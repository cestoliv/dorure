//! What closing, correcting and reopening a task do to other rows.

use dorure_domain::{CloseReason, LinkKind, Status, follow_up_starts};
use serde_json::json;
use sqlx::types::Json as Row;
use uuid::Uuid;

use super::links;
use crate::{auth::Scope, db::Write, error::Error};

pub fn other_task(reason: Option<&CloseReason>) -> Option<Uuid> {
    reason.and_then(|reason| reason.other_task_id)
}

/// Keeps the `superseded_by` link of a task on the other task of its close reason. The reason owns
/// the link, so it goes away with the reason, also when a person made it first.
pub async fn move_link(
    write: &mut Write,
    scope: &Scope,
    task: Uuid,
    from: Option<Uuid>,
    to: Option<Uuid>,
) -> Result<(), Error> {
    if from == to {
        return Ok(());
    }
    if let Some(from) = from {
        let link = sqlx::query_scalar(
            "SELECT id FROM task_links
             WHERE workspace_id = $1 AND source_task_id = $2 AND target_task_id = $3 AND kind = $4",
        )
        .bind(scope.workspace_id)
        .bind(task)
        .bind(from)
        .bind(LinkKind::SupersededBy.as_str())
        .fetch_one(write.conn())
        .await?;
        links::remove(write, scope, link).await?;
    }
    if let Some(to) = to {
        links::add(write, scope, task, to, LinkKind::SupersededBy).await?;
    }
    Ok(())
}

/// Call it only when `task` has just closed.
pub async fn start_follow_ups(write: &mut Write, scope: &Scope, task: Uuid) -> Result<(), Error> {
    let follow_ups: Vec<Row<(Uuid, Status, Vec<Status>)>> = sqlx::query_scalar(
        "SELECT jsonb_build_array(t.id, t.status, ARRAY(
            SELECT p.status FROM task_links l
            JOIN tasks p ON p.workspace_id = l.workspace_id AND p.id = l.source_task_id
            WHERE l.workspace_id = $1 AND l.target_task_id = t.id AND l.kind = $3
                AND p.deleted_at IS NULL
         ))
         FROM task_links f
         JOIN tasks t ON t.workspace_id = f.workspace_id AND t.id = f.target_task_id
         WHERE f.workspace_id = $1 AND f.source_task_id = $2 AND f.kind = $3
            AND t.deleted_at IS NULL
         ORDER BY t.id",
    )
    .bind(scope.workspace_id)
    .bind(task)
    .bind(LinkKind::NextToStart.as_str())
    .fetch_all(write.conn())
    .await?;
    for Row((id, status, predecessors)) in follow_ups {
        if !follow_up_starts(status, &predecessors) {
            continue;
        }
        sqlx::query(
            "UPDATE tasks SET status = $3, updated_at = statement_timestamp()
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(scope.workspace_id)
        .bind(id)
        .bind(Status::Todo.as_str())
        .execute(write.conn())
        .await?;
        let before = json!({"status": status});
        let after = json!({"status": Status::Todo});
        write
            .event("task", id, "updated", Some(&before), Some(&after))
            .await?;
    }
    Ok(())
}
