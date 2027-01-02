//! The store and the client together. The pulls are made by hand.

// clippy.toml allows `unwrap` only inside `#[test]` functions, not in their helpers.
#![allow(clippy::unwrap_used)]

use std::{
    collections::BTreeSet,
    sync::{Mutex, Weak},
    time::Instant,
};

use axum::{
    Json, Router,
    routing::{get, post},
};
use dorure_domain::{
    Bot, CloseKind, CloseReason, Command, Comment, Deleted, HlcTime, LinkKind, Member, NewLabel,
    NewLink, NewProject, NewTask, Operation, Pulled, Push, PushResult, Pushed, Rejection, Role,
    Run, RunState, Status, Task, TaskLink, TaskPatch, Workspace, WorkspaceChanges, WorkspaceKind,
};
use jiff::{
    Timestamp, ToSpan,
    civil::{Date, date},
};

use super::*;

const WORKSPACE: Uuid = Uuid::from_u128(1);
const ME: Uuid = Uuid::from_u128(2);
const OTHER: Uuid = Uuid::from_u128(3);
const REMOVED: Uuid = Uuid::from_u128(4);
const BOT: Uuid = Uuid::from_u128(5);
const DELETED_BOT: Uuid = Uuid::from_u128(6);
const UNKNOWN: Uuid = Uuid::from_u128(99);

/// 2026-03-01, 08:00.
fn now() -> Timestamp {
    "2026-03-01T08:00:00Z".parse().unwrap()
}

fn hlc(time: &str) -> HlcTime {
    let time: Timestamp = time.parse().unwrap();
    HlcTime(u64::try_from(time.as_millisecond()).unwrap() << 16)
}

struct Device {
    folder: tempfile::TempDir,
    client: Arc<Client>,
}

impl std::ops::Deref for Device {
    type Target = Client;

    fn deref(&self) -> &Client {
        &self.client
    }
}

fn open(folder: &tempfile::TempDir) -> Arc<Client> {
    let path = folder.path().join("dorure.db").display().to_string();
    let client = Client::open(path, "http://localhost".into(), "dct_a".into()).unwrap();
    client.store().now = now;
    client
}

impl Device {
    /// A device that has pulled a workspace with nothing in it.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let client = open(&folder);
        let device = Self { folder, client };
        // From an hour before `now`, and the other pulls are from an hour after it.
        let first = Pulled {
            time: hlc("2026-03-01T07:00:00Z"),
            ..pulled(|changes| changes.full = true)
        };
        device.store().apply_pull(&first, first.time).unwrap();
        device
    }

    fn restart(self) -> Self {
        let Self { folder, client } = self;
        drop(client);
        let client = open(&folder);
        Self { folder, client }
    }

    fn pull(&self, fill: impl FnOnce(&mut WorkspaceChanges)) -> Change {
        let pulled = pulled(fill);
        self.store().apply_pull(&pulled, pulled.time).unwrap()
    }

    fn queue(&self) -> Vec<Operation> {
        self.store().pending(1000, usize::MAX).unwrap()
    }

    /// The commands made since `skip` operations.
    fn commands(&self, skip: usize) -> Vec<Command> {
        let queue = self.queue().into_iter().skip(skip);
        queue.map(|operation| operation.command).collect()
    }

    fn accept_all(&self) {
        let results: Vec<_> = self.queue().iter().map(|o| accepted(o.id)).collect();
        self.store().settle(&results).unwrap();
    }

    fn add_project(&self, name: &str, parent_id: Option<Uuid>) -> Uuid {
        self.create_project(WORKSPACE, new_project(name, parent_id))
            .unwrap()
    }

    fn add_task(&self, title: &str) -> Uuid {
        self.create_task(WORKSPACE, new_task(title)).unwrap()
    }

    fn add_subtask(&self, title: &str, parent: Uuid) -> Uuid {
        let new = NewTask {
            parent_task_id: Some(parent),
            ..new_task(title)
        };
        self.create_task(WORKSPACE, new).unwrap()
    }

    fn titles(&self, query: TaskQuery) -> Vec<String> {
        let tasks = self.tasks(query).unwrap().into_iter();
        tasks.map(|view| view.task.title).collect()
    }

    fn found(&self, text: &str) -> BTreeSet<String> {
        let hits = self.search(text.into(), 10).unwrap().into_iter();
        hits.map(|hit| hit.task.task.title).collect()
    }

    /// Everything that a refused command must leave alone.
    fn everything(&self) -> impl PartialEq + std::fmt::Debug + use<> {
        let tasks = self.tasks(TaskQuery::default()).unwrap();
        let of_tasks: Vec<_> = tasks
            .iter()
            .map(|view| {
                let id = view.task.id;
                (self.links(id).unwrap(), self.comments(id).unwrap())
            })
            .collect();
        (
            tasks,
            of_tasks,
            self.projects(WORKSPACE).unwrap(),
            self.labels(WORKSPACE).unwrap(),
            self.queue(),
            self.pending_count().unwrap(),
        )
    }
}

fn pulled(fill: impl FnOnce(&mut WorkspaceChanges)) -> Pulled {
    let bot = |id, deactivated_at| Bot {
        id,
        workspace_id: WORKSPACE,
        name: "Robot".into(),
        icon: None,
        color: None,
        webhook_url: None,
        ack_timeout_minutes: 5,
        max_concurrent_runs: 3,
        created_at: now(),
        updated_at: now(),
        deactivated_at,
    };
    let member = |id, name: &str, deactivated_at| Member {
        id,
        user_id: id,
        email: format!("{name}@example.com"),
        display_name: name.into(),
        role: Role::Member,
        created_at: now(),
        deactivated_at,
    };
    let mut changes = WorkspaceChanges {
        workspace: Workspace {
            id: WORKSPACE,
            name: "Home".into(),
            kind: WorkspaceKind::Shared,
            created_at: now(),
            updated_at: now(),
        },
        actor_id: ME,
        full: false,
        members: vec![
            member(ME, "olive", None),
            member(OTHER, "basil", None),
            member(REMOVED, "thyme", Some(now())),
        ],
        bots: vec![bot(BOT, None), bot(DELETED_BOT, Some(now()))],
        projects: vec![],
        labels: vec![],
        tasks: vec![],
        links: vec![],
        comments: vec![],
        runs: vec![],
        deleted: vec![],
    };
    fill(&mut changes);
    Pulled {
        cursor: "next".into(),
        time: hlc("2026-03-01T09:00:00Z"),
        workspaces: vec![changes],
        removed_workspace_ids: vec![],
    }
}

fn accepted(id: Uuid) -> PushResult {
    PushResult {
        id,
        rejection: None,
    }
}

fn rejected(id: Uuid, code: &str) -> PushResult {
    PushResult {
        id,
        rejection: Some(Rejection {
            code: code.into(),
            message: "no".into(),
        }),
    }
}

fn new_task(title: &str) -> NewTask {
    NewTask {
        title: title.into(),
        project_id: None,
        parent_task_id: None,
        description_md: None,
        priority: 4,
        start_date: None,
        start_time: None,
        due_date: None,
        due_time: None,
        status: Status::Todo,
        close_reason: None,
        assignee_id: None,
        delegate_id: None,
        label_ids: vec![],
        position: None,
    }
}

fn new_project(name: &str, parent_id: Option<Uuid>) -> NewProject {
    NewProject {
        name: name.into(),
        parent_id,
        color: None,
        icon: None,
        position: None,
    }
}

fn new_label(name: &str) -> NewLabel {
    NewLabel {
        name: name.into(),
        color: None,
        prompt: String::new(),
        scope_project_ids: vec![],
    }
}

fn waits(target_task_id: Uuid) -> NewLink {
    NewLink {
        kind: LinkKind::NextToStart,
        target_task_id,
    }
}

/// A task as the server sends it.
fn server_task(id: u128, title: &str) -> Task {
    Task {
        id: Uuid::from_u128(id),
        workspace_id: WORKSPACE,
        project_id: None,
        parent_task_id: None,
        title: title.into(),
        description_md: String::new(),
        priority: 4,
        start_date: None,
        start_time: None,
        due_date: None,
        due_time: None,
        status: Status::Todo,
        close_reason: None,
        closed_at: None,
        closed_by: None,
        assignee_id: OTHER,
        delegate_id: None,
        label_ids: vec![],
        position: format!("K{id}x"),
        created_by: OTHER,
        created_at: now(),
        updated_at: now(),
    }
}

fn server_comment(id: u128, task: u128, author_id: Uuid) -> Comment {
    Comment {
        id: Uuid::from_u128(id),
        workspace_id: WORKSPACE,
        task_id: Uuid::from_u128(task),
        author_id,
        body_md: "Two litres".into(),
        created_at: now(),
        edited_at: None,
    }
}

fn done() -> TaskEdit {
    let reason = CloseReason {
        kind: CloseKind::Completed,
        url: None,
        note: None,
        other_task_id: None,
    };
    status(Status::Done, Some(reason))
}

fn status(status: Status, close_reason: Option<CloseReason>) -> TaskEdit {
    TaskEdit::Status {
        status,
        close_reason,
    }
}

fn duplicate_of(other: Uuid) -> TaskEdit {
    let reason = CloseReason {
        kind: CloseKind::Duplicate,
        url: None,
        note: None,
        other_task_id: Some(other),
    };
    status(Status::Cancelled, Some(reason))
}

fn title(text: &str) -> Vec<TaskEdit> {
    vec![TaskEdit::Title(text.into())]
}

fn put(project_id: Option<Uuid>, parent_task_id: Option<Uuid>, spot: Spot) -> Vec<TaskEdit> {
    vec![TaskEdit::Move {
        project_id,
        parent_task_id,
        spot,
    }]
}

fn code<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result.unwrap_err() {
        Error::Refused { code, .. } => code,
        Error::NotFound => "not_found".into(),
        error => panic!("{error}"),
    }
}

