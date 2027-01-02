//! What closing, correcting and reopening a task do to other rows.

use dorure_domain::{CloseReason, HlcTime, LinkKind, NewTask, Status, Task, follow_up_starts};
use jiff::tz::TimeZone;
use sqlx::types::Json as Row;
use uuid::Uuid;

use super::{links, settings::zone, tasks};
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
        let link = links::between(write, scope, task, from, LinkKind::SupersededBy).await?;
        links::remove(write, scope, link).await?;
    }
    if let Some(to) = to {
        links::add(write, scope, None, task, to, LinkKind::SupersededBy).await?;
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
        tasks::set_status(write, scope, id, status, Status::Todo).await?;
    }
    Ok(())
}

/// Who gets the copy of a task: its assignee with their time zone, and its bot. A removed member gets
/// no new tasks, and the series must go on. A closed task keeps a deleted bot, also after someone
/// opens it again.
async fn people(
    write: &mut Write,
    scope: &Scope,
    task: &Task,
) -> Result<(Uuid, TimeZone, Option<Uuid>), Error> {
    let (assignee, time_zone, delegate): (Uuid, String, Option<Uuid>) = sqlx::query_as(
        "SELECT a.id, u.time_zone, (
            SELECT id FROM actors WHERE workspace_id = $1 AND id = $4 AND deactivated_at IS NULL
         )
         FROM actors a JOIN users u ON u.id = a.user_id
         WHERE a.workspace_id = $1 AND a.deactivated_at IS NULL
         ORDER BY a.id = $2 DESC, a.id = $3 DESC, a.role = 'owner' DESC, a.id LIMIT 1",
    )
    .bind(scope.workspace_id)
    .bind(task.assignee_id)
    .bind(scope.actor_id)
    .bind(task.delegate_id)
    .fetch_one(write.conn())
    .await?;
    Ok((assignee, zone(&time_zone), delegate))
}

/// Writes `copy`, which has the fields of `task` and its new dates and people, as an open task.
async fn create_copy(
    write: &mut Write,
    scope: &Scope,
    task: &Task,
    copy: Task,
) -> Result<Task, Error> {
    let new = NewTask {
        title: copy.title,
        project_id: copy.project_id,
        parent_task_id: copy.parent_task_id,
        description_md: Some(copy.description_md),
        priority: copy.priority,
        start_date: copy.start_date,
        start_time: copy.start_time,
        due_date: copy.due_date,
        due_time: copy.due_time,
        recurrence: copy.recurrence,
        reminders: Some(copy.reminders),
        status: copy.status,
        close_reason: None,
        assignee_id: Some(copy.assignee_id),
        delegate_id: copy.delegate_id,
        label_ids: copy.label_ids,
        // Just after the closed one.
        position: Some(copy.position),
    };
    // A bot keeps its rights on the series when a person closes an occurrence, and gets none when it
    // closes the one of a person.
    let creator = Scope {
        workspace_id: scope.workspace_id,
        actor_id: task.created_by,
        role: scope.role,
        user_id: scope.user_id,
    };
    // A new task can be closed already, so `create` calls `continue_series` too.
    Box::pin(tasks::create(write, &creator, None, new, task.series_id)).await
}

/// Makes the next occurrence of a task that has just closed, when it repeats.
pub async fn continue_series(write: &mut Write, scope: &Scope, task: &Task) -> Result<(), Error> {
    if task.recurrence.is_none() {
        return Ok(());
    }
    let (assignee, time_zone, delegate) = people(write, scope, task).await?;
    // A device can send the close days later.
    let now = write.now;
    let closed_at = write
        .clock
        .map_or(now, |clock| HlcTime(clock.time).moment().min(now));
    let Some(mut next) = task.next_occurrence(closed_at, &time_zone) else {
        return Ok(());
    };
    next.status = Status::Todo;
    (next.assignee_id, next.delegate_id) = (assignee, delegate);
    let next = create_copy(write, scope, task, next).await?;
    copy_subtasks(write, scope, task, &next).await
}

