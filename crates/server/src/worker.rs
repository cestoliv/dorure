//! What happens without a request: reminders fire, and runs start, go out by webhook, and fail.

use std::{collections::BTreeSet, time::Duration};

use dorure_domain::{Attempt, DeliveryStatus, Run, RunState};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use sqlx::types::Json as Row;
use tokio::{task::JoinSet, time::sleep};
use uuid::Uuid;

use crate::{
    AppState,
    db::Write,
    error::Error,
    routes::{payload, reminders, runs},
    webhook,
};

/// The seconds from each failed attempt to the next one. The last of the 7 attempts is 45 minutes
/// and 30 seconds after the first.
const WAITS: [i64; 6] = [30, 120, 300, 600, 780, 900];
/// A delivery that this process took and never finished is free again after this. It is longer than
/// the timeout of a request.
const LEASE: SignedDuration = SignedDuration::from_mins(1);
const PAUSE: Duration = Duration::from_secs(5);

/// Runs until the process ends. Several processes can do it at once.
pub async fn run(state: AppState) {
    // It starts before the first look, so no commit falls in between.
    let mut commits = state.commits.subscribe();
    loop {
        if let Err(error) = tick(&state, Timestamp::now()).await {
            tracing::error!("the worker failed: {error}");
        }
        tokio::select! {
            // An error says that it missed some.
            _ = commits.recv() => {}
            () = sleep(PAUSE) => {}
        }
    }
}

/// Does everything that is due. It commits nothing when nothing is, or it would wake itself forever.
// ponytail: it waits for every request that it sends, so a bot that never answers delays the others
// by 10 seconds. Send outside the loop when that hurts.
pub async fn tick(state: &AppState, now: Timestamp) -> Result<(), Error> {
    expire(state, now).await?;
    start(state, now).await?;
    remind(state, now).await?;
    dispatch(state, now).await?;
    send_due(state, now).await?;
    sqlx::query(
        "DELETE FROM webhook_deliveries
         WHERE status <> 'pending' AND created_at < $1::timestamptz - interval '30 days'",
    )
    .bind(now.to_string())
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// Logs the error of one item, so that it does not stop the others.
fn skip(what: &str, id: Uuid, result: Result<(), Error>) {
    if let Err(error) = result {
        tracing::error!("cannot {what} {id}: {error}");
    }
}

/// Fails the runs that their bot did not acknowledge in time.
async fn expire(state: &AppState, now: Timestamp) -> Result<(), Error> {
    let late: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.workspace_id, r.id FROM bot_runs r
         JOIN workspaces w ON w.id = r.workspace_id AND w.deleted_at IS NULL
         WHERE r.state = 'delivered' AND r.ack_by <= $1::timestamptz",
    )
    .bind(now.to_string())
    .fetch_all(&state.pool)
    .await?;
    for (workspace_id, id) in late {
        skip(
            "expire the run",
            id,
            expire_one(state, workspace_id, id, now).await,
        );
    }
    Ok(())
}

async fn expire_one(
    state: &AppState,
    workspace_id: Uuid,
    id: Uuid,
    now: Timestamp,
) -> Result<(), Error> {
    let mut write = Write::system(state, workspace_id, now).await?;
    let run = runs::find(write.conn(), workspace_id, id).await?;
    // It can have changed before the lock.
    let (Some(from), Some(until)) = (run.delivered_at, run.ack_by.filter(|until| *until <= now))
    else {
        return Ok(());
    };
    let minutes = until.duration_since(from).as_mins();
    let reason = format!("The bot did not acknowledge the task within {minutes} min.");
    runs::fail(&mut write, &run, &reason).await?;
    write.commit().await
}

/// Gives a run to the tasks whose start has come, because no write does it for them.
async fn start(state: &AppState, now: Timestamp) -> Result<(), Error> {
    let mut db = state.pool.acquire().await?;
    let workspaces = runs::unsettled(&mut db, now).await?;
    drop(db);
    for id in workspaces {
        let settled = async { Write::system(state, id, now).await?.commit().await };
        skip("start the tasks of the workspace", id, settled.await);
    }
    Ok(())
}

/// Fires the reminders whose moment has come.
async fn remind(state: &AppState, now: Timestamp) -> Result<(), Error> {
    let mut db = state.pool.acquire().await?;
    let due = reminders::due(&mut db, None, None, now).await?;
    drop(db);
    let workspaces: BTreeSet<Uuid> = due.iter().map(|due| due.workspace_id).collect();
    for id in workspaces {
        skip(
            "remind in the workspace",
            id,
            remind_in(state, id, now).await,
        );
    }
    Ok(())
}

async fn remind_in(state: &AppState, workspace_id: Uuid, now: Timestamp) -> Result<(), Error> {
    let mut write = Write::system(state, workspace_id, now).await?;
    // Another worker can have fired some before the lock.
    let due = reminders::due(write.conn(), Some(workspace_id), None, now).await?;
    if due.is_empty() {
        return Ok(());
    }
    for due in &due {
        reminders::fire(&mut write, due).await?;
    }
    write.commit().await
}

