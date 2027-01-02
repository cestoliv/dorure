//! The runs of bots: how they follow their tasks, and what a bot does with them.

use std::collections::BTreeSet;

use axum::{extract::State, http::StatusCode};
use dorure_domain::{
    Comment, Hlc, LinkKind, NewComment, NewQuestion, Payload, Run, RunState, RunView, Status, Task,
    TaskPatch, bot_eligible, run_follows,
};
use jiff::{SignedDuration, Timestamp, civil::Date, tz::TimeZone};
use serde::Deserialize;
use sqlx::{PgConnection, PgExecutor, types::Json as Row};
use utoipa::IntoParams;
use uuid::Uuid;

use super::{comments, payload, tasks};
use crate::{
    AppState,
    auth::{Anyone, Robot, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path, Query},
};

/// What `bot_eligible` needs of the task `t`.
macro_rules! facts {
    () => {
        "jsonb_build_object('status', t.status, 'start_date', t.start_date,
            'start_time', t.start_time, 'predecessors', ARRAY(
                SELECT p.status FROM task_links l
                JOIN tasks p ON p.workspace_id = l.workspace_id AND p.id = l.source_task_id
                WHERE l.workspace_id = t.workspace_id AND l.target_task_id = t.id AND l.kind = $2
                    AND p.deleted_at IS NULL
            ))"
    };
}

#[derive(Deserialize)]
struct Facts {
    status: Status,
    start_date: Option<Date>,
    start_time: Option<Timestamp>,
    predecessors: Vec<Status>,
}

impl Facts {
    // ponytail: the day is the one in UTC. Use the time zone of the assignee once users have one.
    fn eligible(&self, bot: Uuid, now: Timestamp) -> bool {
        bot_eligible(
            Some(bot),
            self.status,
            self.start_date,
            self.start_time,
            TimeZone::UTC.to_datetime(now).date(),
            now,
            &self.predecessors,
        )
    }
}

/// Makes the runs of a workspace agree with its tasks: open runs go on or end, and a task that a bot
/// can start gets one.
// ponytail: each write looks at every open run and every delegated Todo task of the workspace. Give
// it the changed tasks when a workspace has thousands of them.
pub(crate) async fn settle(write: &mut Write, workspace_id: Uuid) -> Result<(), Error> {
    let now = write.now;
    let open: Vec<Row<(Run, Option<Facts>)>> = sqlx::query_scalar(concat!(
        "SELECT jsonb_build_array(to_jsonb(r),
            CASE WHEN t.deleted_at IS NULL AND t.delegate_id = r.bot_id THEN ",
        facts!(),
        " END) FROM bot_runs r JOIN tasks t ON t.workspace_id = r.workspace_id AND t.id = r.task_id
         WHERE r.workspace_id = $1 AND r.ended_at IS NULL ORDER BY r.id"
    ))
    .bind(workspace_id)
    .bind(LinkKind::NextToStart.as_str())
    .fetch_all(write.conn())
    .await?;
    for Row((run, facts)) in open {
        let status = facts.as_ref().map(|facts| facts.status);
        let eligible = facts.is_some_and(|facts| facts.eligible(run.bot_id, now));
        let state = run_follows(&run, status, eligible);
        if state != run.state {
            advance(write, &run, state).await?;
        }
    }

    for (_, task, bot) in startable(write.conn(), Some(workspace_id), now).await? {
        let Row(run): Row<Run> = sqlx::query_scalar(
            "INSERT INTO bot_runs (workspace_id, task_id, bot_id) VALUES ($1, $2, $3)
             RETURNING to_jsonb(bot_runs)",
        )
        .bind(workspace_id)
        .bind(task)
        .bind(bot)
        .fetch_one(write.conn())
        .await?;
        write
            .event("run", run.id, "created", None::<&Run>, Some(&run))
            .await?;
    }
    Ok(())
}

/// How long a person can undo the close of a task without a new start for its bot.
const UNDO: SignedDuration = SignedDuration::from_mins(5);

