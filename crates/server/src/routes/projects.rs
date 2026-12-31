use std::collections::HashMap;

use axum::{extract::State, http::StatusCode};
use dorure_domain::{NewProject, Project, ProjectPatch, creates_cycle};
use jiff::Timestamp;
use serde::Deserialize;
use sqlx::{PgExecutor, types::Json as Row};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{Anyone, Person, Scope},
    db::{Deleted, Write, position},
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct ProjectPath {
    project_id: Uuid,
}

/// The fields of `Project`.
macro_rules! columns {
    () => {
        "id, workspace_id, parent_id, name, color, icon, position, archived_at, created_at, updated_at"
    };
}

async fn find(db: impl PgExecutor<'_>, scope: &Scope, id: Uuid) -> Result<Project, Error> {
    let Row(project) = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM projects WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL) r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(db)
    .await?;
    Ok(project)
}

/// Every live project and its parent.
pub(super) async fn parents(
    db: impl PgExecutor<'_>,
    scope: &Scope,
) -> Result<HashMap<Uuid, Option<Uuid>>, Error> {
    let parents = sqlx::query_as(
        "SELECT id, parent_id FROM projects WHERE workspace_id = $1 AND deleted_at IS NULL",
    )
    .bind(scope.workspace_id)
    .fetch_all(db)
    .await?;
    Ok(parents.into_iter().collect())
}

/// The foreign key accepts a deleted parent and any loop, so both are checked here. `child` is
/// `None` for a new project.
async fn check_parent(
    write: &mut Write,
    scope: &Scope,
    child: Option<Uuid>,
    parent: Uuid,
) -> Result<(), Error> {
    let parents = parents(write.conn(), scope).await?;
    if !parents.contains_key(&parent) {
        return Err(Error::unprocessable(
            "invalid_reference",
            "the parent project does not exist",
        ));
    }
    if child
        .is_some_and(|child| creates_cycle(child, parent, |id| parents.get(&id).copied().flatten()))
    {
        return Err(Error::unprocessable(
            "cycle",
            "a project cannot move into itself or its sub-projects",
        ));
    }
    Ok(())
}

/// `id` is the project to place, or `None` for a new one.
async fn place(
    write: &mut Write,
    scope: &Scope,
    id: Option<Uuid>,
    parent: Option<Uuid>,
    wanted: Option<String>,
) -> Result<String, Error> {
    let siblings = sqlx::query_scalar(
        "SELECT position FROM projects
         WHERE workspace_id = $1 AND parent_id IS NOT DISTINCT FROM $2
            AND id IS DISTINCT FROM $3 AND deleted_at IS NULL
         ORDER BY position",
    )
    .bind(scope.workspace_id)
    .bind(parent)
    .bind(id);
    position(write.conn(), siblings, wanted).await
}

/// The live projects with these ids, or all of them. Siblings are in order.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Project>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM projects WHERE workspace_id = $1 AND deleted_at IS NULL
            AND ($2::uuid[] IS NULL OR id = ANY($2))
         ) r ORDER BY r.parent_id NULLS FIRST, r.position"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// Every live project of the workspace, archived ones included. Siblings are in order.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/projects",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Project>), (status = "4XX", body = Error)),
)]
pub async fn list_projects(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
) -> Result<Json<Vec<Row<Project>>>, Error> {
    Ok(Json(rows(&state.pool, &scope, None).await?))
}

pub(super) async fn create(
    write: &mut Write,
    scope: &Scope,
    id: Option<Uuid>,
    new: NewProject,
) -> Result<Project, Error> {
    if let Some(parent) = new.parent_id {
        check_parent(write, scope, None, parent).await?;
    }
    let position = place(write, scope, None, new.parent_id, new.position).await?;
    let Row(project): Row<Project> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO projects (id, workspace_id, parent_id, name, color, icon, position)
            VALUES (coalesce($7, uuidv7()), $1, $2, $3, $4, $5, $6) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(new.parent_id)
    .bind(new.name)
    .bind(new.color)
    .bind(new.icon)
    .bind(position)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    write
        .event(
            "project",
            project.id,
            "created",
            None::<&Project>,
            Some(&project),
        )
        .await?;
    Ok(project)
}

/// Without a position, the project goes last under its parent.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/projects",
    params(("workspace_id" = Uuid, Path)),
    request_body = NewProject,
    responses((status = 201, body = Project), (status = "4XX", body = Error)),
)]
pub async fn create_project(
    State(state): State<AppState>,
    Person(scope): Person,
    Json(new): Json<NewProject>,
) -> Result<(StatusCode, Json<Project>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let project = create(&mut write, &scope, None, new).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(project)))
}

