//! Clients against a real server, over TCP.

// clippy.toml allows `unwrap` only inside `#[test]` functions, not in their helpers.
#![allow(clippy::unwrap_used)]

#[path = "../../server/tests/common/mod.rs"]
mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
    net::SocketAddr,
    ops::Deref,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::StatusCode,
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use common::App;
use dorure_core::sync::{
    Change, Client, Error, LabelEdit, Listener, ProjectEdit, Spot, TaskEdit, TaskQuery,
};
use dorure_domain::{
    CloseKind, CloseReason, LinkKind, NewLabel, NewLink, NewProject, NewTask, Reminder, Status,
    TaskDate, TaskView,
};
use jiff::{Timestamp, civil::Date};
use proptest::{prelude::*, test_runner::TestRunner};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, watch},
    task::JoinSet,
    time::{Instant, timeout},
};
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";

/// What goes wrong with the next requests.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    /// The server applies a push, and its answer gets lost.
    LostAnswer,
    /// The server applies a push and never answers.
    Hang,
    NoPull,
    /// The answer to a pull takes a while to arrive.
    SlowPull,
    /// A pull takes a while to reach the server.
    LatePull,
    /// Something in front of the server refuses everything, and not in the shape of the server.
    Proxy,
    /// Something in front of the server asks for a sign-in of its own, on each path with this end.
    Login(&'static str),
    /// A push gets an answer without results.
    NoResults,
    /// It takes one operation at a time, and none with the text "too big".
    Small,
}

struct Server {
    app: App,
    address: SocketAddr,
    fault: Arc<Mutex<Fault>>,
    /// How many requests the fault caught.
    caught: watch::Receiver<u32>,
    /// The path of the workspace of Olive, where Basil is a member.
    workspace: String,
    id: Uuid,
    basil: Value,
}

async fn listen(router: Router) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    address
}

