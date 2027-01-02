use std::{
    collections::{BTreeSet, HashMap},
    iter::successors,
};

use axum::{extract::State, http::StatusCode};
use dorure_domain::{
    LinkKind, NewLink, NewTask, Status, Task, TaskDate, TaskPatch, TaskView, check_close,
    check_schedule, check_transition, creates_cycle, out_of_scope_labels,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgConnection, PgExecutor, types::Json as Row};
use utoipa::IntoParams;
use uuid::Uuid;

use super::{closing, labels, links, projects, reminders, runs};
use crate::{
    AppState,
    auth::{Anyone, Person, Scope},
    db::{Deleted, Write, position},
    error::Error,
    extract::{Json, Path, Query},
};

#[derive(Deserialize)]
pub struct TaskPath {
    pub task_id: Uuid,
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct TaskFilter {
    project_id: Option<Uuid>,
    /// True for the tasks without a project, false for the others.
    inbox: Option<bool>,
    parent_task_id: Option<Uuid>,
    status: Option<Status>,
    assignee_id: Option<Uuid>,
    delegate_id: Option<Uuid>,
}

/// Selects live tasks of the workspace `$1` as `Task`. More conditions can follow.
macro_rules! select {
    () => {
        "SELECT to_jsonb(r) FROM (
            SELECT id, workspace_id, project_id, parent_task_id, title, description_md, priority,
                start_date, start_time, due_date, due_time, recurrence, series_id,
                (
                    SELECT coalesce(jsonb_agg(jsonb_build_object('relative_to', m.relative_to,
                        'minutes_before', m.minutes_before
                    ) ORDER BY m.relative_to, m.minutes_before), '[]')
                    FROM task_reminders m WHERE m.workspace_id = $1 AND m.task_id = tasks.id
                ) AS reminders, status,
                CASE WHEN close_kind IS NOT NULL THEN jsonb_build_object('kind', close_kind,
                    'url', close_url, 'note', close_note, 'other_task_id', close_task_id
                ) END AS close_reason,
                closed_at, closed_by, assignee_id, delegate_id,
                ARRAY(
                    SELECT l.id FROM task_labels tl
                    JOIN labels l ON l.workspace_id = tl.workspace_id AND l.id = tl.label_id
                    WHERE tl.workspace_id = $1 AND tl.task_id = tasks.id AND l.deleted_at IS NULL
                    ORDER BY lower(l.name)
                ) AS label_ids,
                position, created_by, created_at, updated_at
            FROM tasks WHERE workspace_id = $1 AND deleted_at IS NULL
        ) r WHERE true"
    };
}

/// The JSON of a `NewTask` or a `Task` in `$3`, as a row. One value carries all the fields, and
/// Postgres reads the dates.
macro_rules! sent {
    () => {
        "jsonb_to_record($3) AS sent (
            project_id uuid, parent_task_id uuid, title text, description_md text,
            priority smallint, start_date date, start_time timestamptz, due_date date,
            due_time timestamptz, recurrence jsonb, series_id uuid, status text, close_reason jsonb, assignee_id uuid,
            delegate_id uuid, position text
        )"
    };
}

pub(super) async fn find(db: &mut PgConnection, scope: &Scope, id: Uuid) -> Result<Task, Error> {
    let Row(task) = sqlx::query_scalar(concat!(select!(), " AND r.id = $2"))
        .bind(scope.workspace_id)
        .bind(id)
        .fetch_one(db)
        .await?;
    Ok(task)
}

/// The live tasks with these ids, or all of them.
pub(super) async fn rows(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    ids: Option<&[Uuid]>,
) -> Result<Vec<Row<Task>>, Error> {
    Ok(sqlx::query_scalar(concat!(
        select!(),
        " AND ($2::uuid[] IS NULL OR r.id = ANY($2)) ORDER BY r.id"
    ))
    .bind(scope.workspace_id)
    .bind(ids)
    .fetch_all(db)
    .await?)
}

