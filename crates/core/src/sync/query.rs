//! What the apps read. Nothing here waits for the server.

use std::{collections::HashMap, iter::successors};

use dorure_domain::{
    Bot, Comment, EntityKind, Label, Member, Project, SearchHit, Status, Task, TaskLink, TaskView,
    Workspace, out_of_scope_labels,
};
use jiff::civil::Date;
use rusqlite::{Connection, OptionalExtension, Params, Row, params, params_from_iter};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::{
    Client, Error, Item,
    store::{Write, target, uuid},
};

/// The tasks that match every condition. The default has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskQuery {
    pub workspace_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    /// Only the tasks without a project.
    pub inbox: bool,
    pub parent_task_id: Option<Uuid>,
    /// Any of them. Empty means every status.
    pub statuses: Vec<Status>,
    pub assignee_id: Option<Uuid>,
    pub delegate_id: Option<Uuid>,
    /// Due on this day or later. With a bound on the due date, the earliest comes first.
    pub due_from: Option<Date>,
    /// Due on this day or before.
    pub due_by: Option<Date>,
}

/// A change that the server refused. It no longer shows, and it is kept until it is dismissed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Rejected {
    pub id: Uuid,
    pub workspace_id: Uuid,
    /// The row that it was about. It can be gone.
    pub item: Item,
    /// Stable, for programs.
    pub code: String,
    /// For people. It can change.
    pub message: String,
    /// The JSON of the `Command`, with all the text that the user wrote.
    pub command: String,
}