#[test]
fn an_offline_change_shows_at_once_and_survives_a_restart() {
    let device = Device::new();
    let id = device.add_task("Buy milk");
    device.edit_task(id, title("Buy oat milk")).unwrap();
    let comment = device.create_comment(id, "Two litres".into()).unwrap();

    let shows = |device: &Device| {
        let view = device.task(id).unwrap();
        assert_eq!(view.task.title, "Buy oat milk");
        assert_eq!(view.task.assignee_id, ME);
        assert_eq!(view.task.created_at, now());
        assert_eq!(device.comments(id).unwrap()[0].id, comment);
        assert_eq!(device.pending_count().unwrap(), 3);
    };
    shows(&device);
    let (queue, client_id) = (device.queue(), device.store().client_id());
    let device = device.restart();
    shows(&device);
    assert_eq!(device.queue(), queue);
    assert_eq!(device.store().client_id(), client_id);
    assert!(queue.is_sorted_by(|a, b| a.time < b.time));

    let store = &mut device.store();
    assert_eq!(store.pending(2, usize::MAX).unwrap(), queue[..2]);
    assert_eq!(store.pending(2, 1).unwrap(), queue[..1]);
}

#[test]
#[allow(clippy::too_many_lines)]
fn local_rules_refuse_and_queue_nothing() {
    let device = Device::new();
    let shop = device
        .create_label(WORKSPACE, new_label("Caf\u{e9}"))
        .unwrap();
    let garden = device.create_label(WORKSPACE, new_label("Garden")).unwrap();
    let project = device.add_project("House", None);
    let room = device.add_project("Room", Some(project));
    let task = device.add_task("Paint");
    let subtask = device.add_subtask("Buy paint", task);
    let next = device.add_task("Move in");
    device.create_link(task, waits(next)).unwrap();
    device.edit_task(next, vec![duplicate_of(task)]).unwrap();
    device.pull(|changes| {
        changes.tasks = vec![server_task(50, "Of another person")];
        changes.comments = vec![server_comment(51, 50, OTHER)];
        changes.links = vec![TaskLink {
            id: Uuid::from_u128(52),
            workspace_id: WORKSPACE,
            source_task_id: next,
            target_task_id: task,
            kind: LinkKind::SupersededBy,
            created_at: now(),
        }];
    });
    let before = device.everything();

    let new = |change: fn(&mut NewTask)| {
        let mut new = new_task("Sand");
        change(&mut new);
        code(device.create_task(WORKSPACE, new))
    };
    let edit = |id, edit| code(device.edit_task(id, vec![edit]));
    let link = |source, kind, target_task_id| {
        code(device.create_link(
            source,
            NewLink {
                kind,
                target_task_id,
            },
        ))
    };
    let day = Some(date(2026, 3, 1));
    let cases = [
        // Text and ranges.
        ("invalid", new(|new| new.title = " \n".into())),
        ("invalid", new(|new| new.priority = 5)),
        ("invalid", new(|new| new.due_time = Some(now()))),
        ("invalid", edit(task, TaskEdit::Title(String::new()))),
        ("invalid", edit(task, TaskEdit::Priority(0))),
        (
            "invalid",
            edit(
                task,
                TaskEdit::Start {
                    date: None,
                    time: Some(now()),
                },
            ),
        ),
        (
            "invalid",
            code(device.create_project(WORKSPACE, new_project("", None))),
        ),
        (
            "invalid",
            code(device.edit_project(project, vec![ProjectEdit::Name(" ".into())])),
        ),
        (
            "invalid",
            code(device.create_label(WORKSPACE, new_label(&"\u{e9}".repeat(256)))),
        ),
        ("invalid", code(device.create_comment(task, "\t".into()))),
        // Label names.
        (
            "conflict",
            code(device.create_label(WORKSPACE, new_label("CAF\u{c9}"))),
        ),
        (
            "conflict",
            code(device.edit_label(garden, vec![LabelEdit::Name("caf\u{e9}".into())])),
        ),
        // Statuses.
        ("invalid_transition", edit(next, done())),
        ("invalid_transition", new(|new| new.status = Status::Error)),
        (
            "close_reason_required",
            edit(task, status(Status::Done, None)),
        ),
        (
            "close_reason_required",
            new(|new| new.status = Status::Done),
        ),
        ("invalid", edit(task, duplicate_of(task))),
        ("invalid_reference", edit(task, duplicate_of(UNKNOWN))),
        // Trees and links.
        (
            "cycle",
            code(device.edit_task(task, put(None, Some(subtask), Spot::Last))),
        ),
        (
            "cycle",
            code(device.edit_project(
                project,
                vec![ProjectEdit::Move {
                    parent_id: Some(room),
                    spot: Spot::First,
                }],
            )),
        ),
        ("cycle", link(next, LinkKind::NextToStart, task)),
        ("cycle", link(task, LinkKind::NextToStart, task)),
        ("invalid", link(task, LinkKind::ImplementedBy, task)),
        ("not_found", link(UNKNOWN, LinkKind::ImplementedBy, task)),
        (
            "invalid_reference",
            link(task, LinkKind::ImplementedBy, UNKNOWN),
        ),
        ("link_in_use", code(device.delete_link(Uuid::from_u128(52)))),
        // References.
        (
            "invalid_reference",
            new(|new| new.project_id = Some(UNKNOWN)),
        ),
        (
            "invalid_reference",
            new(|new| new.parent_task_id = Some(UNKNOWN)),
        ),
        (
            "invalid_reference",
            new(|new| new.assignee_id = Some(REMOVED)),
        ),
        ("invalid_reference", new(|new| new.assignee_id = Some(BOT))),
        ("invalid_reference", new(|new| new.delegate_id = Some(ME))),
        (
            "invalid_reference",
            new(|new| new.delegate_id = Some(DELETED_BOT)),
        ),
        (
            "invalid_reference",
            new(|new| new.label_ids = vec![UNKNOWN]),
        ),
        (
            "invalid_reference",
            edit(task, TaskEdit::Labels(vec![shop, UNKNOWN])),
        ),
        (
            "invalid_reference",
            code(device.create_project(WORKSPACE, new_project("Attic", Some(UNKNOWN)))),
        ),
        (
            "invalid_reference",
            code(device.edit_label(shop, vec![LabelEdit::Scope(vec![UNKNOWN])])),
        ),
        // Comments of other people, and rows that are not there.
        (
            "not_the_author",
            code(device.edit_comment(Uuid::from_u128(51), "Three litres".into())),
        ),
        ("not_found", code(device.edit_task(UNKNOWN, title("a")))),
        ("not_found", code(device.delete_task(UNKNOWN))),
        ("not_found", code(device.delete_comment(UNKNOWN))),
        // One bad edit takes the whole call back.
        (
            "invalid",
            code(device.edit_task(
                task,
                vec![
                    TaskEdit::Title("Paint twice".into()),
                    TaskEdit::Due {
                        date: day,
                        time: None,
                    },
                    TaskEdit::Priority(9),
                ],
            )),
        ),
    ];
    for (i, (wanted, code)) in cases.into_iter().enumerate() {
        assert_eq!(code, wanted, "case {i}");
    }
    assert_eq!(device.everything(), before);
}

#[test]
fn local_cascades() {
    let device = Device::new();
    let house = device.add_project("House", None);
    let room = device.add_project("Room", Some(house));
    let task = device.add_task("Paint");
    let child = device.add_subtask("Buy paint", task);
    let leaf = device.add_subtask("Pick a colour", child);

    // A move takes the subtasks along.
    device
        .edit_task(task, put(Some(room), None, Spot::Last))
        .unwrap();
    for id in [task, child, leaf] {
        assert_eq!(device.task(id).unwrap().task.project_id, Some(room));
    }

    // Closing the last predecessor starts the draft, and only the draft.
    let other = device.add_task("Clean");
    let next = NewTask {
        status: Status::Draft,
        ..new_task("Move in")
    };
    let next = device.create_task(WORKSPACE, next).unwrap();
    device.create_link(task, waits(next)).unwrap();
    device.create_link(other, waits(next)).unwrap();
    device.edit_task(other, vec![done()]).unwrap();
    assert_eq!(device.task(next).unwrap().task.status, Status::Draft);
    device.edit_task(task, vec![done()]).unwrap();
    assert_eq!(device.task(next).unwrap().task.status, Status::Todo);
    let closed = device.task(task).unwrap().task;
    assert_eq!(
        (closed.closed_at, closed.closed_by),
        (Some(now()), Some(ME))
    );

    // Reopening clears the reason.
    device
        .edit_task(task, vec![status(Status::Todo, None)])
        .unwrap();
    let open = device.task(task).unwrap().task;
    assert_eq!(
        (open.close_reason, open.closed_at, open.closed_by),
        (None, None, None)
    );

    // A deleted project hides its tree, and the links and comments of its tasks.
    let comment = device.create_comment(leaf, "Blue".into()).unwrap();
    assert_eq!(device.found("blue").len(), 1);
    device.delete_project(house).unwrap();
    assert_eq!(device.projects(WORKSPACE).unwrap(), []);
    assert_eq!(device.titles(TaskQuery::default()), ["Clean", "Move in"]);
    assert_eq!(device.task(leaf), Err(Error::NotFound));
    assert_eq!(device.links(next).unwrap().len(), 1);
    assert_eq!(device.found("blue").len(), 0);
    let gone = device.edit_comment(comment, "Red".into());
    assert_eq!(gone, Err(Error::NotFound));
}

#[test]
fn a_view_leaves_out_deleted_labels_and_greys_out_the_others() {
    let device = Device::new();
    let house = device.add_project("House", None);
    let room = device.add_project("Room", Some(house));
    let scoped = NewLabel {
        scope_project_ids: vec![house],
        ..new_label("Scoped")
    };
    let scoped = device.create_label(WORKSPACE, scoped).unwrap();
    let shop = device.create_label(WORKSPACE, new_label("Shop")).unwrap();
    let task = NewTask {
        label_ids: vec![shop, scoped],
        ..new_task("Paint")
    };
    let task = device.create_task(WORKSPACE, task).unwrap();
    let view = device.task(task).unwrap();
    assert_eq!(view.task.label_ids, [scoped, shop]);
    assert_eq!(view.out_of_scope_label_ids, [scoped]);
    device
        .edit_task(task, put(Some(room), None, Spot::Last))
        .unwrap();
    let view = device.task(task).unwrap();
    assert_eq!(view.out_of_scope_label_ids, Vec::<Uuid>::new());

    device.delete_label(shop).unwrap();
    assert_eq!(device.task(task).unwrap().task.label_ids, [scoped]);
    // The label that is gone does not take the task or its other edits along.
    device.edit_task(task, title("Paint twice")).unwrap();
    device.pull(|_| ());
    let view = device.task(task).unwrap().task;
    assert_eq!(
        (view.title.as_str(), view.label_ids),
        ("Paint twice", vec![scoped])
    );
}