/// Checks that a task named in a request is live, because the foreign keys accept a deleted one.
/// Returns its project, or `None` in the Inbox.
pub(super) async fn referenced_task(
    db: &mut PgConnection,
    scope: &Scope,
    task: Uuid,
) -> Result<Option<Uuid>, Error> {
    sqlx::query_scalar(
        "SELECT project_id FROM tasks WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL",
    )
    .bind(scope.workspace_id)
    .bind(task)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| {
        Error::unprocessable("invalid_reference", "a task in the request does not exist")
    })
}

/// Checks a new assignee, because the foreign key accepts a removed member. The key refuses
/// a bot.
async fn check_assignee(write: &mut Write, scope: &Scope, assignee: Uuid) -> Result<(), Error> {
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM actors WHERE workspace_id = $1 AND id = $2 AND deactivated_at IS NULL
        )",
    )
    .bind(scope.workspace_id)
    .bind(assignee)
    .fetch_one(write.conn())
    .await?;
    if !active {
        return Err(Error::unprocessable(
            "invalid_reference",
            "the assignee is not a member of the workspace",
        ));
    }
    Ok(())
}

/// Checks a new delegate, because the foreign key accepts a deleted bot. The key refuses a person.
async fn check_delegate(write: &mut Write, scope: &Scope, delegate: Uuid) -> Result<(), Error> {
    let deleted: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM actors WHERE workspace_id = $1 AND id = $2 AND deactivated_at IS NOT NULL
        )",
    )
    .bind(scope.workspace_id)
    .bind(delegate)
    .fetch_one(write.conn())
    .await?;
    if deleted {
        return Err(Error::unprocessable(
            "invalid_reference",
            "the delegate was deleted",
        ));
    }
    Ok(())
}

/// The direct subtasks, in order.
pub(super) async fn children(
    db: impl PgExecutor<'_>,
    scope: &Scope,
    parent: Uuid,
) -> Result<Vec<Task>, Error> {
    let tasks: Vec<Row<Task>> = sqlx::query_scalar(concat!(
        select!(),
        " AND r.parent_task_id = $2 ORDER BY r.position"
    ))
    .bind(scope.workspace_id)
    .bind(parent)
    .fetch_all(db)
    .await?;
    Ok(tasks.into_iter().map(|Row(task)| task).collect())
}

/// Sets the status of an open task as a side effect, without the rules and the clock of a request.
pub(super) async fn set_status(
    write: &mut Write,
    scope: &Scope,
    id: Uuid,
    from: Status,
    to: Status,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE tasks SET status = $3, updated_at = statement_timestamp()
         WHERE workspace_id = $1 AND id = $2",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .bind(to.as_str())
    .execute(write.conn())
    .await?;
    let (before, after) = (json!({"status": from}), json!({"status": to}));
    write
        .event("task", id, "updated", Some(&before), Some(&after))
        .await
}

/// A delegated task starts with a run, so a bot cannot make one that is In progress.
fn check_start(new: &NewTask) -> Result<(), Error> {
    if new.delegate_id.is_some() && new.status == Status::InProgress {
        return Err(runs::no_run());
    }
    Ok(())
}

/// A bot works only on the tasks it is the delegate of, and on those it made.
pub(super) async fn find_for(write: &mut Write, scope: &Scope, id: Uuid) -> Result<Task, Error> {
    let task = find(write.conn(), scope, id).await?;
    let bot = scope.actor_id;
    if scope.user_id.is_none() && task.delegate_id != Some(bot) && task.created_by != bot {
        return Err(Error::forbidden());
    }
    Ok(task)
}

/// Two queries, however many tasks there are.
pub(super) async fn views(
    db: &mut PgConnection,
    scope: &Scope,
    tasks: Vec<Task>,
) -> Result<Vec<TaskView>, Error> {
    let parents = projects::parents(&mut *db, scope).await?;
    let rows: Vec<(Uuid, Uuid)> =
        sqlx::query_as("SELECT label_id, project_id FROM label_projects WHERE workspace_id = $1")
            .bind(scope.workspace_id)
            .fetch_all(db)
            .await?;
    let mut scopes: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (label, project) in rows {
        scopes.entry(label).or_default().push(project);
    }
    let view = |task: Task| {
        let path: Vec<Uuid> =
            successors(task.project_id, |id| parents.get(id).copied().flatten()).collect();
        TaskView {
            out_of_scope_label_ids: out_of_scope_labels(&task.label_ids, &scopes, &path),
            task,
        }
    };
    Ok(tasks.into_iter().map(view).collect())
}