/// Gives the bot its run back when a person undoes a close, so that it goes on and does not start
/// over. Call it only when a closed task has just opened again. After a close of the bot itself, or
/// a longer time, the work is over.
pub(super) async fn resume(write: &mut Write, task: &Task) -> Result<(), Error> {
    let last: Option<Row<(Run, RunState, Option<Timestamp>)>> = sqlx::query_scalar(
        "SELECT jsonb_build_array(to_jsonb(r), e.payload->'state'->'old', e.payload->'ack_by'->'old')
         FROM bot_runs r
         JOIN actors a ON a.id = r.bot_id AND a.deactivated_at IS NULL
         JOIN events e ON e.workspace_id = r.workspace_id
            AND e.entity_type = 'run' AND e.entity_id = r.id AND e.payload->'state'->>'new' = 'done'
         WHERE r.workspace_id = $1 AND r.task_id = $2 AND r.state = 'done' AND r.bot_id = $4
            AND e.actor_id IS DISTINCT FROM r.bot_id AND r.ended_at >= $3::timestamptz
            -- An older run ended before this close.
            AND e.seq > (
                SELECT max(c.seq) FROM events c
                WHERE c.workspace_id = $1 AND c.entity_type = 'task' AND c.entity_id = $2
                    AND c.payload->'status'->>'new' IN ('done', 'cancelled')
            )",
    )
    .bind(task.workspace_id)
    .bind(task.id)
    .bind((write.now - UNDO).to_string())
    .bind(task.delegate_id)
    .fetch_optional(write.conn())
    .await?;
    let Some(Row((run, state, ack_by))) = last else {
        return Ok(());
    };
    // Another status than the old one is a new decision, and `settle` follows it.
    let old = match run.started_at {
        Some(_) => Status::InProgress,
        None => Status::Todo,
    };
    if task.status == old {
        let mut after = run.clone();
        // The bot could not acknowledge while the task was closed.
        let pause = run
            .ended_at
            .map_or(SignedDuration::ZERO, |end| write.now.duration_since(end));
        (after.state, after.ack_by, after.ended_at) = (state, ack_by.map(|by| by + pause), None);
        save(write, &run, &after).await?;
    }
    Ok(())
}

/// The workspace, the task and the bot of each task that can start and has no open run, in one
/// workspace or in all the live ones.
async fn startable(
    db: &mut PgConnection,
    workspace_id: Option<Uuid>,
    now: Timestamp,
) -> Result<Vec<(Uuid, Uuid, Uuid)>, Error> {
    let waiting: Vec<Row<(Uuid, Uuid, Uuid, Facts)>> = sqlx::query_scalar(concat!(
        "SELECT jsonb_build_array(t.workspace_id, t.id, b.actor_id, ",
        facts!(),
        ") FROM tasks t
         JOIN workspaces w ON w.id = t.workspace_id AND w.deleted_at IS NULL
         JOIN bots b ON b.workspace_id = t.workspace_id AND b.actor_id = t.delegate_id
         JOIN actors a ON a.id = b.actor_id AND a.deactivated_at IS NULL
         WHERE ($1::uuid IS NULL OR t.workspace_id = $1) AND t.status = 'todo'
            AND t.deleted_at IS NULL AND NOT EXISTS (
                SELECT FROM bot_runs r
                WHERE r.workspace_id = t.workspace_id AND r.task_id = t.id AND r.ended_at IS NULL
            )
         ORDER BY t.id"
    ))
    .bind(workspace_id)
    .bind(LinkKind::NextToStart.as_str())
    .fetch_all(db)
    .await?;
    let ready = waiting
        .into_iter()
        .filter_map(|Row((workspace, task, bot, facts))| {
            facts.eligible(bot, now).then_some((workspace, task, bot))
        });
    Ok(ready.collect())
}

/// The workspaces where the start of a task has come since their last write.
pub(crate) async fn unsettled(
    db: &mut PgConnection,
    now: Timestamp,
) -> Result<BTreeSet<Uuid>, Error> {
    let ready = startable(db, None, now).await?;
    Ok(ready.into_iter().map(|(workspace, ..)| workspace).collect())
}

/// The run as it is after it enters a state now. The caller can change more of it before `save`.
fn entered(run: &Run, state: RunState, now: Timestamp) -> Run {
    let mut run = run.clone();
    run.state = state;
    run.ack_by = None;
    match state {
        RunState::Pending | RunState::Delivered => {}
        RunState::Acknowledged => {
            run.acknowledged_at.get_or_insert(now);
        }
        RunState::Active | RunState::AwaitingInput => {
            run.acknowledged_at.get_or_insert(now);
            run.started_at.get_or_insert(now);
        }
        RunState::Done | RunState::Error | RunState::Cancelled => run.ended_at = Some(now),
    }
    run
}