#[test]
fn a_text_that_no_request_can_hold_is_refused() {
    let device = Device::new();
    let task = device.add_task("a");
    let before = device.everything();
    let comment = |bytes| device.create_comment(task, "a".repeat(bytes));
    assert_eq!(code(comment(1_500_000)), "too_large");
    assert_eq!(device.everything(), before);
    comment(1_400_000).unwrap();
}

#[test]
fn a_nul_character_is_refused_and_its_escape_is_text() {
    let device = Device::new();
    let task = device.add_task("a \\u0000 and \\\\u0000");
    let before = device.everything();
    for text in ["\0", "a\0", "\\\0", "\n\\\\\0"] {
        let mut described = new_task("b");
        described.description_md = Some(text.into());
        let mut colored = new_label("b");
        colored.color = Some(text.into());
        let reason = CloseReason {
            kind: CloseKind::Completed,
            url: None,
            note: Some(text.into()),
            other_task_id: None,
        };
        for refused in [
            code(device.create_task(WORKSPACE, described)),
            code(device.create_label(WORKSPACE, colored)),
            code(device.edit_task(task, title(&format!("b{text}")))),
            code(device.edit_task(task, vec![status(Status::Done, Some(reason))])),
            code(device.create_comment(task, format!("b{text}"))),
        ] {
            assert_eq!(refused, "invalid", "{text:?}");
        }
    }
    assert_eq!(device.everything(), before);
}

#[test]
fn a_superseded_by_link_goes_with_its_reason() {
    let link = |id: u128, source, target_task_id| TaskLink {
        id: Uuid::from_u128(id),
        workspace_id: WORKSPACE,
        source_task_id: source,
        target_task_id,
        kind: LinkKind::SupersededBy,
        created_at: now(),
    };
    let device = Device::new();
    let [reopened, corrected, first, second] = ["a", "b", "c", "d"].map(|t| device.add_task(t));
    for task in [reopened, corrected] {
        device.edit_task(task, vec![duplicate_of(first)]).unwrap();
    }
    device.pull(|changes| {
        changes.links = vec![link(50, reopened, first), link(51, corrected, first)];
    });
    assert_eq!(device.links(first).unwrap().len(), 2);

    let edit = status(Status::Todo, None);
    device.edit_task(reopened, vec![edit]).unwrap();
    assert_eq!(device.links(reopened).unwrap(), []);
    assert_eq!(device.links(first).unwrap().len(), 1);

    device
        .edit_task(corrected, vec![duplicate_of(second)])
        .unwrap();
    assert_eq!(device.links(first).unwrap(), []);
    // The server makes the new one.
    assert_eq!(device.links(corrected).unwrap(), []);
}

#[test]
fn a_corrected_reason_keeps_who_closed_the_task_and_when() {
    let device = Device::new();
    let other = device.add_task("a");
    let mut closed = server_task(50, "b");
    closed.status = Status::Cancelled;
    let TaskEdit::Status { close_reason, .. } = duplicate_of(other) else {
        unreachable!()
    };
    closed.close_reason = close_reason;
    let long_ago = "2026-01-01T08:00:00Z".parse().unwrap();
    (closed.closed_at, closed.closed_by) = (Some(long_ago), Some(OTHER));
    let id = closed.id;
    device.pull(|changes| changes.tasks = vec![closed]);

    let reason = CloseReason {
        kind: CloseKind::WontDo,
        url: None,
        note: Some("too late".into()),
        other_task_id: None,
    };
    let edit = status(Status::Cancelled, Some(reason.clone()));
    device.edit_task(id, vec![edit]).unwrap();
    let task = device.task(id).unwrap().task;
    assert_eq!(task.close_reason, Some(reason));
    assert_eq!(
        (task.closed_at, task.closed_by),
        (Some(long_ago), Some(OTHER))
    );
}

#[test]
fn project_and_label_edits() {
    let device = Device::new();
    let project = device.add_project("House", None);
    let edits = vec![
        ProjectEdit::Name("Home".into()),
        ProjectEdit::Color(Some("red".into())),
        ProjectEdit::Icon(Some("house".into())),
        ProjectEdit::Archived(true),
    ];
    device.edit_project(project, edits).unwrap();
    let shown = device.project(project).unwrap();
    assert_eq!(shown.name, "Home");
    assert_eq!(
        (shown.color.as_deref(), shown.icon.as_deref()),
        (Some("red"), Some("house"))
    );
    assert!(shown.archived_at.is_some());
    // Archiving again keeps the first time.
    device
        .edit_project(project, vec![ProjectEdit::Archived(true)])
        .unwrap();
    assert_eq!(
        device.project(project).unwrap().archived_at,
        shown.archived_at
    );
    let edits = vec![
        ProjectEdit::Color(None),
        ProjectEdit::Icon(None),
        ProjectEdit::Archived(false),
    ];
    device.edit_project(project, edits).unwrap();
    let shown = device.project(project).unwrap();
    assert_eq!(
        (shown.color, shown.icon, shown.archived_at),
        (None, None, None)
    );

    let label = device.create_label(WORKSPACE, new_label("Shop")).unwrap();
    let edits = vec![
        LabelEdit::Name("shop".into()),
        LabelEdit::Color(Some("blue".into())),
        LabelEdit::Prompt("Buy it".into()),
        LabelEdit::Scope(vec![project]),
    ];
    device.edit_label(label, edits).unwrap();
    let shown = device.labels(WORKSPACE).unwrap().remove(0);
    assert_eq!(
        (shown.name.as_str(), shown.prompt.as_str()),
        ("shop", "Buy it")
    );
    assert_eq!(
        (shown.color.as_deref(), shown.scope_project_ids),
        (Some("blue"), vec![project])
    );
    let edits = vec![LabelEdit::Color(None), LabelEdit::Scope(vec![])];
    device.edit_label(label, edits).unwrap();
    let shown = device.labels(WORKSPACE).unwrap().remove(0);
    assert_eq!((shown.color, shown.scope_project_ids), (None, vec![]));
}

#[test]
fn a_repeated_link_is_the_same_link() {
    let device = Device::new();
    let (a, b) = (device.add_task("a"), device.add_task("b"));
    let link = device.create_link(a, waits(b)).unwrap();
    let queued = device.pending_count().unwrap();
    assert_eq!(device.create_link(a, waits(b)), Ok(link));
    assert_eq!(device.pending_count().unwrap(), queued);
    device.delete_link(link).unwrap();
    assert_eq!(device.links(a).unwrap(), []);
    assert!(matches!(
        device.commands(queued as usize)[..],
        [Command::DeleteLink { task_id, .. }] if task_id == a
    ));
}

#[test]
#[allow(clippy::many_single_char_names)]
fn spots_give_the_wanted_order() {
    let device = Device::new();
    let [a, b, c] = ["a", "b", "c"].map(|title| device.add_task(title));
    let order = || device.titles(TaskQuery::default()).join("");
    let spot = |id, spot| device.edit_task(id, put(None, None, spot));
    assert_eq!(order(), "abc");
    spot(c, Spot::First).unwrap();
    assert_eq!(order(), "cab");
    spot(c, Spot::After(a)).unwrap();
    assert_eq!(order(), "acb");
    spot(a, Spot::Last).unwrap();
    assert_eq!(order(), "cba");
    spot(c, Spot::After(a)).unwrap();
    assert_eq!(order(), "bac");
    for unknown in [UNKNOWN, b] {
        assert_eq!(code(spot(b, Spot::After(unknown))), "invalid_reference");
    }

    let [x, _, z] = ["x", "y", "z"].map(|name| device.add_project(name, None));
    let first = ProjectEdit::Move {
        parent_id: None,
        spot: Spot::First,
    };
    device.edit_project(z, vec![first]).unwrap();
    let names = || -> String {
        let projects = device.projects(WORKSPACE).unwrap().into_iter();
        projects.map(|project| project.name).collect()
    };
    assert_eq!(names(), "zxy");
    let into = ProjectEdit::Move {
        parent_id: Some(x),
        spot: Spot::After(z),
    };
    assert_eq!(
        code(device.edit_project(z, vec![into])),
        "invalid_reference"
    );
}

#[test]
fn a_reorder_sends_only_the_position() {
    let device = Device::new();
    let project = device.add_project("House", None);
    let [a, b] = ["a", "b"].map(|title| device.add_task(title));
    let child = device.add_subtask("c", a);
    let sent = |id, edits| {
        let queued = device.queue().len();
        device.edit_task(id, edits).unwrap();
        let [Command::UpdateTask { fields, .. }] = &device.commands(queued)[..] else {
            panic!("one update");
        };
        assert!(fields.position.is_some());
        TaskPatch {
            position: None,
            ..fields.clone()
        }
    };
    let nothing = TaskPatch::default();
    assert_eq!(sent(b, put(None, None, Spot::First)), nothing);
    // The parent decides the project, so a wrong one does not matter.
    assert_eq!(
        sent(child, put(Some(project), Some(a), Spot::First)),
        nothing
    );
    let parent = |parent| TaskPatch {
        parent_task_id: Some(parent),
        ..nothing.clone()
    };
    assert_eq!(
        sent(b, put(Some(project), Some(a), Spot::Last)),
        parent(Some(a))
    );
    let home = TaskPatch {
        project_id: Some(Some(project)),
        ..parent(None)
    };
    assert_eq!(sent(b, put(Some(project), None, Spot::Last)), home);

    let queued = device.queue().len();
    let last = ProjectEdit::Move {
        parent_id: None,
        spot: Spot::Last,
    };
    device.edit_project(project, vec![last]).unwrap();
    assert!(matches!(
        &device.commands(queued)[..],
        [Command::UpdateProject { fields, .. }] if fields.parent_id.is_none()
    ));
}