pub(super) async fn view(
    db: &mut PgConnection,
    scope: &Scope,
    task: Task,
) -> Result<TaskView, Error> {
    let mut views = views(db, scope, vec![task]).await?;
    Ok(views.pop().expect("one view per task"))
}

/// Checks where a task goes and returns its project, or `None` for the Inbox. `project` is `None`
/// when the request does not name one.
#[expect(
    clippy::option_option,
    reason = "a patch tells the Inbox from no change"
)]
async fn home(
    write: &mut Write,
    scope: &Scope,
    project: Option<Option<Uuid>>,
    parent: Option<Uuid>,
) -> Result<Option<Uuid>, Error> {
    if let Some(parent) = parent {
        let shared = referenced_task(write.conn(), scope, parent).await?;
        if project.is_some_and(|project| project != shared) {
            return Err(Error::unprocessable(
                "invalid",
                "a subtask has the project of its parent",
            ));
        }
        return Ok(shared);
    }
    let Some(project) = project.flatten() else {
        return Ok(None);
    };
    sqlx::query_scalar(
        "SELECT id FROM projects WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL",
    )
    .bind(scope.workspace_id)
    .bind(project)
    .fetch_optional(write.conn())
    .await?
    .ok_or_else(|| Error::unprocessable("invalid_reference", "the project does not exist"))
}

/// The foreign key accepts any loop. All the ancestors of `parent` are in `project`.
async fn check_cycle(
    write: &mut Write,
    scope: &Scope,
    task: Uuid,
    project: Option<Uuid>,
    parent: Uuid,
) -> Result<(), Error> {
    let parents: HashMap<Uuid, Uuid> = sqlx::query_as(
        "SELECT id, parent_task_id FROM tasks
         WHERE workspace_id = $1 AND project_key = $2 AND parent_task_id IS NOT NULL
            AND deleted_at IS NULL",
    )
    .bind(scope.workspace_id)
    .bind(project.unwrap_or_default())
    .fetch_all(write.conn())
    .await?
    .into_iter()
    .collect();
    if creates_cycle(task, parent, |id| parents.get(&id).copied()) {
        return Err(Error::unprocessable(
            "cycle",
            "a task cannot move into itself or its subtasks",
        ));
    }
    Ok(())
}

/// `id` is the task to place, or `None` for a new one.
async fn place(
    write: &mut Write,
    scope: &Scope,
    id: Option<Uuid>,
    project: Option<Uuid>,
    parent: Option<Uuid>,
    wanted: Option<String>,
) -> Result<String, Error> {
    let siblings = sqlx::query_scalar(
        "SELECT position FROM tasks
         WHERE workspace_id = $1 AND project_key = $2
            AND parent_task_id IS NOT DISTINCT FROM $3 AND id IS DISTINCT FROM $4
            AND deleted_at IS NULL
         ORDER BY position",
    )
    .bind(scope.workspace_id)
    .bind(project.unwrap_or_default())
    .bind(parent)
    .bind(id);
    position(write.conn(), siblings, wanted).await
}

/// Every live task that matches the filters. Siblings are in order.
// ponytail: no pagination, so the answer holds the whole workspace. Add a cursor when a workspace
// passes a few thousand tasks.
#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/tasks",
    params(("workspace_id" = Uuid, Path), TaskFilter),
    responses((status = 200, body = Vec<TaskView>), (status = "4XX", body = Error)),
)]
pub async fn list_tasks(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Query(filter): Query<TaskFilter>,
) -> Result<Json<Vec<TaskView>>, Error> {
    let mut db = state.pool.acquire().await?;
    let tasks: Vec<Row<Task>> = sqlx::query_scalar(concat!(
        select!(),
        " AND ($2::uuid IS NULL OR r.project_id = $2)
          AND ($3::uuid IS NULL OR r.parent_task_id = $3)
          AND ($4::text IS NULL OR r.status = $4)
          AND ($5::uuid IS NULL OR r.assignee_id = $5)
          AND ($6::uuid IS NULL OR r.delegate_id = $6)
          AND ($7::boolean IS NULL OR (r.project_id IS NULL) = $7)
          ORDER BY r.project_id NULLS FIRST, r.parent_task_id NULLS FIRST, r.position"
    ))
    .bind(scope.workspace_id)
    .bind(filter.project_id)
    .bind(filter.parent_task_id)
    .bind(filter.status.map(Status::as_str))
    .bind(filter.assignee_id)
    .bind(filter.delegate_id)
    .bind(filter.inbox)
    .fetch_all(&mut *db)
    .await?;
    let tasks = tasks.into_iter().map(|Row(task)| task).collect();
    Ok(Json(views(&mut db, &scope, tasks).await?))
}

