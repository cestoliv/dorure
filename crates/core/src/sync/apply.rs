//! What a command does to the rows that show. The rules are those of the write routes of the
//! server, so that a refusal comes at once and not after a sync.

use dorure_domain::{
    Bot, Command, Comment, CommentPatch, EntityKind, Label, LabelPatch, LinkKind, Member,
    NewComment, NewLabel, NewLink, NewProject, NewTask, Operation, Project, ProjectPatch, Status,
    Task, TaskLink, TaskPatch, check_close, check_schedule, check_transition, follow_up_starts,
    place,
};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Params};
use uuid::Uuid;

use super::{
    Error, Item,
    query::{find, list, me},
    store::{Write, item, uuid},
};

/// Who changes what, and when.
struct Scope {
    workspace_id: Uuid,
    actor_id: Uuid,
    now: Timestamp,
    /// The queue on top of new rows, which can lack a label that was there when the user chose it.
    replay: bool,
}

fn invalid(message: &str) -> Error {
    Error::refused("invalid", message)
}

fn unknown(message: &str) -> Error {
    Error::refused("invalid_reference", message)
}

fn check_text(text: &str, message: &str) -> Result<(), Error> {
    if text.trim().is_empty() {
        return Err(invalid(message));
    }
    Ok(())
}

fn other_task(task: &Task) -> Option<Uuid> {
    task.close_reason.as_ref()?.other_task_id
}