async fn advance(write: &mut Write, run: &Run, state: RunState) -> Result<Run, Error> {
    let after = entered(run, state, write.now);
    save(write, run, &after).await
}

/// The bot has the run from now on, and has to acknowledge it in time.
pub(crate) async fn delivered(write: &mut Write, run: &Run) -> Result<Run, Error> {
    let minutes: i16 = sqlx::query_scalar(
        "SELECT ack_timeout_minutes FROM bots WHERE workspace_id = $1 AND actor_id = $2",
    )
    .bind(run.workspace_id)
    .bind(run.bot_id)
    .fetch_one(write.conn())
    .await?;
    let now = write.now;
    let mut after = entered(run, RunState::Delivered, now);
    after.dispatched_at.get_or_insert(now);
    after.delivered_at = Some(now);
    after.ack_by = Some(now + SignedDuration::from_mins(minutes.into()));
    save(write, run, &after).await
}

/// Writes a run and logs the change. A webhook that is still on its way is no longer needed once the
/// run leaves `pending`.
async fn save(write: &mut Write, before: &Run, after: &Run) -> Result<Run, Error> {
    let Row(saved): Row<Run> = sqlx::query_scalar(
        "UPDATE bot_runs r SET state = sent.state, error = sent.error,
            question_comment_id = sent.question_comment_id, choices = sent.choices,
            answer_comment_id = sent.answer_comment_id, dispatched_at = sent.dispatched_at,
            delivered_at = sent.delivered_at, ack_by = sent.ack_by,
            acknowledged_at = sent.acknowledged_at, started_at = sent.started_at,
            ended_at = sent.ended_at
         FROM jsonb_populate_record(NULL::bot_runs, $3) AS sent
         WHERE r.workspace_id = $1 AND r.id = $2 RETURNING to_jsonb(r)",
    )
    .bind(before.workspace_id)
    .bind(before.id)
    .bind(Row(after))
    .fetch_one(write.conn())
    .await?;
    if before.state == RunState::Pending && saved.state != RunState::Pending {
        // A bot that acknowledges before its webhook answers has received it.
        let received = saved.ended_at.is_none() && saved.state != RunState::Delivered;
        sqlx::query(
            "UPDATE webhook_deliveries SET next_attempt_at = NULL,
                status = CASE WHEN $3 THEN 'delivered' ELSE 'cancelled' END
             WHERE workspace_id = $1 AND run_id = $2 AND status = 'pending'",
        )
        .bind(before.workspace_id)
        .bind(before.id)
        .bind(received)
        .execute(write.conn())
        .await?;
    }
    let verb = match saved.state {
        RunState::Error => "failed",
        _ => "updated",
    };
    write
        .event("run", before.id, verb, Some(before), Some(&saved))
        .await?;
    Ok(saved)
}

/// Ends an open run that the server gives up on. The task goes to Error, and the bot says why in a
/// comment.
pub(crate) async fn fail(write: &mut Write, run: &Run, reason: &str) -> Result<(), Error> {
    let mut after = entered(run, RunState::Error, write.now);
    after.error = Some(reason.to_owned());
    save(write, run, &after).await?;
    let scope = as_bot(run);
    let task = tasks::find(write.conn(), &scope, run.task_id).await?;
    // An older edit of a device that syncs later must not hide the failure.
    let patch = TaskPatch {
        status: Some(Status::Error),
        ..TaskPatch::default()
    };
    write.claim("task", task.id, patch).await?;
    tasks::set_status(write, &scope, task.id, task.status, Status::Error).await?;
    let comment = NewComment {
        body_md: reason.to_owned(),
    };
    comments::create(write, &scope, None, task.id, comment).await?;
    Ok(())
}

/// The scope of the bot of a run, for what the server does in its name.
pub(crate) fn as_bot(run: &Run) -> Scope {
    Scope {
        workspace_id: run.workspace_id,
        actor_id: run.bot_id,
        role: dorure_domain::Role::Member,
        user_id: None,
    }
}