/// `series` is the one that the task goes on with.
pub(super) async fn create(
    write: &mut Write,
    scope: &Scope,
    id: Option<Uuid>,
    mut new: NewTask,
    series: Option<Uuid>,
) -> Result<Task, Error> {
    check_transition(Status::Draft, new.status)?;
    check_close(new.status, new.close_reason.as_ref())?;
    new.settle();
    let reminders = new.reminders.take().unwrap_or_default();
    let recurrence = new.recurrence.as_ref();
    check_schedule(new.start_date, new.due_date, recurrence, &reminders)?;
    let parent = new.parent_task_id;
    let project = home(write, scope, new.project_id.map(Some), parent).await?;
    let other = closing::other_task(new.close_reason.as_ref());
    if let Some(other) = other {
        referenced_task(write.conn(), scope, other).await?;
    }
    let position = place(write, scope, None, project, parent, new.position).await?;
    new.project_id = project;
    new.position = Some(position);
    let assignee = *new.assignee_id.get_or_insert(scope.actor_id);
    check_assignee(write, scope, assignee).await?;
    if let Some(delegate) = new.delegate_id {
        check_delegate(write, scope, delegate).await?;
    }
    new.description_md.get_or_insert_default();
    let id = sqlx::query_scalar(concat!(
        "INSERT INTO tasks (id, workspace_id, created_by, project_id, parent_task_id, title,
            description_md, priority, start_date, start_time, due_date, due_time, status,
            close_kind, close_url, close_note, close_task_id, closed_at, closed_by,
            assignee_id, delegate_id, position, recurrence, series_id)
         SELECT coalesce($4, uuidv7()), $1, $2, project_id, parent_task_id, title,
            description_md, priority, start_date, start_time, due_date, due_time, status,
            close_reason->>'kind', close_reason->>'url', close_reason->>'note',
            (close_reason->>'other_task_id')::uuid,
            CASE WHEN close_reason IS NOT NULL THEN statement_timestamp() END,
            CASE WHEN close_reason IS NOT NULL THEN $2 END,
            assignee_id, delegate_id, position, recurrence,
            CASE WHEN recurrence IS NOT NULL THEN coalesce($5, uuidv7()) END
         FROM ",
        sent!(),
        " RETURNING id"
    ))
    .bind(scope.workspace_id)
    .bind(scope.actor_id)
    .bind(Row(&new))
    .bind(id)
    .bind(series)
    .fetch_one(write.conn())
    .await?;
    labels::set_on_task(write, scope, id, &new.label_ids).await?;
    reminders::set(write, scope, id, &reminders).await?;
    let task = find(write.conn(), scope, id).await?;
    write
        .event("task", id, "created", None::<&Task>, Some(&task))
        .await?;
    reminders::skip_past(write, &task).await?;
    closing::move_link(write, scope, id, None, other).await?;
    if task.status.is_closed() {
        closing::continue_series(write, scope, &task).await?;
    }
    Ok(task)
}