async fn intercept(
    fault: Fault,
    caught: &watch::Sender<u32>,
    request: Request,
    next: Next,
) -> Response {
    let is_push = request.uri().path().ends_with("/push");
    let is_pull = request.uri().path().ends_with("/pull");
    match fault {
        Fault::LostAnswer if is_push => {
            assert_eq!(next.run(request).await.status(), StatusCode::OK);
            caught.send_modify(|count| *count += 1);
            // The connection breaks before the body.
            let cut = async { Err::<&str, _>(std::io::Error::other("cut")) };
            Body::from_stream(futures_util::stream::once(cut)).into_response()
        }
        Fault::Hang if is_push => {
            assert_eq!(next.run(request).await.status(), StatusCode::OK);
            caught.send_modify(|count| *count += 1);
            std::future::pending().await
        }
        Fault::NoPull if is_pull => {
            caught.send_modify(|count| *count += 1);
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
        Fault::SlowPull if is_pull => {
            let answer = next.run(request).await;
            caught.send_modify(|count| *count += 1);
            tokio::time::sleep(Duration::from_millis(1500)).await;
            answer
        }
        Fault::LatePull if is_pull => {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            next.run(request).await
        }
        Fault::Proxy => (StatusCode::BAD_REQUEST, "<h1>Bad request</h1>").into_response(),
        Fault::Login(end) if request.uri().path().ends_with(end) => {
            caught.send_modify(|count| *count += 1);
            (StatusCode::UNAUTHORIZED, "<h1>Sign in</h1>").into_response()
        }
        Fault::NoResults if is_push => r#"{"results": []}"#.into_response(),
        Fault::Small if is_push => {
            let (parts, body) = request.into_parts();
            let body = to_bytes(body, usize::MAX).await.unwrap();
            let push: Value = serde_json::from_slice(&body).unwrap();
            let operations = push["operations"].as_array().unwrap();
            if operations.len() > 1 || operations[0].to_string().contains("too big") {
                caught.send_modify(|count| *count += 1);
                return StatusCode::PAYLOAD_TOO_LARGE.into_response();
            }
            next.run(Request::from_parts(parts, body.into())).await
        }
        _ => next.run(request).await,
    }
}

impl Server {
    async fn new(pool: PgPool) -> Self {
        // Each operation is a commit, and a test does not need to survive a power cut. The first
        // statement is for the connections to come.
        sqlx::raw_sql(
            "DO $$ BEGIN
                EXECUTE format('ALTER DATABASE %I SET synchronous_commit = off', current_database());
             END $$;
             SET synchronous_commit = off",
        )
        .execute(&pool)
        .await
        .unwrap();
        let app = App::new(pool);
        let workspace = app.workspace(OLIVE).await;
        let basil = app.member(&workspace, BASIL, "member").await;
        let fault = Arc::new(Mutex::new(Fault::None));
        let (caught, catches) = watch::channel(0);
        let state = (fault.clone(), Arc::new(caught));
        let router = app.router.clone().layer(from_fn(move |request, next| {
            let (fault, caught) = state.clone();
            async move {
                let fault = *fault.lock().unwrap();
                intercept(fault, &caught, request, next).await
            }
        }));
        // Behind a path, like behind a reverse proxy.
        let address = listen(Router::new().nest("/dorure", router)).await;
        Self {
            address,
            fault,
            caught: catches,
            id: workspace.rsplit('/').next().unwrap().parse().unwrap(),
            workspace,
            basil,
            app,
        }
    }

    fn set(&self, fault: Fault) {
        *self.fault.lock().unwrap() = fault;
    }

    async fn device(&self, email: &str) -> Device {
        self.device_at(self.address, email).await
    }

    async fn device_at(&self, address: SocketAddr, email: &str) -> Device {
        let folder = tempfile::tempdir().unwrap();
        let url = format!("http://{address}/dorure/");
        let token = self.app.session(email).await;
        let client = open(&folder, &url, &token);
        Device {
            folder,
            url,
            token,
            workspace: self.id,
            client,
        }
    }

    /// A device that has everything.
    async fn synced(&self, email: &str) -> Device {
        let device = self.device(email).await;
        device.sync().await.unwrap();
        device
    }

    /// The titles of the tasks on the server.
    async fn titles(&self) -> Vec<String> {
        let path = format!("{}/tasks", self.workspace);
        let (status, tasks) = self.app.call("GET", &path, OLIVE, None).await;
        assert_eq!(status, StatusCode::OK, "{tasks}");
        let titles = tasks.as_array().unwrap().iter().map(|task| &task["title"]);
        titles.map(|title| title.as_str().unwrap().into()).collect()
    }
}

fn open(folder: &tempfile::TempDir, url: &str, token: &str) -> Arc<Client> {
    let path = folder.path().join("dorure.db").display().to_string();
    Client::open(path, url.into(), token.into()).unwrap()
}

struct Device {
    folder: tempfile::TempDir,
    url: String,
    token: String,
    workspace: Uuid,
    client: Arc<Client>,
}

impl Deref for Device {
    type Target = Client;

    fn deref(&self) -> &Client {
        &self.client
    }
}

impl Device {
    fn restart(self) -> Self {
        let Self {
            folder,
            url,
            token,
            workspace,
            client,
        } = self;
        drop(client);
        let client = open(&folder, &url, &token);
        Self {
            folder,
            url,
            token,
            workspace,
            client,
        }
    }

    fn add_task(&self, title: &str) -> Uuid {
        self.create_task(self.workspace, new_task(title)).unwrap()
    }

    fn all(&self) -> Vec<TaskView> {
        let query = TaskQuery {
            workspace_id: Some(self.workspace),
            ..TaskQuery::default()
        };
        self.tasks(query).unwrap()
    }

    fn titles(&self) -> Vec<String> {
        self.all().into_iter().map(|view| view.task.title).collect()
    }

    fn title(&self, id: Uuid) -> String {
        self.task(id).unwrap().task.title
    }

    fn rejected(&self) -> Vec<String> {
        let rejections = self.rejections().unwrap().into_iter();
        rejections.map(|rejection| rejection.code).collect()
    }

    /// Runs the loop in a task of its own.
    fn start(&self) -> tokio::task::JoinHandle<Result<(), Error>> {
        let client = self.client.clone();
        tokio::spawn(async move { client.run().await })
    }

    /// Everything that shows, by kind and id. Labels of a task have no order here.
    fn everything(&self) -> BTreeMap<(&'static str, Uuid), Value> {
        let mut rows = BTreeMap::new();
        let mut add = |kind, id, mut row: Value| {
            for field in ["label_ids", "out_of_scope_label_ids"] {
                if let Some(ids) = row.get_mut(field).and_then(Value::as_array_mut) {
                    ids.sort_by_key(ToString::to_string);
                }
            }
            rows.insert((kind, id), row);
        };
        for project in self.projects(self.workspace).unwrap() {
            add("project", project.id, json!(project));
        }
        for label in self.labels(self.workspace).unwrap() {
            add("label", label.id, json!(label));
        }
        for view in self.all() {
            let id = view.task.id;
            for link in self.links(id).unwrap() {
                add("link", link.id, json!(link));
            }
            for comment in self.comments(id).unwrap() {
                add("comment", comment.id, json!(comment));
            }
            add("task", id, json!(view));
        }
        rows
    }

    /// What a sync does not change when nobody else wrote: everything but the times and ids that
    /// the server sets, and the links that it makes for a close reason.
    fn effects(&self) -> BTreeSet<String> {
        let everything = self.everything();
        let reasons: BTreeSet<_> = self
            .all()
            .into_iter()
            .filter_map(|view| Some((view.task.id, view.task.close_reason?.other_task_id?)))
            .map(|(task, other)| [task, other].map(|id| json!(id).to_string()))
            .collect();
        let rows = everything.into_iter().filter_map(|((kind, _), mut row)| {
            if kind == "link" {
                let ends = ["source_task_id", "target_task_id"].map(|end| row[end].to_string());
                if row["kind"] == json!(LinkKind::SupersededBy) && reasons.contains(&ends) {
                    return None;
                }
                row["id"].take();
            }
            // The server makes the id of a series.
            for time in ["created_at", "updated_at", "series_id"] {
                row[time].take();
            }
            for time in ["closed_at", "archived_at", "edited_at"] {
                row[time] = json!(!row[time].is_null());
            }
            Some(format!("{kind} {row}"))
        });
        rows.collect()
    }
}

fn new_task(title: &str) -> NewTask {
    serde_json::from_value(json!({"title": title})).unwrap()
}

fn title(text: &str) -> Vec<TaskEdit> {
    vec![TaskEdit::Title(text.into())]
}

fn under(parent: Uuid) -> Vec<TaskEdit> {
    vec![TaskEdit::Move {
        project_id: None,
        parent_task_id: Some(parent),
        spot: Spot::Last,
    }]
}

/// Waits until the clock has moved on, so that the next change is later than those before it. A
/// pull can leave the clock of a device one millisecond ahead.
fn later() {
    let start = Timestamp::now().as_millisecond();
    while Timestamp::now().as_millisecond() < start + 3 {
        std::thread::yield_now();
    }
}

async fn within<T>(seconds: u64, future: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(seconds);
    timeout(limit, future).await.expect("in time")
}

struct Heard(mpsc::UnboundedSender<Change>);

impl Listener for Heard {
    fn changed(&self, change: Change) {
        let _ = self.0.send(change);
    }
}

fn hear(client: &Client) -> mpsc::UnboundedReceiver<Change> {
    let (sender, receiver) = mpsc::unbounded_channel();
    client.subscribe(Arc::new(Heard(sender)));
    receiver
}

/// Waits for a change after which the condition holds.
async fn until(heard: &mut mpsc::UnboundedReceiver<Change>, condition: impl Fn() -> bool) {
    while !condition() {
        heard.recv().await.unwrap();
    }
}

/// TCP in front of the server, which can go away.
struct Proxy {
    address: SocketAddr,
    up: watch::Sender<bool>,
    /// Leaves the connections open, but nothing comes through them any more.
    freeze: watch::Sender<()>,
    /// How many connections came.
    accepted: watch::Receiver<u32>,
}

impl Proxy {
    async fn new(server: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (up, mut state) = watch::channel(true);
        let (count, accepted) = watch::channel(0);
        let freeze = watch::Sender::new(());
        let freezes = freeze.clone();
        tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    changed = state.changed() => match changed {
                        Ok(()) => connections.abort_all(),
                        Err(_) => return,
                    },
                    stream = listener.accept() => {
                        let (mut stream, _) = stream.unwrap();
                        count.send_modify(|count| *count += 1);
                        if *state.borrow() {
                            let mut frozen = freezes.subscribe();
                            connections.spawn(async move {
                                let mut server = TcpStream::connect(server).await.unwrap();
                                tokio::select! {
                                    _ = tokio::io::copy_bidirectional(&mut stream, &mut server) => {}
                                    Ok(()) = frozen.changed() => std::future::pending().await,
                                }
                            });
                        }
                    }
                }
            }
        });
        Self {
            address,
            up,
            freeze,
            accepted,
        }
    }

    /// Waits for more connections.
    async fn accept(&mut self, more: u32) {
        let wanted = *self.accepted.borrow() + more;
        self.accepted
            .wait_for(|count| *count >= wanted)
            .await
            .unwrap();
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_last_edit_of_a_field_wins_in_both_sync_orders(pool: PgPool) {
    let server = Server::new(pool).await;
    // Two people, then two devices of one person.
    for other in [BASIL, OLIVE] {
        for first_syncs_first in [true, false] {
            let (a, b) = (server.synced(OLIVE).await, server.synced(other).await);
            let task = a.add_task("Paint");
            a.sync().await.unwrap();
            b.sync().await.unwrap();

            later();
            a.edit_task(
                task,
                vec![TaskEdit::Title("Paint A".into()), TaskEdit::Priority(1)],
            )
            .unwrap();
            later();
            b.edit_task(task, title("Paint B")).unwrap();
            let order = if first_syncs_first {
                [&a, &b, &a]
            } else {
                [&b, &a, &b]
            };
            for device in order {
                device.sync().await.unwrap();
            }
            for device in [&a, &b] {
                let task = device.task(task).unwrap().task;
                assert_eq!((task.title.as_str(), task.priority), ("Paint B", 1));
                assert_eq!(device.rejected(), [""; 0]);
            }
            assert_eq!(a.everything(), b.everything());
        }
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_replayed_batch_settles(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    let task = device.add_task("Paint");
    server.set(Fault::LostAnswer);
    let lost = device.sync().await;
    assert!(matches!(lost, Err(Error::Offline { .. })), "{lost:?}");
    assert_eq!(server.titles().await, ["Paint"]);
    assert_eq!(device.pending_count(), Ok(1));
    assert_eq!(device.titles(), ["Paint"]);

    server.set(Fault::None);
    device.edit_task(task, title("Paint it")).unwrap();
    device.sync().await.unwrap();
    assert_eq!(device.pending_count(), Ok(0));
    assert_eq!(device.rejected(), [""; 0]);
    assert_eq!(server.titles().await, ["Paint it"]);
    assert_eq!(device.titles(), ["Paint it"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_dropped_sync_leaves_the_queue_and_the_lock_free(pool: PgPool) {
    let mut server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    device.add_task("Paint");
    server.set(Fault::Hang);
    tokio::select! {
        done = device.sync() => panic!("{done:?}"),
        _ = server.caught.changed() => {}
    }
    assert!(!device.is_offline());
    assert_eq!(device.pending_count(), Ok(1));
    server.set(Fault::None);
    within(10, device.sync()).await.unwrap();
    assert_eq!(device.pending_count(), Ok(0));
    assert_eq!(server.titles().await, ["Paint"]);
    assert_eq!(device.titles(), ["Paint"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_restart_between_push_and_pull_keeps_the_change(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    let task = device.add_task("Paint");
    server.set(Fault::NoPull);
    let failed = device.sync().await;
    assert!(matches!(failed, Err(Error::Server { .. })), "{failed:?}");
    assert_eq!(device.pending_count(), Ok(0));

    let device = device.restart();
    assert_eq!(device.titles(), ["Paint"]);
    device.edit_task(task, title("Paint it")).unwrap();
    server.set(Fault::None);
    device.sync().await.unwrap();
    assert_eq!(device.titles(), ["Paint it"]);
    assert_eq!(server.titles().await, ["Paint it"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_cycle_is_rolled_back_locally(pool: PgPool) {
    let server = Server::new(pool).await;
    let (a, b) = (server.synced(OLIVE).await, server.synced(BASIL).await);
    let (x, y) = (a.add_task("X"), a.add_task("Y"));
    a.sync().await.unwrap();
    b.sync().await.unwrap();

    a.edit_task(x, under(y)).unwrap();
    b.edit_task(y, under(x)).unwrap();
    b.edit_task(y, title("Y of B")).unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(b.rejected(), ["cycle"]);
    assert_eq!(a.rejected(), [""; 0]);
    let parent = |id| b.task(id).unwrap().task.parent_task_id;
    assert_eq!((parent(x), parent(y)), (Some(y), None));
    assert_eq!(b.title(y), "Y of B");
    assert_eq!(a.everything(), b.everything());
    assert_eq!(b.everything(), server.synced(BASIL).await.everything());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_refused_batch_goes_one_by_one(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    for title in ["a", "too big", "b", "c"] {
        device.add_task(title);
    }
    server.set(Fault::Small);
    device.sync().await.unwrap();
    // The batch, and the one that is too big alone.
    assert_eq!(*server.caught.borrow(), 2);
    assert_eq!(device.pending_count(), Ok(0));
    assert_eq!(server.titles().await, ["a", "b", "c"]);
    assert_eq!(device.titles(), ["a", "b", "c"]);
    let rejections = device.rejections().unwrap();
    assert_eq!(rejections.len(), 1);
    assert!(rejections[0].command.contains("too big"));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_edit_during_a_slow_pull_keeps_its_time(pool: PgPool) {
    let mut server = Server::new(pool).await;
    let (a, b) = (server.synced(OLIVE).await, server.synced(BASIL).await);
    let task = a.add_task("Paint");
    a.sync().await.unwrap();
    b.sync().await.unwrap();

    server.set(Fault::SlowPull);
    let client = a.client.clone();
    let pulling = tokio::spawn(async move { client.sync().await });
    within(10, server.caught.changed()).await.unwrap();
    server.set(Fault::None);
    later();
    b.edit_task(task, title("Paint B")).unwrap();
    b.sync().await.unwrap();
    later();
    a.edit_task(task, title("Paint A")).unwrap();
    within(10, pulling).await.unwrap().unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.title(task), "Paint A");
    assert_eq!(server.titles().await, ["Paint A"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_late_pull_does_not_put_the_clock_ahead(pool: PgPool) {
    let server = Server::new(pool).await;
    let (a, b) = (server.synced(OLIVE).await, server.device(BASIL).await);
    let task = a.add_task("Paint");
    a.sync().await.unwrap();
    b.sync().await.unwrap();

    server.set(Fault::LatePull);
    a.sync().await.unwrap();
    server.set(Fault::None);
    a.edit_task(task, title("Paint A")).unwrap();
    later();
    b.edit_task(task, title("Paint B")).unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(a.title(task), "Paint B");
    assert_eq!(server.titles().await, ["Paint B"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_wake_leaves_dead_connections(pool: PgPool) {
    let server = Server::new(pool).await;
    let a = server.synced(OLIVE).await;
    let mut proxy = Proxy::new(server.address).await;
    let b = server.device_at(proxy.address, BASIL).await;
    let mut heard = hear(&b);
    let running = b.start();
    // The request, then the socket.
    within(10, proxy.accept(2)).await;
    a.add_task("Paint");
    a.sync().await.unwrap();
    within(10, until(&mut heard, || b.titles() == ["Paint"])).await;

    proxy.freeze.send_replace(());
    a.add_task("Clean");
    a.sync().await.unwrap();
    // The first sync hangs, and a wake does not wait for it.
    b.add_task("Dry");
    b.wake();
    within(10, until(&mut heard, || b.titles().len() == 3)).await;
    b.stop();
    assert_eq!(within(5, running).await.unwrap(), Ok(()));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_refusal_of_a_proxy_keeps_the_queue(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    device.add_task("a");
    device.add_task("b");
    server.set(Fault::Proxy);
    let failed = device.sync().await;
    assert!(matches!(failed, Err(Error::Server { .. })), "{failed:?}");
    assert_eq!(device.pending_count(), Ok(2));
    assert_eq!(device.rejected(), [""; 0]);
    assert_eq!(device.titles(), ["a", "b"]);
    server.set(Fault::None);
    device.sync().await.unwrap();
    assert_eq!(server.titles().await, ["a", "b"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_answer_that_settles_nothing_is_an_error(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    device.add_task("Paint");
    server.set(Fault::NoResults);
    let failed = within(10, device.sync()).await;
    assert!(matches!(failed, Err(Error::Server { .. })), "{failed:?}");
    assert_eq!(device.pending_count(), Ok(1));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_longest_text_reaches_the_server(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    device.add_task("a");
    let big = device.add_task("big");
    // Just below the limit of the store. Each quote takes two bytes on the way.
    let text = "\"".repeat(749_000);
    let edits = vec![TaskEdit::Description(text.clone())];
    device.edit_task(big, edits).unwrap();
    device.add_task("b");
    device.sync().await.unwrap();
    assert_eq!(device.pending_count(), Ok(0));
    assert_eq!(device.rejections().unwrap().len(), 0);
    assert_eq!(server.titles().await, ["a", "big", "b"]);
    assert_eq!(device.task(big).unwrap().task.description_md, text);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_long_queue_goes_in_batches(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    let titles: Vec<String> = (0..250).map(|i| format!("Task {i}")).collect();
    for title in &titles {
        device.add_task(title);
    }
    device.sync().await.unwrap();
    assert_eq!(device.pending_count(), Ok(0));
    assert_eq!(server.titles().await, titles);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_ended_token_stops_sync_and_keeps_the_queue(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    let running = device.start();
    device.add_task("Paint");
    sqlx::query("DELETE FROM tokens")
        .execute(&server.app.pool)
        .await
        .unwrap();
    // It can take the first change with it, but not this one.
    device.add_task("Clean");
    assert_eq!(within(30, running).await.unwrap(), Err(Error::Unauthorized));
    assert_eq!(device.sync().await, Err(Error::Unauthorized));
    assert!(device.pending_count().unwrap() > 0);
    assert_eq!(device.titles(), ["Paint", "Clean"]);
    assert_eq!(device.rejected(), [""; 0]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_the_server_ends_a_session(pool: PgPool) {
    let mut server = Server::new(pool).await;
    let device = server.device(OLIVE).await;
    let mut heard = hear(&device);
    server.set(Fault::Login(""));
    let failed = device.sync().await;
    assert!(matches!(failed, Err(Error::Server { .. })), "{failed:?}");
    let running = device.start();
    // Everything, then only the socket.
    for end in ["", "/ws"] {
        server.set(Fault::Login(end));
        let wanted = *server.caught.borrow() + 2;
        device.wake();
        within(10, server.caught.wait_for(|count| *count >= wanted))
            .await
            .unwrap();
        assert!(!running.is_finished(), "{end}");
    }
    server.set(Fault::None);
    device.add_task("Paint");
    within(10, until(&mut heard, || device.pending_count() == Ok(0))).await;

    sqlx::query("DELETE FROM tokens")
        .execute(&server.app.pool)
        .await
        .unwrap();
    device.add_task("Clean");
    assert_eq!(within(30, running).await.unwrap(), Err(Error::Unauthorized));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn offline_keeps_the_queue(pool: PgPool) {
    let server = Server::new(pool).await;
    // Nothing listens there once the listener is dropped.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let nowhere = server.device_at(address, OLIVE).await;
    let error = nowhere.sync().await.unwrap_err();
    assert!(matches!(error, Error::Offline { .. }), "{error:?}");
    assert!(!format!("{error:?} {error}").contains(&nowhere.token));

    let proxy = Proxy::new(server.address).await;
    let device = server.device_at(proxy.address, OLIVE).await;
    device.sync().await.unwrap();
    device.add_task("Paint");
    proxy.up.send_replace(false);
    let error = device.sync().await.unwrap_err();
    assert!(matches!(error, Error::Offline { .. }), "{error:?}");
    assert_eq!(device.pending_count(), Ok(1));
    assert_eq!(device.titles(), ["Paint"]);
    proxy.up.send_replace(true);
    device.sync().await.unwrap();
    assert_eq!(server.titles().await, ["Paint"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_failed_sync_is_offline_until_a_good_one(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    let mut heard = hear(&device);
    let connection = Change {
        connection: true,
        ..Change::default()
    };
    assert!(!device.is_offline());

    server.set(Fault::NoPull);
    device.sync().await.unwrap_err();
    assert!(device.is_offline());
    assert_eq!(heard.try_recv().as_ref(), Ok(&connection));
    device.sync().await.unwrap_err();
    assert!(device.is_offline());
    assert!(heard.try_recv().is_err());

    server.set(Fault::None);
    device.sync().await.unwrap();
    assert!(!device.is_offline());
    assert_eq!(heard.try_recv().as_ref(), Ok(&connection));
    device.sync().await.unwrap();
    assert!(heard.try_recv().is_err());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_ended_token_or_a_broken_store_is_not_offline(pool: PgPool) {
    let server = Server::new(pool).await;
    let online = server.synced(OLIVE).await;
    let offline = server.synced(OLIVE).await;
    server.set(Fault::NoPull);
    offline.sync().await.unwrap_err();
    server.set(Fault::None);
    sqlx::query("DELETE FROM tokens")
        .execute(&server.app.pool)
        .await
        .unwrap();
    for (device, before) in [(online, false), (offline, true)] {
        let mut heard = hear(&device);
        assert_eq!(device.sync().await, Err(Error::Unauthorized));
        assert_eq!(device.is_offline(), before);
        assert!(!device.is_broken());
        assert!(heard.try_recv().is_err());
        rusqlite::Connection::open(device.folder.path().join("dorure.db"))
            .unwrap()
            .execute_batch("DROP TABLE operations")
            .unwrap();
        let failed = device.sync().await;
        assert!(matches!(failed, Err(Error::Storage { .. })), "{failed:?}");
        assert_eq!(device.is_offline(), before);
        assert!(device.is_broken());
        assert!(heard.try_recv().unwrap().connection);
        assert!(heard.try_recv().is_err());
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_removed_member_keeps_their_text(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(BASIL).await;
    let task = device.add_task("Paint");
    device.sync().await.unwrap();
    device
        .create_comment(task, "Three litres of blue".into())
        .unwrap();
    let path = format!(
        "{}/members/{}",
        server.workspace,
        server.basil.as_str().unwrap()
    );
    let (status, _) = server.app.call("DELETE", &path, OLIVE, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    device.sync().await.unwrap();
    assert_eq!(device.workspaces().unwrap(), []);
    assert_eq!(device.titles(), [""; 0]);
    assert_eq!(device.pending_count(), Ok(0));
    let rejections = device.rejections().unwrap();
    assert_eq!(rejections.len(), 1);
    assert_eq!(rejections[0].code, "not_found");
    assert!(rejections[0].command.contains("Three litres of blue"));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn run_brings_changes_without_polling(pool: PgPool) {
    let server = Server::new(pool).await;
    let (a, b) = (server.synced(OLIVE).await, server.device(BASIL).await);
    let mut heard = hear(&b);
    let running = b.start();
    within(
        10,
        until(&mut heard, || !b.workspaces().unwrap().is_empty()),
    )
    .await;
    a.add_task("Paint");
    a.sync().await.unwrap();
    within(5, until(&mut heard, || b.titles() == ["Paint"])).await;

    // A local change goes out on its own, also while the app syncs by hand.
    b.add_task("Clean");
    b.sync().await.unwrap();
    b.add_task("Dry");
    within(5, until(&mut heard, || b.pending_count() == Ok(0))).await;
    assert_eq!(server.titles().await, ["Paint", "Clean", "Dry"]);

    b.stop();
    assert_eq!(within(5, running).await.unwrap(), Ok(()));
    // One that comes before the first poll counts too, and an old one does not.
    let run = Box::pin(b.run());
    b.stop();
    assert_eq!(within(5, run).await, Ok(()));
    let again = b.start();
    a.add_task("Rest");
    a.sync().await.unwrap();
    within(5, until(&mut heard, || b.titles().len() == 4)).await;
    b.stop();
    assert_eq!(within(5, again).await.unwrap(), Ok(()));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn run_reconnects(pool: PgPool) {
    let server = Server::new(pool).await;
    let a = server.synced(OLIVE).await;
    let mut proxy = Proxy::new(server.address).await;
    let b = server.device_at(proxy.address, BASIL).await;
    let mut heard = hear(&b);
    let running = b.start();
    // The request, then the socket.
    within(10, proxy.accept(2)).await;
    within(
        10,
        until(&mut heard, || !b.workspaces().unwrap().is_empty()),
    )
    .await;
    // The socket can be dead after a pause of the app, so a wake opens another one.
    b.wake();
    within(5, proxy.accept(1)).await;

    proxy.up.send_replace(false);
    a.add_task("Paint");
    a.sync().await.unwrap();
    within(20, proxy.accept(1)).await;
    proxy.up.send_replace(true);
    within(20, until(&mut heard, || b.titles() == ["Paint"])).await;
    // Only a notice brings this one, so the socket is open again and the waits start over.
    a.add_task("Clean");
    a.sync().await.unwrap();
    within(20, until(&mut heard, || b.titles().len() == 2)).await;

    // The waits are 1, 2 and 4 seconds, so without the wake the next try is 8 seconds away.
    proxy.up.send_replace(false);
    within(30, proxy.accept(3)).await;
    a.add_task("Dry");
    a.sync().await.unwrap();
    proxy.up.send_replace(true);
    let start = Instant::now();
    b.wake();
    within(20, until(&mut heard, || b.titles().len() == 3)).await;
    assert!(start.elapsed() < Duration::from_secs(5));

    b.stop();
    assert_eq!(within(5, running).await.unwrap(), Ok(()));
}

/// The cascades that a random script seldom reaches.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_cascade_shows_the_same_before_and_after_a_sync(pool: PgPool) {
    let server = Server::new(pool).await;
    let device = server.synced(OLIVE).await;
    let project = |name: &str, parent: Option<Uuid>| {
        let new = json!({"name": name, "parent_id": parent});
        let new = serde_json::from_value(new).unwrap();
        device.create_project(server.id, new).unwrap()
    };
    let waits = |task, target_task_id| {
        let kind = LinkKind::NextToStart;
        device
            .create_link(
                task,
                NewLink {
                    kind,
                    target_task_id,
                },
            )
            .unwrap();
    };
    let house = project("House", None);
    let room = project("Room", Some(house));
    let [task, child, leaf, other, old] = ["a", "b", "c", "d", "e"].map(|t| device.add_task(t));
    let draft = NewTask {
        status: Status::Draft,
        ..new_task("f")
    };
    let next = device.create_task(server.id, draft).unwrap();
    device.edit_task(child, under(task)).unwrap();
    device.edit_task(leaf, under(child)).unwrap();
    waits(task, next);
    waits(other, next);
    device.create_comment(leaf, "Blue".into()).unwrap();
    device.sync().await.unwrap();

    let same = async || {
        let before = device.effects();
        device.sync().await.unwrap();
        assert_eq!(device.effects(), before);
        assert_eq!(device.rejected(), [""; 0]);
    };
    let shown = |id| device.task(id).unwrap().task;
    // The subtasks follow a move, and the draft starts with the last of its predecessors.
    let edit = TaskEdit::Move {
        project_id: Some(room),
        parent_task_id: None,
        spot: Spot::Last,
    };
    device.edit_task(task, vec![edit]).unwrap();
    device.edit_task(other, vec![status(5, None)]).unwrap();
    assert_eq!(shown(leaf).project_id, Some(room));
    assert_eq!(shown(next).status, Status::Draft);
    same().await;
    device.edit_task(task, vec![status(5, None)]).unwrap();
    assert_eq!(shown(next).status, Status::Todo);
    same().await;
    // The server makes the link of a reason, and it goes with the reason.
    device.edit_task(old, vec![status(8, Some(other))]).unwrap();
    same().await;
    assert_eq!(device.links(old).unwrap().len(), 1);
    device.edit_task(old, vec![status(2, None)]).unwrap();
    assert_eq!(device.links(old).unwrap(), []);
    same().await;
    // A project takes its tree along, with links and comments.
    device.delete_project(house).unwrap();
    assert_eq!(device.titles(), ["d", "e", "f"]);
    same().await;
    assert_eq!(server.titles().await, ["d", "e", "f"]);
}

/// One step of a script: a change below `SYNC`, a sync that fails between its push and its pull at
/// `SYNC`, and a sync above it. The numbers choose among what the device shows at that moment.
#[derive(Clone, Copy, Debug)]
struct Step {
    device: usize,
    action: u8,
    pick: [u8; 3],
}

const SYNC: u8 = 36;

fn step() -> impl Strategy<Value = Step> {
    (0..2usize, 0..42u8, any::<[u8; 3]>()).prop_map(|(device, action, pick)| Step {
        device,
        action,
        pick,
    })
}

fn choose<T: Copy>(from: &[T], pick: u8) -> Option<T> {
    from.get(usize::from(pick).checked_rem(from.len())?)
        .copied()
}

const TEXTS: [&str; 6] = ["a", "A", "\u{e9}", "\u{c9}", "b \\u0000 \"c\"", "Milk"];

fn text(pick: u8) -> String {
    choose(&TEXTS, pick).unwrap().into()
}

fn status(pick: u8, other: Option<Uuid>) -> TaskEdit {
    let reason = |kind, other_task_id| CloseReason {
        kind,
        url: None,
        note: Some(text(pick)),
        other_task_id,
    };
    let (status, close_reason) = match pick % 10 {
        0 | 1 => (Status::Draft, None),
        2 => (Status::Todo, None),
        3 => (Status::InProgress, None),
        4 => (Status::Error, None),
        5 | 6 => (Status::Done, Some(reason(CloseKind::Completed, None))),
        7 => (Status::Cancelled, Some(reason(CloseKind::WontDo, None))),
        8 => (Status::Cancelled, Some(reason(CloseKind::Duplicate, other))),
        _ => (Status::Done, Some(reason(CloseKind::Superseded, other))),
    };
    TaskEdit::Status {
        status,
        close_reason,
    }
}

/// A rule can refuse the step here, and then it changes nothing.
#[allow(clippy::too_many_lines)]
fn play(device: &Client, workspace: Uuid, action: u8, [a, b, c]: [u8; 3]) -> Result<(), Error> {
    let query = TaskQuery {
        workspace_id: Some(workspace),
        ..TaskQuery::default()
    };
    let tasks: Vec<_> = device
        .tasks(query)?
        .iter()
        .map(|view| view.task.id)
        .collect();
    let projects: Vec<_> = device
        .projects(workspace)?
        .iter()
        .map(|row| row.id)
        .collect();
    let labels: Vec<_> = device.labels(workspace)?.iter().map(|row| row.id).collect();
    let members: Vec<_> = device
        .members(workspace)?
        .iter()
        .map(|row| row.id)
        .collect();
    let task = choose(&tasks, a);
    let other = choose(&tasks, b);
    // Half of the time there is none.
    let maybe = |from: &[Uuid], pick: u8| choose(from, pick / 2).filter(|_| pick % 2 == 0);
    let some_labels = || {
        labels
            .iter()
            .enumerate()
            .filter(|(i, _)| b >> (i % 8) & 1 == 1)
            .map(|(_, id)| *id)
            .collect()
    };
    let day = |pick: u8| Date::constant(2026, 3, 1 + (pick % 28).cast_signed());
    let time =
        |pick: u8| (pick % 3 == 0).then(|| "2026-03-01T08:00:00.123456789Z".parse().unwrap());
    let spot = |siblings: &[Uuid]| match c % 3 {
        0 => Spot::First,
        1 => Spot::Last,
        _ => choose(siblings, c / 3).map_or(Spot::Last, Spot::After),
    };
    match (action, task) {
        (0..=3, _) => {
            let new = NewTask {
                project_id: maybe(&projects, b),
                parent_task_id: maybe(&tasks, a),
                status: if c % 3 == 0 {
                    Status::Draft
                } else {
                    Status::Todo
                },
                label_ids: some_labels(),
                ..new_task(&text(c))
            };
            device.create_task(workspace, new)?;
        }
        (4, _) => {
            let new: NewProject = serde_json::from_value(json!({
                "name": text(a), "parent_id": maybe(&projects, b),
            }))?;
            device.create_project(workspace, new)?;
        }
        (5, _) => {
            let new: NewLabel = serde_json::from_value(json!({"name": text(a)}))?;
            device.create_label(workspace, new)?;
        }
        (6, _) => {
            if let Some(project) = choose(&projects, a) {
                let edit = match b % 4 {
                    0 => ProjectEdit::Name(text(c)),
                    1 => ProjectEdit::Color((c % 2 == 0).then(|| text(c))),
                    2 => ProjectEdit::Icon((c % 2 == 0).then(|| text(c))),
                    _ => ProjectEdit::Archived(c % 2 == 0),
                };
                device.edit_project(project, vec![edit])?;
            }
        }
        (7 | 8, _) => {
            if let Some(project) = choose(&projects, a) {
                let parent_id = maybe(&projects, b);
                let siblings: Vec<_> = device
                    .projects(workspace)?
                    .into_iter()
                    .filter(|row| row.parent_id == parent_id && row.id != project)
                    .map(|row| row.id)
                    .collect();
                device.edit_project(
                    project,
                    vec![ProjectEdit::Move {
                        parent_id,
                        spot: spot(&siblings),
                    }],
                )?;
            }
        }
        (9, _) => {
            if let Some(project) = choose(&projects, a).filter(|_| b % 4 == 0) {
                device.delete_project(project)?;
            }
        }
        (10 | 11, _) => {
            if let Some(label) = choose(&labels, a) {
                let edit = match b % 4 {
                    0 => LabelEdit::Name(text(c)),
                    1 => LabelEdit::Color((c % 2 == 0).then(|| text(c))),
                    2 => LabelEdit::Prompt(text(c)),
                    _ => LabelEdit::Scope(maybe(&projects, c).into_iter().collect()),
                };
                device.edit_label(label, vec![edit])?;
            }
        }
        (12, _) => {
            if let Some(label) = choose(&labels, a).filter(|_| b % 3 == 0) {
                device.delete_label(label)?;
            }
        }
        (_, None) => {}
        (13, Some(task)) => device.edit_task(task, vec![TaskEdit::Title(text(b))])?,
        (14, Some(task)) => device.edit_task(
            task,
            vec![
                TaskEdit::Description(text(b)),
                TaskEdit::Priority(i16::from(c % 5)),
            ],
        )?,
        (15, Some(task)) => device.edit_task(
            task,
            vec![TaskEdit::Start {
                date: (b % 4 != 0).then(|| day(b)),
                time: time(c),
            }],
        )?,
        (16, Some(task)) => device.edit_task(
            task,
            vec![TaskEdit::Due {
                date: (b % 4 != 0).then(|| day(b)),
                time: time(c),
            }],
        )?,
        (17, Some(task)) => {
            device.edit_task(task, vec![TaskEdit::Assignee(choose(&members, b).unwrap())])?;
        }
        (18 | 19, Some(task)) => device.edit_task(task, vec![TaskEdit::Labels(some_labels())])?,
        (23, Some(task)) => {
            // One that others wait for, when there is one.
            let links: Vec<_> = device
                .links(task)?
                .iter()
                .map(|row| row.source_task_id)
                .collect();
            device.edit_task(choose(&links, b).unwrap_or(task), vec![status(5, None)])?;
        }
        (20..=22, Some(task)) => device.edit_task(task, vec![status(b, choose(&tasks, c))])?,
        (24..=26, Some(task)) => {
            let parent_task_id = maybe(&tasks, b);
            let project_id = maybe(&projects, c);
            let siblings: Vec<_> = device
                .tasks(TaskQuery::default())?
                .into_iter()
                .map(|view| view.task)
                .filter(|row| row.id != task && row.parent_task_id == parent_task_id)
                .filter(|row| parent_task_id.is_some() || row.project_id == project_id)
                .map(|row| row.id)
                .collect();
            device.edit_task(
                task,
                vec![TaskEdit::Move {
                    project_id,
                    parent_task_id,
                    spot: spot(&siblings),
                }],
            )?;
        }
        (27, Some(task)) => {
            if b % 4 == 0 {
                device.delete_task(task)?;
            }
        }
        (28..=30, Some(task)) => {
            let kind = match c % 6 {
                0..=3 => LinkKind::NextToStart,
                4 => LinkKind::ImplementedBy,
                _ => LinkKind::SupersededBy,
            };
            device.create_link(
                task,
                NewLink {
                    kind,
                    target_task_id: other.unwrap(),
                },
            )?;
        }
        (31, Some(task)) => {
            let links: Vec<_> = device.links(task)?.iter().map(|row| row.id).collect();
            if let Some(link) = choose(&links, b) {
                device.delete_link(link)?;
            }
        }
        (32, Some(task)) => {
            device.create_comment(task, text(b))?;
        }
        (34, Some(task)) => {
            let rule = choose(&["FREQ=DAILY", "FREQ=WEEKLY;INTERVAL=2", "FREQ=MONTHLY"], c);
            let recurrence = json!({"rule": rule, "from_completion": c % 2 == 0});
            let recurrence = (b % 4 != 0).then(|| serde_json::from_value(recurrence).unwrap());
            device.edit_task(task, vec![TaskEdit::Recurrence(recurrence)])?;
        }
        (35, Some(task)) => {
            let relative_to = if b % 2 == 0 {
                TaskDate::Due
            } else {
                TaskDate::Start
            };
            let reminder = |minutes_before| Reminder {
                relative_to,
                minutes_before,
            };
            let reminders = (0..i32::from(c % 4)).rev().map(reminder).collect();
            device.edit_task(task, vec![TaskEdit::Reminders(reminders)])?;
        }
        (_, Some(task)) => {
            let comments: Vec<_> = device.comments(task)?.iter().map(|row| row.id).collect();
            match choose(&comments, b) {
                Some(comment) if c % 3 == 0 => device.delete_comment(comment)?,
                Some(comment) => device.edit_comment(comment, text(c))?,
                None => {}
            }
        }
    }
    Ok(())
}

/// Plays a script on the devices of two new members, then syncs until both have everything.
async fn converge(server: &Server, steps: Vec<Step>) {
    static PEOPLE: AtomicU32 = AtomicU32::new(0);
    let case = PEOPLE.fetch_add(1, Ordering::Relaxed);
    let emails = ["a", "b"].map(|name| format!("{name}{case}@example.com"));
    let path = server.app.workspace(&emails[0]).await;
    server.app.member(&path, &emails[1], "member").await;
    let workspace = path.rsplit('/').next().unwrap().parse().unwrap();
    let device = async |email: &str| Device {
        workspace,
        ..server.synced(email).await
    };
    let devices = [device(&emails[0]).await, device(&emails[1]).await];
    // Something to work on for both, with the same picks each time.
    for (action, pick) in [
        (4, [0, 1, 0]),
        (4, [1, 0, 0]),
        (5, [0, 0, 0]),
        (5, [2, 0, 0]),
        (0, [1, 1, 0]),
        (0, [1, 0, 1]),
        (0, [0, 1, 2]),
        (0, [0, 1, 3]),
        (0, [1, 1, 4]),
        (28, [0, 4, 0]),
        (32, [0, 0, 0]),
    ] {
        play(&devices[0], workspace, action, pick).unwrap();
    }
    devices[0].sync().await.unwrap();
    devices[1].sync().await.unwrap();
    // Whether the server has a change of the other device that this one has not pulled.
    let mut behind = [false; 2];
    // Whether the server can have made an occurrence or ended a series, which no device does.
    let mut repeats = false;
    for Step {
        device: i,
        action,
        pick,
    } in steps
    {
        let device = &devices[i];
        if action < SYNC {
            repeats |= matches!(action, 20..=23)
                && device
                    .all()
                    .iter()
                    .any(|view| view.task.recurrence.is_some());
            match play(device, workspace, action, pick) {
                Ok(()) | Err(Error::Refused { .. }) => {}
                Err(error) => panic!("{error:?}"),
            }
            continue;
        }
        let (before, rejected) = (device.effects(), device.rejected());
        behind[1 - i] |= device.pending_count().unwrap() > 0;
        if action == SYNC {
            server.set(Fault::NoPull);
            let failed = device.sync().await;
            assert!(matches!(failed, Err(Error::Server { .. })), "{failed:?}");
            server.set(Fault::None);
        } else {
            device.sync().await.unwrap();
        }
        // The rules here and on the server are the same.
        if !behind[i] && !repeats {
            assert_eq!(device.rejected(), rejected);
            assert_eq!(device.effects(), before);
        }
        behind[i] &= action == SYNC;
    }
    let [a, b] = &devices;
    for device in [a, b, a] {
        device.sync().await.unwrap();
    }
    let everything = a.everything();
    assert_eq!(b.everything(), everything);
    assert_eq!(device(&emails[0]).await.everything(), everything);
    for device in [a, b] {
        assert_eq!(device.pending_count(), Ok(0));
        device.sync().await.unwrap();
        assert_eq!(device.everything(), everything);
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn two_clients_converge_in_any_order(pool: PgPool) {
    let server = Server::new(pool).await;
    let runtime = tokio::runtime::Handle::current();
    // The runner is not async, so it has a thread of its own.
    let run = move || {
        let config = ProptestConfig {
            // Longer runs only find more scripts. A failure has to print before the test is killed.
            cases: 16,
            max_shrink_time: 10_000,
            failure_persistence: None,
            ..ProptestConfig::default()
        };
        TestRunner::new(config).run(&prop::collection::vec(step(), 1..80), |steps| {
            runtime.block_on(converge(&server, steps));
            Ok(())
        })
    };
    if let Err(error) = tokio::task::spawn_blocking(run).await.unwrap() {
        panic!("{error}");
    }
}
