use axum::{extract::State, http::StatusCode};
use dorure_domain::{CreatedToken, Me, NewToken, Token, TokenKind};
use serde::Deserialize;
use sqlx::types::Json as Row;
use uuid::Uuid;

use super::accounts;
use crate::{
    AppState,
    auth::{Caller, Holder, Session, User, columns, issue, live},
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct TokenPath {
    token_id: Uuid,
}

/// The user or the bot that the token belongs to.
#[utoipa::path(get, path = "/v1/me", responses(
    (status = 200, body = Me),
    (status = "4XX", body = Error),
))]
pub async fn get_me(State(state): State<AppState>, caller: Caller) -> Result<Json<Row<Me>>, Error> {
    let (id, sql) = match caller {
        Caller::User(user, _) => (
            user.id,
            concat!(
                "SELECT to_jsonb(r) FROM (SELECT 'user' AS kind, ",
                accounts::columns!(),
                " FROM users WHERE id = $1) r"
            ),
        ),
        Caller::Bot { actor_id } => (
            actor_id,
            "SELECT to_jsonb(r) FROM (
                SELECT 'bot' AS kind, actor_id AS id, name, workspace_id FROM bots
                WHERE actor_id = $1
            ) r",
        ),
    };
    let me = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(me))
}

/// The sessions, CLI tokens and personal tokens of the caller that still work, oldest first.
#[utoipa::path(get, path = "/v1/tokens", responses(
    (status = 200, body = Vec<Token>),
    (status = "4XX", body = Error),
))]
pub async fn list_tokens(
    State(state): State<AppState>,
    user: User,
) -> Result<Json<Vec<Row<Token>>>, Error> {
    let tokens = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM tokens WHERE user_id = $1 AND ",
        live!(),
        ") r ORDER BY r.id"
    ))
    .bind(user.id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(tokens))
}

/// Create a personal token. Only a session can. No other answer shows the secret.
#[utoipa::path(post, path = "/v1/tokens", request_body = NewToken, responses(
    (status = 201, body = CreatedToken),
    (status = "4XX", body = Error),
))]
pub async fn create_token(
    State(state): State<AppState>,
    Session(user): Session,
    Json(new): Json<NewToken>,
) -> Result<(StatusCode, Json<CreatedToken>), Error> {
    let mut tx = state.pool.begin().await?;
    let created = issue(
        &mut tx,
        TokenKind::Personal,
        Holder::User(user.id),
        &new.name,
    )
    .await?;
    user.check(&mut tx).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// Revoke a token of the caller, of any kind. It stops working at once.
#[utoipa::path(delete, path = "/v1/tokens/{token_id}",
    params(("token_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_token(
    State(state): State<AppState>,
    user: User,
    Path(TokenPath { token_id }): Path<TokenPath>,
) -> Result<StatusCode, Error> {
    sqlx::query("DELETE FROM tokens WHERE id = $1 AND user_id = $2 RETURNING id")
        .bind(token_id)
        .bind(user.id)
        .fetch_one(&state.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
