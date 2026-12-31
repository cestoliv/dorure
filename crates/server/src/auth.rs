//! Who is calling, and as which member of the workspace in the path.

use axum::{
    extract::FromRequestParts,
    http::{StatusCode, request::Parts},
};
use dorure_domain::Role;
use serde::Deserialize;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{AppState, error::Error, extract::Path};

/// A stub until accounts exist. It trusts the `X-Dorure-User` header.
pub struct User(pub Uuid);

impl FromRequestParts<AppState> for User {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Error> {
        let email = parts
            .headers
            .get("X-Dorure-User")
            .filter(|_| state.dev_auth)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|email| email.contains('@'))
            .ok_or_else(|| {
                Error::new(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "sign in to continue",
                )
            })?;
        // ponytail: writes the user row on each request. The accounts ticket replaces this stub.
        // The update changes nothing. It makes the statement return the row that exists already,
        // also when a parallel request has just created it.
        let id = sqlx::query_scalar(
            "INSERT INTO users (email, display_name) VALUES ($1, $1)
             ON CONFLICT (lower(email)) DO UPDATE SET email = users.email
             RETURNING id",
        )
        .bind(email)
        .fetch_one(&state.pool)
        .await?;
        Ok(Self(id))
    }
}

/// Proof that the caller is a member of the live workspace in the path. Routes learn a workspace
/// id only from here.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Scope {
    pub workspace_id: Uuid,
    pub user_id: Uuid,
    pub actor_id: Uuid,
    pub role: Role,
}

#[derive(Deserialize)]
struct WorkspacePath {
    workspace_id: Uuid,
}

impl FromRequestParts<AppState> for Scope {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Error> {
        let User(user_id) = User::from_request_parts(parts, state).await?;
        let Path(WorkspacePath { workspace_id }) = Path::from_request_parts(parts, state).await?;
        let Json(scope) = sqlx::query_scalar(
            "SELECT to_jsonb(r) FROM (
                SELECT a.workspace_id, a.user_id, a.id AS actor_id, a.role
                FROM actors a JOIN workspaces w ON w.id = a.workspace_id
                WHERE a.workspace_id = $1 AND a.user_id = $2
                    AND a.deactivated_at IS NULL AND w.deleted_at IS NULL
            ) r",
        )
        .bind(workspace_id)
        .bind(user_id)
        .fetch_one(&state.pool)
        .await?;
        Ok(scope)
    }
}