/// Gives the free slots of the bots with a webhook to their oldest runs, and queues a delivery for
/// each run that needs one.
async fn dispatch(state: &AppState, now: Timestamp) -> Result<(), Error> {
    let workspaces: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT r.workspace_id FROM bot_runs r
         JOIN workspaces w ON w.id = r.workspace_id AND w.deleted_at IS NULL
         JOIN bots b ON b.actor_id = r.bot_id AND b.webhook_url IS NOT NULL
         WHERE r.state = 'pending' AND NOT EXISTS (
            SELECT FROM webhook_deliveries d WHERE d.run_id = r.id AND d.status = 'pending'
         ) AND (r.dispatched_at IS NOT NULL OR b.max_concurrent_runs > (
            SELECT count(*) FROM bot_runs o
            WHERE o.bot_id = b.actor_id AND o.ended_at IS NULL AND o.dispatched_at IS NOT NULL
         ))",
    )
    .fetch_all(&state.pool)
    .await?;
    for id in workspaces {
        skip(
            "dispatch in the workspace",
            id,
            dispatch_in(state, id, now).await,
        );
    }
    Ok(())
}

async fn dispatch_in(state: &AppState, workspace_id: Uuid, now: Timestamp) -> Result<(), Error> {
    // Every write of a run holds this lock, so the count of the slots stays true.
    let mut write = Write::system(state, workspace_id, now).await?;
    sqlx::query(
        "WITH queue AS (
            SELECT r.id, b.max_concurrent_runs - (
                SELECT count(*) FROM bot_runs o
                WHERE o.bot_id = b.actor_id AND o.ended_at IS NULL AND o.dispatched_at IS NOT NULL
            ) AS free, row_number() OVER (PARTITION BY r.bot_id ORDER BY r.created_at, r.id) AS place
            FROM bot_runs r JOIN bots b ON b.actor_id = r.bot_id AND b.webhook_url IS NOT NULL
            WHERE r.workspace_id = $1 AND r.state = 'pending' AND r.dispatched_at IS NULL
         )
         UPDATE bot_runs SET dispatched_at = $2::timestamptz
         WHERE id IN (SELECT id FROM queue WHERE place <= free)",
    )
    .bind(workspace_id)
    .bind(now.to_string())
    .execute(write.conn())
    .await?;
    sqlx::query(
        "INSERT INTO webhook_deliveries
            (workspace_id, bot_id, run_id, event, status, next_attempt_at)
         SELECT r.workspace_id, r.bot_id, r.id,
            CASE WHEN r.answer_comment_id IS NULL THEN 'task.ready' ELSE 'task.answered' END,
            'pending', $2::timestamptz
         FROM bot_runs r JOIN bots b ON b.actor_id = r.bot_id AND b.webhook_url IS NOT NULL
         WHERE r.workspace_id = $1 AND r.state = 'pending' AND r.dispatched_at IS NOT NULL
         ORDER BY r.created_at, r.id
         ON CONFLICT (run_id) WHERE status = 'pending' DO NOTHING",
    )
    .bind(workspace_id)
    .bind(now.to_string())
    .execute(write.conn())
    .await?;
    write.commit().await
}

#[derive(Clone, Copy, Deserialize)]
struct Due {
    id: Uuid,
    workspace_id: Uuid,
    bot_id: Uuid,
    run_id: Uuid,
    /// The end of the lease.
    next_attempt_at: Timestamp,
}

async fn send_due(state: &AppState, now: Timestamp) -> Result<(), Error> {
    // The lease and SKIP LOCKED keep two workers off the same delivery, and no lock is held while
    // the request runs.
    let due: Vec<Row<Due>> = sqlx::query_scalar(
        "UPDATE webhook_deliveries SET next_attempt_at = $2::timestamptz, sending = true
         WHERE id IN (
            SELECT d.id FROM webhook_deliveries d
            JOIN workspaces w ON w.id = d.workspace_id AND w.deleted_at IS NULL
            WHERE d.status = 'pending' AND d.next_attempt_at <= $1::timestamptz
            ORDER BY d.next_attempt_at LIMIT 20 FOR UPDATE OF d SKIP LOCKED
         ) RETURNING to_jsonb(webhook_deliveries)",
    )
    .bind(now.to_string())
    .bind((now + LEASE).to_string())
    .fetch_all(&state.pool)
    .await?;
    let mut sending = JoinSet::new();
    for Row(due) in due {
        let state = state.clone();
        sending.spawn(async move {
            skip(
                "send the delivery",
                due.id,
                send_one(&state, due, now).await,
            );
        });
    }
    while sending.join_next().await.is_some() {}
    Ok(())
}