pub(crate) async fn find(
    db: &mut PgConnection,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<Run, Error> {
    let Row(run) = sqlx::query_scalar(
        "SELECT to_jsonb(bot_runs) FROM bot_runs WHERE workspace_id = $1 AND id = $2",
    )
    .bind(workspace_id)
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(run)
}

/// The runs with these ids that wait for an answer, or all of them. `settle` ends the run of a
/// deleted task, so none of those is left.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Run>>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT to_jsonb(r) FROM bot_runs r
         WHERE workspace_id = $1 AND state = 'awaiting_input'
            AND ($2::uuid[] IS NULL OR id = ANY($2))
         ORDER BY id",
    )
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

pub(super) async fn open_of(
    db: &mut PgConnection,
    scope: &Scope,
    task_id: Uuid,
) -> Result<Option<Run>, Error> {
    let run: Option<Row<Run>> = sqlx::query_scalar(
        "SELECT to_jsonb(bot_runs) FROM bot_runs
         WHERE workspace_id = $1 AND task_id = $2 AND ended_at IS NULL",
    )
    .bind(scope.workspace_id)
    .bind(task_id)
    .fetch_optional(db)
    .await?;
    Ok(run.map(|Row(run)| run))
}

/// Sends a run to its bot once more.
pub(super) async fn send_again(write: &mut Write, run: &Run) -> Result<Run, Error> {
    let mut after = entered(run, RunState::Pending, write.now);
    // A person can take the task back again, as from a bot that has not seen it.
    if after.started_at.is_none() {
        after.acknowledged_at = None;
    }
    save(write, run, &after).await
}

/// The comment of a person answers the open question of a bot, which then gets the run again.
pub(super) async fn answered(
    write: &mut Write,
    scope: &Scope,
    comment: &Comment,
) -> Result<(), Error> {
    let run = open_of(write.conn(), scope, comment.task_id).await?;
    if let Some(run) = run.filter(|run| run.state == RunState::AwaitingInput) {
        // Each pull moves the clock of a device past the time of the server. So an older comment
        // is from a person who had not seen the question.
        if let (Some(clock), Some(question)) = (write.clock, run.question_comment_id) {
            let asked: Row<Timestamp> = sqlx::query_scalar(
                "SELECT to_jsonb(created_at) FROM comments WHERE workspace_id = $1 AND id = $2",
            )
            .bind(run.workspace_id)
            .bind(question)
            .fetch_one(write.conn())
            .await?;
            if clock.time < Hlc::tick(0, asked.0) {
                return Ok(());
            }
        }
        let mut after = entered(&run, RunState::Pending, write.now);
        after.answer_comment_id = Some(comment.id);
        save(write, &run, &after).await?;
    }
    Ok(())
}

pub(super) fn no_run() -> Error {
    Error::new(
        StatusCode::CONFLICT,
        "no_run",
        "the bot has no open run for this task",
    )
}

/// A bot that sets a task In progress acknowledges its run by that. It cannot start a task that the
/// rules keep from it.
pub(super) async fn started(write: &mut Write, scope: &Scope, task: &Task) -> Result<(), Error> {
    if task.delegate_id.is_none() {
        return Ok(());
    }
    let run = open_of(write.conn(), scope, task.id).await?;
    let run = run
        .filter(|run| run.bot_id == scope.actor_id)
        .ok_or_else(no_run)?;
    check_held(&run)?;
    let waits = matches!(run.state, RunState::Active | RunState::AwaitingInput);
    if !waits && received(write, &run).await? {
        advance(write, &run, RunState::Active).await?;
    }
    Ok(())
}

/// Whether the bot can have the last message of its run. When it has not, an acknowledgement is a
/// repeated one for an older message, and it must not hide the answer of a person.
async fn received(write: &mut Write, run: &Run) -> Result<bool, Error> {
    if run.state != RunState::Pending || run.answer_comment_id.is_none() {
        return Ok(true);
    }
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM webhook_deliveries
            WHERE workspace_id = $1 AND run_id = $2 AND status = 'pending'
                AND (sending OR unanswered)
        )",
    )
    .bind(run.workspace_id)
    .bind(run.id)
    .fetch_one(write.conn())
    .await?)
}

