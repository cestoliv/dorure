use axum::{extract::State, http::StatusCode};
use dorure_domain::{Bot, BotPatch, CreatedToken, NewBot, NewToken, Token, TokenKind};
use serde::Deserialize;
use sqlx::{PgConnection, PgExecutor, types::Json as Row};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{self, Admin, Anyone, Holder, Scope, issue},
    db::Write,
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct BotPath {
    bot_id: Uuid,
}

#[derive(Deserialize)]
pub struct BotTokenPath {
    bot_id: Uuid,
    token_id: Uuid,
}

/// The fields of `Bot`.
macro_rules! columns {
    () => {
        "actor_id AS id, workspace_id, name, created_at, updated_at"
    };
}

async fn find(db: &mut PgConnection, scope: &Scope, id: Uuid) -> Result<Bot, Error> {
    let Row(bot) = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM bots WHERE workspace_id = $1 AND actor_id = $2) r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(bot)
}

/// The bots with these actor ids, or all of them, oldest first.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Bot>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM bots WHERE workspace_id = $1 AND ($2::uuid[] IS NULL OR actor_id = ANY($2))
         ) r ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// The bots of the workspace, oldest first.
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
    let mut write = Write::begin(&state, &scope).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO actors (workspace_id, kind, role) VALUES ($1, 'bot', 'member') RETURNING id",
    )
    .bind(scope.workspace_id)
    .fetch_one(write.conn())
    .await?;
    let Row(bot): Row<Bot> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO bots (workspace_id, actor_id, name) VALUES ($1, $2, $3) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .bind(new.name)
    .fetch_one(write.conn())
    .await?;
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
    let mut write = Write::begin(&state, &scope).await?;
    let before = find(write.conn(), &scope, bot_id).await?;
    let name = patch.name.unwrap_or_else(|| before.name.clone());
    if name == before.name {
        return Ok(Json(before));
    }
    let Row(after): Row<Bot> = sqlx::query_scalar(concat!(
        "WITH r AS (
            UPDATE bots SET name = $3, updated_at = statement_timestamp()
            WHERE workspace_id = $1 AND actor_id = $2 RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(bot_id)
    .bind(name)
    .fetch_one(write.conn())
    .await?;
    write
        .event("bot", bot_id, "updated", Some(&before), Some(&after))
        .await?;
    write.commit().await?;
    Ok(Json(after))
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
