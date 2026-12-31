use axum::{extract::State, http::StatusCode};
use dorure_domain::{Invitation, Member, NewInvitation, NewServerInvitation, Role, WorkspaceKind};
use serde::Deserialize;
use sqlx::{PgConnection, PgPool, Postgres, Transaction, types::Json as Row};
use uuid::Uuid;

use super::{members, workspaces};
use crate::{
    AppState,
    auth::{Owner, User, digest, secret},
    db::Write,
    error::Error,
    extract::{Json, Path},
    mail,
};

pub struct NewRow<'a> {
    pub email: &'a str,
    /// `None` for an invitation to the server only.
    pub workspace: Option<(Uuid, Role)>,
    pub is_admin: bool,
    /// Whether the secret goes to the address, and so proves it.
    pub mailed: bool,
    /// `None` for the command line.
    pub created_by: Option<Uuid>,
}

/// Replaces the pending invitation of the address to the same workspace, and returns the secret.
/// An address gets one mail a minute, whoever invites it.
pub async fn invite(db: &mut PgConnection, new: NewRow<'_>) -> Result<String, Error> {
    let email = mail::address(new.email)?;
    let email: &str = email.as_ref();
    // The unique index covers one workspace. The limit covers all of them, so it needs this lock.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended(lower($1), 0))")
        .bind(email)
        .execute(&mut *db)
        .await?;
    if new.mailed {
        let recent: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT FROM invitations WHERE lower(email) = lower($1) AND mailed
                    AND created_at > statement_timestamp() - interval '1 minute'
            )",
        )
        .bind(email)
        .fetch_one(&mut *db)
        .await?;
        if recent {
            return Err(Error::too_many_attempts());
        }
    }
    let (workspace_id, role) = new.workspace.unzip();
    sqlx::query(
        "DELETE FROM invitations
         WHERE lower(email) = lower($1) AND workspace_id IS NOT DISTINCT FROM $2",
    )
    .bind(email)
    .bind(workspace_id)
    .execute(&mut *db)
    .await?;
    let secret = secret("");
    sqlx::query(
        "INSERT INTO invitations
            (email, workspace_id, role, is_admin, mailed, secret_hash, created_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, statement_timestamp() + interval '7 days')",
    )
    .bind(email)
    .bind(workspace_id)
    .bind(role.map(Role::as_str))
    .bind(new.is_admin)
    .bind(new.mailed)
    .bind(digest(&secret))
    .bind(new.created_by)
    .execute(db)
    .await?;
    Ok(secret)
}

/// Mails the link of a committed invitation. The caller holds no transaction, because a slow mail
/// server would block the workspace and use up the connections. A failed mail takes the invitation
/// back.
async fn send(state: &AppState, email: &str, secret: &str, intro: &str) -> Result<(), Error> {
    let link = mail::link(&state.config.public_url, "invitation", secret);
    let body = format!("{intro}, open this link:\n\n{link}\n\nIt works once, for 7 days.\n");
    let sent = mail::send(state, email, "Your invitation to Dorure", body).await;
    if sent.is_err() {
        // Deleted and not expired, so that the limit on mails does not count it.
        sqlx::query("DELETE FROM invitations WHERE secret_hash = $1")
            .bind(digest(secret))
            .execute(&state.pool)
            .await?;
    }
    sent
}

/// An invitation that was just used.
#[derive(Deserialize)]
pub struct Invited {
    pub email: String,
    pub workspace_id: Option<Uuid>,
    pub role: Option<Role>,
    pub is_admin: bool,
    pub mailed: bool,
}

/// Uses an invitation up. For a user who has an account, only one to a workspace and to their own
/// address counts.
pub async fn consume(
    db: &mut PgConnection,
    secret: &str,
    user_id: Option<Uuid>,
) -> Result<Invited, Error> {
    // The workspace comes before its invitations in every transaction, so that none deadlock.
    sqlx::query(
        "SELECT FROM workspaces
         WHERE id = (SELECT workspace_id FROM invitations WHERE secret_hash = $1) FOR UPDATE",
    )
    .bind(digest(secret))
    .execute(&mut *db)
    .await?;
    let invited: Option<Row<Invited>> = sqlx::query_scalar(
        "WITH r AS (
            DELETE FROM invitations
            WHERE secret_hash = $1 AND expires_at > statement_timestamp()
                AND ($2::uuid IS NULL OR (
                    workspace_id IS NOT NULL
                    AND lower(email) = (SELECT lower(email) FROM users WHERE id = $2)
                ))
            RETURNING email, workspace_id, role, is_admin, mailed
        ) SELECT to_jsonb(r) FROM r",
    )
    .bind(digest(secret))
    .bind(user_id)
    .fetch_optional(db)
    .await?;
    invited
        .map(|Row(invited)| invited)
        .ok_or_else(Error::invalid_link)
}

