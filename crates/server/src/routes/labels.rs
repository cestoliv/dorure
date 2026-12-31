use axum::{extract::State, http::StatusCode};
use dorure_domain::{Label, LabelPatch, NewLabel};
use serde::Deserialize;
use sqlx::{PgExecutor, types::Json as Row};
use uuid::Uuid;

use crate::{
    AppState,
    auth::{Anyone, Person, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct LabelPath {
    label_id: Uuid,
}

/// Selects live labels of the workspace `$1` as `Label`. More conditions can follow. The scope
/// shows deleted projects too, because an empty one would mean that the label applies everywhere.
macro_rules! select {
    () => {
        "SELECT to_jsonb(r) FROM (
            SELECT id, workspace_id, name, color, prompt,
                ARRAY(
                    SELECT project_id FROM label_projects
                    WHERE workspace_id = $1 AND label_id = labels.id ORDER BY project_id
                ) AS scope_project_ids,
                created_at, updated_at
            FROM labels WHERE workspace_id = $1 AND deleted_at IS NULL
        ) r WHERE true"
    };
}

async fn find(db: impl PgExecutor<'_>, scope: &Scope, id: Uuid) -> Result<Label, Error> {
    let Row(label) = sqlx::query_scalar(concat!(select!(), " AND r.id = $2"))
        .bind(scope.workspace_id)
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(label)
}

/// Replaces the scope of a label. A deleted project can stay, but not be added.
async fn set_scope(
    write: &mut Write,
    scope: &Scope,
    label: Uuid,
    projects: &[Uuid],
) -> Result<(), Error> {
    sqlx::query(
        "DELETE FROM label_projects
         WHERE workspace_id = $1 AND label_id = $2 AND project_id <> ALL($3)",
    )
    .bind(scope.workspace_id)
    .bind(label)
    .bind(projects)
    .execute(write.conn())
    .await?;
    sqlx::query(
        "INSERT INTO label_projects (workspace_id, label_id, project_id)
         SELECT $1, $2, id FROM projects
         WHERE workspace_id = $1 AND id = ANY($3) AND deleted_at IS NULL
         ON CONFLICT DO NOTHING",
    )
    .bind(scope.workspace_id)
    .bind(label)
    .bind(projects)
    .execute(write.conn())
    .await?;
    let complete: bool = sqlx::query_scalar(
        "SELECT $3 <@ ARRAY(
            SELECT project_id FROM label_projects WHERE workspace_id = $1 AND label_id = $2
        )",
    )
    .bind(scope.workspace_id)
    .bind(label)
    .bind(projects)
    .fetch_one(write.conn())
    .await?;
    if !complete {
        return Err(Error::unprocessable(
            "invalid_reference",
            "a project of the scope does not exist",
        ));
    }
    Ok(())
}

/// Replaces the labels of a task. A deleted label can stay, but not be added. A device can have
/// missed that a label is gone, and its operation goes on without that label.
pub(super) async fn set_on_task(
    write: &mut Write,
    scope: &Scope,
    task: Uuid,
    labels: &[Uuid],
) -> Result<(), Error> {
    sqlx::query(
        "DELETE FROM task_labels WHERE workspace_id = $1 AND task_id = $2 AND label_id <> ALL($3)",
    )
    .bind(scope.workspace_id)
    .bind(task)
    .bind(labels)
    .execute(write.conn())
    .await?;
    sqlx::query(
        "INSERT INTO task_labels (workspace_id, task_id, label_id)
         SELECT $1, $2, id FROM labels
         WHERE workspace_id = $1 AND id = ANY($3) AND deleted_at IS NULL
         ON CONFLICT DO NOTHING",
    )
    .bind(scope.workspace_id)
    .bind(task)
    .bind(labels)
    .execute(write.conn())
    .await?;
    let complete: bool = sqlx::query_scalar(
        "SELECT $3 <@ ARRAY(
            SELECT label_id FROM task_labels WHERE workspace_id = $1 AND task_id = $2
        )",
    )
    .bind(scope.workspace_id)
    .bind(task)
    .bind(labels)
    .fetch_one(write.conn())
    .await?;
    if !complete && write.clock.is_none() {
        return Err(Error::unprocessable(
            "invalid_reference",
            "a label does not exist",
        ));
    }
    Ok(())
}