/// Gives the next occurrence the subtasks of the closed one, all open again. Three kinds stay behind: a
/// subtask that repeats goes on in its own series, another task replaces one that closed as Duplicate
/// or Superseded, and the ones that a bot made for its work would pile up.
async fn copy_subtasks(
    write: &mut Write,
    scope: &Scope,
    closed: &Task,
    next: &Task,
) -> Result<(), Error> {
    let (mut from, mut to) = (vec![closed.id], vec![next.id]);
    let mut parents = vec![(closed.id, next.id)];
    while let Some((old_parent, new_parent)) = parents.pop() {
        for subtask in tasks::children(write.conn(), scope, old_parent).await? {
            if subtask.recurrence.is_some() || other_task(subtask.close_reason.as_ref()).is_some() {
                continue;
            }
            let (by_bot, waited): (bool, bool) = sqlx::query_as(
                "SELECT user_id IS NULL, coalesce((
                    SELECT bool_and(p.closed_at IS NOT NULL) FROM task_links l
                    JOIN tasks p ON p.workspace_id = l.workspace_id AND p.id = l.source_task_id
                    WHERE l.workspace_id = $1 AND l.target_task_id = $3 AND l.kind = $4
                        AND p.deleted_at IS NULL
                 ), false)
                 FROM actors WHERE workspace_id = $1 AND id = $2",
            )
            .bind(scope.workspace_id)
            .bind(subtask.created_by)
            .bind(subtask.id)
            .bind(LinkKind::NextToStart.as_str())
            .fetch_one(write.conn())
            .await?;
            if by_bot {
                continue;
            }
            let (assignee, time_zone, delegate) = people(write, scope, &subtask).await?;
            let Some(mut copy) = subtask.for_occurrence(closed, next, &time_zone) else {
                continue;
            };
            copy.project_id = next.project_id;
            copy.parent_task_id = Some(new_parent);
            (copy.assignee_id, copy.delegate_id) = (assignee, delegate);
            // A Draft stays one while a task that it waits for is open.
            if copy.status != Status::Draft || waited {
                copy.status = Status::Todo;
            }
            // Otherwise the bot would do the work of the next occurrence at once.
            if delegate.is_some() {
                let start = (next.start_date, next.start_time);
                if next.start_date.is_some() && (copy.start_date, copy.start_time) < start {
                    (copy.start_date, copy.start_time) = start;
                } else if copy.start_date.is_none() {
                    copy.start_date = copy.due_date.into_iter().chain(next.due_date).min();
                }
            }
            let copy = create_copy(write, scope, &subtask, copy).await?;
            parents.push((subtask.id, copy.id));
            from.push(subtask.id);
            to.push(copy.id);
        }
    }
    // The steps keep their order, so each one waits again for those before it.
    let steps: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "WITH copies AS (SELECT * FROM unnest($2::uuid[], $3::uuid[]) AS c (old, new))
         SELECT s.new, t.new FROM task_links l
         JOIN copies s ON s.old = l.source_task_id
         JOIN copies t ON t.old = l.target_task_id
         WHERE l.workspace_id = $1 AND l.kind = $4 ORDER BY l.id",
    )
    .bind(scope.workspace_id)
    .bind(&from)
    .bind(&to)
    .bind(LinkKind::NextToStart.as_str())
    .fetch_all(write.conn())
    .await?;
    for (source, target) in steps {
        links::add(write, scope, None, source, target, LinkKind::NextToStart).await?;
        let status = tasks::find(write.conn(), scope, target).await?.status;
        // The occurrence itself stays a Todo. A bot waits for its predecessors anyway.
        if status != Status::Draft && target != next.id {
            tasks::set_status(write, scope, target, status, Status::Draft).await?;
        }
    }
    // `rejoin_series` tells the copies from what someone adds later by this time.
    sqlx::query(
        "UPDATE task_links l SET created_at = n.created_at FROM tasks n
         WHERE l.workspace_id = $1 AND l.target_task_id = ANY($2) AND l.source_task_id = ANY($2)
            AND n.workspace_id = $1 AND n.id = $3",
    )
    .bind(scope.workspace_id)
    .bind(&to)
    .bind(next.id)
    .execute(write.conn())
    .await?;
    sqlx::query(
        "UPDATE tasks t SET created_at = n.created_at, updated_at = n.created_at FROM tasks n
         WHERE t.workspace_id = $1 AND t.id = ANY($2) AND n.workspace_id = $1 AND n.id = $3",
    )
    .bind(scope.workspace_id)
    .bind(&to)
    .bind(next.id)
    .execute(write.conn())
    .await?;
    Ok(())
}

/// Call it before a closed task of a series opens again. The next occurrence goes away when nobody
/// touched it, which undoes the close. Otherwise the task leaves the series, because a series has one
/// open occurrence.
pub async fn rejoin_series(
    write: &mut Write,
    scope: &Scope,
    before: &Task,
    wanted: &mut Task,
) -> Result<(), Error> {
    // Someone can have closed, and not undone, occurrences that came after this one.
    let next: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT n.id, NOT EXISTS (
                -- Copied subtasks and links have the time of their occurrence, and added ones have not.
                WITH RECURSIVE tree AS (
                    SELECT n.id, n.created_at, n.updated_at
                    UNION ALL
                    SELECT s.id, s.created_at, s.updated_at
                    FROM tasks s JOIN tree ON tree.id = s.parent_task_id WHERE s.workspace_id = $1
                )
                SELECT FROM tree WHERE created_at <> n.created_at OR updated_at <> n.created_at
                    OR EXISTS (SELECT FROM comments c WHERE c.workspace_id = $1
                        AND c.task_id = tree.id AND c.deleted_at IS NULL)
                    OR EXISTS (SELECT FROM attachments f WHERE f.workspace_id = $1
                        AND f.task_id = tree.id)
                    OR EXISTS (SELECT FROM task_links l WHERE l.workspace_id = $1
                        AND tree.id IN (l.source_task_id, l.target_task_id)
                        AND l.created_at <> n.created_at)
            )
            AND NOT EXISTS (SELECT FROM tasks o WHERE o.workspace_id = $1
                AND o.series_id = n.series_id AND o.closed_at IS NOT NULL
                AND o.created_at > t.created_at AND o.created_at < n.created_at)
         FROM tasks t JOIN tasks n ON n.workspace_id = $1 AND n.series_id = t.series_id
            AND n.id <> t.id AND n.deleted_at IS NULL AND n.status NOT IN ('done', 'cancelled')
         WHERE t.workspace_id = $1 AND t.id = $2",
    )
    .bind(scope.workspace_id)
    .bind(before.id)
    .fetch_optional(write.conn())
    .await?;
    match next {
        None => {}
        Some((next, true)) => tasks::delete(write, scope, next).await?,
        Some((_, false)) => {
            wanted.series_id = None;
            // A rule in the same request starts a new series.
            if wanted.recurrence == before.recurrence {
                wanted.recurrence = None;
            }
        }
    }
    Ok(())
}
