//! The log of the webhooks of a bot.

use axum::{extract::State, http::StatusCode};
use dorure_domain::{Delivery, DeliveryStatus, Run, RunState, Status, TaskPatch};
use jiff::Timestamp;
use serde::Deserialize;
use sqlx::{PgExecutor, types::Json as Row};
use uuid::Uuid;

use super::{
    bots::{self, BotPath},
    payload, runs, tasks,
};
use crate::{
    AppState,
    auth::{Admin, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path},
    webhook, worker,
};

/// Selects the deliveries of the workspace `$1` as `Delivery`. More conditions can follow.
macro_rules! select {
    () => {
        "SELECT to_jsonb(d) || jsonb_build_object('task_id', r.task_id)
         FROM webhook_deliveries d LEFT JOIN bot_runs r ON r.id = d.run_id
         WHERE d.workspace_id = $1"
    };
}

async fn find(db: impl PgExecutor<'_>, scope: &Scope, id: Uuid) -> Result<Delivery, Error> {
    let Row(delivery) = sqlx::query_scalar(concat!(select!(), " AND d.id = $2"))
        .bind(scope.workspace_id)
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(delivery)
}

/// The last 100 webhooks of a bot, newest first. They stay for 30 days.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/deliveries",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Delivery>), (status = "4XX", body = Error)),
)]
pub async fn list_deliveries(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
) -> Result<Json<Vec<Row<Delivery>>>, Error> {
    let mut db = state.pool.acquire().await?;
    bots::find(&mut db, &scope, bot_id).await?;
    let deliveries = sqlx::query_scalar(concat!(
        select!(),
        " AND d.bot_id = $2 ORDER BY d.created_at DESC, d.id DESC LIMIT 100"
    ))
    .bind(scope.workspace_id)
    .bind(bot_id)
    .fetch_all(&mut *db)
    .await?;
    Ok(Json(deliveries))
}

/// Send a `test.ping` to the webhook of a bot, once. The answer says how it went.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/test",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    responses((status = 200, body = Delivery), (status = "4XX", body = Error)),
)]
pub async fn send_test_event(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
) -> Result<Json<Delivery>, Error> {
    let now = Timestamp::now();
    let mut db = state.pool.acquire().await?;
    bots::find(&mut db, &scope, bot_id).await?;
    let target = worker::target(&mut db, scope.workspace_id, bot_id, now)
        .await?
        .ok_or_else(|| Error::unprocessable("no_webhook", "the bot has no webhook URL"))?;
    let bot = Scope {
        actor_id: bot_id,
        user_id: None,
        ..scope
    };
    let payload = payload::build(&state, &mut db, &bot, None, now).await?;
    drop(db);
    let body = serde_json::to_string(&payload).expect("a payload is JSON");
    let id = Uuid::now_v7();
    let (attempt, _) =
        webhook::send(&state, &target.url, &target.secrets, id, body.clone(), now).await;
    let status = match attempt.status {
        Some(200..300) => DeliveryStatus::Delivered,
        _ => DeliveryStatus::Failed,
    };
    sqlx::query(
        "INSERT INTO webhook_deliveries (id, workspace_id, bot_id, event, status, attempts, body)
         VALUES ($1, $2, $3, $4, $5, jsonb_build_array($6), $7)",
    )
    .bind(id)
    .bind(scope.workspace_id)
    .bind(bot_id)
    .bind(payload.event.as_str())
    .bind(status.as_str())
    .bind(Row(attempt))
    .bind(body)
    .execute(&state.pool)
    .await?;
    Ok(Json(find(&state.pool, &scope, id).await?))
}

#[derive(Deserialize)]
pub struct DeliveryPath {
    delivery_id: Uuid,
}

/// Send the run of a delivery again. A delivery that waits for its next attempt goes out now. One
/// whose task the bot did not start goes out with a new id. A task in Error goes back to Todo, with a
/// new run. Anything else is a 409.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/deliveries/{delivery_id}/redeliver",
    params(("workspace_id" = Uuid, Path), ("delivery_id" = Uuid, Path)),
    responses((status = 200, body = Run), (status = "4XX", body = Error)),
)]
pub async fn redeliver(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(DeliveryPath { delivery_id }): Path<DeliveryPath>,
) -> Result<Json<Run>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let delivery = find(write.conn(), &scope, delivery_id).await?;
    let Some(run_id) = delivery.run_id else {
        return Err(Error::unprocessable(
            "no_run",
            "this was a test event, so send another one",
        ));
    };
    let mut run = runs::find(write.conn(), scope.workspace_id, run_id).await?;
    if delivery.status == DeliveryStatus::Pending {
        sqlx::query(
            "UPDATE webhook_deliveries SET next_attempt_at = $2::timestamptz WHERE id = $1",
        )
        .bind(delivery_id)
        // The worker compares it with its own clock, which can be behind the one of the database.
        .bind(write.now.to_string())
        .execute(write.conn())
        .await?;
    } else if matches!(run.state, RunState::Delivered | RunState::Acknowledged) {
        run = runs::send_again(&mut write, &run).await?;
    } else {
        let task = tasks::find(write.conn(), &scope, run.task_id).await?;
        let failed = run.state == RunState::Error && task.status == Status::Error;
        if !failed || task.delegate_id != Some(run.bot_id) {
            return Err(Error::new(
                StatusCode::CONFLICT,
                "nothing_to_redeliver",
                format!(
                    "the run is over or the bot works on it: {}",
                    run.state.as_str()
                ),
            ));
        }
        let patch = TaskPatch {
            status: Some(Status::Todo),
            ..TaskPatch::default()
        };
        tasks::update(&mut write, &scope, task.id, patch).await?;
        runs::settle(&mut write, scope.workspace_id).await?;
        // A predecessor can hold the task back, and then the run comes later.
        run = runs::open_of(write.conn(), &scope, task.id)
            .await?
            .unwrap_or(run);
    }
    write.commit().await?;
    Ok(Json(run))
}