/// Refuses a run that the bot does not hold.
fn check_held(run: &Run) -> Result<(), Error> {
    if run.ended_at.is_some() {
        let message = format!("this run has ended: {}", run.state.as_str());
        return Err(Error::new(StatusCode::CONFLICT, "run_ended", message));
    }
    if run.dispatched_at.is_none() {
        return Err(Error::new(
            StatusCode::CONFLICT,
            "not_claimed",
            "this run is in the queue, so claim it first",
        ));
    }
    Ok(())
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct RunFilter {
    task_id: Option<Uuid>,
    bot_id: Option<Uuid>,
    /// True for the runs that have not ended, false for the others.
    open: Option<bool>,
}

/// The runs that match the filters, newest first.
// ponytail: no pagination. Add a cursor when a workspace passes a few thousand runs.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/runs",
    params(("workspace_id" = Uuid, Path), RunFilter),
    responses((status = 200, body = Vec<RunView>), (status = "4XX", body = Error)),
)]
pub async fn list_runs(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Query(filter): Query<RunFilter>,
) -> Result<Json<Vec<Row<RunView>>>, Error> {
    let runs = sqlx::query_scalar(
        "SELECT to_jsonb(v) FROM (
            SELECT r.*, CASE WHEN r.ended_at IS NULL AND r.dispatched_at IS NULL THEN
                row_number() OVER (
                    PARTITION BY r.bot_id, r.ended_at IS NULL AND r.dispatched_at IS NULL
                    ORDER BY r.created_at, r.id
                )
            END AS queue_position
            FROM bot_runs r WHERE r.workspace_id = $1 AND ($3::uuid IS NULL OR r.bot_id = $3)
         ) v
         WHERE ($2::uuid IS NULL OR v.task_id = $2)
            AND ($4::boolean IS NULL OR (v.ended_at IS NULL) = $4)
         ORDER BY v.created_at DESC, v.id DESC",
    )
    .bind(scope.workspace_id)
    .bind(filter.task_id)
    .bind(filter.bot_id)
    .bind(filter.open)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(runs))
}

/// How many more runs the bot can hold.
async fn free_slots(db: &mut PgConnection, scope: &Scope) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "SELECT b.max_concurrent_runs - (
            SELECT count(*) FROM bot_runs r
            WHERE r.bot_id = b.actor_id AND r.ended_at IS NULL AND r.dispatched_at IS NOT NULL
         ) FROM bots b WHERE b.workspace_id = $1 AND b.actor_id = $2",
    )
    .bind(scope.workspace_id)
    .bind(scope.actor_id)
    .fetch_one(db)
    .await?)
}

/// The runs that the bot can claim now, oldest first. It is empty when the bot is full. A bot with a
/// webhook can claim from here too.
#[utoipa::path(get, path = "/v1/bots/me/inbox", responses(
    (status = 200, body = Vec<Run>),
    (status = "4XX", body = Error),
))]
pub async fn list_inbox(
    State(state): State<AppState>,
    Robot(scope): Robot,
) -> Result<Json<Vec<Row<Run>>>, Error> {
    let mut db = state.pool.acquire().await?;
    let free = free_slots(&mut db, &scope).await?;
    // A run with an answer keeps its slot, so it is always there.
    let runs = sqlx::query_scalar(
        "SELECT to_jsonb(q) - 'place' FROM (
            SELECT *, row_number() OVER (
                PARTITION BY dispatched_at IS NULL ORDER BY created_at, id
            ) AS place
            FROM bot_runs WHERE workspace_id = $1 AND bot_id = $2 AND state = 'pending'
         ) q WHERE dispatched_at IS NOT NULL OR place <= $3
         ORDER BY created_at, id",
    )
    .bind(scope.workspace_id)
    .bind(scope.actor_id)
    .bind(free)
    .fetch_all(&mut *db)
    .await?;
    Ok(Json(runs))
}

#[derive(Deserialize)]
pub struct RunPath {
    run_id: Uuid,
}

/// Locks the workspace, so that two workers of a bot never take the same run.
async fn own(state: &AppState, scope: &Scope, id: Uuid) -> Result<(Write, Run), Error> {
    let mut write = Write::begin(state, scope).await?;
    let run = find(write.conn(), scope.workspace_id, id).await?;
    if run.bot_id != scope.actor_id {
        return Err(Error::not_found());
    }
    Ok((write, run))
}