#[test]
fn an_edit_call_queues_one_operation_per_edit() {
    let device = Device::new();
    let id = device.add_task("Buy milk");
    let day = date(2026, 3, 1);
    let due = TaskEdit::Due {
        date: Some(day),
        time: None,
    };
    let edits = vec![TaskEdit::Title("Buy oat milk".into()), due, done()];
    device.edit_task(id, edits).unwrap();
    let update = |fields| Command::UpdateTask { id, fields };
    let nothing = TaskPatch::default();
    let TaskEdit::Status { close_reason, .. } = done() else {
        unreachable!()
    };
    assert_eq!(
        device.commands(1),
        [
            update(TaskPatch {
                title: Some("Buy oat milk".into()),
                ..nothing.clone()
            }),
            update(TaskPatch {
                due_date: Some(Some(day)),
                due_time: Some(None),
                ..nothing.clone()
            }),
            update(TaskPatch {
                status: Some(Status::Done),
                close_reason,
                ..nothing
            }),
        ]
    );
}

#[test]
fn a_pull_keeps_unsent_changes_on_top() {
    let device = Device::new();
    let id = Uuid::from_u128(50);
    device.pull(|changes| changes.tasks = vec![server_task(50, "Buy milk")]);
    device.edit_task(id, title("Buy oat milk")).unwrap();
    let pull = || {
        device.pull(|changes| {
            changes.tasks = vec![Task {
                priority: 1,
                ..server_task(50, "Buy soy milk")
            }];
        })
    };
    // The same pull again gives the same rows.
    for _ in 0..2 {
        pull();
        let task = device.task(id).unwrap().task;
        assert_eq!((task.title.as_str(), task.priority), ("Buy oat milk", 1));
        assert_eq!(device.pending_count().unwrap(), 1);
    }

    // The task goes away under the edit, and the pull names it twice.
    let comment = device.create_comment(id, "Two litres".into()).unwrap();
    let kind = EntityKind::Task;
    for _ in 0..2 {
        device.pull(|changes| changes.deleted = vec![Deleted { kind, id }; 2]);
        assert_eq!(device.task(id), Err(Error::NotFound));
        assert!(device.found("milk").is_empty());
        assert!(device.found("litres").is_empty());
    }
    let queue = device.queue();
    assert_eq!(queue.len(), 2);
    let gone = [
        rejected(queue[0].id, "deleted"),
        rejected(queue[1].id, "not_found"),
    ];
    device.store().settle(&gone).unwrap();
    let kept = device.rejections().unwrap();
    assert!(kept[0].command.contains("Buy oat milk"));
    assert_eq!(
        (kept[1].item.id, kept[1].code.as_str()),
        (comment, "not_found")
    );
    assert!(kept[1].command.contains("Two litres"));
}

#[test]
fn a_row_that_the_server_has_already_shows_once() {
    let device = Device::new();
    let id = device.add_task("Buy milk");
    let row = Task {
        id,
        ..server_task(50, "Buy milk")
    };
    device.pull(|changes| changes.tasks = vec![row]);
    let task = device.task(id).unwrap().task;
    assert_eq!((task.position.as_str(), task.created_by), ("K50x", OTHER));
    assert_eq!(device.titles(TaskQuery::default()).len(), 1);
    assert_eq!(device.pending_count().unwrap(), 1);
}

#[test]
fn a_rejection_rolls_the_view_back_and_is_kept() {
    let device = Device::new();
    let id = Uuid::from_u128(50);
    device.pull(|changes| changes.tasks = vec![server_task(50, "Buy milk")]);
    device
        .edit_task(
            id,
            vec![
                TaskEdit::Title("Buy oat milk".into()),
                TaskEdit::Priority(1),
            ],
        )
        .unwrap();
    let queue = device.queue();
    let results = [rejected(queue[0].id, "invalid"), accepted(queue[1].id)];
    let change = device.store().settle(&results).unwrap();
    let item = Item {
        kind: EntityKind::Task,
        id,
    };
    assert_eq!(change.items, [item]);
    assert!(change.rejected);
    // The same answer again changes nothing.
    let again = device.store().settle(&results).unwrap();
    assert_eq!(again, Change::default());

    let device = device.restart();
    let task = device.task(id).unwrap().task;
    assert_eq!((task.title.as_str(), task.priority), ("Buy milk", 1));
    assert_eq!(device.pending_count().unwrap(), 0);
    let kept = device.rejections().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (
            kept[0].id,
            kept[0].workspace_id,
            kept[0].item,
            kept[0].code.as_str()
        ),
        (queue[0].id, WORKSPACE, item, "invalid")
    );
    assert!(kept[0].command.contains("Buy oat milk"));
    device.pull(|changes| changes.full = true);
    assert_eq!(device.rejections().unwrap(), kept);

    device.dismiss_rejection(kept[0].id).unwrap();
    assert_eq!(device.rejections().unwrap(), []);
    assert_eq!(device.dismiss_rejection(kept[0].id), Err(Error::NotFound));
}

#[test]
fn a_refused_operation_takes_its_dependants_out_of_the_view_only_when_they_need_it() {
    let device = Device::new();
    let project = device.add_project("House", None);
    let label = device.create_label(WORKSPACE, new_label("Shop")).unwrap();
    let inside = NewTask {
        project_id: Some(project),
        ..new_task("Paint")
    };
    let inside = device.create_task(WORKSPACE, inside).unwrap();
    device.add_subtask("Buy paint", inside);
    device.edit_task(inside, title("Paint twice")).unwrap();
    let labelled = NewTask {
        label_ids: vec![label],
        ..new_task("Buy milk")
    };
    let labelled = device.create_task(WORKSPACE, labelled).unwrap();
    // It moves a task that shows into the project, with a subtask that follows.
    let moved = device.add_task("Clean");
    let follows = device.add_subtask("Buy soap", moved);
    device
        .edit_task(moved, put(Some(project), None, Spot::Last))
        .unwrap();

    let queue = device.queue();
    let refused = [
        rejected(queue[0].id, "x"),
        rejected(queue[1].id, "conflict"),
    ];
    device.store().settle(&refused).unwrap();
    assert_eq!(
        device.titles(TaskQuery::default()),
        ["Buy milk", "Clean", "Buy soap"]
    );
    assert_eq!(
        device.task(labelled).unwrap().task.label_ids,
        Vec::<Uuid>::new()
    );
    assert_eq!(device.task(follows).unwrap().task.project_id, None);
    // The server decides about the others, so they stay in the queue.
    assert_eq!(device.queue(), queue[2..]);
}

#[test]
fn sent_operations_show_until_the_pull() {
    let device = Device::new();
    let id = device.add_task("Buy milk");
    device.accept_all();
    let device = device.restart();
    assert_eq!(device.task(id).unwrap().task.title, "Buy milk");
    assert_eq!(device.pending_count().unwrap(), 0);
    assert_eq!(device.queue(), []);

    // A new edit goes on top of the row that the server does not know yet.
    device.edit_task(id, title("Buy oat milk")).unwrap();
    let mut row = Task {
        id,
        ..server_task(50, "Buy milk")
    };
    row.position = "V".into();
    device.pull(|changes| changes.tasks = vec![row]);
    assert_eq!(device.titles(TaskQuery::default()), ["Buy oat milk"]);
    device.accept_all();
    // The answer without the row ends what was sent.
    device.pull(|_| ());
    assert_eq!(device.titles(TaskQuery::default()), ["Buy milk"]);
    assert_eq!(device.store().cursor().unwrap(), "next");
}

#[test]
fn a_full_snapshot_drops_rows_the_server_lost() {
    let device = Device::new();
    device.pull(|changes| {
        changes.tasks = vec![server_task(50, "Buy milk"), server_task(51, "Clean")];
        changes.comments = vec![server_comment(52, 50, OTHER)];
    });
    let mine = device.add_task("Paint");
    let change = device.pull(|changes| {
        changes.full = true;
        changes.tasks = vec![server_task(51, "Clean")];
    });
    assert_eq!(device.titles(TaskQuery::default()), ["Clean", "Paint"]);
    assert!(device.task(mine).is_ok());
    assert!(device.found("milk").is_empty());
    let item = |kind, id| Item {
        kind,
        id: Uuid::from_u128(id),
    };
    // Rows that are the same as before are not in the change.
    assert_eq!(
        change.items,
        [item(EntityKind::Task, 50), item(EntityKind::Comment, 52)]
    );
}