/// A subtask takes the project of its parent. Without a project and a parent, the task goes to the
/// Inbox. Without a position, it goes last. A bot can only add subtasks, to a task it is the delegate
/// of or made, and they get the assignee of their parent.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/tasks",
    params(("workspace_id" = Uuid, Path)),
    request_body = NewTask,
    responses((status = 201, body = TaskView), (status = "4XX", body = Error)),
)]
pub async fn create_task(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Json(mut new): Json<NewTask>,
) -> Result<(StatusCode, Json<TaskView>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    if scope.user_id.is_none() {
        let parent = new.parent_task_id.ok_or_else(Error::forbidden)?;
        let parent = find_for(&mut write, &scope, parent).await?;
        new.assignee_id.get_or_insert(parent.assignee_id);
        check_start(&new)?;
    }
    let task = create(&mut write, &scope, None, new, None).await?;
    let view = view(write.conn(), &scope, task).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(view)))
}

/// Create a task that starts when the task in the path closes. It is a Draft until then, and it goes
/// to the same project unless the request names another place. A bot can do it for a task it is the
/// delegate of or made, and the new task gets the same assignee.
#[utoipa::path(post, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}/follow-ups",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = NewTask,
    responses((status = 201, body = TaskView), (status = "4XX", body = Error)),
)]
pub async fn create_follow_up(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
    Json(mut new): Json<NewTask>,
) -> Result<(StatusCode, Json<TaskView>), Error> {
    let mut write = Write::begin(&state, &scope).await?;
    let source = find_for(&mut write, &scope, task_id).await?;
    if let Some(parent) = new.parent_task_id {
        find_for(&mut write, &scope, parent).await?;
    } else {
        new.project_id = new.project_id.or(source.project_id);
    }
    if scope.user_id.is_none() {
        new.assignee_id.get_or_insert(source.assignee_id);
        check_start(&new)?;
    }
    // Only a Draft starts by itself, and only when a predecessor closes.
    if new.status == Status::Todo && !source.status.is_closed() {
        new.status = Status::Draft;
    }
    let task = create(&mut write, &scope, None, new, None).await?;
    let link = NewLink {
        kind: LinkKind::NextToStart,
        target_task_id: task.id,
    };
    links::create(&mut write, &scope, None, task_id, link).await?;
    let view = view(write.conn(), &scope, task).await?;
    write.commit().await?;
    Ok((StatusCode::CREATED, Json(view)))
}

#[utoipa::path(get, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    responses((status = 200, body = TaskView), (status = "4XX", body = Error)),
)]
pub async fn get_task(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
) -> Result<Json<TaskView>, Error> {
    let mut db = state.pool.acquire().await?;
    let task = find(&mut db, &scope, task_id).await?;
    Ok(Json(view(&mut db, &scope, task).await?))
}

/// Where a patch puts a task: its project and its parent. Another project, or the Inbox,
/// without a parent detaches the task.
async fn destination(
    write: &mut Write,
    scope: &Scope,
    task: &Task,
    patch: &TaskPatch,
) -> Result<(Option<Uuid>, Option<Uuid>), Error> {
    let leaves = patch.project_id.is_some_and(|id| id != task.project_id);
    let parent = match patch.parent_task_id {
        Some(parent) => parent,
        None if leaves => None,
        None => task.parent_task_id,
    };
    let project = match parent {
        Some(_) => patch.project_id,
        None => patch.project_id.or(Some(task.project_id)),
    };
    let project = home(write, scope, project, parent).await?;
    if let Some(parent) = parent {
        check_cycle(write, scope, task.id, project, parent).await?;
    }
    Ok((project, parent))
}

/// Writes the project, parent and position of a task. Returns the live subtasks that changed
/// project with it. The deleted ones move too, because the foreign key covers them.
async fn relocate(write: &mut Write, scope: &Scope, task: &Task) -> Result<Vec<Uuid>, Error> {
    // Subtasks already in the project have nothing to change, so the tree stops there.
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE tree AS (
            SELECT id FROM tasks WHERE workspace_id = $1 AND id = $2
            UNION ALL
            SELECT t.id FROM tasks t JOIN tree ON tree.id = t.parent_task_id
            WHERE t.workspace_id = $1 AND t.project_id IS DISTINCT FROM $3
        ), moved AS (
            UPDATE tasks SET project_id = $3,
                parent_task_id = CASE WHEN id = $2 THEN $4 ELSE parent_task_id END,
                position = CASE WHEN id = $2 THEN $5 ELSE position END,
                updated_at = statement_timestamp()
            WHERE workspace_id = $1 AND id IN (SELECT id FROM tree) RETURNING id, deleted_at
        )
        SELECT id FROM moved WHERE id <> $2 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(scope.workspace_id)
    .bind(task.id)
    .bind(task.project_id)
    .bind(task.parent_task_id)
    .bind(&task.position)
    .fetch_all(write.conn())
    .await?)
}