/// Take a run from the inbox. The answer is what a webhook would send. Acknowledge it before
/// `ack_by`. Only one claim works, and the others get a 409.
#[utoipa::path(post, path = "/v1/runs/{run_id}/claim", params(("run_id" = Uuid, Path)), responses(
    (status = 200, body = Payload),
    (status = "4XX", body = Error),
))]
pub async fn claim_run(
    State(state): State<AppState>,
    Robot(scope): Robot,
    Path(RunPath { run_id }): Path<RunPath>,
) -> Result<Json<Payload>, Error> {
    let (mut write, run) = own(&state, &scope, run_id).await?;
    if run.state != RunState::Pending {
        let message = format!("this run is no longer in the inbox: {}", run.state.as_str());
        return Err(Error::new(StatusCode::CONFLICT, "not_claimable", message));
    }
    if run.dispatched_at.is_none() && free_slots(write.conn(), &scope).await? <= 0 {
        return Err(Error::new(
            StatusCode::CONFLICT,
            "bot_is_full",
            "the bot has all the runs it can hold",
        ));
    }
    let run = delivered(&mut write, &run).await?;
    let now = write.now;
    // Before the commit, so that an error does not lose the claim.
    let payload = payload::build(&state, write.conn(), &scope, Some(&run), now).await?;
    write.commit().await?;
    Ok(Json(payload))
}

/// Say that the bot took the run. It can do it again. While the answer of a person is still on its way
/// to the bot, the run stays `pending`, and the bot has to acknowledge the answer.
#[utoipa::path(post, path = "/v1/runs/{run_id}/ack", params(("run_id" = Uuid, Path)), responses(
    (status = 200, body = Run),
    (status = "4XX", body = Error),
))]
pub async fn acknowledge_run(
    State(state): State<AppState>,
    Robot(scope): Robot,
    Path(RunPath { run_id }): Path<RunPath>,
) -> Result<Json<Run>, Error> {
    let (mut write, mut run) = own(&state, &scope, run_id).await?;
    check_held(&run)?;
    // A webhook that is still waiting for its answer leaves the run pending.
    if matches!(run.state, RunState::Pending | RunState::Delivered)
        && received(&mut write, &run).await?
    {
        // After an answer, the task is In progress already.
        let next = match run.started_at {
            Some(_) => RunState::Active,
            None => RunState::Acknowledged,
        };
        run = advance(&mut write, &run, next).await?;
        write.commit().await?;
    }
    Ok(Json(run))
}

/// Ask a person. The question becomes a comment, and the next comment of a person is the answer. The
/// bot then gets the run again, as `task.answered`.
#[utoipa::path(post, path = "/v1/runs/{run_id}/question", params(("run_id" = Uuid, Path)),
    request_body = NewQuestion,
    responses((status = 200, body = Run), (status = "4XX", body = Error)),
)]
pub async fn ask_question(
    State(state): State<AppState>,
    Robot(scope): Robot,
    Path(RunPath { run_id }): Path<RunPath>,
    Json(new): Json<NewQuestion>,
) -> Result<Json<Run>, Error> {
    let blank = |choice: &String| choice.trim().is_empty() || choice.chars().count() > 255;
    if new.choices.len() > 3 || new.choices.iter().any(blank) {
        return Err(Error::unprocessable(
            "invalid",
            "a question has at most 3 choices, each with 1 to 255 characters",
        ));
    }
    let (mut write, run) = own(&state, &scope, run_id).await?;
    check_held(&run)?;
    if !received(&mut write, &run).await? {
        return Err(Error::new(
            StatusCode::CONFLICT,
            "answer_waiting",
            "a person answered the last question, so take the answer first",
        ));
    }
    let body_md = new.body_md;
    let question = NewComment { body_md };
    let comment = comments::create(&mut write, &scope, None, run.task_id, question).await?;
    let mut after = entered(&run, RunState::AwaitingInput, write.now);
    after.question_comment_id = Some(comment.id);
    after.choices = new.choices;
    after.answer_comment_id = None;
    let run = save(&mut write, &run, &after).await?;
    let patch = TaskPatch {
        status: Some(Status::InProgress),
        ..TaskPatch::default()
    };
    tasks::update(&mut write, &scope, run.task_id, patch).await?;
    write.commit().await?;
    Ok(Json(run))
}
