use axum::{extract::State, http::StatusCode};
use dorure_domain::{NewWorkspace, Role, Workspace, WorkspaceKind, WorkspacePatch};
use sqlx::{PgExecutor, Postgres, Transaction, types::Json as Row};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{Admin, Anyone, Owner, User},
    db::Write,
    error::Error,
    extract::Json,
};

/// The fields of `Workspace`.
macro_rules! columns {
    () => {
        "id, name, kind, created_at, updated_at"
    };
}

pub async fn find(db: impl PgExecutor<'_>, id: Uuid) -> Result<Workspace, Error> {
    let Row(workspace) = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM workspaces WHERE id = $1 AND deleted_at IS NULL) r"
    ))
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(workspace)
}

/// Inserts a workspace with its owner, and logs it. The transaction stays open.
pub async fn create(
    state: &AppState,
    mut tx: Transaction<'static, Postgres>,
    user_id: Uuid,
    name: &str,
    kind: WorkspaceKind,
) -> Result<(Write, Workspace), Error> {
    let Row(workspace): Row<Workspace> = sqlx::query_scalar(concat!(
        "WITH r AS (INSERT INTO workspaces (name, kind) VALUES ($1, $2) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(name)
    .bind(kind.as_str())
    .fetch_one(&mut *tx)
    .await?;
    let owner: Uuid = sqlx::query_scalar(
        "INSERT INTO actors (workspace_id, kind, user_id, role) VALUES ($1, 'user', $2, $3)
         RETURNING id",
    )
    .bind(workspace.id)
    .bind(user_id)
    .bind(Role::Owner.as_str())
    .fetch_one(&mut *tx)
    .await?;
    let mut write = Write::locked(state, tx, workspace.id, owner);
    write
        .event(
            "workspace",
            workspace.id,
            "created",
            None::<&Workspace>,
            Some(&workspace),
        )
        .await?;
    Ok((write, workspace))
}

/// The live workspaces of the caller, oldest first.
#[utoipa::path(get, path = "/v1/workspaces", responses(
    (status = 200, body = Vec<Workspace>),
    (status = "4XX", body = Error),
))]
pub async fn list_workspaces(
    State(state): State<AppState>,
    User { id: user_id, .. }: User,
) -> Result<Json<Vec<Row<Workspace>>>, Error> {
    let workspaces = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM workspaces WHERE deleted_at IS NULL AND id IN (
            SELECT workspace_id FROM actors WHERE user_id = $1 AND deactivated_at IS NULL
        )) r ORDER BY r.id"
    ))
    .bind(user_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(workspaces))
}

/// Create a shared workspace, owned by the caller.
#[utoipa::path(post, path = "/v1/workspaces", request_body = NewWorkspace, responses(
    (status = 201, body = Workspace),
    (status = "4XX", body = Error),
))]
pub async fn create_workspace(
    State(state): State<AppState>,
    User { id: user_id, .. }: User,
    Json(new): Json<NewWorkspace>,
) -> Result<(StatusCode, Json<Workspace>), Error> {
    let tx = state.pool.begin().await?;
    let (write, workspace) = create(&state, tx, user_id, &new.name, WorkspaceKind::Shared).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(workspace)))
}

#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 200, body = Workspace), (status = "4XX", body = Error)),
)]
pub async fn get_workspace(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
) -> Result<Json<Workspace>, Error> {
    Ok(Json(find(&state.pool, scope.workspace_id).await?))
}

#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}",
    params(("workspace_id" = Uuid, Path)),
    request_body = WorkspacePatch,
    responses((status = 200, body = Workspace), (status = "4XX", body = Error)),
)]
pub async fn update_workspace(
    State(state): State<AppState>,
    Admin(scope): Admin,
    Json(patch): Json<WorkspacePatch>,
) -> Result<Json<Workspace>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let before = find(write.conn(), scope.workspace_id).await?;
    let name = patch.name.unwrap_or_else(|| before.name.clone());
    if name == before.name {
        return Ok(Json(before));
    }
    let Row(after): Row<Workspace> = sqlx::query_scalar(concat!(
        "WITH r AS (
            UPDATE workspaces SET name = $2, updated_at = statement_timestamp()
            WHERE id = $1 RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(name)
    .fetch_one(write.conn())
    .await?;
    write
        .event(
            "workspace",
            after.id,
            "updated",
            Some(&before),
            Some(&after),
        )
        .await?;
    write.commit().await?;
    Ok(Json(after))
}

#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_workspace(
    State(state): State<AppState>,
    Owner(scope): Owner,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    if find(write.conn(), scope.workspace_id).await?.kind == WorkspaceKind::Personal {
        return Err(Error::unprocessable(
            "personal_workspace",
            "a personal workspace cannot be deleted",
        ));
    }
    let workspace = sqlx::query_scalar(
        "UPDATE workspaces SET deleted_at = statement_timestamp(),
            updated_at = statement_timestamp()
         WHERE id = $1 RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .fetch_one(write.conn())
    .await?;
    write.deleted("workspace", &[workspace]).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
