//! The changes that the apps make. Each one shows at once and waits in the queue.

use dorure_domain::{
    CloseReason, Command, CommentPatch, EntityKind, LabelPatch, NewComment, NewLabel, NewLink,
    NewProject, NewTask, Project, ProjectPatch, Recurrence, Reminder, Status, Task, TaskLink,
    TaskPatch, order_key,
};
use jiff::{Timestamp, civil::Date};
use uuid::Uuid;

use super::{Client, Error, query::find, store::Write};

/// A place among the rows under the same parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Spot {
    First,
    Last,
    After(Uuid),
}

/// Each edit has all the fields that only make sense together.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TaskEdit {
    Title(String),
    /// In Markdown.
    Description(String),
    /// From 1 to 4.
    Priority(i16),
    Start {
        date: Option<Date>,
        time: Option<Timestamp>,
    },
    Due {
        date: Option<Date>,
        time: Option<Timestamp>,
    },
    /// It needs a start date or a due date. To take the last date away, end the recurrence first.
    Recurrence(Option<Recurrence>),
    /// All of them, at most 10.
    Reminders(Vec<Reminder>),
    Status {
        status: Status,
        close_reason: Option<CloseReason>,
    },
    /// Without a project and a parent, the task goes to the Inbox. A parent decides the project.
    Move {
        project_id: Option<Uuid>,
        parent_task_id: Option<Uuid>,
        spot: Spot,
    },
    Assignee(Uuid),
    Delegate(Option<Uuid>),
    Labels(Vec<Uuid>),
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ProjectEdit {
    Name(String),
    Color(Option<String>),
    Icon(Option<String>),
    Move { parent_id: Option<Uuid>, spot: Spot },
    Archived(bool),
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LabelEdit {
    Name(String),
    Color(Option<String>),
    Prompt(String),
    /// The projects where the label applies. Empty means all of them.
    Scope(Vec<Uuid>),
}

impl Write<'_> {
    /// The workspace of a row that shows.
    fn workspace_of(&self, kind: EntityKind, id: Uuid) -> Result<Uuid, Error> {
        #[derive(serde::Deserialize)]
        struct Row {
            workspace_id: Uuid,
        }
        let Row { workspace_id } = find(self, kind, id, None)?;
        Ok(workspace_id)
    }

    /// The order key of a spot. `id` is the row that moves, or `None` for a new one.
    fn key(
        &self,
        kind: EntityKind,
        workspace_id: Uuid,
        project: Option<Uuid>,
        parent: Option<Uuid>,
        id: Option<Uuid>,
        spot: Spot,
    ) -> Result<String, Error> {
        let siblings = self.siblings(kind, workspace_id, project, parent, id)?;
        let positions = || siblings.iter().map(|(_, position)| position.as_str());
        let key = match spot {
            Spot::First => order_key(None, positions().next()),
            Spot::Last => order_key(positions().next_back(), None),
            Spot::After(other) => {
                let (_, after) = siblings
                    .iter()
                    .find(|(id, _)| *id == other)
                    .ok_or_else(|| {
                        Error::refused("invalid_reference", "the row to go after is not here")
                    })?;
                order_key(
                    Some(after),
                    positions().find(|position| position > &after.as_str()),
                )
            }
        };
        key.ok_or_else(|| Error::refused("invalid", "there is no place there"))
    }

    fn task_patch(&self, id: Uuid, workspace_id: Uuid, edit: TaskEdit) -> Result<TaskPatch, Error> {
        let mut patch = TaskPatch::default();
        match edit {
            TaskEdit::Title(title) => patch.title = Some(title),
            TaskEdit::Description(description) => patch.description_md = Some(description),
            TaskEdit::Priority(priority) => patch.priority = Some(priority),
            TaskEdit::Start { date, time } => {
                (patch.start_date, patch.start_time) = (Some(date), Some(time));
            }
            TaskEdit::Due { date, time } => {
                (patch.due_date, patch.due_time) = (Some(date), Some(time));
            }
            TaskEdit::Recurrence(recurrence) => patch.recurrence = Some(recurrence),
            TaskEdit::Reminders(reminders) => patch.reminders = Some(reminders),
            TaskEdit::Status {
                status,
                close_reason,
            } => (patch.status, patch.close_reason) = (Some(status), close_reason),
            TaskEdit::Move {
                project_id,
                parent_task_id: parent,
                spot,
            } => {
                let task: Task = find(self, EntityKind::Task, id, None)?;
                // A move that stays leaves the parent out, so that it does not undo the move of
                // another device.
                let stays = parent == task.parent_task_id
                    && (parent.is_some() || project_id == task.project_id);
                if !stays {
                    patch.parent_task_id = Some(parent);
                    patch.project_id = parent.is_none().then_some(project_id);
                }
                let kind = EntityKind::Task;
                patch.position =
                    Some(self.key(kind, workspace_id, project_id, parent, Some(id), spot)?);
            }
            TaskEdit::Assignee(assignee) => patch.assignee_id = Some(assignee),
            TaskEdit::Delegate(delegate) => patch.delegate_id = Some(delegate),
            TaskEdit::Labels(labels) => patch.label_ids = Some(labels),
        }
        Ok(patch)
    }

    fn project_patch(
        &self,
        id: Uuid,
        workspace_id: Uuid,
        edit: ProjectEdit,
    ) -> Result<ProjectPatch, Error> {
        let mut patch = ProjectPatch::default();
        match edit {
            ProjectEdit::Name(name) => patch.name = Some(name),
            ProjectEdit::Color(color) => patch.color = Some(color),
            ProjectEdit::Icon(icon) => patch.icon = Some(icon),
            ProjectEdit::Move { parent_id, spot } => {
                let kind = EntityKind::Project;
                let project: Project = find(self, kind, id, None)?;
                if parent_id != project.parent_id {
                    patch.parent_id = Some(parent_id);
                }
                patch.position =
                    Some(self.key(kind, workspace_id, None, parent_id, Some(id), spot)?);
            }
            ProjectEdit::Archived(archived) => patch.archived = Some(archived),
        }
        Ok(patch)
    }
}