/// Reads rows with the JSON of a domain type in their only column.
pub(super) fn list<T: DeserializeOwned>(
    db: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>, Error> {
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut list = Vec::new();
    while let Some(row) = rows.next()? {
        list.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
    }
    Ok(list)
}

/// The rows of one kind in a workspace.
fn of_workspace<T: DeserializeOwned>(
    db: &Connection,
    kind: EntityKind,
    workspace_id: Uuid,
    order: &str,
) -> Result<Vec<T>, Error> {
    let sql = format!(
        "SELECT view FROM entities WHERE kind = ?1 AND workspace_id = ?2 AND view IS NOT NULL
         ORDER BY {order}"
    );
    list(db, &sql, [kind.as_str(), &workspace_id.to_string()])
}

pub(super) fn projects(db: &Connection, workspace_id: Uuid) -> Result<Vec<Project>, Error> {
    let order = "parent_id, view ->> 'position', id";
    of_workspace(db, EntityKind::Project, workspace_id, order)
}

/// A row that shows, in this workspace or in any.
pub(super) fn find<T: DeserializeOwned>(
    db: &Connection,
    kind: EntityKind,
    id: Uuid,
    workspace_id: Option<Uuid>,
) -> Result<T, Error> {
    let view: Option<String> = db
        .prepare_cached(
            "SELECT view FROM entities WHERE kind = ?1 AND id = ?2 AND view IS NOT NULL
                AND (?3 IS NULL OR workspace_id = ?3)",
        )?
        .query_row(
            params![
                kind.as_str(),
                id.to_string(),
                workspace_id.map(|id| id.to_string())
            ],
            |row| row.get(0),
        )
        .optional()?;
    Ok(serde_json::from_str(&view.ok_or(Error::NotFound)?)?)
}

pub(super) fn me(db: &Connection, workspace_id: Uuid) -> Result<Option<Uuid>, Error> {
    let actor: Option<String> = db
        .prepare_cached("SELECT actor_id FROM actors WHERE workspace_id = ?1")?
        .query_row([workspace_id.to_string()], |row| row.get(0))
        .optional()?;
    actor.as_deref().map(uuid).transpose()
}

fn views(db: &Connection, tasks: Vec<Task>) -> Result<Vec<TaskView>, Error> {
    let projects: Vec<(Uuid, Option<Uuid>)> = list(
        db,
        "SELECT json_array(id, parent_id) FROM entities
         WHERE kind = 'project' AND view IS NOT NULL",
        [],
    )?;
    let parents: HashMap<_, _> = projects.into_iter().collect();
    let labels: Vec<(Uuid, Vec<Uuid>)> = list(
        db,
        "SELECT json_array(id, view -> 'scope_project_ids') FROM entities
         WHERE kind = 'label' AND view IS NOT NULL ORDER BY lower(view ->> 'name')",
        [],
    )?;
    let ranks: HashMap<Uuid, usize> = labels
        .iter()
        .enumerate()
        .map(|(rank, (id, _))| (*id, rank))
        .collect();
    let scopes: HashMap<_, _> = labels.into_iter().collect();
    let view = |mut task: Task| {
        // Like the server: by name, and without the deleted ones.
        task.label_ids.retain(|id| ranks.contains_key(id));
        task.label_ids.sort_by_key(|id| ranks[id]);
        task.label_ids.dedup();
        let path: Vec<Uuid> =
            successors(task.project_id, |id| parents.get(id).copied().flatten()).collect();
        TaskView {
            out_of_scope_label_ids: out_of_scope_labels(&task.label_ids, &scopes, &path),
            task,
        }
    };
    Ok(tasks.into_iter().map(view).collect())
}

pub(super) fn tasks(db: &Connection, query: &TaskQuery) -> Result<Vec<TaskView>, Error> {
    let mut sql = "SELECT view FROM entities WHERE kind = 'task' AND view IS NOT NULL".to_owned();
    let mut values = Vec::new();
    for (condition, value) in [
        (" AND workspace_id = ?", query.workspace_id),
        (" AND project_id = ?", query.project_id),
        (" AND parent_id = ?", query.parent_task_id),
        (" AND view ->> 'assignee_id' = ?", query.assignee_id),
        (" AND view ->> 'delegate_id' = ?", query.delegate_id),
    ] {
        if let Some(value) = value {
            sql += condition;
            values.push(value.to_string());
        }
    }
    if query.inbox {
        sql += " AND project_id IS NULL";
    }
    let mut order = "";
    for (condition, date) in [
        (" AND due_date >= ?", query.due_from),
        (" AND due_date <= ?", query.due_by),
    ] {
        if let Some(date) = date {
            sql += condition;
            values.push(date.to_string());
            order = "due_date, ";
        }
    }
    if !query.statuses.is_empty() {
        let marks = vec!["?"; query.statuses.len()].join(", ");
        sql += &[" AND status IN (", &marks, ")"].concat();
        values.extend(query.statuses.iter().map(|status| status.as_str().into()));
    }
    sql += &[
        " ORDER BY ",
        order,
        "project_id, parent_id, view ->> 'position', id",
    ]
    .concat();
    let tasks = list(db, &sql, params_from_iter(values))?;
    views(db, tasks)
}

/// The full-text query for what a person typed: each word is the start of a word in the text.
/// Quotes take the meaning away from every other character. A word of signs alone matches nothing,
/// so it is left out. `routes/search.rs` in the server has the same rules.
fn full_text(text: &str) -> String {
    let words = text
        .split(|c: char| c.is_whitespace() || c == '\0')
        .filter(|word| word.contains(char::is_alphanumeric))
        .map(|word| format!("\"{}\"*", word.replace('"', "\"\"")));
    words.collect::<Vec<_>>().join(" ")
}

fn rejected(row: &Row) -> Result<Rejected, Error> {
    let command: String = row.get(4)?;
    Ok(Rejected {
        id: uuid(&row.get::<_, String>(0)?)?,
        workspace_id: uuid(&row.get::<_, String>(1)?)?,
        item: target(&serde_json::from_str(&command)?),
        code: row.get(2)?,
        message: row.get(3)?,
        command,
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Client {
    pub fn workspaces(&self) -> Result<Vec<Workspace>, Error> {
        list(
            self.store().db(),
            "SELECT view FROM entities WHERE kind = 'workspace' AND view IS NOT NULL ORDER BY id",
            [],
        )
    }

    /// Who the user is in a workspace: an id of `members`.
    pub fn me(&self, workspace_id: Uuid) -> Result<Option<Uuid>, Error> {
        me(self.store().db(), workspace_id)
    }

    /// The people of a workspace, also the removed ones.
    pub fn members(&self, workspace_id: Uuid) -> Result<Vec<Member>, Error> {
        of_workspace(self.store().db(), EntityKind::Member, workspace_id, "id")
    }

    /// The bots of a workspace, also the deleted ones.
    pub fn bots(&self, workspace_id: Uuid) -> Result<Vec<Bot>, Error> {
        of_workspace(self.store().db(), EntityKind::Bot, workspace_id, "id")
    }

    /// Archived ones included. Siblings are in order.
    pub fn projects(&self, workspace_id: Uuid) -> Result<Vec<Project>, Error> {
        projects(self.store().db(), workspace_id)
    }

    /// By name.
    pub fn labels(&self, workspace_id: Uuid) -> Result<Vec<Label>, Error> {
        let order = "lower(view ->> 'name')";
        of_workspace(self.store().db(), EntityKind::Label, workspace_id, order)
    }

    pub fn project(&self, id: Uuid) -> Result<Project, Error> {
        find(self.store().db(), EntityKind::Project, id, None)
    }

    pub fn task(&self, id: Uuid) -> Result<TaskView, Error> {
        let store = self.store();
        let task = find(store.db(), EntityKind::Task, id, None)?;
        let view = views(store.db(), vec![task])?.pop();
        view.ok_or(Error::NotFound)
    }

    /// Siblings are in order.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "a binding gives owned values"
    )]
    pub fn tasks(&self, query: TaskQuery) -> Result<Vec<TaskView>, Error> {
        tasks(self.store().db(), &query)
    }

    /// The links from and to a task, oldest first.
    pub fn links(&self, task_id: Uuid) -> Result<Vec<TaskLink>, Error> {
        list(
            self.store().db(),
            "SELECT view FROM entities
             WHERE kind = 'link' AND (task_id = ?1 OR target_id = ?1) ORDER BY id",
            [task_id.to_string()],
        )
    }

    /// The comments of a task, oldest first.
    pub fn comments(&self, task_id: Uuid) -> Result<Vec<Comment>, Error> {
        list(
            self.store().db(),
            "SELECT view FROM entities WHERE kind = 'comment' AND task_id = ?1 ORDER BY id",
            [task_id.to_string()],
        )
    }

    /// The tasks and comments with every word of `text`, best first. The end of a word can be
    /// missing, and accents and case do not matter.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "a binding gives owned values"
    )]
    pub fn search(&self, text: String, limit: u32) -> Result<Vec<SearchHit>, Error> {
        let query = full_text(&text);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let store = self.store();
        let db = store.db();
        // A word in a title counts more than one in a long text.
        let mut statement = db.prepare_cached(
            "SELECT e.kind, e.view FROM search JOIN entities e ON e.rowid = search.rowid
             WHERE search MATCH ?1 ORDER BY bm25(search, 10.0, 1.0), e.rowid LIMIT ?2",
        )?;
        let mut rows = statement.query(params![query, limit])?;
        let (mut tasks, mut comments) = (Vec::new(), Vec::new());
        while let Some(row) = rows.next()? {
            let view: String = row.get(1)?;
            let comment = match row.get_ref(0)?.as_str() {
                Ok("comment") => Some(serde_json::from_str::<Comment>(&view)?),
                _ => None,
            };
            tasks.push(match &comment {
                Some(comment) => match find(db, EntityKind::Task, comment.task_id, None) {
                    Err(Error::NotFound) => continue,
                    task => task?,
                },
                None => serde_json::from_str(&view)?,
            });
            comments.push(comment);
        }
        let hits = views(db, tasks)?.into_iter().zip(comments);
        Ok(hits
            .map(|(task, comment)| SearchHit { task, comment })
            .collect())
    }

    /// How many changes the server has not settled.
    pub fn pending_count(&self) -> Result<u32, Error> {
        let sql = "SELECT count(*) FROM operations WHERE state = 'pending'";
        Ok(self.store().db().query_row(sql, [], |row| row.get(0))?)
    }

    /// Oldest first.
    pub fn rejections(&self) -> Result<Vec<Rejected>, Error> {
        let store = self.store();
        let mut statement = store.db().prepare_cached(
            "SELECT id, workspace_id, code, message, command FROM operations
             WHERE state = 'rejected' ORDER BY seq",
        )?;
        let mut rows = statement.query([])?;
        let mut rejections = Vec::new();
        while let Some(row) = rows.next()? {
            rejections.push(rejected(row)?);
        }
        Ok(rejections)
    }

    /// Forgets a rejection, with its text.
    pub fn dismiss_rejection(&self, id: Uuid) -> Result<(), Error> {
        self.write(|write: &mut Write| {
            let dismissed = write.execute(
                "DELETE FROM operations WHERE state = 'rejected' AND id = ?1",
                [id.to_string()],
            )?;
            write.rejected = dismissed > 0;
            write.rejected.then_some(()).ok_or(Error::NotFound)
        })
    }
}
