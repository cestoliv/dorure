use axum::{extract::State, http::StatusCode};
use dorure_domain::{Member, MemberPatch, Role};
use serde::Deserialize;
use sqlx::{PgConnection, PgExecutor, types::Json as Row};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{Anyone, Owner, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct MemberPath {
    member_id: Uuid,
}

/// Selects the people of the workspace `$1`, removed ones too, as `Member`. More conditions can
/// follow.
macro_rules! select {
    () => {
        "SELECT to_jsonb(r) FROM (
            SELECT a.id, a.user_id, u.email, u.display_name, a.role, a.created_at,
                a.deactivated_at
            FROM actors a JOIN users u ON u.id = a.user_id
            WHERE a.workspace_id = $1
        ) r WHERE true"
    };
}
pub(super) use select;

/// A bot or a removed member is not found.
async fn find(db: &mut PgConnection, scope: &Scope, id: Uuid) -> Result<Member, Error> {
    let Row(member) = sqlx::query_scalar(concat!(
        select!(),
        " AND r.id = $2 AND r.deactivated_at IS NULL"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(member)
}

/// Before a member loses their role. The workspace lock of the `Write` keeps the other owners
/// as they are until it commits.
async fn check_last_owner(write: &mut Write, scope: &Scope, member: &Member) -> Result<(), Error> {
    if member.role != Role::Owner {
        return Ok(());
    }
    let others: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM actors
            WHERE workspace_id = $1 AND id <> $2 AND role = 'owner' AND deactivated_at IS NULL
        )",
    )
    .bind(scope.workspace_id)
    .bind(member.id)
    .fetch_one(write.conn())
    .await?;
    if !others {
        return Err(Error::unprocessable(
            "last_owner",
            "a workspace keeps at least one owner",
        ));
    }
    Ok(())
}

/// Ends the pending invitations to the workspace that the member made, and the ones to `email`.
/// The rows stay, because the limit on mails reads them.
async fn cancel_invitations(
    write: &mut Write,
    scope: &Scope,
    member: &Member,
    email: Option<&str>,
) -> Result<(), Error> {
    // A password reset locks the user before it deletes their invitations. The same order here
    // avoids a deadlock.
    sqlx::query("SELECT FROM users WHERE id = $1 FOR SHARE")
        .bind(member.user_id)
        .execute(write.conn())
        .await?;
    sqlx::query(
        "UPDATE invitations SET expires_at = statement_timestamp()
         WHERE workspace_id = $1 AND expires_at > statement_timestamp()
            AND (created_by = $2 OR lower(email) = lower($3))",
    )
    .bind(scope.workspace_id)
    .bind(member.user_id)
    .bind(email)
    .execute(write.conn())
    .await?;
    Ok(())
}

/// The people with these actor ids, or all of them, oldest first. Removed ones too.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Member>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        select!(),
        " AND ($2::uuid[] IS NULL OR r.id = ANY($2)) ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// The people of the workspace, oldest first. Removed ones have `deactivated_at`, so that a client
/// can name the author of old work.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/members",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Member>), (status = "4XX", body = Error)),
)]
pub async fn list_members(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
) -> Result<Json<Vec<Row<Member>>>, Error> {
    Ok(Json(rows(&state.pool, &scope, None).await?))
}

/// Change the role of a member. The last owner stays one.
#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}/members/{member_id}",
    params(("workspace_id" = Uuid, Path), ("member_id" = Uuid, Path)),
    request_body = MemberPatch,
    responses((status = 200, body = Member), (status = "4XX", body = Error)),
)]
pub async fn update_member(
    State(state): State<AppState>,
    Owner(scope): Owner,
    Path(MemberPath { member_id }): Path<MemberPath>,
    Json(patch): Json<MemberPatch>,
) -> Result<Json<Member>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let before = find(write.conn(), &scope, member_id).await?;
    if patch.role == before.role {
        return Ok(Json(before));
    }
    check_last_owner(&mut write, &scope, &before).await?;
    // Only owners invite, so only a member who was one has any.
    cancel_invitations(&mut write, &scope, &before, None).await?;
    sqlx::query("UPDATE actors SET role = $3 WHERE workspace_id = $1 AND id = $2")
        .bind(scope.workspace_id)
        .bind(member_id)
        .bind(patch.role.as_str())
        .execute(write.conn())
        .await?;
    let after = Member {
        role: patch.role,
        ..before.clone()
    };
    write
        .event("member", member_id, "updated", Some(&before), Some(&after))
        .await?;
    write.commit().await?;
    Ok(Json(after))
}

/// Remove a member. Their work and their tasks stay. The last owner cannot be removed.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/members/{member_id}",
    params(("workspace_id" = Uuid, Path), ("member_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_member(
    State(state): State<AppState>,
    Owner(scope): Owner,
    Path(MemberPath { member_id }): Path<MemberPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let before = find(write.conn(), &scope, member_id).await?;
    check_last_owner(&mut write, &scope, &before).await?;
    cancel_invitations(&mut write, &scope, &before, Some(&before.email)).await?;
    let Row(deactivated_at) = sqlx::query_scalar(
        "UPDATE actors SET deactivated_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2 RETURNING to_jsonb(deactivated_at)",
    )
    .bind(scope.workspace_id)
    .bind(member_id)
    .fetch_one(write.conn())
    .await?;
    let after = Member {
        deactivated_at,
        ..before.clone()
    };
    write
        .event("member", member_id, "deleted", Some(&before), Some(&after))
        .await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