#[test]
fn a_removed_workspace_leaves_its_text_in_the_rejections() {
    let device = Device::new();
    device.pull(|changes| changes.tasks = vec![server_task(50, "Buy milk")]);
    device
        .edit_task(Uuid::from_u128(50), title("Buy oat milk"))
        .unwrap();
    device.add_task("Paint");
    let gone = Pulled {
        workspaces: vec![],
        removed_workspace_ids: vec![WORKSPACE],
        ..pulled(|_| ())
    };
    for again in [false, true] {
        let change = device.store().apply_pull(&gone, gone.time).unwrap();
        assert_eq!(change.rejected, !again);
        assert_eq!(device.tasks(TaskQuery::default()).unwrap(), []);
        assert_eq!(device.workspaces().unwrap(), []);
        assert_eq!(device.members(WORKSPACE).unwrap(), []);
        assert_eq!(device.me(WORKSPACE).unwrap(), None);
        assert_eq!(device.pending_count().unwrap(), 0);
        let count = "SELECT count(*) FROM entities";
        let rows: u32 = device
            .store()
            .db()
            .query_row(count, [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        let kept = device.rejections().unwrap();
        assert!(kept.iter().all(|kept| kept.code == "not_found"));
        assert!(kept[0].command.contains("Buy oat milk"));
        assert!(kept[1].command.contains("Paint"));
    }
    assert_eq!(
        device.create_task(WORKSPACE, new_task("Clean")),
        Err(Error::NotFound)
    );
}

#[test]
fn the_clock_recovers_after_a_wrong_date() {
    let device = Device::new();
    device.store().now = || "2099-01-01T00:00:00Z".parse().unwrap();
    device.add_task("From 2099");
    device.add_task("Also from 2099");
    let ahead = hlc("2099-01-01T00:00:00Z");
    assert_eq!(device.queue()[0].time, ahead);

    // The date is right again, but the clock never goes back on its own.
    device.store().now = now;
    device.add_task("Later");
    assert!(device.queue()[2].time > ahead);

    let server = hlc("2026-03-01T09:00:00Z");
    device.pull(|_| ());
    assert!(
        device
            .queue()
            .iter()
            .all(|operation| operation.time == server)
    );
    assert_eq!(
        device.titles(TaskQuery::default()),
        ["From 2099", "Also from 2099", "Later"]
    );
    // A clock that is behind the server catches up.
    device.add_task("After the pull");
    assert_eq!(device.queue()[3].time, HlcTime(server.0 + 1));
}

#[test]
fn search_finds_words_by_prefix_and_without_accents() {
    let device = Device::new();
    let id = device.add_task("Acheter du caf\u{e9} moulu");
    device.add_task("Paint");
    device
        .edit_task(
            id,
            vec![TaskEdit::Description("Chez l'\u{e9}picier".into())],
        )
        .unwrap();
    let comment = device.create_comment(id, "Deux paquets".into()).unwrap();
    let title = BTreeSet::from(["Acheter du caf\u{e9} moulu".to_owned()]);
    for text in [
        "cafe",
        "CAF\u{c9}",
        "ach mou",
        "epic",
        "l'epicier",
        "paquet",
        "cafe\u{301}",
    ] {
        assert_eq!(device.found(text), title, "{text}");
    }
    for text in ["oulu", "cafe paint", "d'epicier"] {
        assert!(device.found(text).is_empty(), "{text}");
    }
    let hits = device.search("deux".into(), 10).unwrap();
    assert_eq!(hits[0].comment.as_ref().unwrap().id, comment);
    assert_eq!(device.search("a".into(), 1).unwrap().len(), 1);

    device
        .edit_task(id, self::title("Acheter du th\u{e9}"))
        .unwrap();
    assert!(device.found("cafe").is_empty());
    device.delete_task(id).unwrap();
    assert!(device.found("the").is_empty() && device.found("deux").is_empty());
}

#[test]
fn search_takes_any_text() {
    let device = Device::new();
    let all = device.add_task("Rock AND roll (live) \"now\" \u{1f389} 100%");
    for text in [
        "\"",
        "\"\"",
        "*",
        "(",
        ")",
        "^",
        "-",
        ":",
        "",
        " ",
        "\u{1f389}",
        "\0",
        "\u{301}",
        "\u{24b6}",
        "NEAR(",
        "title:",
        "%",
    ] {
        device.search(text.into(), 10).unwrap();
    }
    for text in [
        "AND",
        "AND roll",
        "(live)",
        "\"now\"",
        "\"now",
        "live*",
        "\u{1f389} rock",
        "rock\0roll",
        "100%",
        "rock \u{24b6}",
    ] {
        assert_eq!(
            device.search(text.into(), 10).unwrap()[0].task.task.id,
            all,
            "{text}"
        );
    }
    for text in ["", "*", "\u{1f389}", "NOT", "title:rock"] {
        assert!(device.found(text).is_empty(), "{text}");
    }
}

/// Reads the client while it hears a change.
struct Ear {
    client: Weak<Client>,
    heard: Mutex<Vec<(Change, u32)>>,
}

impl Listener for Ear {
    fn changed(&self, change: Change) {
        let client = self.client.upgrade().unwrap();
        // Neither the store nor the list of listeners is locked.
        client.unsubscribe(1000);
        let pending = client.pending_count().unwrap();
        self.heard.lock().unwrap().push((change, pending));
    }
}

#[test]
fn listeners_hear_each_transaction_once() {
    let device = Device::new();
    let ear = Arc::new(Ear {
        client: Arc::downgrade(&device.client),
        heard: Mutex::default(),
    });
    let heard = || std::mem::take(&mut *ear.heard.lock().unwrap());
    let subscription = device.subscribe(ear.clone());
    let id = device.add_task("Buy milk");
    let item = Item {
        kind: EntityKind::Task,
        id,
    };
    let change = Change {
        items: vec![item],
        ..Change::default()
    };
    assert_eq!(heard(), [(change.clone(), 1)]);
    let edits = vec![
        TaskEdit::Title("Buy oat milk".into()),
        TaskEdit::Priority(1),
    ];
    device.edit_task(id, edits).unwrap();
    assert_eq!(heard(), [(change, 3)]);

    // A refused command says nothing.
    device.edit_task(id, title("")).unwrap_err();
    device.edit_task(id, vec![]).unwrap();
    assert_eq!(heard(), []);

    let first = device.queue()[0].id;
    device
        .store()
        .settle(&[rejected(first, "invalid")])
        .unwrap();
    device
        .dismiss_rejection(device.rejections().unwrap()[0].id)
        .unwrap();
    let dismissed = Change {
        items: vec![],
        rejected: true,
        ..Change::default()
    };
    assert_eq!(heard(), [(dismissed, 2)]);

    device.unsubscribe(subscription);
    device.add_task("Paint");
    assert_eq!(heard(), []);
}

#[test]
fn a_panic_does_not_lock_the_client_out() {
    let device = Device::new();
    let client = device.client.clone();
    let panicked = std::thread::spawn(move || {
        let mut store = client.store();
        let _ = store.write(|write| -> Result<(), Error> {
            write
                .run(WORKSPACE, &Command::DeleteTask { id: UNKNOWN })
                .unwrap_err();
            panic!("on purpose");
        });
    })
    .join();
    assert!(panicked.is_err());
    device.add_task("Buy milk");
    assert_eq!(device.pending_count().unwrap(), 1);
}

/// The server is made by hand, because only the connection of the client itself can be full.
#[tokio::test]
async fn a_full_store_is_broken_until_a_good_sync() {
    let answer = Arc::new(Mutex::new(pulled(|changes| changes.full = true)));
    let pull = {
        let answer = answer.clone();
        async move || Json(answer.lock().unwrap().clone())
    };
    let push = async |Json(push): Json<Push>| {
        let results = push.operations.iter().map(|o| accepted(o.id)).collect();
        Json(Pushed { results })
    };
    let router = Router::new()
        .route("/v1/sync/pull", get(pull))
        .route("/v1/sync/push", post(push));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dorure.db").display().to_string();
    let client = Client::open(path, url, "dct_a".into()).unwrap();
    let device = Device { folder, client };
    device.sync().await.unwrap();

    let id = device.add_task("Paint");
    *answer.lock().unwrap() = pulled(|changes| {
        changes.tasks = vec![
            Task {
                id,
                ..server_task(20, "Paint")
            },
            Task {
                description_md: "blue ".repeat(20_000),
                ..server_task(21, "Clean")
            },
        ];
    });
    let ear = Arc::new(Ear {
        client: Arc::downgrade(&device.client),
        heard: Mutex::default(),
    });
    let connections = || {
        let heard = std::mem::take(&mut *ear.heard.lock().unwrap());
        heard.iter().filter(|(change, _)| change.connection).count()
    };
    device.subscribe(ear.clone());
    let limit = |pages: u32| {
        let pragma = format!("PRAGMA max_page_count = {pages}");
        device.store().db().execute_batch(&pragma).unwrap();
    };
    // SQLite takes the size of the file when that is more.
    limit(1);
    for news in [1, 0] {
        let failed = device.sync().await;
        assert!(matches!(failed, Err(Error::Storage { .. })), "{failed:?}");
        assert!(device.is_broken());
        assert!(!device.is_offline());
        assert_eq!(connections(), news);
        assert_eq!(device.titles(TaskQuery::default()), ["Paint"]);
    }

    limit(1_000_000);
    device.sync().await.unwrap();
    assert!(!device.is_broken());
    assert_eq!(connections(), 1);
    assert_eq!(device.titles(TaskQuery::default()), ["Paint", "Clean"]);
    assert_eq!(device.pending_count(), Ok(0));
}

#[test]
fn an_old_store_pulls_everything_again() {
    // Version 1 has bots without their settings, and version 2 has no runs.
    for (version, kept) in [(1, "label"), (2, "bot,label")] {
        let folder = tempfile::tempdir().unwrap();
        let old = rusqlite::Connection::open(folder.path().join("dorure.db")).unwrap();
        old.execute_batch(include_str!("schema.sql")).unwrap();
        old.execute_batch(
            r#"
        INSERT INTO meta VALUES ('cursor', 'old');
        INSERT INTO entities (kind, id, workspace_id, base, view, dirty) VALUES
            ('bot', 'a', 'w', '{"name": "Robot"}', '{"name": "Robot"}', 0),
            ('label', 'b', 'w', '{}', '{}', 0);"#,
        )
        .unwrap();
        old.pragma_update(None, "user_version", version).unwrap();
        open(&folder);
        let left: String = old
            .query_row(
                "SELECT group_concat(kind ORDER BY kind) FROM entities",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let cursor: String = old
            .query_row("SELECT value FROM meta WHERE key = 'cursor'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!((left.as_str(), cursor.as_str()), (kept, ""));
    }
}

#[test]
fn a_store_of_a_newer_app_does_not_open() {
    let device = Device::new();
    let version = "PRAGMA user_version = 1000";
    device.store().db().execute_batch(version).unwrap();
    let path = device.folder.path().join("dorure.db").display().to_string();
    let opened = Client::open(path, "http://localhost".into(), "dct_a".into());
    assert!(matches!(opened, Err(Error::Storage { .. })));
}

#[test]
fn task_queries() {
    let device = Device::new();
    let project = device.add_project("House", None);
    let a = NewTask {
        project_id: Some(project),
        due_date: Some(date(2026, 3, 2)),
        delegate_id: Some(BOT),
        ..new_task("a")
    };
    let a = device.create_task(WORKSPACE, a).unwrap();
    device.add_subtask("b", a);
    let c = NewTask {
        assignee_id: Some(OTHER),
        due_date: Some(date(2026, 3, 1)),
        ..new_task("c")
    };
    let c = device.create_task(WORKSPACE, c).unwrap();
    device.edit_task(c, vec![done()]).unwrap();
    let all = TaskQuery::default;
    let found = |query| device.titles(query).join("");
    assert_eq!(found(all()), "cab");
    assert_eq!(
        found(TaskQuery {
            workspace_id: Some(WORKSPACE),
            ..all()
        }),
        "cab"
    );
    assert_eq!(
        found(TaskQuery {
            workspace_id: Some(UNKNOWN),
            ..all()
        }),
        ""
    );
    assert_eq!(
        found(TaskQuery {
            project_id: Some(project),
            ..all()
        }),
        "ab"
    );
    assert_eq!(
        found(TaskQuery {
            inbox: true,
            ..all()
        }),
        "c"
    );
    assert_eq!(
        found(TaskQuery {
            parent_task_id: Some(a),
            ..all()
        }),
        "b"
    );
    assert_eq!(
        found(TaskQuery {
            statuses: vec![Status::Done, Status::Draft],
            ..all()
        }),
        "c"
    );
    assert_eq!(
        found(TaskQuery {
            assignee_id: Some(OTHER),
            ..all()
        }),
        "c"
    );
    assert_eq!(
        found(TaskQuery {
            delegate_id: Some(BOT),
            ..all()
        }),
        "a"
    );
    assert_eq!(
        found(TaskQuery {
            due_by: Some(date(2026, 3, 1)),
            ..all()
        }),
        "c"
    );
}

#[test]
fn a_due_bound_sorts_by_due_date() {
    let device = Device::new();
    let project = device.add_project("House", None);
    for (name, project_id, day) in [
        ("a", Some(project), Some(2)),
        ("b", None, Some(3)),
        ("c", None, Some(1)),
        ("d", None, None),
    ] {
        let task = NewTask {
            project_id,
            due_date: day.map(|day| date(2026, 3, day)),
            ..new_task(name)
        };
        device.create_task(WORKSPACE, task).unwrap();
    }
    let found = |due_from, due_by| {
        let query = TaskQuery {
            due_from,
            due_by,
            ..TaskQuery::default()
        };
        device.titles(query).join("")
    };
    let (first, second) = (date(2026, 3, 1), date(2026, 3, 2));
    assert_eq!(found(None, None), "bcda");
    assert_eq!(found(Some(second), None), "ab");
    assert_eq!(found(None, Some(second)), "ca");
    assert_eq!(found(Some(first), Some(first)), "c");
}

/// Its timings show with `cargo nextest run --release -p dorure-core large --no-capture`.
#[test]
fn a_large_store_answers_right() {
    let device = Device::new();
    let mut projects = Vec::new();
    for n in 0..50 {
        projects.push(device.add_project(&format!("Project {n}"), None));
    }
    device.accept_all();
    let rows = |changes: &mut WorkspaceChanges| {
        changes.full = true;
        changes.projects = device.projects(WORKSPACE).unwrap();
        changes.tasks = (0..5000)
            .map(|n| Task {
                project_id: Some(projects[n % 50]),
                description_md: "Two litres of milk from the shop. ".repeat(10),
                ..server_task(1000 + n as u128, &format!("Task {n}"))
            })
            .collect();
    };
    let time = |what: &str, start: Instant| eprintln!("{what}: {:?}", start.elapsed());
    let snapshot = pulled(rows);
    let start = Instant::now();
    device.store().apply_pull(&snapshot, snapshot.time).unwrap();
    time("first pull", start);

    let id = |n: u128| Uuid::from_u128(1000 + n);
    device.edit_task(id(0), title("warm up")).unwrap();
    for n in 1..100 {
        let start = Instant::now();
        device.edit_task(id(n), title("Buy oat milk")).unwrap();
        if n == 1 {
            time("one edit", start);
        }
    }
    let start = Instant::now();
    let query = TaskQuery {
        project_id: Some(projects[0]),
        ..TaskQuery::default()
    };
    let tasks = device.tasks(query).unwrap();
    time("tasks of a project", start);
    assert_eq!(tasks.len(), 100);
    let start = Instant::now();
    let hits = device.search("milk".into(), 50).unwrap();
    time("search", start);
    assert_eq!(hits.len(), 50);

    let start = Instant::now();
    let change = device.pull(|changes| changes.tasks = vec![server_task(1001, "Task 1")]);
    time("rebase with 100 operations", start);
    assert_eq!(change.items.len(), 1);
    assert_eq!(device.pending_count().unwrap(), 100);
    assert_eq!(device.task(id(1)).unwrap().task.title, "Buy oat milk");
}

const TODAY: Date = date(2026, 3, 1);
const PERSONAL: Uuid = Uuid::from_u128(7);

fn server_run(id: u128, task: u128) -> Run {
    Run {
        id: Uuid::from_u128(id),
        workspace_id: WORKSPACE,
        task_id: Uuid::from_u128(task),
        bot_id: BOT,
        state: RunState::AwaitingInput,
        error: None,
        question_comment_id: None,
        choices: vec![],
        answer_comment_id: None,
        created_at: now(),
        dispatched_at: None,
        delivered_at: None,
        ack_by: None,
        acknowledged_at: Some(now()),
        started_at: Some(now()),
        ended_at: None,
    }
}

/// The titles, with two dots for each level.
fn outline(rows: &[TaskRow]) -> Vec<String> {
    let line = |row: &TaskRow| "..".repeat(row.depth as usize) + &row.view.task.title;
    rows.iter().map(line).collect()
}

impl Device {
    fn rows(&self, place: TaskPlace, filter: TaskFilter) -> Vec<TaskRow> {
        self.task_list(place, filter, TODAY).unwrap().rows
    }

    fn outline(&self, place: TaskPlace, filter: TaskFilter) -> Vec<String> {
        outline(&self.rows(place, filter))
    }

    fn add_to(&self, project: Uuid, title: &str) -> Uuid {
        let new = NewTask {
            project_id: Some(project),
            ..new_task(title)
        };
        self.create_task(WORKSPACE, new).unwrap()
    }

    fn add_due(&self, title: &str, parent: Option<Uuid>, due: Date) -> Uuid {
        let new = NewTask {
            parent_task_id: parent,
            due_date: Some(due),
            ..new_task(title)
        };
        self.create_task(WORKSPACE, new).unwrap()
    }

    /// Adds the personal workspace of the user.
    fn pull_personal(&self) {
        self.pull(|changes| {
            changes.workspace.id = PERSONAL;
            changes.workspace.kind = WorkspaceKind::Personal;
            changes.actor_id = Uuid::from_u128(8);
            changes.members.truncate(1);
            changes.members[0].id = changes.actor_id;
            changes.bots.clear();
        });
    }
}

#[test]
fn a_list_is_a_tree_in_order() {
    let device = Device::new();
    let p = device.add_project("P", None);
    let archived = device.add_project("A", Some(p));
    let below = device.add_project("Below A", Some(archived));
    let q = device.add_project("Q", Some(p));
    let r = device.add_project("R", Some(q));
    let s = device.add_project("S", Some(p));
    let archive = vec![ProjectEdit::Archived(true)];
    device.edit_project(archived, archive).unwrap();
    for (project, title) in [(s, "s"), (r, "r"), (q, "q"), (archived, "a"), (below, "b")] {
        device.add_to(project, title);
    }
    let one = device.add_to(p, "1");
    let two = device.add_to(p, "2");
    let middle = device.add_subtask("2.1", two);
    device.add_subtask("2.1.1", middle);
    device.add_subtask("2.2", two);
    device.add_subtask("1.1", one);
    device.add_to(p, "3");

    let list = device.outline(TaskPlace::Project(p), TaskFilter::All);
    let all = ["1", "..1.1", "2", "..2.1", "....2.1.1", "..2.2", "3"];
    assert_eq!(list, [&all[..], &["q", "r", "s"]].concat());

    let unknown = device.task_list(TaskPlace::Project(UNKNOWN), TaskFilter::All, TODAY);
    assert_eq!(unknown, Err(Error::NotFound));
}

#[test]
fn a_subtask_of_a_closed_task_goes_among_the_roots_by_position() {
    let device = Device::new();
    let project = device.add_project("P", None);
    for place in [TaskPlace::Inbox, TaskPlace::Project(project)] {
        let project_id = (place != TaskPlace::Inbox).then_some(project);
        let add = |title: &str, parent_task_id: Option<Uuid>, position: &str| {
            let new = NewTask {
                project_id: project_id.filter(|_| parent_task_id.is_none()),
                parent_task_id,
                position: Some(position.into()),
                ..new_task(title)
            };
            device.create_task(WORKSPACE, new).unwrap()
        };
        let closed = add("closed", None, "A");
        add("b", None, "D");
        add("a", None, "B");
        add("y", Some(closed), "E");
        let x = add("x", Some(closed), "C");
        add("x.1", Some(x), "A");
        device.edit_task(closed, vec![done()]).unwrap();
        let list = device.outline(place, TaskFilter::All);
        assert_eq!(list, ["a", "x", "..x.1", "b", "y"]);
    }
}

#[test]
fn an_inbox_groups_by_workspace() {
    let device = Device::new();
    device.pull_personal();
    for (workspace, title) in [
        (PERSONAL, "c"),
        (WORKSPACE, "a"),
        (PERSONAL, "d"),
        (WORKSPACE, "b"),
    ] {
        device.create_task(workspace, new_task(title)).unwrap();
    }
    device.add_to(device.add_project("P", None), "not here");
    let inbox = device.outline(TaskPlace::Inbox, TaskFilter::All);
    assert_eq!(inbox, ["a", "b", "c", "d"]);
}

#[test]
fn today_and_upcoming_sort_by_due_date() {
    let device = Device::new();
    device.add_due("later", None, date(2026, 3, 5));
    device.add_due("today", None, TODAY);
    let parent = device.add_due("parent", None, date(2026, 2, 27));
    device.add_due("child", Some(parent), date(2026, 2, 20));
    device.add_due("soon", None, date(2026, 3, 2));
    device.add_due("overdue", None, date(2026, 2, 26));
    device.add_due("child of soon", Some(parent), date(2026, 3, 3));
    device.add_task("without a date");

    let today = || device.outline(TaskPlace::Today, TaskFilter::All);
    assert_eq!(today(), ["overdue", "parent", "..child", "today"]);
    // Its parent is not in this list.
    let upcoming = device.outline(TaskPlace::Upcoming, TaskFilter::All);
    assert_eq!(upcoming, ["soon", "child of soon", "later"]);

    let no_date = TaskEdit::Due {
        date: None,
        time: None,
    };
    device.edit_task(parent, vec![no_date]).unwrap();
    assert_eq!(today(), ["child", "overdue", "today"]);
}

#[test]
fn filters_and_counts() {
    let device = Device::new();
    let waiting = |id, title: &str, assignee_id| Task {
        assignee_id,
        delegate_id: Some(BOT),
        status: Status::InProgress,
        ..server_task(id, title)
    };
    device.pull(|changes| {
        changes.tasks = vec![
            waiting(50, "asks me", ME),
            waiting(51, "asks another", OTHER),
            waiting(52, "asks nobody", ME),
            server_task(53, "of another"),
            Task {
                assignee_id: ME,
                ..server_task(54, "mine")
            },
        ];
        changes.runs = vec![server_run(60, 50), server_run(61, 51)];
    });
    for (filter, titles) in [
        (
            TaskFilter::All,
            &[
                "asks me",
                "asks another",
                "asks nobody",
                "of another",
                "mine",
            ][..],
        ),
        (TaskFilter::Mine, &["mine"]),
        (
            TaskFilter::Bots,
            &["asks me", "asks another", "asks nobody"],
        ),
        (TaskFilter::Waiting, &["asks me"]),
    ] {
        let list = device.task_list(TaskPlace::Inbox, filter, TODAY).unwrap();
        assert_eq!(outline(&list.rows), titles);
        let counts = FilterCounts {
            all: 5,
            mine: 1,
            bots: 3,
            waiting: 1,
        };
        assert_eq!(list.counts, counts);
    }

    // The answer of a person ends the wait.
    device.pull(|changes| {
        changes.deleted = vec![Deleted {
            kind: EntityKind::Run,
            id: Uuid::from_u128(60),
        }];
    });
    assert_eq!(device.rows(TaskPlace::Inbox, TaskFilter::Waiting), []);
}

#[test]
fn a_change_that_ends_the_run_ends_the_wait() {
    for edit in [
        done(),
        status(Status::Draft, None),
        status(Status::Todo, None),
        TaskEdit::Delegate(None),
    ] {
        let device = Device::new();
        let project = device.add_project("P", None);
        device.accept_all();
        device.pull(|changes| {
            changes.projects = device.projects(WORKSPACE).unwrap();
            changes.tasks = vec![Task {
                project_id: Some(project),
                assignee_id: ME,
                delegate_id: Some(BOT),
                status: Status::InProgress,
                ..server_task(50, "a")
            }];
            changes.runs = vec![server_run(60, 50)];
        });
        let waiting = || {
            let board = device.board(project, TaskFilter::Waiting).unwrap();
            board.iter().map(|column| column.rows.len()).sum::<usize>()
        };
        assert_eq!(waiting(), 1);
        let text = format!("{edit:?}");
        device.edit_task(Uuid::from_u128(50), vec![edit]).unwrap();
        assert_eq!(waiting(), 0, "{text}");
    }
}

#[test]
fn a_filter_keeps_each_row_below_its_own_parent() {
    let device = Device::new();
    let a = device.add_task("a");
    let hidden = device.add_subtask("hidden", a);
    device.add_subtask("orphan", hidden);
    device.add_subtask("a.2", a);
    device.add_task("b");
    let to_bot = vec![TaskEdit::Delegate(Some(BOT))];
    device.edit_task(hidden, to_bot).unwrap();
    let mine = device.outline(TaskPlace::Inbox, TaskFilter::Mine);
    assert_eq!(mine, ["a", "..a.2", "orphan", "b"]);
}

#[test]
fn a_filter_keeps_the_order_by_due_date() {
    let device = Device::new();
    for (place, first) in [
        (TaskPlace::Upcoming, date(2026, 3, 3)),
        (TaskPlace::Today, date(2026, 2, 20)),
    ] {
        let day = |n: i32| first.checked_add(n.days()).unwrap();
        let parent = device.add_due("parent", None, day(0));
        device.add_due("child", Some(parent), day(2));
        device.add_due("other", None, day(1));
        let to_bot = vec![TaskEdit::Delegate(Some(BOT))];
        device.edit_task(parent, to_bot).unwrap();
        let all = device.outline(place, TaskFilter::All);
        assert_eq!(all, ["parent", "..child", "other"]);
        let mine = device.outline(place, TaskFilter::Mine);
        assert_eq!(mine, ["other", "child"]);
    }
}

#[test]
fn a_row_counts_its_subtasks_and_comments() {
    let device = Device::new();
    let task = device.add_task("a");
    let child = device.add_subtask("b", task);
    device.add_subtask("c", child);
    let closed = device.add_subtask("d", task);
    device.edit_task(closed, vec![done()]).unwrap();
    let deleted = device.add_subtask("e", task);
    device.delete_task(deleted).unwrap();
    for text in ["One", "Two", "Three"] {
        device.create_comment(task, text.into()).unwrap();
    }
    let last = device.comments(task).unwrap().pop().unwrap();
    device.delete_comment(last.id).unwrap();

    let rows = device.rows(TaskPlace::Inbox, TaskFilter::All);
    let counts = |row: &TaskRow| (row.subtasks, row.closed_subtasks, row.comments);
    let counts: Vec<_> = rows.iter().map(counts).collect();
    assert_eq!(counts, [(2, 1, 2), (1, 0, 0), (0, 0, 0)]);
}

#[test]
fn a_board_has_six_columns_in_order() {
    let device = Device::new();
    let p = device.add_project("P", None);
    let q = device.add_project("Q", Some(p));
    device.accept_all();
    let task = |id: u128, title: &str, status, closed: Option<&str>| Task {
        project_id: Some(p),
        status,
        closed_at: closed.map(|time| time.parse().unwrap()),
        ..server_task(id, title)
    };
    device.pull(|changes| {
        changes.projects = device.projects(WORKSPACE).unwrap();
        changes.tasks = vec![
            Task {
                project_id: Some(q),
                ..task(10, "in Q", Status::Todo, None)
            },
            task(11, "1", Status::Todo, None),
            task(12, "2", Status::Todo, None),
            Task {
                parent_task_id: Some(Uuid::from_u128(11)),
                ..task(13, "1.1", Status::Todo, None)
            },
            task(14, "failed", Status::Error, None),
            task(15, "first", Status::Done, Some("2026-03-01T01:00:00Z")),
            task(16, "last", Status::Done, Some("2026-03-01T03:00:00Z")),
            task(17, "second", Status::Done, Some("2026-03-01T02:00:00Z")),
        ];
    });
    let board = device.board(p, TaskFilter::All).unwrap();
    let columns: Vec<_> = board
        .iter()
        .map(|column| (column.status, outline(&column.rows).join(", ")))
        .collect();
    let expected = [
        (Status::Draft, ""),
        (Status::Todo, "1, 1.1, 2, in Q"),
        (Status::InProgress, ""),
        (Status::Error, "failed"),
        (Status::Done, "last, second, first"),
        (Status::Cancelled, ""),
    ];
    assert_eq!(
        columns,
        expected.map(|(status, rows)| (status, rows.into()))
    );

    let bots = device.board(p, TaskFilter::Bots).unwrap();
    assert_eq!(bots.len(), 6);
    assert!(bots.iter().all(|column| column.rows.is_empty()));
}

#[test]
fn a_drop_gives_the_order_on_screen() {
    let device = Device::new();
    let p = device.add_project("P", None);
    let q = device.add_project("Q", Some(p));
    for (project, name) in [(p, "a"), (p, "b"), (p, "c"), (q, "d"), (q, "e")] {
        let root = device.add_to(project, name);
        if name != "c" {
            let child = device.add_subtask(&format!("{name}1"), root);
            device.add_subtask(&format!("{name}11"), child);
            device.add_subtask(&format!("{name}2"), root);
        }
    }
    let place = TaskPlace::Project(p);
    let rows = device.rows(place, TaskFilter::All);
    let shape = |rows: &[TaskRow]| -> Vec<(Uuid, u32)> {
        rows.iter()
            .map(|row| (row.view.task.id, row.depth))
            .collect()
    };
    let screen = shape(&rows);
    let mut drops = 0;
    for (i, &(id, old)) in screen.iter().enumerate() {
        let below = screen[i + 1..].iter().take_while(|row| row.1 > old).count();
        let (moved, mut rest) = (&screen[i..=i + below], screen.clone());
        rest.drain(i..=i + below);
        for &(below, _) in moved {
            assert_eq!(drop_target(&rows, id, Some(below), 0), None);
        }
        for gap in 0..=rest.len() {
            let above = gap.checked_sub(1).map(|above| rest[above]);
            let least = rest.get(gap).map_or(0, |next| next.1);
            let most = above.map_or(0, |above| above.1 + 1);
            for depth in -1..=4 {
                let target = drop_target(&rows, id, above.map(|above| above.0), depth).unwrap();
                let wanted = u32::try_from(depth).unwrap_or(0).clamp(least, most);
                assert_eq!(target.depth, wanted);

                let mut expected = rest.clone();
                let block = moved.iter().map(|&(id, depth)| (id, depth - old + wanted));
                expected.splice(gap..gap, block);
                let mut shown = Vec::new();
                // The error takes the edit back.
                let undone: Result<(), Error> = device.write(|write| {
                    let fields = write.task_patch(id, WORKSPACE, target.edit)?;
                    write.run(WORKSPACE, &Command::UpdateTask { id, fields })?;
                    shown = lists::task_list(write, place, TaskFilter::All, TODAY)?.rows;
                    Err(Error::NotFound)
                });
                assert_eq!(undone, Err(Error::NotFound));
                assert_eq!(shape(&shown), expected, "{id} at {gap}, depth {depth}");
                drops += 1;
            }
        }
    }
    assert!(drops > 1000, "{drops}");
}

/// Drops a row of a list in place.
fn drop_row(device: &Device, filter: TaskFilter, id: Uuid, after: Option<Uuid>, depth: i32) {
    let rows = device.rows(TaskPlace::Inbox, filter);
    let target = drop_target(&rows, id, after, depth).unwrap();
    device.edit_task(id, vec![target.edit]).unwrap();
}

#[test]
fn a_drop_with_a_filter_keeps_hidden_siblings_in_order() {
    let device = Device::new();
    let [a, hidden_1, b, hidden_2, c] =
        ["a", "x", "b", "y", "c"].map(|title| device.add_task(title));
    let parent = device.add_task("parent");
    let [hidden_3, one, two] = ["z", "1", "2"].map(|title| device.add_subtask(title, parent));
    for hidden in [hidden_1, hidden_2, hidden_3, parent] {
        let to_bot = vec![TaskEdit::Delegate(Some(BOT))];
        device.edit_task(hidden, to_bot).unwrap();
    }
    let filter = TaskFilter::Mine;
    assert_eq!(
        device.outline(TaskPlace::Inbox, filter),
        ["a", "b", "c", "1", "2"]
    );

    drop_row(&device, filter, c, Some(a), 0);
    let all = || device.outline(TaskPlace::Inbox, TaskFilter::All);
    let start = ["a", "c", "x", "b", "y", "parent"];
    assert_eq!(all(), [&start[..], &["..z", "..1", "..2"]].concat());

    // Two rows with the same hidden parent stay siblings.
    let three = device.add_subtask("3", parent);
    drop_row(&device, filter, three, Some(one), 0);
    assert_eq!(all(), [&start[..], &["..z", "..1", "..3", "..2"]].concat());

    // Any other row goes after the last one without a parent.
    drop_row(&device, filter, a, Some(two), 0);
    let end = ["x", "b", "a", "y", "parent", "..z", "..1", "..3", "..2"];
    assert_eq!(all(), [&["c"], &end[..]].concat());
    drop_row(&device, filter, two, Some(b), 0);
    let end = ["x", "b", "2", "a", "y", "parent", "..z", "..1", "..3"];
    assert_eq!(all(), [&["c"], &end[..]].concat());
}

#[test]
fn a_drop_that_makes_no_sense_is_none() {
    let device = Device::new();
    device.pull_personal();
    let a = device.add_task("a");
    let child = device.add_subtask("a.1", a);
    let b = device.add_task("b");
    let [c, d] = ["c", "d"].map(|title| device.create_task(PERSONAL, new_task(title)).unwrap());
    let rows = device.rows(TaskPlace::Inbox, TaskFilter::All);
    assert_eq!(outline(&rows), ["a", "..a.1", "b", "c", "d"]);
    for (id, after) in [
        (a, Some(a)),
        (a, Some(child)),
        (UNKNOWN, None),
        (a, Some(UNKNOWN)),
        // Another workspace.
        (a, Some(c)),
        (a, Some(d)),
        (d, None),
        (d, Some(a)),
        (d, Some(child)),
    ] {
        assert_eq!(drop_target(&rows, id, after, 1), None, "{id} {after:?}");
    }

    // Where the workspaces meet, each one keeps its own rows.
    let top = drop_target(&rows, d, Some(b), 1).unwrap();
    let edit = put(None, None, Spot::First).remove(0);
    assert_eq!(top, DropTarget { depth: 0, edit });
    let end = drop_target(&rows, a, Some(b), 1).unwrap();
    let edit = put(None, Some(b), Spot::First).remove(0);
    assert_eq!(end, DropTarget { depth: 1, edit });
}

#[test]
fn a_drop_under_a_sub_project_moves_the_task_there() {
    let device = Device::new();
    let p = device.add_project("P", None);
    let q = device.add_project("Q", Some(p));
    let empty = device.add_project("Empty", Some(q));
    let a = device.add_to(p, "a");
    let b = device.add_to(q, "b");
    let drop = |place, id, after, depth| {
        let rows = device.rows(TaskPlace::Project(place), TaskFilter::All);
        drop_target(&rows, id, after, depth).unwrap().edit
    };
    let to = |project, parent, spot| put(Some(project), parent, spot).remove(0);
    assert_eq!(drop(p, a, Some(b), 0), to(q, None, Spot::After(b)));
    assert_eq!(drop(p, a, Some(b), 1), to(q, Some(b), Spot::First));
    // On top, the next row decides.
    assert_eq!(drop(p, b, None, 0), to(p, None, Spot::First));
    // Alone, it stays in its own project.
    let alone = device.add_to(empty, "c");
    assert_eq!(drop(empty, alone, None, 0), to(empty, None, Spot::First));
}

#[test]
fn a_drop_below_an_orphan_stays_in_its_project() {
    let device = Device::new();
    let p = device.add_project("P", None);
    let q = device.add_project("Q", Some(p));
    device.add_to(p, "a");
    let closed = device.add_to(q, "closed");
    let orphan = device.add_subtask("orphan", closed);
    device.edit_task(closed, vec![done()]).unwrap();
    let b = device.add_to(q, "b");
    let rows = device.rows(TaskPlace::Project(p), TaskFilter::All);
    let target = drop_target(&rows, b, Some(orphan), 0).unwrap();
    assert_eq!(target.edit, put(Some(q), None, Spot::First).remove(0));
}

#[test]
fn add_task_goes_where_the_list_is() {
    let device = Device::new();
    let add = |place, status| device.client.add_task(place, "new".into(), status, TODAY);
    let inbox = TaskPlace::Inbox;
    assert_eq!(add(inbox, Status::Todo), Err(Error::NotFound));
    device.pull_personal();
    let project = device.add_project("P", None);
    device.add_to(project, "old");
    for (place, due, home) in [
        (inbox, None, None),
        (TaskPlace::Today, Some(TODAY), None),
        (TaskPlace::Upcoming, Some(date(2026, 3, 2)), None),
        (TaskPlace::Project(project), None, Some(project)),
    ] {
        for status in [Status::Draft, Status::Todo, Status::InProgress] {
            let id = add(place, status).unwrap();
            let task = device.task(id).unwrap().task;
            let workspace = home.map_or(PERSONAL, |_| WORKSPACE);
            assert_eq!(
                (
                    task.workspace_id,
                    task.project_id,
                    task.due_date,
                    task.status
                ),
                (workspace, home, due, status)
            );
            let rows = device.rows(place, TaskFilter::All);
            assert_eq!(rows.last().unwrap().view.task.id, id);
        }
    }
    let unknown = add(TaskPlace::Project(UNKNOWN), Status::Todo);
    assert_eq!(unknown, Err(Error::NotFound));
}

#[test]
fn the_undo_of_a_close_brings_everything_back() {
    let device = Device::new();
    let [task, other, waiting] = ["a", "b", "c"].map(|title| device.add_task(title));
    let draft = |title| NewTask {
        status: Status::Draft,
        ..new_task(title)
    };
    let next = device.create_task(WORKSPACE, draft("next")).unwrap();
    let blocked = device.create_task(WORKSPACE, draft("blocked")).unwrap();
    for (from, to) in [
        (task, next),
        (task, blocked),
        (other, blocked),
        (task, waiting),
    ] {
        device.create_link(from, waits(to)).unwrap();
    }
    let all = [task, next, blocked, waiting];
    let shown = || all.map(|id| device.task(id).unwrap().task);
    let statuses = || shown().map(|task| task.status);
    let reason = || CloseReason {
        kind: CloseKind::Completed,
        url: None,
        note: None,
        other_task_id: None,
    };
    for old in [
        Status::Draft,
        Status::Todo,
        Status::InProgress,
        Status::Error,
    ] {
        // A draft cannot fail.
        for step in [Status::Todo, old] {
            device.edit_task(task, vec![status(step, None)]).unwrap();
        }
        let before = shown();
        let undo = device.close_task(task, Status::Done, reason()).unwrap();
        let closed = [Status::Done, Status::Todo, Status::Draft, Status::Todo];
        assert_eq!(statuses(), closed);
        assert_eq!(
            undo.iter().map(|undo| undo.id).collect::<Vec<_>>(),
            [task, next]
        );
        for Undo { id, edit } in undo {
            device.edit_task(id, vec![edit]).unwrap();
        }
        assert_eq!(shown(), before);
    }

    let queue = device.queue();
    let refused = device.close_task(task, Status::Todo, reason());
    assert_eq!(code(refused), "close_reason_on_open_task");
    let unknown = device.close_task(UNKNOWN, Status::Done, reason());
    assert_eq!(unknown, Err(Error::NotFound));
    assert_eq!(device.queue(), queue);
}

#[test]
fn a_schedule_keeps_the_hour_and_can_be_undone() {
    let device = Device::new();
    let time = |text: &str| -> Timestamp { text.parse().unwrap() };
    let timed = device.add_due("timed", None, date(2026, 3, 28));
    let at_nine = TaskEdit::Due {
        date: Some(date(2026, 3, 28)),
        time: Some(time("2026-03-28T08:00:00Z")),
    };
    device.edit_task(timed, vec![at_nine]).unwrap();
    let plain = device.add_task("plain");
    let ids = vec![timed, plain];
    let due = |id| {
        let task = device.task(id).unwrap().task;
        (task.due_date, task.due_time)
    };
    let before = [due(timed), due(plain)];
    let schedule =
        |ids: &[Uuid], day, zone: &str| device.schedule_tasks(ids.to_vec(), day, zone.to_owned());

    // Europe moves its clocks on the 29th.
    let day = Some(date(2026, 3, 30));
    for (date, expected) in [
        (
            day,
            [(day, Some(time("2026-03-30T07:00:00Z"))), (day, None)],
        ),
        (None, [(None, None); 2]),
    ] {
        let scheduled = schedule(&ids, date, "Europe/Paris").unwrap();
        assert_eq!([due(timed), due(plain)], expected);
        assert_eq!(scheduled.iter().map(|s| s.id).collect::<Vec<_>>(), ids);
        for Undo { id, edit } in scheduled {
            device.edit_task(id, vec![edit]).unwrap();
        }
        assert_eq!([due(timed), due(plain)], before);
    }

    let queue = device.queue();
    for zone in ["", "Europe/Atlantis"] {
        assert_eq!(code(schedule(&ids, day, zone)), "invalid");
    }
    assert_eq!(device.queue(), queue);
    // A repeated id has one undo, with the first value.
    let twice = schedule(&[timed, timed], day, "UTC").unwrap();
    assert_eq!(twice.len(), 1);
    device
        .edit_task(timed, vec![twice[0].edit.clone()])
        .unwrap();
    assert_eq!(due(timed), before[0]);
    let queue = device.queue();
    let unknown = schedule(&[timed, UNKNOWN], day, "UTC");
    assert_eq!(unknown, Err(Error::NotFound));
    assert_eq!([due(timed), due(plain)], before);
    assert_eq!(device.queue(), queue);
}