/// Each `edit_*` call applies all its edits or none, and queues one operation per edit, so that the
/// server can refuse one and take the others.
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Client {
    /// Returns the id. Without a position, the project goes last under its parent.
    pub fn create_project(&self, workspace_id: Uuid, mut new: NewProject) -> Result<Uuid, Error> {
        let id = Uuid::now_v7();
        self.write(|write| {
            if new.position.is_none() {
                // The place that shows is the place to keep.
                let kind = EntityKind::Project;
                let last = write.key(kind, workspace_id, None, new.parent_id, None, Spot::Last)?;
                new.position = Some(last);
            }
            write.run(workspace_id, &Command::CreateProject { id, fields: new })
        })?;
        Ok(id)
    }

    pub fn edit_project(&self, id: Uuid, edits: Vec<ProjectEdit>) -> Result<(), Error> {
        self.write(|write| {
            let workspace_id = write.workspace_of(EntityKind::Project, id)?;
            for edit in edits {
                let fields = write.project_patch(id, workspace_id, edit)?;
                write.run(workspace_id, &Command::UpdateProject { id, fields })?;
            }
            Ok(())
        })
    }

    /// Deletes the project, its sub-projects and all their tasks.
    pub fn delete_project(&self, id: Uuid) -> Result<(), Error> {
        self.delete(EntityKind::Project, id, &Command::DeleteProject { id })
    }

    /// Returns the id. A parent decides the project. Without a position, the task goes last.
    pub fn create_task(&self, workspace_id: Uuid, mut new: NewTask) -> Result<Uuid, Error> {
        let id = Uuid::now_v7();
        self.write(|write| {
            let (project, parent) = (new.project_id, new.parent_task_id);
            if new.position.is_none() {
                let kind = EntityKind::Task;
                let last = write.key(kind, workspace_id, project, parent, None, Spot::Last)?;
                new.position = Some(last);
            }
            // The parent can move to another project before the server hears of the subtask.
            new.project_id = project.filter(|_| parent.is_none());
            write.run(workspace_id, &Command::CreateTask { id, fields: new })
        })?;
        Ok(id)
    }

    pub fn edit_task(&self, id: Uuid, edits: Vec<TaskEdit>) -> Result<(), Error> {
        self.write(|write| {
            let workspace_id = write.workspace_of(EntityKind::Task, id)?;
            for edit in edits {
                let fields = write.task_patch(id, workspace_id, edit)?;
                write.run(workspace_id, &Command::UpdateTask { id, fields })?;
            }
            Ok(())
        })
    }

    /// Deletes the task and all its subtasks.
    pub fn delete_task(&self, id: Uuid) -> Result<(), Error> {
        self.delete(EntityKind::Task, id, &Command::DeleteTask { id })
    }

    /// Returns the id.
    pub fn create_label(&self, workspace_id: Uuid, new: NewLabel) -> Result<Uuid, Error> {
        let id = Uuid::now_v7();
        self.write(|write| write.run(workspace_id, &Command::CreateLabel { id, fields: new }))?;
        Ok(id)
    }

    pub fn edit_label(&self, id: Uuid, edits: Vec<LabelEdit>) -> Result<(), Error> {
        self.write(|write| {
            let workspace_id = write.workspace_of(EntityKind::Label, id)?;
            for edit in edits {
                let mut fields = LabelPatch::default();
                match edit {
                    LabelEdit::Name(name) => fields.name = Some(name),
                    LabelEdit::Color(color) => fields.color = Some(color),
                    LabelEdit::Prompt(prompt) => fields.prompt = Some(prompt),
                    LabelEdit::Scope(projects) => fields.scope_project_ids = Some(projects),
                }
                write.run(workspace_id, &Command::UpdateLabel { id, fields })?;
            }
            Ok(())
        })
    }

    pub fn delete_label(&self, id: Uuid) -> Result<(), Error> {
        self.delete(EntityKind::Label, id, &Command::DeleteLabel { id })
    }

    /// `task_id` is the source of the link. Returns the id, which is that of the old link when the
    /// two tasks have it already.
    pub fn create_link(&self, task_id: Uuid, new: NewLink) -> Result<Uuid, Error> {
        self.write(|write| {
            let workspace_id = write.workspace_of(EntityKind::Task, task_id)?;
            if let Some(link) = write.link(task_id, new.target_task_id, new.kind)? {
                return Ok(link);
            }
            let id = Uuid::now_v7();
            let command = Command::CreateLink {
                id,
                task_id,
                fields: new,
            };
            write.run(workspace_id, &command)?;
            Ok(id)
        })
    }

    pub fn delete_link(&self, id: Uuid) -> Result<(), Error> {
        self.write(|write| {
            let link: TaskLink = find(write, EntityKind::Link, id, None)?;
            let command = Command::DeleteLink {
                task_id: link.source_task_id,
                fields: NewLink {
                    kind: link.kind,
                    target_task_id: link.target_task_id,
                },
            };
            write.run(link.workspace_id, &command)
        })
    }

    /// Returns the id. The body is Markdown.
    pub fn create_comment(&self, task_id: Uuid, body_md: String) -> Result<Uuid, Error> {
        let id = Uuid::now_v7();
        self.write(|write| {
            let workspace_id = write.workspace_of(EntityKind::Task, task_id)?;
            let command = Command::CreateComment {
                id,
                task_id,
                fields: NewComment { body_md },
            };
            write.run(workspace_id, &command)
        })?;
        Ok(id)
    }

    /// Only the author can edit a comment.
    pub fn edit_comment(&self, id: Uuid, body_md: String) -> Result<(), Error> {
        self.write(|write| {
            let workspace_id = write.workspace_of(EntityKind::Comment, id)?;
            let fields = CommentPatch { body_md };
            write.run(workspace_id, &Command::UpdateComment { id, fields })
        })
    }

    pub fn delete_comment(&self, id: Uuid) -> Result<(), Error> {
        self.delete(EntityKind::Comment, id, &Command::DeleteComment { id })
    }
}

impl Client {
    fn delete(&self, kind: EntityKind, id: Uuid, command: &Command) -> Result<(), Error> {
        self.write(|write| {
            let workspace_id = write.workspace_of(kind, id)?;
            write.run(workspace_id, command)
        })
    }
}
