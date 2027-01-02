//! The rows of the task lists and of the board, ready to draw, and the rule for a dragged row.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

use dorure_domain::{
    CloseReason, Command, EntityKind, NewTask, Project, Run, RunState, Status, Task, TaskView,
    Workspace, WorkspaceKind, run_follows,
};
use jiff::{civil::Date, tz::TimeZone};
use rusqlite::Connection;
use uuid::Uuid;

use super::{
    Client, Error, Spot, TaskEdit, TaskQuery,
    query::{find, list, projects, tasks},
};

/// The columns of the board, in order.
const COLUMNS: [Status; 6] = [
    Status::Draft,
    Status::Todo,
    Status::InProgress,
    Status::Error,
    Status::Done,
    Status::Cancelled,
];

/// What a list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TaskPlace {
    /// The tasks without a project, of every workspace.
    Inbox,
    /// Due today or before.
    Today,
    /// Due after today.
    Upcoming,
    /// With its sub-projects. An archived one is left out, with what is below it.
    Project(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TaskFilter {
    All,
    /// Assigned to the user, and not delegated.
    Mine,
    /// Delegated to a bot.
    Bots,
    /// `TaskRow::is_waiting`.
    Waiting,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskRow {
    pub view: TaskView,
    /// The row above with one less is the parent. 0 for a task whose parent is not in the list.
    pub depth: u32,
    /// The direct ones, open and closed.
    pub subtasks: u32,
    pub closed_subtasks: u32,
    pub comments: u32,
    /// Whether a bot waits for an answer of the user.
    pub is_waiting: bool,
}

/// How many rows each filter gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FilterCounts {
    pub all: u32,
    pub mine: u32,
    pub bots: u32,
    pub waiting: u32,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskList {
    pub rows: Vec<TaskRow>,
    /// The same for every filter.
    pub counts: FilterCounts,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BoardColumn {
    pub status: Status,
    pub rows: Vec<TaskRow>,
}

/// Where a dragged row lands.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DropTarget {
    /// The depth that the row gets, which can be another one than the finger asks for.
    pub depth: u32,
    pub edit: TaskEdit,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Undo {
    pub id: Uuid,
    /// Puts the old value back.
    pub edit: TaskEdit,
}

/// Who the user is in each workspace.
fn actors(db: &Connection) -> Result<HashMap<Uuid, Uuid>, Error> {
    let actors: Vec<(Uuid, Uuid)> = list(
        db,
        "SELECT json_array(workspace_id, actor_id) FROM actors",
        [],
    )?;
    Ok(actors.into_iter().collect())
}

/// The tasks as rows, in the same order and with the depth 0.
fn rows(
    db: &Connection,
    me: &HashMap<Uuid, Uuid>,
    tasks: Vec<TaskView>,
) -> Result<Vec<TaskRow>, Error> {
    let subtasks: Vec<(Uuid, u32, u32)> = list(
        db,
        "SELECT json_array(parent_id, count(*), sum(status IN ('done', 'cancelled')))
         FROM entities WHERE kind = 'task' AND parent_id IS NOT NULL GROUP BY parent_id",
        [],
    )?;
    let subtasks: HashMap<_, _> = subtasks
        .into_iter()
        .map(|(id, all, closed)| (id, (all, closed)))
        .collect();
    let comments: Vec<(Uuid, u32)> = list(
        db,
        "SELECT json_array(task_id, count(*)) FROM entities
         WHERE kind = 'comment' AND task_id IS NOT NULL GROUP BY task_id",
        [],
    )?;
    let comments: HashMap<_, _> = comments.into_iter().collect();
    let runs: Vec<Run> = list(
        db,
        "SELECT view FROM entities WHERE kind = 'run' AND view IS NOT NULL",
        [],
    )?;
    let runs: HashMap<_, _> = runs.into_iter().map(|run| (run.task_id, run)).collect();
    let row = |view: TaskView| {
        let task = &view.task;
        let (all, closed) = subtasks.get(&task.id).copied().unwrap_or_default();
        // A change on this device can end the run before the next pull says so.
        let is_open = runs.get(&task.id).is_some_and(|run| {
            let status = (task.delegate_id == Some(run.bot_id)).then_some(task.status);
            run_follows(run, status, false) == RunState::AwaitingInput
        });
        TaskRow {
            depth: 0,
            subtasks: all,
            closed_subtasks: closed,
            comments: comments.get(&task.id).copied().unwrap_or_default(),
            is_waiting: is_open && me.get(&task.workspace_id) == Some(&task.assignee_id),
            view,
        }
    };
    Ok(tasks.into_iter().map(row).collect())
}

/// Puts each row below its parent, when that is in the list too. Siblings keep their order.
fn tree(rows: Vec<TaskRow>) -> Vec<TaskRow> {
    let ids: HashSet<Uuid> = rows.iter().map(|row| row.view.task.id).collect();
    let mut below: HashMap<Option<Uuid>, Vec<TaskRow>> = HashMap::new();
    for row in rows {
        let parent = row.view.task.parent_task_id.filter(|id| ids.contains(id));
        below.entry(parent).or_default().push(row);
    }
    let mut sorted = Vec::with_capacity(ids.len());
    // The next row is the last one.
    let mut waiting: Vec<(u32, TaskRow)> = Vec::new();
    let mut push = |waiting: &mut Vec<_>, parent, depth| {
        let rows = below.remove(&parent).unwrap_or_default();
        waiting.extend(rows.into_iter().rev().map(|row| (depth, row)));
    };
    push(&mut waiting, None, 0);
    while let Some((depth, mut row)) = waiting.pop() {
        push(&mut waiting, Some(row.view.task.id), depth + 1);
        row.depth = depth;
        sorted.push(row);
    }
    sorted
}

fn fits(row: &TaskRow, filter: TaskFilter, me: &HashMap<Uuid, Uuid>) -> bool {
    let task = &row.view.task;
    match filter {
        TaskFilter::All => true,
        TaskFilter::Mine => {
            task.delegate_id.is_none() && me.get(&task.workspace_id) == Some(&task.assignee_id)
        }
        TaskFilter::Bots => task.delegate_id.is_some(),
        TaskFilter::Waiting => row.is_waiting,
    }
}

/// By position alone, so that a subtask without its parent goes among the roots.
fn by_position(tasks: &mut [TaskView]) {
    tasks.sort_by(|TaskView { task: a, .. }, TaskView { task: b, .. }| {
        (a.workspace_id, &a.position, a.id).cmp(&(b.workspace_id, &b.position, b.id))
    });
}

/// The tasks of a project, then those of each live sub-project, in the order of the tree.
fn in_project(db: &Connection, id: Uuid, statuses: &[Status]) -> Result<Vec<TaskView>, Error> {
    let root: Project = find(db, EntityKind::Project, id, None)?;
    let projects = projects(db, root.workspace_id)?;
    let mut found = Vec::new();
    let mut waiting = vec![id];
    while let Some(id) = waiting.pop() {
        let query = TaskQuery {
            project_id: Some(id),
            statuses: statuses.to_vec(),
            ..TaskQuery::default()
        };
        let mut tasks = tasks(db, &query)?;
        by_position(&mut tasks);
        found.append(&mut tasks);
        let below = projects
            .iter()
            .rev()
            .filter(|project| project.parent_id == Some(id) && project.archived_at.is_none());
        waiting.extend(below.map(|project| project.id));
    }
    Ok(found)
}

fn day_after(today: Date) -> Result<Date, Error> {
    today
        .tomorrow()
        .map_err(|error| Error::refused("invalid", &error.to_string()))
}

pub(super) fn task_list(
    db: &Connection,
    place: TaskPlace,
    filter: TaskFilter,
    today: Date,
) -> Result<TaskList, Error> {
    let open: Vec<Status> = COLUMNS
        .into_iter()
        .filter(|status| !status.is_closed())
        .collect();
    let mut query = TaskQuery {
        statuses: open,
        ..TaskQuery::default()
    };
    let found = match place {
        TaskPlace::Inbox => {
            query.inbox = true;
            let mut tasks = tasks(db, &query)?;
            by_position(&mut tasks);
            tasks
        }
        TaskPlace::Today => {
            query.due_by = Some(today);
            tasks(db, &query)?
        }
        TaskPlace::Upcoming => {
            query.due_from = Some(day_after(today)?);
            tasks(db, &query)?
        }
        TaskPlace::Project(id) => in_project(db, id, &query.statuses)?,
    };
    let me = actors(db)?;
    let mut rows = rows(db, &me, found)?;
    if matches!(place, TaskPlace::Inbox | TaskPlace::Project(_)) {
        // A row stays where the whole list has it. The other lists stay in the order of the dates.
        rows = tree(rows);
    }
    let mut counts = FilterCounts::default();
    for row in &rows {
        for (filter, count) in [
            (TaskFilter::All, &mut counts.all),
            (TaskFilter::Mine, &mut counts.mine),
            (TaskFilter::Bots, &mut counts.bots),
            (TaskFilter::Waiting, &mut counts.waiting),
        ] {
            *count += u32::from(fits(row, filter, &me));
        }
    }
    rows.retain(|row| fits(row, filter, &me));
    // After the filter, because that can take a parent away.
    Ok(TaskList {
        rows: tree(rows),
        counts,
    })
}

/// Where a row goes when it is dropped just below `after`, or on top without it. `rows` are those
/// on screen, in order, and can lack the rows that a filter hides. The rows below `id` in the tree
/// go along. `None` when it cannot go there.
///
/// It knows only the rows on screen. So below a row that a hidden task joins to `id`, the edit can
/// still be refused with `cycle`.
pub fn drop_target(
    rows: &[TaskRow],
    id: Uuid,
    after: Option<Uuid>,
    depth: i32,
) -> Option<DropTarget> {
    let from = rows.iter().position(|row| row.view.task.id == id)?;
    let (before, rest) = rows.split_at(from);
    let (moved, rest) = rest.split_first()?;
    let subtasks = rest.iter().take_while(|row| row.depth > moved.depth);
    let rest: Vec<&TaskRow> = before.iter().chain(&rest[subtasks.count()..]).collect();
    let gap = match after {
        Some(after) => rest.iter().position(|row| row.view.task.id == after)? + 1,
        None => 0,
    };
    let (above, below) = rest.split_at(gap);

    let moved = &moved.view.task;
    let is_here = |row: &&&TaskRow| row.view.task.workspace_id == moved.workspace_id;
    let (previous, next) = (above.last().filter(is_here), below.first().filter(is_here));
    if previous.is_none() && next.is_none() && !rest.is_empty() {
        return None;
    }
    let depth = u32::try_from(depth)
        .unwrap_or(0)
        .min(previous.map_or(0, |row| row.depth + 1))
        .max(next.map_or(0, |row| row.depth));

    let mut above = above.iter().rev().filter(is_here);
    let (project_id, parent_task_id, spot) = match above.find(|row| row.depth <= depth) {
        None => {
            let project = next.map_or(moved.project_id, |row| row.view.task.project_id);
            (project, None, Spot::First)
        }
        Some(row) => {
            let task = &row.view.task;
            let parent = task.parent_task_id;
            let (parent, spot) = if row.depth < depth {
                (Some(task.id), Spot::First)
            } else if depth > 0 || parent.is_none() || parent == moved.parent_task_id {
                (parent, Spot::After(task.id))
            } else {
                // The parent of this row is not on screen, so the task does not join it.
                let root = above
                    .map(|row| &row.view.task)
                    .take_while(|other| other.project_id == task.project_id)
                    .find(|other| other.parent_task_id.is_none());
                (None, root.map_or(Spot::First, |root| Spot::After(root.id)))
            };
            (task.project_id, parent, spot)
        }
    };
    let edit = TaskEdit::Move {
        project_id,
        parent_task_id,
        spot,
    };
    Some(DropTarget { depth, edit })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Client {
    /// The open tasks of a place. A subtask comes just below its parent.
    pub fn task_list(
        &self,
        place: TaskPlace,
        filter: TaskFilter,
        today: Date,
    ) -> Result<TaskList, Error> {
        task_list(self.store().db(), place, filter, today)
    }

    /// One column per status, always in the same order. Every row has the depth 0. The last closed
    /// task comes first.
    pub fn board(&self, project_id: Uuid, filter: TaskFilter) -> Result<Vec<BoardColumn>, Error> {
        let store = self.store();
        let me = actors(store.db())?;
        // ponytail: reads every closed task of the project. Limit them when there are thousands.
        let tasks = in_project(store.db(), project_id, &[])?;
        let (open, mut closed): (Vec<_>, Vec<_>) = rows(store.db(), &me, tasks)?
            .into_iter()
            .partition(|row| !row.view.task.status.is_closed());
        closed.sort_by_key(|row| Reverse(row.view.task.closed_at));
        let mut columns = COLUMNS.map(|status| BoardColumn {
            status,
            rows: Vec::new(),
        });
        for mut row in tree(open).into_iter().chain(closed) {
            row.depth = 0;
            let status = row.view.task.status;
            if let Some(column) = columns.iter_mut().find(|column| column.status == status)
                && fits(&row, filter, &me)
            {
                column.rows.push(row);
            }
        }
        Ok(columns.into())
    }

    /// Creates a task that shows in `place`, and returns its id. Outside a project, it goes to the
    /// Inbox of the personal workspace.
    pub fn add_task(
        &self,
        place: TaskPlace,
        title: String,
        status: Status,
        today: Date,
    ) -> Result<Uuid, Error> {
        let (workspace_id, project_id) = match place {
            TaskPlace::Project(id) => (self.project(id)?.workspace_id, Some(id)),
            TaskPlace::Inbox | TaskPlace::Today | TaskPlace::Upcoming => {
                let is_personal = |workspace: &Workspace| workspace.kind == WorkspaceKind::Personal;
                let personal = self.workspaces()?.into_iter().find(is_personal);
                (personal.ok_or(Error::NotFound)?.id, None)
            }
        };
        let due_date = match place {
            TaskPlace::Today => Some(today),
            TaskPlace::Upcoming => Some(day_after(today)?),
            TaskPlace::Inbox | TaskPlace::Project(_) => None,
        };
        let new = NewTask {
            title,
            project_id,
            parent_task_id: None,
            description_md: None,
            priority: 4,
            start_date: None,
            start_time: None,
            due_date,
            due_time: None,
            status,
            close_reason: None,
            assignee_id: None,
            delegate_id: None,
            label_ids: Vec::new(),
            position: None,
        };
        self.create_task(workspace_id, new)
    }

    /// Closes a task, which can start its follow-ups. The edits in the answer undo all of it.
    pub fn close_task(
        &self,
        id: Uuid,
        status: Status,
        reason: CloseReason,
    ) -> Result<Vec<Undo>, Error> {
        self.write(|write| {
            let task: Task = find(write, EntityKind::Task, id, None)?;
            let mut before = write.follow_ups(id)?;
            let close = TaskEdit::Status {
                status,
                close_reason: Some(reason),
            };
            let fields = write.task_patch(id, task.workspace_id, close)?;
            write.run(task.workspace_id, &Command::UpdateTask { id, fields })?;
            let after = write.follow_ups(id)?;
            before.retain(|old| {
                after
                    .iter()
                    .any(|new| new.id == old.id && new.status != old.status)
            });
            before.insert(0, task);
            let undo = before.into_iter().map(|task| Undo {
                id: task.id,
                edit: TaskEdit::Status {
                    status: task.status,
                    close_reason: task.close_reason,
                },
            });
            Ok(undo.collect())
        })
    }

    /// Sets the due date of all the tasks or of none. A due time keeps its hour in `time_zone`, an
    /// IANA name. Without a date, both go. Each edit in the answer undoes one change, and a repeated
    /// id counts once.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "a binding gives owned values"
    )]
    pub fn schedule_tasks(
        &self,
        ids: Vec<Uuid>,
        date: Option<Date>,
        time_zone: String,
    ) -> Result<Vec<Undo>, Error> {
        let invalid = |error: jiff::Error| Error::refused("invalid", &error.to_string());
        let zone = TimeZone::get(&time_zone).map_err(invalid)?;
        self.write(|write| {
            let mut scheduled = Vec::new();
            let mut seen = HashSet::new();
            for id in ids.into_iter().filter(|id| seen.insert(*id)) {
                let task: Task = find(write, EntityKind::Task, id, None)?;
                let time = match (date, task.due_time) {
                    (Some(date), Some(time)) => {
                        let hour = zone.to_datetime(time).time();
                        let moved = zone.to_timestamp(date.to_datetime(hour));
                        Some(moved.map_err(invalid)?)
                    }
                    _ => None,
                };
                let due = TaskEdit::Due { date, time };
                let fields = write.task_patch(id, task.workspace_id, due)?;
                write.run(task.workspace_id, &Command::UpdateTask { id, fields })?;
                let edit = TaskEdit::Due {
                    date: task.due_date,
                    time: task.due_time,
                };
                scheduled.push(Undo { id, edit });
            }
            Ok(scheduled)
        })
    }
}