async fn member(
    db: &mut PgConnection,
    workspace_id: Uuid,
    user_id: Uuid,
) -> Result<Option<Member>, Error> {
    let member: Option<Row<Member>> =
        sqlx::query_scalar(concat!(members::select!(), " AND r.user_id = $2"))
            .bind(workspace_id)
            .bind(user_id)
            .fetch_optional(db)
            .await?;
    Ok(member.map(|Row(member)| member))
}

/// Makes the user a member, or brings a removed one back with the new role. A deleted workspace
/// refuses, as an unknown link does.
pub async fn join(
    state: &AppState,
    mut tx: Transaction<'static, Postgres>,
    workspace_id: Uuid,
    user_id: Uuid,
    role: Role,
) -> Result<Transaction<'static, Postgres>, Error> {
    // It comes first. The insert takes a weaker lock on the workspace for its foreign key, and two
    // joins that hold that one would both wait to log their event.
    sqlx::query("SELECT FROM workspaces WHERE id = $1 AND deleted_at IS NULL FOR UPDATE")
        .bind(workspace_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(Error::invalid_link)?;
    let before = member(&mut tx, workspace_id, user_id).await?;
    if before
        .as_ref()
        .is_some_and(|member| member.deactivated_at.is_none())
    {
        return Err(Error::new(
            StatusCode::CONFLICT,
            "already_member",
            "you are already a member of this workspace",
        ));
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO actors (workspace_id, kind, user_id, role) VALUES ($1, 'user', $2, $3)
         ON CONFLICT ON CONSTRAINT actors_user_key
            DO UPDATE SET role = excluded.role, deactivated_at = NULL
         RETURNING id",
    )
    .bind(workspace_id)
    .bind(user_id)
    .bind(role.as_str())
    .fetch_one(&mut *tx)
    .await?;
    let after = member(&mut tx, workspace_id, user_id).await?;
    let verb = if before.is_some() {
        "updated"
    } else {
        "created"
    };
    let mut write = Write::locked(state, tx, workspace_id, id);
    write
        .event("member", id, verb, before.as_ref(), after.as_ref())
        .await?;
    Ok(write.into_tx())
}

/// Invite someone to the server, by mail. Only a server admin can.
#[utoipa::path(post, path = "/v1/invitations", request_body = NewServerInvitation, responses(
    (status = 204),
    (status = "4XX", body = Error),
    (status = 502, body = Error),
))]
pub async fn create_server_invitation(
    State(state): State<AppState>,
    user: User,
    Json(new): Json<NewServerInvitation>,
) -> Result<StatusCode, Error> {
    let mut tx = state.pool.begin().await?;
    // A password reset deletes the invitations of the user, so this one runs before or after it.
    let is_admin: bool = sqlx::query_scalar("SELECT is_admin FROM users WHERE id = $1 FOR SHARE")
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await?;
    user.check(&mut tx).await?;
    if !is_admin {
        return Err(Error::forbidden());
    }
    let row = NewRow {
        email: &new.email,
        workspace: None,
        is_admin: false,
        mailed: true,
        created_by: Some(user.id),
    };
    let secret = invite(&mut tx, row).await?;
    tx.commit().await?;
    let intro = "You are invited to Dorure. To create your account";
    send(&state, &new.email, &secret, intro).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct InvitationPath {
    invitation_id: Uuid,
}

/// The fields of `Invitation`.
macro_rules! columns {
    () => {
        "id, email, role, created_at, expires_at"
    };
}

/// The pending invitations to the workspace, oldest first.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/invitations",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Invitation>), (status = "4XX", body = Error)),
)]
pub async fn list_invitations(
    State(state): State<AppState>,
    Owner(scope): Owner,
) -> Result<Json<Vec<Row<Invitation>>>, Error> {
    let invitations = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM invitations WHERE workspace_id = $1 AND expires_at > statement_timestamp()
        ) r ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(invitations))
}