impl Write<'_> {
    /// Shows what an operation does. After an error, the caller rolls back what it did until then.
    pub fn apply(&mut self, operation: Operation, replay: bool) -> Result<(), Error> {
        let workspace_id = operation.workspace_id;
        let scope = Scope {
            workspace_id,
            actor_id: me(self, workspace_id)?.ok_or(Error::NotFound)?,
            now: operation.time.moment(),
            replay,
        };
        match operation.command {
            Command::CreateProject { id, fields } => self.create_project(&scope, id, fields),
            Command::UpdateProject { id, fields } => self.update_project(&scope, id, fields),
            Command::DeleteProject { id } => self.delete_project(&scope, id),
            Command::CreateTask { id, fields } => self.create_task(&scope, id, fields),
            Command::UpdateTask { id, fields } => self.update_task(&scope, id, fields),
            Command::DeleteTask { id } => {
                self.exists(&scope, EntityKind::Task, id)?;
                let tree = self.tree(EntityKind::Task, id)?;
                self.hide_tasks(tree)
            }
            Command::CreateLabel { id, fields } => self.create_label(&scope, id, fields),
            Command::UpdateLabel { id, fields } => self.update_label(&scope, id, fields),
            Command::DeleteLabel { id } => {
                self.exists(&scope, EntityKind::Label, id)?;
                self.hide(EntityKind::Label, id)
            }
            Command::CreateLink {
                id,
                task_id,
                fields,
            } => self.create_link(&scope, id, task_id, &fields),
            Command::DeleteLink { task_id, fields } => self.delete_link(&scope, task_id, &fields),
            Command::CreateComment {
                id,
                task_id,
                fields,
            } => self.create_comment(&scope, id, task_id, fields),
            Command::UpdateComment { id, fields } => self.update_comment(&scope, id, fields),
            Command::DeleteComment { id } => {
                self.exists(&scope, EntityKind::Comment, id)?;
                self.hide(EntityKind::Comment, id)
            }
        }
    }

    fn exists(&self, scope: &Scope, kind: EntityKind, id: Uuid) -> Result<(), Error> {
        let _: serde::de::IgnoredAny = find(self, kind, id, Some(scope.workspace_id))?;
        Ok(())
    }

    /// The server can hold a new row already, when its answer was lost.
    fn check_new(&self, scope: &Scope, kind: EntityKind, id: Uuid) -> Result<(), Error> {
        match self.exists(scope, kind, id) {
            Err(Error::NotFound) => Ok(()),
            Ok(()) => Err(Error::refused("conflict", "it exists already")),
            error => error,
        }
    }

    /// Checks a row that a field names.
    fn check_reference(
        &self,
        scope: &Scope,
        kind: EntityKind,
        id: Uuid,
        message: &str,
    ) -> Result<(), Error> {
        match self.exists(scope, kind, id) {
            Err(Error::NotFound) => Err(unknown(message)),
            found => found,
        }
    }

    fn ids(&self, sql: &str, params: impl Params) -> Result<Vec<Uuid>, Error> {
        let mut statement = self.prepare_cached(sql)?;
        let mut rows = statement.query(params)?;
        let mut ids = Vec::new();
        while let Some(row) = rows.next()? {
            ids.push(uuid(&row.get::<_, String>(0)?)?);
        }
        Ok(ids)
    }

    /// A project or a task, and everything below it.
    fn tree(&self, kind: EntityKind, id: Uuid) -> Result<Vec<Uuid>, Error> {
        self.ids(
            "WITH RECURSIVE tree (id) AS (
                SELECT ?2
                UNION
                SELECT e.id FROM entities e JOIN tree ON e.parent_id = tree.id WHERE e.kind = ?1
             ) SELECT id FROM tree",
            [kind.as_str(), &id.to_string()],
        )
    }

    /// The other rows under a parent and their positions, in order. A parent task has all its
    /// subtasks in one project.
    pub fn siblings(
        &self,
        kind: EntityKind,
        workspace_id: Uuid,
        project: Option<Uuid>,
        parent: Option<Uuid>,
        except: Option<Uuid>,
    ) -> Result<Vec<(Uuid, String)>, Error> {
        let (place, parent) = match parent {
            Some(parent) => ("parent_id = ?3", Some(parent)),
            None => ("parent_id IS NULL AND project_id IS ?3", project),
        };
        let sql = format!(
            "SELECT json_array(id, view ->> 'position') FROM entities
             WHERE kind = ?1 AND workspace_id = ?2 AND {place} AND view IS NOT NULL
                AND id IS NOT ?4
             ORDER BY view ->> 'position', id"
        );
        let text = |id: Option<Uuid>| id.map(|id| id.to_string());
        let params = (
            kind.as_str(),
            workspace_id.to_string(),
            text(parent),
            text(except),
        );
        list(self, &sql, params)
    }

    fn position(
        &self,
        scope: &Scope,
        kind: EntityKind,
        (project, parent): (Option<Uuid>, Option<Uuid>),
        id: Uuid,
        wanted: Option<String>,
    ) -> Result<String, Error> {
        let siblings = self.siblings(kind, scope.workspace_id, project, parent, Some(id))?;
        let positions: Vec<String> = siblings.into_iter().map(|(_, position)| position).collect();
        place(&positions, wanted)
            .filter(|position| position.len() <= 255)
            .ok_or_else(|| invalid("the position is not an order key"))
    }

    fn check_parent_project(
        &self,
        scope: &Scope,
        child: Option<Uuid>,
        parent: Uuid,
    ) -> Result<(), Error> {
        let kind = EntityKind::Project;
        self.check_reference(scope, kind, parent, "the parent project does not exist")?;
        if let Some(child) = child
            && self.tree(kind, child)?.contains(&parent)
        {
            return Err(Error::refused(
                "cycle",
                "a project cannot move into itself or its sub-projects",
            ));
        }
        Ok(())
    }

    fn create_project(&mut self, scope: &Scope, id: Uuid, new: NewProject) -> Result<(), Error> {
        self.check_new(scope, EntityKind::Project, id)?;
        check_text(&new.name, "a project needs a name")?;
        if let Some(parent) = new.parent_id {
            self.check_parent_project(scope, None, parent)?;
        }
        let place = (None, new.parent_id);
        let project = Project {
            id,
            workspace_id: scope.workspace_id,
            parent_id: new.parent_id,
            name: new.name,
            color: new.color,
            icon: new.icon,
            position: self.position(scope, EntityKind::Project, place, id, new.position)?,
            archived_at: None,
            created_at: scope.now,
            updated_at: scope.now,
        };
        self.show(EntityKind::Project, scope.workspace_id, id, &project)
    }

    fn update_project(
        &mut self,
        scope: &Scope,
        id: Uuid,
        patch: ProjectPatch,
    ) -> Result<(), Error> {
        let before: Project = find(self, EntityKind::Project, id, Some(scope.workspace_id))?;
        let mut project = before.clone();
        if let Some(name) = patch.name {
            check_text(&name, "a project needs a name")?;
            project.name = name;
        }
        if let Some(color) = patch.color {
            project.color = color;
        }
        if let Some(icon) = patch.icon {
            project.icon = icon;
        }
        if let Some(archived) = patch.archived {
            project.archived_at = archived.then(|| before.archived_at.unwrap_or(scope.now));
        }
        if let Some(parent) = patch.parent_id {
            project.parent_id = parent;
        }
        let moves = project.parent_id != before.parent_id;
        if let Some(parent) = project.parent_id.filter(|_| moves) {
            self.check_parent_project(scope, Some(id), parent)?;
        }
        if moves || patch.position.is_some() {
            let place = (None, project.parent_id);
            project.position =
                self.position(scope, EntityKind::Project, place, id, patch.position)?;
        }
        if project == before {
            return Ok(());
        }
        project.updated_at = scope.now;
        self.show(EntityKind::Project, scope.workspace_id, id, &project)
    }

    fn delete_project(&mut self, scope: &Scope, id: Uuid) -> Result<(), Error> {
        self.exists(scope, EntityKind::Project, id)?;
        for project in self.tree(EntityKind::Project, id)? {
            let tasks = self.ids(
                "SELECT id FROM entities WHERE kind = 'task' AND project_id = ?1",
                [project.to_string()],
            )?;
            self.hide_tasks(tasks)?;
            self.hide(EntityKind::Project, project)?;
        }
        Ok(())
    }

    /// Hides the tasks with their links and comments.
    fn hide_tasks(&mut self, tasks: Vec<Uuid>) -> Result<(), Error> {
        for task in tasks {
            let mut items = vec![Item {
                kind: EntityKind::Task,
                id: task,
            }];
            {
                let mut statement = self.prepare_cached(
                    "SELECT kind, id FROM entities WHERE task_id = ?1 OR target_id = ?1",
                )?;
                let mut rows = statement.query([task.to_string()])?;
                while let Some(row) = rows.next()? {
                    items.push(item(row)?);
                }
            }
            for Item { kind, id } in items {
                self.hide(kind, id)?;
            }
        }
        Ok(())
    }

    /// Checks where a task goes and returns its project, or `None` for the Inbox. `project` is
    /// `None` when the command does not name one.
    #[expect(
        clippy::option_option,
        reason = "a patch tells the Inbox from no change"
    )]
    fn home(
        &self,
        scope: &Scope,
        project: Option<Option<Uuid>>,
        parent: Option<Uuid>,
    ) -> Result<Option<Uuid>, Error> {
        if let Some(parent) = parent {
            let parent: Task = self.other(scope, parent)?;
            if project.is_some_and(|project| project != parent.project_id) {
                return Err(invalid("a subtask has the project of its parent"));
            }
            return Ok(parent.project_id);
        }
        let project = project.flatten();
        if let Some(project) = project {
            let kind = EntityKind::Project;
            self.check_reference(scope, kind, project, "the project does not exist")?;
        }
        Ok(project)
    }

    /// A task that a field names.
    fn other(&self, scope: &Scope, id: Uuid) -> Result<Task, Error> {
        match find(self, EntityKind::Task, id, Some(scope.workspace_id)) {
            Err(Error::NotFound) => Err(unknown("a task in the request does not exist")),
            task => task,
        }
    }

    /// The labels to store. A deleted label can stay, but not be added.
    fn known_labels(
        &self,
        scope: &Scope,
        wanted: Vec<Uuid>,
        current: &[Uuid],
    ) -> Result<Vec<Uuid>, Error> {
        let mut known = Vec::new();
        for id in wanted {
            match self.exists(scope, EntityKind::Label, id) {
                Err(Error::NotFound) if current.contains(&id) => known.push(id),
                Err(Error::NotFound) if scope.replay => {}
                Err(Error::NotFound) => return Err(unknown("a label does not exist")),
                found => {
                    found?;
                    known.push(id);
                }
            }
        }
        Ok(known)
    }

    /// Checks what the fields of a task say, whatever it was before. `before` is `None` for a new
    /// task.
    fn check_task(&self, scope: &Scope, before: Option<&Task>, task: &Task) -> Result<(), Error> {
        check_transition(
            before.map_or(Status::Draft, |task| task.status),
            task.status,
        )?;
        check_close(task.status, task.close_reason.as_ref())?;
        check_text(&task.title, "a task needs a title")?;
        if !(1..=4).contains(&task.priority) {
            return Err(invalid("a priority goes from 1 to 4"));
        }
        if task.start_time.is_some() && task.start_date.is_none()
            || task.due_time.is_some() && task.due_date.is_none()
        {
            return Err(invalid("a time needs a date"));
        }
        let recurrence = task.recurrence.as_ref();
        check_schedule(task.start_date, task.due_date, recurrence, &task.reminders)?;
        // A task can stay with a removed member.
        if before.is_none_or(|before| before.assignee_id != task.assignee_id) {
            let workspace = Some(scope.workspace_id);
            match find::<Member>(self, EntityKind::Member, task.assignee_id, workspace) {
                Ok(member) if member.deactivated_at.is_none() => {}
                Ok(_) | Err(Error::NotFound) => {
                    return Err(unknown("the assignee is not a member of the workspace"));
                }
                Err(error) => return Err(error),
            }
        }
        // A closed task can stay with a deleted bot.
        if let Some(bot) = task.delegate_id
            && before.and_then(|before| before.delegate_id) != Some(bot)
        {
            match find::<Bot>(self, EntityKind::Bot, bot, Some(scope.workspace_id)) {
                Ok(bot) if bot.deactivated_at.is_none() => {}
                Ok(_) | Err(Error::NotFound) => {
                    return Err(unknown("the delegate is not a bot of the workspace"));
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(other) = other_task(task)
            && before.and_then(other_task) != Some(other)
        {
            if other == task.id {
                return Err(invalid("a task cannot be the other task of its own reason"));
            }
            self.other(scope, other)?;
        }
        Ok(())
    }

    fn create_task(&mut self, scope: &Scope, id: Uuid, mut new: NewTask) -> Result<(), Error> {
        new.settle();
        self.check_new(scope, EntityKind::Task, id)?;
        let parent = new.parent_task_id;
        let project = self.home(scope, new.project_id.map(Some), parent)?;
        let closed = new.close_reason.is_some();
        let task = Task {
            id,
            workspace_id: scope.workspace_id,
            project_id: project,
            parent_task_id: parent,
            title: new.title,
            description_md: new.description_md.unwrap_or_default(),
            priority: new.priority,
            start_date: new.start_date,
            start_time: new.start_time,
            due_date: new.due_date,
            due_time: new.due_time,
            recurrence: new.recurrence,
            series_id: None,
            reminders: new.reminders.unwrap_or_default(),
            status: new.status,
            close_reason: new.close_reason,
            closed_at: closed.then_some(scope.now),
            closed_by: closed.then_some(scope.actor_id),
            assignee_id: new.assignee_id.unwrap_or(scope.actor_id),
            delegate_id: new.delegate_id,
            label_ids: self.known_labels(scope, new.label_ids, &[])?,
            position: self.position(
                scope,
                EntityKind::Task,
                (project, parent),
                id,
                new.position,
            )?,
            created_by: scope.actor_id,
            created_at: scope.now,
            updated_at: scope.now,
        };
        self.check_task(scope, None, &task)?;
        self.show(EntityKind::Task, scope.workspace_id, id, &task)
    }

    /// Where a patch puts a task: its project and its parent. Another project, or the Inbox,
    /// without a parent detaches the task.
    fn destination(
        &self,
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
        let project = self.home(scope, project, parent)?;
        if let Some(parent) = parent
            && self.tree(EntityKind::Task, task.id)?.contains(&parent)
        {
            return Err(Error::refused(
                "cycle",
                "a task cannot move into itself or its subtasks",
            ));
        }
        Ok((project, parent))
    }

    fn update_task(&mut self, scope: &Scope, id: Uuid, mut patch: TaskPatch) -> Result<(), Error> {
        let before: Task = find(self, EntityKind::Task, id, Some(scope.workspace_id))?;
        let mut task = before.clone();
        if let Some(labels) = patch.label_ids.take() {
            task.label_ids = self.known_labels(scope, labels, &before.label_ids)?;
        }
        if patch.project_id.is_some() || patch.parent_task_id.is_some() {
            (task.project_id, task.parent_task_id) = self.destination(scope, &before, &patch)?;
        }
        let place = (task.project_id, task.parent_task_id);
        let position = patch.position.take();
        if position.is_some() || place != (before.project_id, before.parent_task_id) {
            task.position = self.position(scope, EntityKind::Task, place, id, position)?;
        }
        task.apply(patch);
        self.check_task(scope, Some(&before), &task)?;
        if task == before {
            return Ok(());
        }
        // A correction of the reason keeps who closed the task and when.
        let closed = task.status.is_closed();
        task.closed_at = closed.then(|| before.closed_at.unwrap_or(scope.now));
        task.closed_by = closed.then(|| before.closed_by.unwrap_or(scope.actor_id));
        task.updated_at = scope.now;
        self.show(EntityKind::Task, scope.workspace_id, id, &task)?;

        if task.project_id != before.project_id {
            self.move_subtasks(scope, &task)?;
        }
        // The server makes the next occurrence of a task that repeats, with its own id.
        if closed && !before.status.is_closed() {
            self.start_follow_ups(scope, id)?;
        }
        // The reason owns its link. The server makes the new one, with its own id.
        if let Some(other) = other_task(&before)
            && other_task(&task) != Some(other)
            && let Some(link) = self.link(id, other, LinkKind::SupersededBy)?
        {
            self.hide(EntityKind::Link, link)?;
        }
        Ok(())
    }

    /// The subtasks follow a task to another project.
    fn move_subtasks(&mut self, scope: &Scope, task: &Task) -> Result<(), Error> {
        for id in self.tree(EntityKind::Task, task.id)? {
            let mut subtask: Task = find(self, EntityKind::Task, id, None)?;
            if subtask.project_id != task.project_id {
                subtask.project_id = task.project_id;
                subtask.updated_at = scope.now;
                self.show(EntityKind::Task, scope.workspace_id, id, &subtask)?;
            }
        }
        Ok(())
    }

    /// Call it only when `task` has just closed.
    fn start_follow_ups(&mut self, scope: &Scope, task: Uuid) -> Result<(), Error> {
        let follow_ups: Vec<Task> = list(
            self,
            "SELECT t.view FROM entities l
             JOIN entities t ON t.kind = 'task' AND t.id = l.target_id
             WHERE l.kind = 'link' AND l.task_id = ?1
                AND l.view ->> 'kind' = 'next_to_start' AND t.view IS NOT NULL",
            [task.to_string()],
        )?;
        for mut follow_up in follow_ups {
            let id = follow_up.id;
            let predecessors: Vec<Status> = list(
                self,
                "SELECT t.view -> 'status' FROM entities l
                 JOIN entities t ON t.kind = 'task' AND t.id = l.task_id
                 WHERE l.kind = 'link' AND l.target_id = ?1
                    AND l.view ->> 'kind' = 'next_to_start' AND t.view IS NOT NULL",
                [id.to_string()],
            )?;
            if follow_up_starts(follow_up.status, &predecessors) {
                follow_up.status = Status::Todo;
                follow_up.updated_at = scope.now;
                self.show(EntityKind::Task, scope.workspace_id, id, &follow_up)?;
            }
        }
        Ok(())
    }

    /// Checks the name and the scope of a label. A deleted project can stay in the scope, but not
    /// be added.
    fn check_label(&self, scope: &Scope, label: &Label, current: &[Uuid]) -> Result<(), Error> {
        check_text(&label.name, "a label needs a name")?;
        if label.name.chars().count() > 255 {
            return Err(invalid("the name of a label has at most 255 characters"));
        }
        let names: Vec<(Uuid, String)> = list(
            self,
            "SELECT json_array(id, view ->> 'name') FROM entities
             WHERE kind = 'label' AND workspace_id = ?1 AND view IS NOT NULL",
            [scope.workspace_id.to_string()],
        )?;
        let name = label.name.to_lowercase();
        if names
            .iter()
            .any(|(id, other)| *id != label.id && other.to_lowercase() == name)
        {
            return Err(Error::refused("conflict", "a label has this name already"));
        }
        for project in &label.scope_project_ids {
            if !current.contains(project) {
                let message = "a project of the scope does not exist";
                self.check_reference(scope, EntityKind::Project, *project, message)?;
            }
        }
        Ok(())
    }

    fn create_label(&mut self, scope: &Scope, id: Uuid, new: NewLabel) -> Result<(), Error> {
        self.check_new(scope, EntityKind::Label, id)?;
        let label = Label {
            id,
            workspace_id: scope.workspace_id,
            name: new.name,
            color: new.color,
            prompt: new.prompt,
            scope_project_ids: new.scope_project_ids,
            created_at: scope.now,
            updated_at: scope.now,
        };
        self.check_label(scope, &label, &[])?;
        self.show(EntityKind::Label, scope.workspace_id, id, &label)
    }

    fn update_label(&mut self, scope: &Scope, id: Uuid, patch: LabelPatch) -> Result<(), Error> {
        let before: Label = find(self, EntityKind::Label, id, Some(scope.workspace_id))?;
        let mut label = before.clone();
        if let Some(name) = patch.name {
            label.name = name;
        }
        if let Some(color) = patch.color {
            label.color = color;
        }
        if let Some(prompt) = patch.prompt {
            label.prompt = prompt;
        }
        if let Some(projects) = patch.scope_project_ids {
            label.scope_project_ids = projects;
        }
        if label == before {
            return Ok(());
        }
        self.check_label(scope, &label, &before.scope_project_ids)?;
        label.updated_at = scope.now;
        self.show(EntityKind::Label, scope.workspace_id, id, &label)
    }

    /// The id of the link that joins two tasks.
    pub fn link(&self, source: Uuid, target: Uuid, kind: LinkKind) -> Result<Option<Uuid>, Error> {
        let id: Option<String> = self
            .prepare_cached(
                "SELECT id FROM entities
                 WHERE kind = 'link' AND task_id = ?1 AND target_id = ?2 AND view ->> 'kind' = ?3",
            )?
            .query_row(
                [&source.to_string(), &target.to_string(), kind.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        id.as_deref().map(uuid).transpose()
    }

    fn create_link(
        &mut self,
        scope: &Scope,
        id: Uuid,
        source: Uuid,
        new: &NewLink,
    ) -> Result<(), Error> {
        let target = new.target_task_id;
        self.exists(scope, EntityKind::Task, source)?;
        self.other(scope, target)?;
        if new.kind == LinkKind::NextToStart {
            let follow_ups = self.ids(
                "WITH RECURSIVE follow_ups (id) AS (
                    SELECT ?1
                    UNION
                    SELECT l.target_id FROM entities l JOIN follow_ups f ON l.task_id = f.id
                    WHERE l.kind = 'link' AND l.view ->> 'kind' = 'next_to_start'
                 ) SELECT id FROM follow_ups",
                [target.to_string()],
            )?;
            if follow_ups.contains(&source) {
                return Err(Error::refused(
                    "cycle",
                    "a task cannot wait for itself or its own follow-ups",
                ));
            }
        }
        if source == target {
            return Err(invalid("a link joins two tasks"));
        }
        // The server can have the same link under another id.
        if self.link(source, target, new.kind)?.is_some() {
            return Ok(());
        }
        let link = TaskLink {
            id,
            workspace_id: scope.workspace_id,
            source_task_id: source,
            target_task_id: target,
            kind: new.kind,
            created_at: scope.now,
        };
        self.show(EntityKind::Link, scope.workspace_id, id, &link)
    }

    fn delete_link(&mut self, scope: &Scope, source: Uuid, link: &NewLink) -> Result<(), Error> {
        let target = link.target_task_id;
        let id = self.link(source, target, link.kind)?;
        let id = id.ok_or(Error::NotFound)?;
        let task: Task = find(self, EntityKind::Task, source, Some(scope.workspace_id))?;
        if link.kind == LinkKind::SupersededBy && other_task(&task) == Some(target) {
            return Err(Error::refused(
                "link_in_use",
                "the close reason of the task names this link, so change the reason instead",
            ));
        }
        self.hide(EntityKind::Link, id)
    }

    fn create_comment(
        &mut self,
        scope: &Scope,
        id: Uuid,
        task_id: Uuid,
        new: NewComment,
    ) -> Result<(), Error> {
        self.check_new(scope, EntityKind::Comment, id)?;
        self.exists(scope, EntityKind::Task, task_id)?;
        check_text(&new.body_md, "a comment needs a text")?;
        let comment = Comment {
            id,
            workspace_id: scope.workspace_id,
            task_id,
            author_id: scope.actor_id,
            body_md: new.body_md,
            created_at: scope.now,
            edited_at: None,
        };
        self.show(EntityKind::Comment, scope.workspace_id, id, &comment)
    }

    fn update_comment(
        &mut self,
        scope: &Scope,
        id: Uuid,
        patch: CommentPatch,
    ) -> Result<(), Error> {
        let mut comment: Comment = find(self, EntityKind::Comment, id, Some(scope.workspace_id))?;
        if comment.author_id != scope.actor_id {
            return Err(Error::refused(
                "not_the_author",
                "only the author can edit a comment",
            ));
        }
        check_text(&patch.body_md, "a comment needs a text")?;
        if patch.body_md == comment.body_md {
            return Ok(());
        }
        comment.body_md = patch.body_md;
        comment.edited_at = Some(scope.now);
        self.show(EntityKind::Comment, scope.workspace_id, id, &comment)
    }
}
