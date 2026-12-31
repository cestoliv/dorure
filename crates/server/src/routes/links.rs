use std::collections::HashMap;

use axum::{extract::State, http::StatusCode};
use dorure_domain::{LinkKind, NewLink, TaskLink, creates_cycle};
use serde::Deserialize;
use sqlx::types::Json as Row;
use uuid::Uuid;

use super::tasks::{self, TaskPath};
use crate::{
    AppState,
    auth::{Anyone, Person, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct LinkPath {
    link_id: Uuid,
}

/// The fields of `TaskLink`.
macro_rules! columns {
    () => {
        "id, workspace_id, source_task_id, target_task_id, kind, created_at"
    };
}

/// The condition for a link between two live tasks. A link stays when one of them is deleted.
macro_rules! live {
    () => {
        "NOT EXISTS (
            SELECT FROM tasks t WHERE t.workspace_id = task_links.workspace_id
                AND t.id IN (source_task_id, target_task_id) AND t.deleted_at IS NOT NULL
        )"
    };
}

/// `None` when the link exists already.
pub(super) async fn add(
    write: &mut Write,
    scope: &Scope,
    source: Uuid,
    target: Uuid,
    kind: LinkKind,
) -> Result<Option<TaskLink>, Error> {
    let link: Option<Row<TaskLink>> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO task_links (workspace_id, source_task_id, target_task_id, kind)
            VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(source)
    .bind(target)
    .bind(kind.as_str())
    .fetch_optional(write.conn())
    .await?;
    let Some(Row(link)) = link else {
        return Ok(None);
    };
    write
        .event("link", link.id, "created", None::<&TaskLink>, Some(&link))
        .await?;
    Ok(Some(link))
}

pub(super) async fn remove(write: &mut Write, scope: &Scope, id: Uuid) -> Result<(), Error> {
    let Row(link): Row<TaskLink> = sqlx::query_scalar(concat!(
        "WITH r AS (
            DELETE FROM task_links WHERE workspace_id = $1 AND id = $2 RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    write
        .event("link", id, "deleted", Some(&link), None::<&TaskLink>)
        .await
}

async fn check_cycle(
    write: &mut Write,
    scope: &Scope,
    source: Uuid,
    target: Uuid,
) -> Result<(), Error> {
    let links: Vec<(Uuid, Uuid)> = sqlx::query_as(concat!(
        "SELECT source_task_id, target_task_id FROM task_links
         WHERE workspace_id = $1 AND kind = $2 AND ",
        live!()
    ))
    .bind(scope.workspace_id)
    .bind(LinkKind::NextToStart.as_str())
    .fetch_all(write.conn())
    .await?;
    let mut follow_ups: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (source, target) in links {
        follow_ups.entry(source).or_default().push(target);
    }
    if creates_cycle(source, target, |id| {
        follow_ups.get(&id).cloned().unwrap_or_default()
    }) {
        return Err(Error::unprocessable(
            "cycle",
            "a task cannot wait for itself or its own follow-ups",
        ));
    }
    Ok(())
}

/// The links from and to the task, oldest first. Links with a deleted task are left out.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}/links",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    responses((status = 200, body = Vec<TaskLink>), (status = "4XX", body = Error)),
)]
pub async fn list_links(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
) -> Result<Json<Vec<Row<TaskLink>>>, Error> {
    let mut db = state.pool.acquire().await?;
    tasks::find(&mut db, &scope, task_id).await?;
    let links = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM task_links
          WHERE workspace_id = $1 AND $2 IN (source_task_id, target_task_id) AND ",
        live!(),
        ") r ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .fetch_all(&mut *db)
    .await?;
    Ok(Json(links))
}

/// The task in the path is the source of the link.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}/links",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = NewLink,
    responses((status = 201, body = TaskLink), (status = "4XX", body = Error)),
)]
pub async fn create_link(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(TaskPath { task_id }): Path<TaskPath>,
    Json(new): Json<NewLink>,
) -> Result<(StatusCode, Json<TaskLink>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    tasks::find(write.conn(), &scope, task_id).await?;
    let target = new.target_task_id;
    tasks::referenced_task(write.conn(), &scope, target).await?;
    if new.kind == LinkKind::NextToStart {
        check_cycle(&mut write, &scope, task_id, target).await?;
    }
    let link = add(&mut write, &scope, task_id, target, new.kind)
        .await?
        .ok_or_else(|| Error::new(StatusCode::CONFLICT, "conflict", "the link exists already"))?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(link)))
}

/// Refuses the `superseded_by` link that the close reason of its source names.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/links/{link_id}",
    params(("workspace_id" = Uuid, Path), ("link_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_link(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(LinkPath { link_id }): Path<LinkPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let in_use: bool = sqlx::query_scalar(concat!(
        "SELECT kind = $3 AND EXISTS (
            SELECT FROM tasks t WHERE t.workspace_id = $1 AND t.id = source_task_id
                AND t.close_task_id = target_task_id
         ) FROM task_links WHERE workspace_id = $1 AND id = $2 AND ",
        live!()
    ))
    .bind(scope.workspace_id)
    .bind(link_id)
    .bind(LinkKind::SupersededBy.as_str())
    .fetch_one(write.conn())
    .await?;
    if in_use {
        return Err(Error::unprocessable(
            "link_in_use",
            "the close reason of the task names this link, so change the reason instead",
        ));
    }
    remove(&mut write, &scope, link_id).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
