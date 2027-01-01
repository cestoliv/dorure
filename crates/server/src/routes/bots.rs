use axum::{extract::State, http::StatusCode};
use dorure_domain::{
    Bot, BotPatch, BotSecret, CreatedToken, NewBot, NewToken, TaskPatch, Token, TokenKind,
};
use serde::Deserialize;
use sqlx::{PgConnection, PgExecutor, types::Json as Row};
use uuid::Uuid;

use super::tasks;
use crate::{
    AppState,
    auth::{self, Admin, Anyone, Holder, Scope, issue},
    db::Write,
    error::Error,
    extract::{Json, Path},
    webhook,
};

#[derive(Deserialize)]
pub struct BotPath {
    pub bot_id: Uuid,
}

#[derive(Deserialize)]
pub struct BotTokenPath {
    bot_id: Uuid,
    token_id: Uuid,
}

/// Selects the bots of the workspace `$1` as `Bot`. More conditions can follow.
macro_rules! select {
    () => {
        "SELECT to_jsonb(r) FROM (
            SELECT b.actor_id AS id, b.workspace_id, b.name, b.icon, b.color, b.webhook_url,
                b.ack_timeout_minutes, b.max_concurrent_runs, b.created_at, b.updated_at,
                a.deactivated_at
            FROM bots b JOIN actors a ON a.workspace_id = b.workspace_id AND a.id = b.actor_id
            WHERE b.workspace_id = $1
        ) r WHERE true"
    };
}

/// A deleted bot is not found.
pub(super) async fn find(db: &mut PgConnection, scope: &Scope, id: Uuid) -> Result<Bot, Error> {
    let Row(bot) = sqlx::query_scalar(concat!(
        select!(),
        " AND r.id = $2 AND r.deactivated_at IS NULL"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(bot)
}

/// The bots with these actor ids, or all of them, oldest first. Deleted ones have `deactivated_at`.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Bot>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        select!(),
        " AND ($2::uuid[] IS NULL OR r.id = ANY($2)) ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// The bots of the workspace, oldest first. Deleted ones have `deactivated_at`, so that a client can
/// name the author of old work.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/bots",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Bot>), (status = "4XX", body = Error)),
)]
pub async fn list_bots(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
) -> Result<Json<Vec<Row<Bot>>>, Error> {
    Ok(Json(rows(&state.pool, &scope, None).await?))
}

#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/bots",
    params(("workspace_id" = Uuid, Path)),
    request_body = NewBot,
    responses((status = 201, body = Bot), (status = "4XX", body = Error)),
)]
pub async fn create_bot(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Json(new): Json<NewBot>,
) -> Result<(StatusCode, Json<Bot>), Error> {
    if let Some(url) = &new.webhook_url {
        webhook::check_url(url)?;
    }
    let mut write = Write::begin(&state, &scope).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO actors (workspace_id, kind, role) VALUES ($1, 'bot', 'member') RETURNING id",
    )
    .bind(scope.workspace_id)
    .fetch_one(write.conn())
    .await?;
    sqlx::query(
        "INSERT INTO bots (workspace_id, actor_id, name, icon, color, webhook_url,
            ack_timeout_minutes, max_concurrent_runs)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .bind(new.name)
    .bind(new.icon)
    .bind(new.color)
    .bind(new.webhook_url)
    .bind(new.ack_timeout_minutes)
    .bind(new.max_concurrent_runs)
    .execute(write.conn())
    .await?;
    let bot = find(write.conn(), &scope, id).await?;
    write
        .event("bot", id, "created", None::<&Bot>, Some(&bot))
        .await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(bot)))
}

#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    request_body = BotPatch,
    responses((status = 200, body = Bot), (status = "4XX", body = Error)),
)]
pub async fn update_bot(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
    Json(patch): Json<BotPatch>,
) -> Result<Json<Bot>, Error> {
    if let Some(Some(url)) = &patch.webhook_url {
        webhook::check_url(url)?;
    }
    let mut write = Write::begin(&state, &scope).await?;
    let before = find(write.conn(), &scope, bot_id).await?;
    let mut wanted = before.clone();
    macro_rules! set {
        ($($field:ident),*) => {$(
            if let Some(value) = patch.$field {
                wanted.$field = value;
            }
        )*};
    }
    set!(
        name,
        icon,
        color,
        webhook_url,
        ack_timeout_minutes,
        max_concurrent_runs
    );
    if wanted == before {
        return Ok(Json(before));
    }
    sqlx::query(
        "UPDATE bots SET name = $3, icon = $4, color = $5, webhook_url = $6,
            ack_timeout_minutes = $7, max_concurrent_runs = $8, updated_at = statement_timestamp()
         WHERE workspace_id = $1 AND actor_id = $2",
    )
    .bind(scope.workspace_id)
    .bind(bot_id)
    .bind(wanted.name)
    .bind(wanted.icon)
    .bind(wanted.color)
    .bind(wanted.webhook_url)
    .bind(wanted.ack_timeout_minutes)
    .bind(wanted.max_concurrent_runs)
    .execute(write.conn())
    .await?;
    let after = find(write.conn(), &scope, bot_id).await?;
    write
        .event("bot", bot_id, "updated", Some(&before), Some(&after))
        .await?;
    write.commit().await?;
    Ok(Json(after))
}