/// The live labels with these ids, or all of them, by name.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Label>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        select!(),
        " AND ($2::uuid[] IS NULL OR r.id = ANY($2)) ORDER BY lower(r.name)"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// Every live label of the workspace, by name.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/labels",
    params(("workspace_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Label>), (status = "4XX", body = Error)),
)]
pub async fn list_labels(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
) -> Result<Json<Vec<Row<Label>>>, Error> {
    Ok(Json(rows(&state.pool, &scope, None).await?))
}

pub(super) async fn create(
    write: &mut Write,
    scope: &Scope,
    id: Option<Uuid>,
    new: NewLabel,
) -> Result<Label, Error> {
    let id = sqlx::query_scalar(
        "INSERT INTO labels (id, workspace_id, name, color, prompt)
         VALUES (coalesce($5, uuidv7()), $1, $2, $3, $4)
         RETURNING id",
    )
    .bind(scope.workspace_id)
    .bind(new.name)
    .bind(new.color)
    .bind(new.prompt)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    set_scope(write, scope, id, &new.scope_project_ids).await?;
    let label = find(write.conn(), scope, id).await?;
    write
        .event("label", id, "created", None::<&Label>, Some(&label))
        .await?;
    Ok(label)
}

/// Without a scope, the label applies to every project.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/labels",
    params(("workspace_id" = Uuid, Path)),
    request_body = NewLabel,
    responses((status = 201, body = Label), (status = "4XX", body = Error)),
)]
pub async fn create_label(
    State(state): State<AppState>,
    Person(scope): Person,
    Json(new): Json<NewLabel>,
) -> Result<(StatusCode, Json<Label>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let label = create(&mut write, &scope, None, new).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(label)))
}

#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/labels/{label_id}",
    params(("workspace_id" = Uuid, Path), ("label_id" = Uuid, Path)),
    responses((status = 200, body = Label), (status = "4XX", body = Error)),
)]
pub async fn get_label(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(LabelPath { label_id }): Path<LabelPath>,
) -> Result<Json<Label>, Error> {
    Ok(Json(find(&state.pool, &scope, label_id).await?))
}

pub(super) async fn update(
    write: &mut Write,
    scope: &Scope,
    id: Uuid,
    patch: LabelPatch,
) -> Result<Label, Error> {
    let before = find(write.conn(), scope, id).await?;
    let patch = write.claim("label", id, patch).await?;
    let mut wanted = before.clone();
    if let Some(projects) = &patch.scope_project_ids {
        set_scope(write, scope, id, projects).await?;
        wanted = find(write.conn(), scope, id).await?;
    }
    if let Some(name) = patch.name {
        wanted.name = name;
    }
    if let Some(color) = patch.color {
        wanted.color = color;
    }
    if let Some(prompt) = patch.prompt {
        wanted.prompt = prompt;
    }
    if wanted == before {
        return Ok(before);
    }
    sqlx::query(
        "UPDATE labels SET name = $3, color = $4, prompt = $5, updated_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .bind(wanted.name)
    .bind(wanted.color)
    .bind(wanted.prompt)
    .execute(write.conn())
    .await?;
    let after = find(write.conn(), scope, id).await?;
    write
        .event("label", id, "updated", Some(&before), Some(&after))
        .await?;
    Ok(after)
}

#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}/labels/{label_id}",
    params(("workspace_id" = Uuid, Path), ("label_id" = Uuid, Path)),
    request_body = LabelPatch,
    responses((status = 200, body = Label), (status = "4XX", body = Error)),
)]
pub async fn update_label(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(LabelPath { label_id }): Path<LabelPath>,
    Json(patch): Json<LabelPatch>,
) -> Result<Json<Label>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let label = update(&mut write, &scope, label_id, patch).await?;
    write.commit().await?;
    Ok(Json(label))
}

pub(super) async fn delete(write: &mut Write, scope: &Scope, id: Uuid) -> Result<(), Error> {
    let label = sqlx::query_scalar(
        "UPDATE labels SET deleted_at = statement_timestamp(), updated_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL
         RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    write.deleted("label", &[label]).await
}

/// Tasks keep the label in the database, but no answer shows it.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/labels/{label_id}",
    params(("workspace_id" = Uuid, Path), ("label_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_label(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(LabelPath { label_id }): Path<LabelPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    delete(&mut write, &scope, label_id).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