pub(super) async fn update(
    write: &mut Write,
    scope: &Scope,
    id: Uuid,
    patch: TaskPatch,
) -> Result<Task, Error> {
    let before = find(write.conn(), scope, id).await?;
    let mut patch = write.claim("task", id, patch).await?;
    let mut wanted = before.clone();
    // The task can still carry deleted labels, which `before` does not show. Without a change they
    // stay, so that a client that has not seen the delete can send them again.
    let current: BTreeSet<&Uuid> = before.label_ids.iter().collect();
    let labels = patch.label_ids.as_ref();
    if let Some(ids) = labels.filter(|ids| ids.iter().collect::<BTreeSet<_>>() != current) {
        labels::set_on_task(write, scope, id, ids).await?;
        wanted = find(write.conn(), scope, id).await?;
    }
    if patch.project_id.is_some() || patch.parent_task_id.is_some() {
        (wanted.project_id, wanted.parent_task_id) =
            destination(write, scope, &before, &patch).await?;
    }
    let (project, parent) = (wanted.project_id, wanted.parent_task_id);
    let position = patch.position.take();
    if position.is_some() || (project, parent) != (before.project_id, before.parent_task_id) {
        wanted.position = place(write, scope, Some(id), project, parent, position).await?;
    }
    wanted.apply(patch);
    // A task can stay with a removed member.
    if wanted.assignee_id != before.assignee_id {
        check_assignee(write, scope, wanted.assignee_id).await?;
    }
    let delegate = wanted
        .delegate_id
        .filter(|_| wanted.delegate_id != before.delegate_id);
    if let Some(delegate) = delegate {
        check_delegate(write, scope, delegate).await?;
    }
    check_transition(before.status, wanted.status)?;
    check_close(wanted.status, wanted.close_reason.as_ref())?;
    let old_other = closing::other_task(before.close_reason.as_ref());
    let other = closing::other_task(wanted.close_reason.as_ref());
    if let Some(other) = other.filter(|_| other != old_other) {
        referenced_task(write.conn(), scope, other).await?;
    }
    check_schedule(
        wanted.start_date,
        wanted.due_date,
        wanted.recurrence.as_ref(),
        &wanted.reminders,
    )?;
    if wanted == before {
        return Ok(before);
    }
    let reopens = before.status.is_closed() && !wanted.status.is_closed();
    if reopens {
        closing::rejoin_series(write, scope, &before, &mut wanted).await?;
    }

    let subtasks = relocate(write, scope, &wanted).await?;
    // A correction of the reason keeps who closed the task and when.
    sqlx::query(concat!(
        "UPDATE tasks SET title = sent.title, description_md = sent.description_md,
            priority = sent.priority, start_date = sent.start_date, start_time = sent.start_time,
            due_date = sent.due_date, due_time = sent.due_time, status = sent.status,
            close_kind = close_reason->>'kind', close_url = close_reason->>'url',
            close_note = close_reason->>'note',
            close_task_id = (close_reason->>'other_task_id')::uuid,
            closed_at = CASE WHEN close_reason IS NOT NULL
                THEN coalesce(closed_at, statement_timestamp()) END,
            closed_by = CASE WHEN close_reason IS NOT NULL THEN coalesce(closed_by, $4) END,
            assignee_id = sent.assignee_id, delegate_id = sent.delegate_id,
            recurrence = sent.recurrence, series_id = coalesce(sent.series_id,
                CASE WHEN sent.recurrence IS NOT NULL THEN uuidv7() END),
            updated_at = statement_timestamp()
         FROM ",
        sent!(),
        " WHERE workspace_id = $1 AND id = $2"
    ))
    .bind(scope.workspace_id)
    .bind(id)
    .bind(Row(&wanted))
    .bind(scope.actor_id)
    .execute(write.conn())
    .await?;
    if wanted.reminders != before.reminders {
        reminders::set(write, scope, id, &wanted.reminders).await?;
    }
    let after = find(write.conn(), scope, id).await?;
    write
        .event("task", id, "updated", Some(&before), Some(&after))
        .await?;
    if after.status.is_closed() && !before.status.is_closed() {
        closing::start_follow_ups(write, scope, id).await?;
        closing::continue_series(write, scope, &after).await?;
    }
    let dates = |task: &Task| [TaskDate::Due, TaskDate::Start].map(|which| task.date(which));
    if reopens || dates(&after) != dates(&before) || after.reminders != before.reminders {
        reminders::skip_past(write, &after).await?;
    }
    let old = json!({"project_id": before.project_id});
    let new = json!({"project_id": after.project_id});
    for subtask in subtasks {
        write
            .event("task", subtask, "updated", Some(&old), Some(&new))
            .await?;
    }
    closing::move_link(write, scope, id, old_other, other).await?;
    Ok(after)
}

