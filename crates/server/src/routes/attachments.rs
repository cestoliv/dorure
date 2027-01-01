//! Files of tasks and comments. The bytes go straight between the client and S3.

use axum::{extract::State, http::StatusCode};
use dorure_domain::{
    Attachment, AttachmentDownload, AttachmentUpload, Comment, NewAttachment, attachment_ids,
};
use serde::Deserialize;
use sqlx::{PgExecutor, types::Json as Row};
use uuid::Uuid;

use super::tasks::{self, TaskPath};
use crate::{
    AppState,
    auth::{Anyone, Scope},
    db::Write,
    error::Error,
    extract::{Json, Path},
};

#[derive(Deserialize)]
pub struct AttachmentPath {
    attachment_id: Uuid,
}

/// The fields of `Attachment`.
macro_rules! columns {
    () => {
        "id, workspace_id, task_id, comment_id, file_name, mime_type, size_bytes, uploaded_by,
            created_at"
    };
}

/// Ties the files that a comment names to it. A file of another task, or of an earlier comment,
/// stays as it is. It logs nothing, because the event of the comment has the reference.
pub(super) async fn tie(write: &mut Write, scope: &Scope, comment: &Comment) -> Result<(), Error> {
    let ids = Vec::from_iter(attachment_ids(&comment.body_md));
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE attachments SET comment_id = $3
         WHERE workspace_id = $1 AND task_id = $2 AND id = ANY($4) AND comment_id IS NULL",
    )
    .bind(scope.workspace_id)
    .bind(comment.task_id)
    .bind(comment.id)
    .bind(ids)
    .execute(write.conn())
    .await?;
    Ok(())
}

/// The files of a task and of its comments, oldest first.
pub(super) async fn of_task(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    task_id: Uuid,
) -> Result<Vec<Row<Attachment>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM attachments WHERE workspace_id = $1 AND task_id = $2) r ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .fetch_all(db)
    .await?)
}

/// Declare a file of a task, and get the URL to send its bytes to.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}/attachments",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = NewAttachment,
    responses((status = 201, body = AttachmentUpload), (status = "4XX", body = Error)),
)]
pub async fn create_attachment(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
    Json(new): Json<NewAttachment>,
) -> Result<(StatusCode, Json<AttachmentUpload>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    tasks::find(write.conn(), &scope, task_id).await?;
    let Row(attachment): Row<Attachment> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO attachments
                (workspace_id, task_id, file_name, mime_type, size_bytes, uploaded_by)
            VALUES ($1, $2, $3, $4, $5, $6) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(scope.workspace_id)
    .bind(task_id)
    .bind(new.file_name)
    .bind(new.mime_type)
    .bind(new.size_bytes)
    .bind(scope.actor_id)
    .fetch_one(write.conn())
    .await?;
    write
        .event(
            "attachment",
            attachment.id,
            "created",
            None::<&Attachment>,
            Some(&attachment),
        )
        .await?;
    let upload_url = state.config.s3.upload_url(&attachment).await?;
    write.commit().await?;
    let upload = AttachmentUpload {
        attachment,
        upload_url,
    };
    Ok((StatusCode::CREATED, Json(upload)))
}

/// A file of a deleted task is out of reach. One of a deleted comment is not, because the
/// description or another comment can name it too.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/attachments/{attachment_id}",
    params(("workspace_id" = Uuid, Path), ("attachment_id" = Uuid, Path)),
    responses((status = 200, body = AttachmentDownload), (status = "4XX", body = Error)),
)]
pub async fn get_attachment(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(AttachmentPath { attachment_id }): Path<AttachmentPath>,
) -> Result<Json<AttachmentDownload>, Error> {
    let Row(attachment): Row<Attachment> = sqlx::query_scalar(concat!(
        "SELECT to_jsonb(r) FROM (SELECT ",
        columns!(),
        " FROM attachments WHERE workspace_id = $1 AND id = $2
            AND task_id IN (SELECT id FROM tasks WHERE workspace_id = $1 AND deleted_at IS NULL)
         ) r"
    ))
    .bind(scope.workspace_id)
    .bind(attachment_id)
    .fetch_one(&state.pool)
    .await?;
    let download_url = state.config.s3.download_url(&attachment).await?;
    Ok(Json(AttachmentDownload {
        attachment,
        download_url,
    }))
}