/// Invite someone to a shared workspace, by mail. It replaces the pending invitation of the same
/// address. The answer does not have the link.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/invitations",
    params(("workspace_id" = Uuid, Path)),
    request_body = NewInvitation,
    responses(
        (status = 201, body = Invitation),
        (status = "4XX", body = Error),
        (status = 502, body = Error),
    ),
)]
pub async fn create_invitation(
    State(state): State<AppState>,
    Owner(scope): Owner,
    user: User,
    Json(new): Json<NewInvitation>,
) -> Result<(StatusCode, Json<Row<Invitation>>), Error> {
    // It logs no event. It takes the workspace lock for the order of locks and to check the role.
    let mut write = Write::begin(&state, &scope).await?;
    let workspace = workspaces::find(write.conn(), scope.workspace_id).await?;
    if workspace.kind == WorkspaceKind::Personal {
        return Err(Error::unprocessable(
            "personal_workspace",
            "nobody can join a personal workspace",
        ));
    }
    // A password reset deletes the invitations of the user, so this one runs before or after it.
    let inviter: String =
        sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1 FOR SHARE")
            .bind(user.id)
            .fetch_one(write.conn())
            .await?;
    user.check(write.conn()).await?;
    let is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM actors a JOIN users u ON u.id = a.user_id
            WHERE a.workspace_id = $1 AND lower(u.email) = lower($2) AND a.deactivated_at IS NULL
        )",
    )
    .bind(scope.workspace_id)
    .bind(new.email.trim())
    .fetch_one(write.conn())
    .await?;
    if is_member {
        return Err(Error::new(
            StatusCode::CONFLICT,
            "already_member",
            "this person is already a member of the workspace",
        ));
    }
    let row = NewRow {
        email: &new.email,
        workspace: Some((scope.workspace_id, new.role)),
        is_admin: false,
        mailed: true,
        created_by: Some(user.id),
    };
    let secret = invite(write.conn(), row).await?;
    let invitation = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM invitations WHERE secret_hash = $1) r"
    ))
    .bind(digest(&secret))
    .fetch_one(write.conn())
    .await?;
    write.commit().await?;
    let intro = format!(
        "{} invites you to the workspace {} on Dorure. To join",
        mail::one_line(&inviter),
        mail::one_line(&workspace.name),
    );
    send(&state, &new.email, &secret, &intro).await?;
    Ok((StatusCode::CREATED, Json(invitation)))
}

/// Revoke a pending invitation. Its link stops working at once.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/invitations/{invitation_id}",
    params(("workspace_id" = Uuid, Path), ("invitation_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_invitation(
    State(state): State<AppState>,
    Owner(scope): Owner,
    Path(InvitationPath { invitation_id }): Path<InvitationPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    // The row stays, because the limit on mails reads it.
    sqlx::query(
        "UPDATE invitations SET expires_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2 AND expires_at > statement_timestamp()
         RETURNING id",
    )
    .bind(scope.workspace_id)
    .bind(invitation_id)
    .fetch_one(write.conn())
    .await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// For the command line: makes an account a server admin, or returns a link to create one. It needs
/// no mail, so it works for the first account.
pub async fn invite_admin(pool: &PgPool, public_url: &str, email: &str) -> Result<String, Error> {
    let existing: Option<String> = sqlx::query_scalar(
        "UPDATE users SET is_admin = true WHERE lower(email) = lower($1) RETURNING email",
    )
    .bind(email.trim())
    .fetch_optional(pool)
    .await?;
    if let Some(email) = existing {
        return Ok(format!("{email} has an account. It is a server admin now."));
    }
    let mut tx = pool.begin().await?;
    let row = NewRow {
        email,
        workspace: None,
        is_admin: true,
        mailed: false,
        created_by: None,
    };
    let secret = invite(&mut tx, row).await?;
    tx.commit().await?;
    let link = mail::link(public_url, "invitation", &secret);
    Ok(format!(
        "To create a server admin, open this link within 7 days:\n{link}"
    ))
}