/// Closing a task starts its follow-ups, and makes the next occurrence when it repeats. Opening it again
/// deletes that occurrence when nobody touched it, or takes the task out of the series. A task takes its subtasks along to another project. A bot can
/// only set In progress or Error and close, on a task it is the delegate of or made.
#[utoipa::path(patch, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = TaskPatch,
    responses((status = 200, body = TaskView), (status = "4XX", body = Error)),
)]
pub async fn update_task(
    State(state): State<AppState>,
    Anyone(scope): Anyone,
    Path(TaskPath { task_id }): Path<TaskPath>,
    Json(patch): Json<TaskPatch>,
) -> Result<Json<TaskView>, Error> {
    // It names every other field, so a new one is refused too.
    let only_status = TaskPatch {
        status: patch.status,
        close_reason: patch.close_reason.clone(),
        ..TaskPatch::default()
    };
    let bot_may =
        patch == only_status && !matches!(patch.status, Some(Status::Draft | Status::Todo));
    if scope.user_id.is_none() && !bot_may {
        return Err(Error::forbidden());
    }
    let mut write = Write::begin(&state, &scope).await?;
    if scope.user_id.is_none() {
        let task = find_for(&mut write, &scope, task_id).await?;
        if patch.status == Some(Status::InProgress) {
            runs::started(&mut write, &scope, &task).await?;
        }
    }
    let task = update(&mut write, &scope, task_id, patch).await?;
    let view = view(write.conn(), &scope, task).await?;
    write.commit().await?;
    Ok(Json(view))
}

pub(super) async fn delete(write: &mut Write, scope: &Scope, id: Uuid) -> Result<(), Error> {
    let tasks: Vec<Deleted> = sqlx::query_scalar(
        "WITH RECURSIVE tree AS (
            SELECT id FROM tasks WHERE workspace_id = $1 AND id = $2 AND deleted_at IS NULL
            UNION ALL
            SELECT t.id FROM tasks t JOIN tree ON tree.id = t.parent_task_id
            WHERE t.workspace_id = $1 AND t.deleted_at IS NULL
        )
        UPDATE tasks SET deleted_at = statement_timestamp(), updated_at = statement_timestamp()
        WHERE workspace_id = $1 AND id IN (SELECT id FROM tree)
        RETURNING jsonb_build_array(id, deleted_at)",
    )
    .bind(scope.workspace_id)
    .bind(id)
    .fetch_all(write.conn())
    .await?;
    if tasks.is_empty() {
        return Err(Error::not_found());
    }
    write.deleted("task", &tasks).await
}

/// Deletes the task and all its subtasks.
#[utoipa::path(delete, path = "/v1/workspaces/{workspace_id}/tasks/{task_id}",
    params(("workspace_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = Error)),
)]
pub async fn delete_task(
    State(state): State<AppState>,
    Person(scope): Person,
    Path(TaskPath { task_id }): Path<TaskPath>,
) -> Result<StatusCode, Error> {
    let mut write = Write::begin(&state, &scope).await?;
    delete(&mut write, &scope, task_id).await?;
    write.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