async fn send_one(state: &AppState, due: Due, now: Timestamp) -> Result<(), Error> {
    let mut db = state.pool.acquire().await?;
    let run = runs::find(&mut db, due.workspace_id, due.run_id).await?;
    let scope = runs::as_bot(&run);
    let target = target(&mut db, due.workspace_id, due.bot_id, now).await?;
    let Some(target) = target.filter(|_| run.state == RunState::Pending) else {
        // The run stays in the inbox when the bot has no webhook any more.
        sqlx::query(
            "UPDATE webhook_deliveries SET status = 'cancelled', next_attempt_at = NULL
             WHERE id = $1 AND status = 'pending'",
        )
        .bind(due.id)
        .execute(&mut *db)
        .await?;
        return Ok(());
    };
    // At each attempt, because the URLs of the attachments end before the last one.
    let payload = payload(state, &mut db, &scope, Some(&run), now).await?;
    drop(db);
    let body = serde_json::to_string(&payload).expect("a payload is JSON");
    let (attempt, unanswered) = webhook::send(
        state,
        &target.url,
        &target.secrets,
        due.id,
        body.clone(),
        now,
    )
    .await;
    record(state, due, &body, attempt, unanswered, now).await
}

/// Where the webhooks of a bot go, and what signs them.
#[derive(Deserialize)]
pub(crate) struct Target {
    pub url: String,
    pub secrets: Vec<String>,
}

/// `None` for a bot without a webhook.
pub(crate) async fn target(
    db: &mut sqlx::PgConnection,
    workspace_id: Uuid,
    bot_id: Uuid,
    now: Timestamp,
) -> Result<Option<Target>, Error> {
    let target: Option<Row<Target>> = sqlx::query_scalar(
        "SELECT jsonb_build_object('url', webhook_url, 'secrets', array_remove(ARRAY[
            webhook_secret, CASE WHEN secret_rotated_at > $3::timestamptz - interval '24 hours'
                THEN previous_secret END
         ], NULL)) FROM bots
         WHERE workspace_id = $1 AND actor_id = $2 AND webhook_url IS NOT NULL",
    )
    .bind(workspace_id)
    .bind(bot_id)
    .bind(now.to_string())
    .fetch_optional(db)
    .await?;
    Ok(target.map(|Row(target)| target))
}

async fn record(
    state: &AppState,
    due: Due,
    body: &str,
    attempt: Attempt,
    unanswered: bool,
    now: Timestamp,
) -> Result<(), Error> {
    let now = now + SignedDuration::from_millis(attempt.latency_ms);
    let mut write = Write::system(state, due.workspace_id, now).await?;
    let (status, attempts): (String, i32) = sqlx::query_as(
        "UPDATE webhook_deliveries SET attempts = attempts || jsonb_build_array($2), body = $3,
            sending = false, unanswered = unanswered OR $4
         WHERE id = $1 RETURNING status, jsonb_array_length(attempts)",
    )
    .bind(due.id)
    .bind(Row(&attempt))
    .bind(body)
    .bind(unanswered)
    .fetch_one(write.conn())
    .await?;
    // The run can have moved on while the request ran: the bot was faster, or a person took the task
    // back. Then the result is only for the log.
    let waiting = status == DeliveryStatus::Pending.as_str();
    let worked = attempt
        .status
        .is_some_and(|status| (200..300).contains(&status));
    let wait = usize::try_from(attempts - 1)
        .ok()
        .and_then(|i| WAITS.get(i));
    let next = match (worked, wait) {
        (true, _) => DeliveryStatus::Delivered,
        (false, _) if !waiting => return write.commit().await,
        (false, Some(_)) => DeliveryStatus::Pending,
        (false, None) => DeliveryStatus::Failed,
    };
    sqlx::query(
        "UPDATE webhook_deliveries SET status = $2, next_attempt_at = CASE
            WHEN $2 <> 'pending' THEN NULL
            WHEN next_attempt_at = $4::timestamptz THEN $3::timestamptz
            -- Someone asked for another attempt while this one ran.
            ELSE next_attempt_at END WHERE id = $1",
    )
    .bind(due.id)
    .bind(next.as_str())
    .bind((now + SignedDuration::from_secs(wait.copied().unwrap_or_default())).to_string())
    .bind(due.next_attempt_at.to_string())
    .execute(write.conn())
    .await?;
    if waiting {
        let run: Run = runs::find(write.conn(), due.workspace_id, due.run_id).await?;
        match next {
            DeliveryStatus::Delivered => {
                runs::delivered(&mut write, &run).await?;
            }
            DeliveryStatus::Failed => {
                let last = match (attempt.status, attempt.error) {
                    (Some(status), _) => format!("The last answer was {status}."),
                    (None, error) => format!("Last error: {}.", error.unwrap_or_default()),
                };
                let reason = format!("The webhook failed {attempts} times. {last}");
                runs::fail(&mut write, &run, &reason).await?;
            }
            _ => {}
        }
    }
    write.commit().await
}
