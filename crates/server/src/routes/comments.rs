use std::collections::BTreeMap;

use axum::{extract::State, http::StatusCode};
use dorure_domain::{Comment, CommentPatch, NewComment};
use serde::Deserialize;
use sqlx::{PgExecutor, types::Json as Row};
use uuid::Uuid;

use super::{
    attachments, runs,
    tasks::{self, TaskPath},
};
use crate::{
    AppState,
    auth::{Anyone, Person, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct CommentPath {
    comment_id: Uuid,
}

/// The fields of `Comment`.
macro_rules! columns {
    () => {
        "id, workspace_id, task_id, author_id, body_md, created_at, edited_at"
    };
}

/// A comment on a deleted task is out of reach.
async fn find(write: &mut Write, scope: &Scope, id: Uuid) -> Result<Comment, Error> {
    let Row(comment): Row<Comment> = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM comments WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL) r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    tasks::find(write.conn(), scope, comment.task_id).await?;
    Ok(comment)
}

/// The live comments with these ids, or all of them. The ones on a deleted task are left out.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Comment>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM comments WHERE workspace_id = $1 AND deleted_at IS NULL
            AND ($2::uuid[] IS NULL OR id = ANY($2))
            AND task_id IN (SELECT id FROM tasks WHERE workspace_id = $1 AND deleted_at IS NULL)
         ) r ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// The live comments of a task, oldest first.
pub(super) async fn of_task(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    task_id: Uuid,
) -> Result<Vec<Row<Comment>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM comments WHERE workspace_id = $1 AND task_id = $2 AND deleted_at IS NULL) r
         ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

/// The comments of a task, oldest first.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}/comments",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    responses((status = 200, body = Vec<Comment>), (status = "4XX", body = Error)),
)]
pub async fn list_comments(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
) -> Result<Json<Vec<Row<Comment>>>, Error> {
    let mut db = state.pool.acquire().await?;
    tasks::find(&mut db, &scope, task_id).await?;
    Ok(Json(of_task(&mut *db, &scope, task_id).await?))
}

pub(super) async fn create(
    write: &mut Write,
    scope: &Scope,
    id: Option<Uuid>,
    task_id: Uuid,
    new: NewComment,
) -> Result<Comment, Error> {
    tasks::find(write.conn(), scope, task_id).await?;
    let Row(comment): Row<Comment> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO comments (id, workspace_id, task_id, author_id, body_md)
            VALUES (coalesce($5, uuidv7()), $1, $2, $3, $4) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .bind(scope.actor_id)
    .bind(new.body_md)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    write
        .event(
            "comment",
            comment.id,
            "created",
            None::<&Comment>,
            Some(&comment),
        )
        .await?;
    attachments::tie(write, scope, &comment).await?;
    if scope.user_id.is_some() {
        runs::answered(write, scope, &comment).await?;
    }
    Ok(comment)
}

#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}/comments",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = NewComment,
    responses((status = 201, body = Comment), (status = "4XX", body = Error)),
)]
pub async fn create_comment(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
    Json(new): Json<NewComment>,
) -> Result<(StatusCode, Json<Comment>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let comment = create(&mut write, &scope, None, task_id, new).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(comment)))
}

pub(super) async fn update(
    write: &mut Write,
    scope: &Scope,
    id: Uuid,
    patch: CommentPatch,
) -> Result<Comment, Error> {
    let before = find(write, scope, id).await?;
    if before.author_id != scope.actor_id {
        return Err(Error::new(
            StatusCode::FORBIDDEN,
            "not_the_author",
            "only the author can edit a comment",
        ));
    }
    let patch = BTreeMap::from([("body_md".to_owned(), patch.body_md)]);
    let mut patch = write.claim("comment", id, patch).await?;
    let Some(body_md) = patch
        .remove("body_md")
        .filter(|body_md| *body_md != before.body_md)
    else {
        return Ok(before);
    };
    let Row(after): Row<Comment> = sqlx::query_scalar(concat!(
        "WITH r AS (
            UPDATE comments SET body_md = $3, edited_at = statement_timestamp()
            WHERE workspace_id = $1 AND id = $2 RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .bind(body_md)
    .fetch_one(write.conn())
    .await?;
    write
        .event("comment", id, "updated", Some(&before), Some(&after))
        .await?;
    attachments::tie(write, scope, &after).await?;
    Ok(after)
}

/// Only the author can edit a comment.
#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}/comments/{comment_id}",
    params(("workspace_id" = Uuid, Path), ("comment_id" = Uuid, Path)),
    request_body = CommentPatch,
    responses((status = 200, body = Comment), (status = "4XX", body = Error)),
)]
pub async fn update_comment(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(CommentPath { comment_id }): Path<CommentPath>,
    Json(patch): Json<CommentPatch>,
) -> Result<Json<Comment>, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let comment = update(&mut write, &scope, comment_id, patch).await?;
    write.commit().await?;
    Ok(Json(comment))
}

pub(super) async fn delete(write: &mut Write, scope: &Scope, id: Uuid) -> Result<(), Error> {
    find(write, scope, id).await?;
    let comment = sqlx::query_scalar(
        "UPDATE comments SET deleted_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2 RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    write.deleted("comment", &[comment]).await
}

#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/comments/{comment_id}",
    params(("workspace_id" = Uuid, Path), ("comment_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_comment(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(CommentPath { comment_id }): Path<CommentPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    delete(&mut write, &scope, comment_id).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