/// Delete a bot and its tokens. Its open tasks lose their delegate and stay with their assignee.
/// Closed tasks and comments still name it.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_bot(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let before = find(write.conn(), &scope, bot_id).await?;
    let tasks: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM tasks
         WHERE workspace_id = $1 AND delegate_id = $2 AND deleted_at IS NULL
            AND status NOT IN ('done', 'cancelled')
         ORDER BY id",
    )
    .bind(scope.workspace_id)
    .bind(bot_id)
    .fetch_all(write.conn())
    .await?;
    for task in tasks {
        let patch = TaskPatch {
            delegate_id: Some(None),
            ..TaskPatch::default()
        };
        tasks::update(&mut write, &scope, task, patch).await?;
    }
    sqlx::query("DELETE FROM tokens WHERE workspace_id = $1 AND bot_id = $2")
        .bind(scope.workspace_id)
        .bind(bot_id)
        .execute(write.conn())
        .await?;
    let Row(deactivated_at) = sqlx::query_scalar(
        "UPDATE actors SET deactivated_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2 RETURNING to_jsonb(deactivated_at)",
    )
    .bind(scope.workspace_id)
    .bind(bot_id)
    .fetch_one(write.conn())
    .await?;
    let after = Bot {
        deactivated_at,
        ..before.clone()
    };
    write
        .event("bot", bot_id, "deleted", Some(&before), Some(&after))
        .await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Selects the `BotSecret` of the bot `$2` in the workspace `$1`.
const SECRET: &str = "SELECT to_jsonb(r) FROM (
    SELECT webhook_secret AS secret, secret_rotated_at AS rotated_at,
        CASE WHEN both_sign THEN previous_secret END AS previous_secret,
        CASE WHEN both_sign THEN secret_rotated_at + interval '24 hours' END AS previous_expires_at
    FROM (
        SELECT *, secret_rotated_at > statement_timestamp() - interval '24 hours' AS both_sign
        FROM bots WHERE workspace_id = $1 AND actor_id = $2
    ) b
) r";

/// The secret that signs the webhooks of a bot.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/secret",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    responses((status = 200, body = BotSecret), (status = "4XX", body = Error)),
)]
pub async fn get_bot_secret(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
) -> Result<Json<Row<BotSecret>>, Error> {
    let mut db = state.pool.acquire().await?;
    find(&mut db, &scope, bot_id).await?;
    let secret = sqlx::query_scalar(SECRET)
        .bind(scope.workspace_id)
        .bind(bot_id)
        .fetch_one(&mut *db)
        .await?;
    Ok(Json(secret))
}

/// Make a new secret. The old one signs too for 24 hours, so that the bot can change it in between.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/secret",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    responses((status = 200, body = BotSecret), (status = "4XX", body = Error)),
)]
pub async fn rotate_bot_secret(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
) -> Result<Json<Row<BotSecret>>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    find(write.conn(), &scope, bot_id).await?;
    sqlx::query(
        "UPDATE bots SET previous_secret = webhook_secret, webhook_secret = DEFAULT,
            secret_rotated_at = statement_timestamp()
         WHERE workspace_id = $1 AND actor_id = $2",
    )
    .bind(scope.workspace_id)
    .bind(bot_id)
    .execute(write.conn())
    .await?;
    let secret = sqlx::query_scalar(SECRET)
        .bind(scope.workspace_id)
        .bind(bot_id)
        .fetch_one(write.conn())
        .await?;
    write.commit().await?;
    Ok(Json(secret))
}

/// The tokens of a bot, oldest first.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/tokens",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Token>), (status = "4XX", body = Error)),
)]
pub async fn list_bot_tokens(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
) -> Result<Json<Vec<Row<Token>>>, Error> {
    let mut db = state.pool.acquire().await?;
    find(&mut db, &scope, bot_id).await?;
    let tokens = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        auth::columns!(),
        " FROM tokens WHERE workspace_id = $1 AND bot_id = $2) r ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(bot_id)
    .fetch_all(&mut *db)
    .await?;
    Ok(Json(tokens))
}

/// Create a token that acts as the bot. No other answer shows the secret.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/tokens",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path)),
    request_body = NewToken,
    responses((status = 201, body = CreatedToken), (status = "4XX", body = Error)),
)]
pub async fn create_bot_token(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotPath { bot_id }): Path<BotPath>,
    Json(new): Json<NewToken>,
) -> Result<(StatusCode, Json<CreatedToken>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    find(write.conn(), &scope, bot_id).await?;
    let holder = Holder::Bot {
        workspace_id: scope.workspace_id,
        bot_id,
        // An admin is always a person.
        created_by: scope.user_id.ok_or_else(Error::forbidden)?,
    };
    let created = issue(write.conn(), TokenKind::Bot, holder, &new.name).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Revoke a token of a bot. It stops working at once.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/bots/{bot_id}/tokens/{token_id}",
    params(("workspace_id" = Uuid, Path), ("bot_id" = Uuid, Path), ("token_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_bot_token(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Path(BotTokenPath { bot_id, token_id }): Path<BotTokenPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    sqlx::query(
        "DELETE FROM tokens WHERE workspace_id = $1 AND bot_id = $2 AND id = $3 RETURNING id",
    )
    .bind(scope.workspace_id)
    .bind(bot_id)
    .bind(token_id)
    .fetch_one(write.conn())
    .await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