#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/projects/{project_id}",
    params(("workspace_id" = Uuid, Path), ("project_id" = Uuid, Path)),
    responses((status = 200, body = Project), (status = "4XX", body = Error)),
)]
pub async fn get_project(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(ProjectPath { project_id }): Path<ProjectPath>,
) -> Result<Json<Project>, Error> {
    Ok(Json(find(&state.pool, &scope, project_id).await?))
}

pub(super) async fn update(
    write: &mut Write,
    scope: &Scope,
    id: Uuid,
    patch: ProjectPatch,
) -> Result<Project, Error> {
    let before = find(write.conn(), scope, id).await?;
    let patch = write.claim("project", id, patch).await?;
    let mut wanted = before.clone();
    if let Some(name) = patch.name {
        wanted.name = name;
    }
    if let Some(color) = patch.color {
        wanted.color = color;
    }
    if let Some(icon) = patch.icon {
        wanted.icon = icon;
    }
    if let Some(archived) = patch.archived {
        wanted.archived_at = archived.then(|| before.archived_at.unwrap_or_else(Timestamp::now));
    }
    if let Some(parent_id) = patch.parent_id {
        wanted.parent_id = parent_id;
    }
    let moves = wanted.parent_id != before.parent_id;
    if let Some(parent) = wanted.parent_id.filter(|_| moves) {
        check_parent(write, scope, Some(id), parent).await?;
    }
    if moves || patch.position.is_some() {
        wanted.position = place(write, scope, Some(id), wanted.parent_id, patch.position).await?;
    }
    if wanted == before {
        return Ok(before);
    }
    // The database sets the archive time, like every other time.
    let Row(after): Row<Project> = sqlx::query_scalar(concat!(
        "WITH r AS (
            UPDATE projects SET parent_id = $3, name = $4, color = $5, icon = $6, position = $7,
                archived_at = CASE WHEN $8 THEN coalesce(archived_at, statement_timestamp()) END,
                updated_at = statement_timestamp()
            WHERE workspace_id = $1 AND id = $2 RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .bind(wanted.parent_id)
    .bind(wanted.name)
    .bind(wanted.color)
    .bind(wanted.icon)
    .bind(wanted.position)
    .bind(wanted.archived_at.is_some())
    .fetch_one(write.conn())
    .await?;
    write
        .event("project", id, "updated", Some(&before), Some(&after))
        .await?;
    Ok(after)
}

/// With a new parent and no position, the project goes last under that parent.
#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}/projects/{project_id}",
    params(("workspace_id" = Uuid, Path), ("project_id" = Uuid, Path)),
    request_body = ProjectPatch,
    responses((status = 200, body = Project), (status = "4XX", body = Error)),
)]
pub async fn update_project(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(ProjectPath { project_id }): Path<ProjectPath>,
    Json(patch): Json<ProjectPatch>,
) -> Result<Json<Project>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let project = update(&mut write, &scope, project_id, patch).await?;
    write.commit().await?;
    Ok(Json(project))
}

pub(super) async fn delete(write: &mut Write, scope: &Scope, id: Uuid) -> Result<(), Error> {
    let projects: Vec<Deleted> = sqlx::query_scalar(
        "WITH RECURSIVE tree AS (
            SELECT id FROM projects WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL
            UNION ALL
            SELECT p.id FROM projects p JOIN tree ON tree.id = p.parent_id
            WHERE p.workspace_id = $1 AND p.deleted_at IS NULL
        )
        UPDATE projects SET deleted_at = statement_timestamp(), updated_at = statement_timestamp()
        WHERE workspace_id = $1 AND id IN (SELECT id FROM tree)
        RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_all(write.conn())
    .await?;
    if projects.is_empty() {
        return Err(Error::not_found());
    }
    let ids: Vec<Uuid> = projects.iter().map(|Row((id, _))| *id).collect();
    let tasks: Vec<Deleted> = sqlx::query_scalar(
        "UPDATE tasks SET deleted_at = statement_timestamp(), updated_at = statement_timestamp()
         WHERE workspace_id = $1 AND project_key = ANY($2) AND deleted_at IS NULL
         RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(write.conn())
    .await?;
    write.deleted("project", &projects).await?;
    write.deleted("task", &tasks).await
}

/// Deletes the project, its sub-projects and all their tasks.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/projects/{project_id}",
    params(("workspace_id" = Uuid, Path), ("project_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_project(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(ProjectPath { project_id }): Path<ProjectPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    delete(&mut write, &scope, project_id).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
