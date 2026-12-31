use axum::{extract::State, http::StatusCode};
use dorure_domain::{Comment, CommentPatch, NewComment};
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
    let comments = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM comments WHERE workspace_id = $1 AND task_id = $2 AND deleted_at IS NULL) r
         ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .fetch_all(&mut *db)
    .await?;
    Ok(Json(comments))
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
    tasks::find(write.conn(), &scope, task_id).await?;
    let Row(comment): Row<Comment> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO comments (workspace_id, task_id, author_id, body_md)
            VALUES ($1, $2, $3, $4) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .bind(scope.actor_id)
    .bind(new.body_md)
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
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(comment)))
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
    let before = find(&mut write, &scope, comment_id).await?;
    if before.author_id != scope.actor_id {
        return Err(Error::new(
            StatusCode::FORBIDDEN,
            "not_the_author",
            "only the author can edit a comment",
        ));
    }
    if patch.body_md == before.body_md {
        return Ok(Json(before));
    }
    let Row(after): Row<Comment> = sqlx::query_scalar(concat!(
        "WITH r AS (
            UPDATE comments SET body_md = $3, edited_at = statement_timestamp()
            WHERE workspace_id = $1 AND id = $2 RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(comment_id)
    .bind(patch.body_md)
    .fetch_one(write.conn())
    .await?;
    write
        .event(
            "comment",
            comment_id,
            "updated",
            Some(&before),
            Some(&after),
        )
        .await?;
    write.commit().await?;
    Ok(Json(after))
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
    find(&mut write, &scope, comment_id).await?;
    let comment = sqlx::query_scalar(
        "UPDATE comments SET deleted_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2 RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .bind(comment_id)
    .fetch_one(write.conn())
    .await?;
    write.deleted("comment", &[comment]).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
