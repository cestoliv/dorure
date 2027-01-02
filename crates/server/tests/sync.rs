//! Push, pull and the socket.

mod common;

use std::{collections::BTreeSet, time::Duration};

use axum::http::StatusCode;
use common::App;
use dorure_domain::{Hlc, HlcTime, Notice, Pulled};
use futures_util::StreamExt;
use jiff::Timestamp;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const PHONE: Uuid = Uuid::from_u128(1);
const LAPTOP: Uuid = Uuid::from_u128(2);

/// A clock time, some seconds ago.
fn ago(seconds: u64) -> u64 {
    Hlc::tick(0, Timestamp::now()) - ((seconds * 1000) << 16)
}

fn new_id() -> Value {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1000);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    json!(Uuid::from_u128(next.into()))
}

/// One workspace, seen by its owner. Paths are relative to it.
struct Home {
    app: App,
    workspace: String,
}

impl Home {
    async fn new(pool: PgPool) -> Self {
        let app = App::new(pool);
        let workspace = app.workspace(OLIVE).await;
        Self { app, workspace }
    }

    fn id(&self) -> &str {
        self.workspace.rsplit('/').next().expect("an id")
    }

    fn operation(&self, time: u64, command: Value) -> Value {
        let mut operation =
            json!({"id": new_id(), "workspace_id": self.id(), "time": HlcTime(time)});
        operation["command"] = command;
        operation
    }

    /// Pushes and returns the code of each rejection, or null.
    async fn push_all(&self, client: Uuid, operations: &[Value]) -> Vec<Value> {
        let body = json!({"client_id": client, "operations": operations});
        let (status, pushed) = self
            .app
            .call("POST", "/v1/sync/push", OLIVE, Some(body))
            .await;
        assert_eq!(status, StatusCode::OK, "{pushed}");
        let results = pushed["results"].as_array().expect("a list");
        let ids = |rows: &[Value]| rows.iter().map(|row| row["id"].clone()).collect::<Vec<_>>();
        assert_eq!(ids(results), ids(operations));
        results
            .iter()
            .map(|result| result["rejection"]["code"].clone())
            .collect()
    }

    async fn push(&self, client: Uuid, time: u64, command: Value) -> Value {
        let operation = self.operation(time, command);
        self.push_all(client, &[operation]).await.remove(0)
    }

    async fn pull_as(&self, email: &str, cursor: &str) -> Pulled {
        let path = format!("/v1/sync/pull?cursor={cursor}");
        let (status, pulled) = self.app.call("GET", &path, email, None).await;
        assert_eq!(status, StatusCode::OK, "{pulled}");
        serde_json::from_value(pulled).expect("the changes")
    }

    async fn pull(&self, cursor: &str) -> Pulled {
        self.pull_as(OLIVE, cursor).await
    }

    /// The changes of this workspace after the cursor, as JSON, and the next cursor.
    async fn changes(&self, cursor: &str) -> (Value, String) {
        let pulled = self.pull(cursor).await;
        assert_eq!(pulled.workspaces.len(), 1, "{pulled:?}");
        assert_eq!(json!(pulled.removed_workspace_ids), json!([]));
        (json!(pulled.workspaces[0]), pulled.cursor)
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let path = format!("{}{path}", self.workspace);
        self.app.call(method, &path, OLIVE, body).await
    }

    async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {answer}");
        answer
    }

    async fn task(&self, body: Value) -> Value {
        self.ok("POST", "/tasks", Some(body)).await["id"].clone()
    }

    async fn get(&self, id: &Value) -> Value {
        self.ok("GET", &format!("/tasks/{}", text(id)), None).await
    }

    /// The last event of an entity: its kind and payload.
    async fn last_event(&self, id: &Value) -> (String, Value) {
        let events = self.app.events(&self.workspace).await;
        let event = events
            .into_iter()
            .rfind(|event| event.2 == *id)
            .expect("an event");
        (event.1, event.3)
    }

    async fn last_seq(&self) -> i64 {
        sqlx::query_scalar("SELECT last_seq FROM workspaces WHERE id = $1::uuid")
            .bind(self.id())
            .fetch_one(&self.app.pool)
            .await
            .expect("an answer")
    }
}

fn text(id: &Value) -> &str {
    id.as_str().expect("an id")
}

fn create_task(id: &Value, title: &str) -> Value {
    json!({"type": "create_task", "id": id, "fields": {"title": title}})
}

fn update_task(id: &Value, fields: Value) -> Value {
    let mut command = json!({"type": "update_task", "id": id});
    command["fields"] = fields;
    command
}

fn ids(rows: &Value) -> BTreeSet<String> {
    let rows = rows.as_array().expect("a list").iter();
    rows.map(|row| text(&row["id"]).to_owned()).collect()
}

fn set<const N: usize>(ids: [&Value; N]) -> BTreeSet<String> {
    ids.map(|id| text(id).to_owned()).into()
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_replayed_batch_changes_nothing(pool: PgPool) {
    let home = Home::new(pool).await;
    let (task, label) = (new_id(), new_id());
    let taken = home
        .ok("POST", "/labels", Some(json!({"name": "home"})))
        .await;
    let batch = [
        home.operation(ago(9), create_task(&task, "Buy milk")),
        home.operation(ago(8), update_task(&task, json!({"title": "Buy oat milk"}))),
        home.operation(
            ago(7),
            json!({"type": "create_label", "id": label, "fields": {"name": "Home"}}),
        ),
    ];
    let codes = home.push_all(PHONE, &batch).await;
    assert_eq!(codes, [Value::Null, Value::Null, json!("conflict")]);
    // The cause of the refusal goes away, and the title changes.
    home.ok("DELETE", &format!("/labels/{}", text(&taken["id"])), None)
        .await;
    home.ok(
        "PATCH",
        &format!("/tasks/{}", text(&task)),
        Some(json!({"title": "Soy"})),
    )
    .await;

    let state = async || {
        (
            home.get(&task).await,
            home.ok("GET", "/labels", None).await,
            home.app.events(&home.workspace).await.len(),
            home.last_seq().await,
        )
    };
    let before = state().await;
    assert_eq!(home.push_all(PHONE, &batch).await, codes);
    assert_eq!(state().await, before);
    assert_eq!(before.0["title"], "Soy");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_last_write_wins_per_field(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task(json!({"title": "a"})).await;
    let newer = update_task(&task, json!({"title": "newer"}));
    assert_eq!(home.push(PHONE, ago(10), newer).await, Value::Null);
    let older = update_task(&task, json!({"title": "older", "priority": 1}));
    assert_eq!(home.push(LAPTOP, ago(20), older).await, Value::Null);
    let after = home.get(&task).await;
    assert_eq!(
        (&after["title"], &after["priority"]),
        (&json!("newer"), &json!(1))
    );
    let events = home.app.events(&home.workspace).await;
    let lost: Vec<&Value> = events
        .iter()
        .filter(|event| event.1 == "task.overridden")
        .map(|event| &event.3)
        .collect();
    assert_eq!(lost, [&json!({"title": {"lost": "older"}})]);

    // The client settles a tie, and the same client wins over itself.
    let time = ago(5);
    for (client, title, wins) in [
        (LAPTOP, "laptop", true),
        (PHONE, "phone", false),
        (LAPTOP, "laptop again", true),
    ] {
        let edit = update_task(&task, json!({"title": title}));
        assert_eq!(home.push(client, time, edit).await, Value::Null);
        assert_eq!(home.get(&task).await["title"] == title, wins, "{title}");
    }

    // A patch that loses everything is settled too, for each entity.
    let project = home
        .ok("POST", "/projects", Some(json!({"name": "p"})))
        .await["id"]
        .clone();
    let label = home.ok("POST", "/labels", Some(json!({"name": "l"}))).await["id"].clone();
    let comments = format!("/tasks/{}/comments", text(&task));
    let comment = home
        .ok("POST", &comments, Some(json!({"body_md": "c"})))
        .await["id"]
        .clone();
    for (kind, id, field) in [
        ("project", project, "name"),
        ("label", label, "name"),
        ("comment", comment, "body_md"),
    ] {
        let kind_of = format!("update_{kind}");
        for (time, value) in [(ago(10), "newer"), (ago(20), "older")] {
            let edit = json!({"type": kind_of, "id": id, "fields": {field: value}});
            assert_eq!(home.push(PHONE, time, edit).await, Value::Null);
        }
        let (event, payload) = home.last_event(&id).await;
        assert_eq!(event, format!("{kind}.overridden"));
        assert_eq!(payload, json!({field: {"lost": "older"}}));
        let (changes, _) = home.changes("").await;
        let rows = changes[format!("{kind}s")].as_array().unwrap();
        assert_eq!(
            rows.iter().find(|row| row["id"] == id).unwrap()[field],
            "newer"
        );
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn grouped_fields_share_a_clock(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home
        .task(json!({"title": "a", "due_date": "2026-03-01"}))
        .await;
    let newer = update_task(&task, json!({"due_date": null}));
    home.push(PHONE, ago(10), newer).await;
    let older = json!({"due_date": "2026-04-01", "due_time": "2026-04-01T08:00:00Z"});
    home.push(LAPTOP, ago(20), update_task(&task, older)).await;
    let after = home.get(&task).await;
    assert_eq!(
        (&after["due_date"], &after["due_time"]),
        (&Value::Null, &Value::Null)
    );

    let newer = update_task(&task, json!({"status": "in_progress"}));
    home.push(PHONE, ago(10), newer).await;
    let older = json!({"status": "done", "close_reason": {"kind": "completed"}});
    let code = home.push(LAPTOP, ago(20), update_task(&task, older)).await;
    assert_eq!(code, Value::Null);
    let after = home.get(&task).await;
    assert_eq!(after["status"], "in_progress");
    assert_eq!(after["close_reason"], Value::Null);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_move_that_loses_takes_its_position_along(pool: PgPool) {
    let home = Home::new(pool).await;
    let first = home.task(json!({"title": "a"})).await;
    let second = home.task(json!({"title": "b"})).await;
    let task = home.task(json!({"title": "c"})).await;
    let newer = update_task(&task, json!({"parent_task_id": first, "position": "V"}));
    home.push(PHONE, ago(10), newer).await;
    let older = update_task(&task, json!({"parent_task_id": second, "position": "k"}));
    assert_eq!(home.push(LAPTOP, ago(20), older).await, Value::Null);
    let after = home.get(&task).await;
    assert_eq!(
        (&after["parent_task_id"], &after["position"]),
        (&first, &json!("V"))
    );
    let (_, payload) = home.last_event(&task).await;
    assert_eq!(payload["position"], json!({"lost": "k"}));

    // The position of a lost move is lost even when its own clock is the newest.
    let other = home.task(json!({"title": "d"})).await;
    let newer = update_task(&other, json!({"parent_task_id": first}));
    home.push(PHONE, ago(10), newer).await;
    let position = home.get(&other).await["position"].clone();
    let older = update_task(&other, json!({"parent_task_id": second, "position": "k"}));
    home.push(LAPTOP, ago(20), older).await;
    assert_eq!(home.get(&other).await["position"], position);
    // It did not take the clock of the position, so an older reorder still applies.
    let reorder = update_task(&other, json!({"position": "z"}));
    home.push(PHONE, ago(30), reorder).await;
    assert_eq!(home.get(&other).await["position"], "z");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_rest_write_beats_an_older_offline_edit(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task(json!({"title": "a"})).await;
    let path = format!("/tasks/{}", text(&task));
    home.ok("PATCH", &path, Some(json!({"title": "rest"})))
        .await;
    let older = update_task(&task, json!({"title": "offline"}));
    assert_eq!(home.push(PHONE, ago(10), older).await, Value::Null);
    assert_eq!(home.get(&task).await["title"], "rest");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_clock_ahead_is_cut_to_now(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task(json!({"title": "a"})).await;
    let path = format!("/tasks/{}", text(&task));
    let future = Hlc::tick(0, "2099-01-01T00:00:00Z".parse().unwrap());
    let title = async || home.get(&task).await["title"].clone();
    let edit = |title: &str| update_task(&task, json!({"title": title}));
    let next_millisecond = || tokio::time::sleep(Duration::from_millis(5));

    // The cut keeps the order of one device.
    let batch = [
        home.operation(future, edit("future 1")),
        home.operation(future + 1, edit("future 2")),
    ];
    home.push_all(PHONE, &batch).await;
    assert_eq!(title().await, "future 2");
    next_millisecond().await;
    home.ok("PATCH", &path, Some(json!({"title": "rest"})))
        .await;
    assert_eq!(title().await, "rest");
    next_millisecond().await;
    home.push(LAPTOP, ago(0), edit("now")).await;
    assert_eq!(title().await, "now");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_cycle_is_rejected_and_the_rest_applies(pool: PgPool) {
    let home = Home::new(pool).await;
    let [a, b, c, d, p, q, last] = [(); 7].map(|()| new_id());
    let project = |id: &Value| json!({"type": "create_project", "id": id, "fields": {"name": "p"}});
    let nest = |id: &Value, parent: &Value| json!({"type": "update_project", "id": id, "fields": {"parent_id": parent}});
    let link = |from: &Value, to: &Value| {
        json!({"type": "create_link", "id": new_id(), "task_id": from,
            "fields": {"kind": "next_to_start", "target_task_id": to}})
    };
    let commands = [
        create_task(&a, "a"),
        create_task(&b, "b"),
        create_task(&c, "c"),
        create_task(&d, "d"),
        update_task(&b, json!({"parent_task_id": a})),
        update_task(&a, json!({"parent_task_id": b, "title": "lost"})),
        project(&p),
        project(&q),
        nest(&q, &p),
        nest(&p, &q),
        link(&c, &d),
        link(&d, &c),
        create_task(&last, "last"),
    ];
    let batch: Vec<Value> = commands
        .into_iter()
        .map(|command| home.operation(ago(1), command))
        .collect();
    let codes = home.push_all(PHONE, &batch).await;
    let cycles: Vec<usize> = (0..codes.len()).filter(|&i| codes[i] == "cycle").collect();
    assert_eq!(cycles, [5, 9, 11], "{codes:?}");
    assert_eq!(codes.iter().filter(|code| code.is_null()).count(), 10);
    // Nothing of a rejected operation stays, its clocks included.
    assert_eq!(home.get(&a).await["title"], "a");
    let older = update_task(&a, json!({"title": "older"}));
    home.push(PHONE, ago(20), older).await;
    assert_eq!(home.get(&a).await["title"], "older");
    assert_eq!(home.get(&last).await["title"], "last");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bad_operation_does_not_block_the_batch(pool: PgPool) {
    let home = Home::new(pool).await;
    sqlx::raw_sql(
        "CREATE FUNCTION fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
            RAISE EXCEPTION USING ERRCODE = split_part(new.title, ' ', 2);
         END $$;
         CREATE TRIGGER fail BEFORE INSERT ON tasks FOR EACH ROW
            WHEN (new.title LIKE 'fail %') EXECUTE FUNCTION fail()",
    )
    .execute(&home.app.pool)
    .await
    .unwrap();
    let [first, big, last] = [(); 3].map(|()| new_id());
    let (stuck, broken) = (new_id(), new_id());
    let long = "x".repeat(1_000_000);
    let batch = [
        home.operation(ago(1), create_task(&first, "first")),
        home.operation(ago(1), json!({"type": "paint_task", "id": first})),
        home.operation(ago(1), create_task(&new_id(), "a\0b")),
        home.operation(ago(1), update_task(&first, json!({"title": "a\0b"}))),
        home.operation(ago(1), create_task(&broken, "fail 54000")),
        home.operation(ago(1), create_task(&big, &long)),
        json!({"id": new_id()}),
        home.operation(ago(1), create_task(&last, "last")),
    ];
    let codes = home.push_all(PHONE, &batch).await;
    let expected = [
        Value::Null,
        json!("invalid"),
        json!("invalid"),
        json!("invalid"),
        json!("internal"),
        Value::Null,
        json!("invalid"),
        Value::Null,
    ];
    assert_eq!(codes, expected);
    assert_eq!(home.get(&first).await["title"], "first");
    assert_eq!(home.get(&big).await["title"], long);
    assert_eq!(home.get(&last).await["title"], "last");

    // An error that a retry can fix fails the request. What came before stays.
    let before = new_id();
    let batch = [
        home.operation(ago(1), create_task(&before, "before")),
        home.operation(ago(1), create_task(&stuck, "fail 57014")),
    ];
    let push = async |operations: Value| {
        let body = json!({"client_id": PHONE, "operations": operations});
        home.app
            .call("POST", "/v1/sync/push", OLIVE, Some(body))
            .await
            .0
    };
    assert_eq!(push(json!(batch)).await, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(home.get(&before).await["title"], "before");
    // Only the settled answers are on record.
    sqlx::raw_sql("DROP TRIGGER fail ON tasks")
        .execute(&home.app.pool)
        .await
        .unwrap();
    assert_eq!(
        home.push_all(PHONE, &batch).await,
        [Value::Null, Value::Null]
    );
    assert_eq!(home.get(&stuck).await["title"], "fail 57014");

    // Without a readable id there is no way to answer, so nothing applies.
    let unread = new_id();
    let batch = json!([home.operation(ago(1), create_task(&unread, "a")), {"id": 1}]);
    assert_eq!(push(batch).await, StatusCode::UNPROCESSABLE_ENTITY);
    let path = format!("/tasks/{}", text(&unread));
    assert_eq!(home.call("GET", &path, None).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_edit_after_a_delete_is_kept_in_the_history(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task(json!({"title": "a"})).await;
    let comments = format!("/tasks/{}/comments", text(&task));
    let comment = home
        .ok("POST", &comments, Some(json!({"body_md": "c"})))
        .await["id"]
        .clone();
    home.ok("DELETE", &format!("/tasks/{}", text(&task)), None)
        .await;

    let edit = update_task(&task, json!({"title": "b", "due_date": null}));
    assert_eq!(home.push(PHONE, ago(0), edit).await, "deleted");
    let (kind, payload) = home.last_event(&task).await;
    assert_eq!(kind, "task.overridden");
    assert_eq!(
        payload,
        json!({"title": {"lost": "b"}, "due_date": {"lost": null}})
    );

    // The comment itself is not deleted, but it is out of reach.
    let edit = json!({"type": "update_comment", "id": comment, "fields": {"body_md": "d"}});
    assert_eq!(home.push(PHONE, ago(0), edit).await, "deleted");
    let expected = (
        "comment.overridden".to_owned(),
        json!({"body_md": {"lost": "d"}}),
    );
    assert_eq!(home.last_event(&comment).await, expected);

    let seq = home.last_seq().await;
    let edit = update_task(&task, json!({"title": "a\0b"}));
    assert_eq!(home.push(PHONE, ago(0), edit).await, "deleted");
    let edit = update_task(&new_id(), json!({"title": "b"}));
    assert_eq!(home.push(PHONE, ago(0), edit).await, "not_found");
    assert_eq!(home.last_seq().await, seq);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn deletes_and_links_repeat_without_an_error(pool: PgPool) {
    let home = Home::new(pool).await;
    let [a, b, project, label, comment, link] = [(); 6].map(|()| new_id());
    let fields = json!({"kind": "implemented_by", "target_task_id": b});
    let create_link =
        |id: &Value| json!({"type": "create_link", "id": id, "task_id": a, "fields": fields});
    let delete_link = json!({"type": "delete_link", "task_id": a, "fields": fields});
    let delete = |kind: &str, id: &Value| json!({"type": format!("delete_{kind}"), "id": id});
    let commands = [
        create_task(&a, "a"),
        create_task(&b, "b"),
        json!({"type": "create_project", "id": project, "fields": {"name": "p"}}),
        json!({"type": "create_label", "id": label, "fields": {"name": "l"}}),
        json!({"type": "create_comment", "id": comment, "task_id": a, "fields": {"body_md": "c"}}),
        create_link(&link),
        create_link(&new_id()),
    ];
    for command in commands {
        assert_eq!(
            home.push(PHONE, ago(1), command.clone()).await,
            Value::Null,
            "{command}"
        );
    }
    let (changes, _) = home.changes("").await;
    assert_eq!(ids(&changes["links"]), set([&link]));

    for command in [
        // The device can know the link under another id, so the command has none.
        delete_link,
        delete("comment", &comment),
        delete("label", &label),
        delete("project", &project),
        delete("task", &a),
    ] {
        assert_eq!(
            home.push(PHONE, ago(1), command.clone()).await,
            Value::Null,
            "{command}"
        );
        let seq = home.last_seq().await;
        assert_eq!(
            home.push(LAPTOP, ago(1), command.clone()).await,
            Value::Null,
            "{command}"
        );
        assert_eq!(home.last_seq().await, seq, "{command}");
    }
    let (changes, _) = home.changes("").await;
    assert_eq!(ids(&changes["tasks"]), set([&b]));
    for kind in ["projects", "labels", "comments", "links"] {
        assert_eq!(changes[kind], json!([]), "{kind}");
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_dead_label_does_not_lose_the_task(pool: PgPool) {
    let home = Home::new(pool).await;
    let label = async |name: &str| {
        home.ok("POST", "/labels", Some(json!({"name": name})))
            .await["id"]
            .clone()
    };
    let (live, dead) = (label("live").await, label("dead").await);
    home.ok("DELETE", &format!("/labels/{}", text(&dead)), None)
        .await;
    let task = new_id();
    let labels = json!([new_id(), dead, live]);
    let new = json!({"title": "a", "label_ids": labels});
    let create = json!({"type": "create_task", "id": task, "fields": new});
    assert_eq!(home.push(PHONE, ago(1), create).await, Value::Null);
    assert_eq!(home.get(&task).await["label_ids"], json!([live]));
    let edit = update_task(&task, json!({"label_ids": [dead], "title": "b"}));
    assert_eq!(home.push(PHONE, ago(1), edit).await, Value::Null);
    let after = home.get(&task).await;
    assert_eq!(
        (&after["label_ids"], &after["title"]),
        (&json!([]), &json!("b"))
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn device_ids_are_kept(pool: PgPool) {
    let home = Home::new(pool).await;
    let [a, b, project, label, comment, link] = [(); 6].map(|()| new_id());
    let commands = [
        create_task(&a, "a"),
        create_task(&b, "b"),
        json!({"type": "create_project", "id": project, "fields": {"name": "p"}}),
        json!({"type": "create_label", "id": label, "fields": {"name": "l"}}),
        json!({"type": "create_comment", "id": comment, "task_id": a, "fields": {"body_md": "c"}}),
        json!({"type": "create_link", "id": link, "task_id": a,
            "fields": {"kind": "implemented_by", "target_task_id": b}}),
    ];
    for command in &commands {
        assert_eq!(
            home.push(PHONE, ago(1), command.clone()).await,
            Value::Null,
            "{command}"
        );
    }
    let (changes, _) = home.changes("").await;
    assert_eq!(ids(&changes["tasks"]), set([&a, &b]));
    for (kind, id) in [
        ("projects", &project),
        ("labels", &label),
        ("comments", &comment),
        ("links", &link),
    ] {
        assert_eq!(ids(&changes[kind]), set([id]), "{kind}");
    }
    // The same id for something else.
    for command in &commands {
        let mut command = command.clone();
        match command["type"].as_str().unwrap() {
            "create_label" => command["fields"]["name"] = json!("other"),
            "create_link" => command["fields"]["kind"] = json!("next_to_start"),
            _ => {}
        }
        assert_eq!(
            home.push(PHONE, ago(1), command.clone()).await,
            "conflict",
            "{command}"
        );
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn pull_gives_everything_then_only_changes(pool: PgPool) {
    let home = Home::new(pool).await;
    let basil = home.app.member(&home.workspace, BASIL, "member").await;
    let (bot, _) = home.app.bot(&home.workspace).await;
    let project = home
        .ok("POST", "/projects", Some(json!({"name": "p"})))
        .await["id"]
        .clone();
    let label = home.ok("POST", "/labels", Some(json!({"name": "l"}))).await["id"].clone();
    let parent = home
        .task(json!({"title": "a", "project_id": project, "label_ids": [label]}))
        .await;
    let child = home
        .task(json!({"title": "b", "parent_task_id": parent}))
        .await;
    let other = home.task(json!({"title": "c"})).await;
    let comment = async |task: &Value| {
        let path = format!("/tasks/{}/comments", text(task));
        home.ok("POST", &path, Some(json!({"body_md": "c"}))).await["id"].clone()
    };
    let (on_child, on_other) = (comment(&child).await, comment(&other).await);
    let path = format!("/tasks/{}/links", text(&other));
    let link = json!({"kind": "next_to_start", "target_task_id": child});
    let link = home.ok("POST", &path, Some(link)).await["id"].clone();

    let now = ago(0);
    assert!(home.pull("").await.time.0 >= now);
    let (all, cursor) = home.changes("").await;
    assert_eq!(all["full"], true);
    assert_eq!(all["workspace"]["id"], home.id());
    assert_eq!(all["deleted"], json!([]));
    let members = all["members"].as_array().unwrap();
    let olive = members
        .iter()
        .find(|member| member["email"] == OLIVE)
        .unwrap();
    assert_eq!(all["actor_id"], olive["id"]);
    assert_eq!(ids(&all["members"]), set([&olive["id"], &basil]));
    assert_eq!(ids(&all["bots"]), set([&bot]));
    assert_eq!(ids(&all["projects"]), set([&project]));
    assert_eq!(ids(&all["labels"]), set([&label]));
    assert_eq!(ids(&all["tasks"]), set([&parent, &child, &other]));
    assert_eq!(ids(&all["links"]), set([&link]));
    assert_eq!(ids(&all["comments"]), set([&on_child, &on_other]));

    let again = home.pull(&cursor).await;
    assert_eq!((again.workspaces, &again.cursor), (vec![], &cursor));

    // What the changes list, by kind.
    let summary = |changes: &Value| {
        assert_eq!(changes["full"], false);
        let mut seen = BTreeSet::new();
        for kind in [
            "members", "bots", "projects", "labels", "tasks", "links", "comments", "runs",
        ] {
            seen.extend(
                ids(&changes[kind])
                    .into_iter()
                    .map(|id| format!("{kind} {id}")),
            );
        }
        for gone in changes["deleted"].as_array().unwrap() {
            seen.insert(format!(
                "deleted {} {}",
                text(&gone["kind"]),
                text(&gone["id"])
            ));
        }
        seen
    };
    let expect = |entries: &[(&str, &Value)]| -> BTreeSet<String> {
        let entries = entries.iter();
        entries
            .map(|(kind, id)| format!("{kind} {}", text(id)))
            .collect()
    };

    let path = format!("/projects/{}", text(&project));
    home.ok("PATCH", &path, Some(json!({"name": "q"}))).await;
    let (changes, cursor) = home.changes(&cursor).await;
    assert_eq!(summary(&changes), expect(&[("projects", &project)]));
    assert_eq!(changes["projects"][0]["name"], "q");

    // The links and comments of a live task stay as they are.
    let path = format!("/tasks/{}", text(&other));
    home.ok("PATCH", &path, Some(json!({"title": "d"}))).await;
    let (changes, cursor) = home.changes(&cursor).await;
    assert_eq!(summary(&changes), expect(&[("tasks", &other)]));

    // The tasks of a label change without an event of their own.
    let path = format!("/labels/{}", text(&label));
    home.ok("PATCH", &path, Some(json!({"name": "m"}))).await;
    let (changes, cursor) = home.changes(&cursor).await;
    assert_eq!(
        summary(&changes),
        expect(&[("labels", &label), ("tasks", &parent)])
    );
    home.ok("DELETE", &path, None).await;
    let (changes, cursor) = home.changes(&cursor).await;
    let expected = [("deleted label", &label), ("tasks", &parent)];
    assert_eq!(summary(&changes), expect(&expected));
    assert_eq!(changes["tasks"][0]["label_ids"], json!([]));

    home.ok("DELETE", &format!("/members/{}", text(&basil)), None)
        .await;
    let (changes, cursor) = home.changes(&cursor).await;
    assert_eq!(summary(&changes), expect(&[("members", &basil)]));
    assert_ne!(changes["members"][0]["deactivated_at"], Value::Null);

    home.ok("DELETE", &format!("/projects/{}", text(&project)), None)
        .await;
    let (changes, cursor) = home.changes(&cursor).await;
    let expected = [
        ("deleted project", &project),
        ("deleted task", &parent),
        ("deleted task", &child),
        ("deleted link", &link),
        ("deleted comment", &on_child),
    ];
    assert_eq!(summary(&changes), expect(&expected));

    home.ok("DELETE", &format!("/comments/{}", text(&on_other)), None)
        .await;
    let (changes, _) = home.changes(&cursor).await;
    assert_eq!(summary(&changes), expect(&[("deleted comment", &on_other)]));
    let (all, _) = home.changes("").await;
    assert_eq!(ids(&all["tasks"]), set([&other]));
    assert_eq!((&all["links"], &all["comments"]), (&json!([]), &json!([])));
    assert_eq!(ids(&all["members"]).len(), 2);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_pull_has_the_runs_that_wait(pool: PgPool) {
    let home = Home::new(pool).await;
    let (bot, token) = home.app.bot(&home.workspace).await;
    let as_bot = async |method: &str, path: &str, body: Option<Value>| {
        let (status, answer) = home.app.send(method, path, Some(&token), body).await;
        assert!(status.is_success(), "{method} {path}: {answer}");
        answer
    };
    let new = json!({"title": "a", "status": "todo", "delegate_id": bot});
    let task = home.task(new).await;
    let run = as_bot("GET", "/v1/bots/me/inbox", None).await[0]["id"].clone();
    let gone = json!([{"kind": "run", "id": run}]);

    // A run that is still in the queue is not for the devices.
    let (all, cursor) = home.changes("").await;
    assert_eq!(all["runs"], json!([]));
    let path = format!("/v1/runs/{}", text(&run));
    as_bot("POST", &format!("{path}/claim"), None).await;
    let ask = async || {
        let question = json!({"body_md": "Which one?"});
        as_bot("POST", &format!("{path}/question"), Some(question)).await;
    };
    ask().await;
    let (changes, cursor) = home.changes(&cursor).await;
    assert_eq!(ids(&changes["runs"]), set([&run]));
    assert_eq!(changes["runs"][0]["state"], "awaiting_input");
    assert_eq!(changes["runs"][0]["task_id"], task);
    assert_eq!(changes["deleted"], json!([]));
    assert_eq!(ids(&home.changes("").await.0["runs"]), set([&run]));

    let comments = format!("/tasks/{}/comments", text(&task));
    home.ok("POST", &comments, Some(json!({"body_md": "Blue"})))
        .await;
    let (changes, _) = home.changes(&cursor).await;
    assert_eq!((&changes["runs"], &changes["deleted"]), (&json!([]), &gone));

    // A deleted task takes its run along.
    as_bot("POST", &format!("{path}/claim"), None).await;
    ask().await;
    let (changes, cursor) = home.changes(&cursor).await;
    assert_eq!(ids(&changes["runs"]), set([&run]));
    home.ok("DELETE", &format!("/tasks/{}", text(&task)), None)
        .await;
    let (changes, _) = home.changes(&cursor).await;
    assert_eq!(changes["runs"], json!([]));
    let deleted = changes["deleted"].as_array().unwrap();
    assert!(deleted.contains(&gone[0]), "{deleted:?}");
    assert_eq!(home.changes("").await.0["runs"], json!([]));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn pull_starts_again_after_a_restore(pool: PgPool) {
    let home = Home::new(pool).await;
    let first = home.task(json!({"title": "a"})).await;
    let backup = home.last_seq().await;
    home.task(json!({"title": "b"})).await;
    let (_, cursor) = home.changes("").await;
    // The backup does not have the second task.
    for sql in [
        "DELETE FROM events WHERE seq > $1",
        "DELETE FROM tasks WHERE title = 'b' AND $1 > 0",
        "UPDATE workspaces SET last_seq = $1",
    ] {
        sqlx::query(sql)
            .bind(backup)
            .execute(&home.app.pool)
            .await
            .unwrap();
    }
    let (changes, _) = home.changes(&cursor).await;
    assert_eq!(changes["full"], true);
    assert_eq!(ids(&changes["tasks"]), set([&first]));

    // A new write takes the old seq, then others pass it.
    for title in ["c", "d"] {
        home.task(json!({"title": title})).await;
        let (changes, next) = home.changes(&cursor).await;
        assert_eq!(changes["full"], true, "{title}");
        assert_eq!(home.pull(&next).await.workspaces, []);
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn sync_is_for_people_and_their_workspaces(pool: PgPool) {
    let home = Home::new(pool).await;
    let (_, bot) = home.app.bot(&home.workspace).await;
    let empty = json!({"client_id": PHONE, "operations": []});
    for (secret, expected) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some(bot.as_str()), StatusCode::FORBIDDEN),
    ] {
        for (method, path) in [("POST", "push"), ("GET", "pull"), ("GET", "ws")] {
            let body = (method == "POST").then(|| empty.clone());
            let path = format!("/v1/sync/{path}");
            let (status, error) = home.app.send(method, &path, secret, body).await;
            assert_eq!(status, expected, "{path}: {error}");
        }
    }
    let (status, error) = home.app.call("GET", "/v1/sync/ws", OLIVE, None).await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(error["code"], "bad_request");

    // Another workspace.
    let basils = home.app.workspace(BASIL).await;
    let theirs = basils.rsplit('/').next().unwrap();
    let task = new_id();
    let mut operation = home.operation(ago(1), create_task(&task, "a"));
    operation["workspace_id"] = json!(theirs);
    let batch = [operation, home.operation(ago(1), create_task(&task, "a"))];
    assert_eq!(
        home.push_all(PHONE, &batch).await,
        [json!("not_found"), Value::Null]
    );
    let pulled = home.pull("").await;
    assert_eq!(pulled.workspaces.len(), 1);

    // A workspace that Olive joins and leaves.
    let olive = home.app.member(&basils, OLIVE, "member").await;
    let cursor = home.pull("").await.cursor;
    assert_eq!(home.push_all(PHONE, &batch[..1]).await, ["conflict"]);
    let path = format!("{basils}/members/{}", text(&olive));
    let (status, _) = home.app.call("DELETE", &path, BASIL, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let pulled = home.pull(&cursor).await;
    assert_eq!(json!(pulled.removed_workspace_ids), json!([theirs]));
    assert_eq!(pulled.workspaces, []);
    let again = home.pull(&pulled.cursor).await;
    assert_eq!(json!(again.removed_workspace_ids), json!([]));
    assert_eq!(home.push_all(PHONE, &batch[..1]).await, ["not_found"]);

    let id = home.id().replace('-', "");
    for cursor in [
        "x".to_owned(),
        ".".to_owned(),
        id.clone(),
        format!("{id}-1"),
        format!("{id}-x-00000000"),
        format!("{id}--1-00000000"),
        format!("{id}-1-0000000g"),
        format!("{id}-1-0000"),
        format!("{id}-1-00000000."),
        format!("{}-1-00000000", home.id()),
    ] {
        let path = format!("/v1/sync/pull?cursor={cursor}");
        let (status, error) = home.app.call("GET", &path, OLIVE, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{cursor}");
        assert_eq!(error["code"], "invalid_cursor");
    }
    let (status, _) = home.app.call("GET", "/v1/sync/pull", OLIVE, None).await;
    assert_eq!(status, StatusCode::OK);
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The cursor of the next notice, or `None` when the socket closes.
async fn notice(socket: &mut Socket) -> Option<String> {
    let next = async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    let notice: Notice = serde_json::from_str(&text).expect("a notice");
                    return Some(notice.cursor);
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    };
    timeout(Duration::from_secs(10), next)
        .await
        .expect("in time")
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_socket_tells_of_new_cursors(pool: PgPool) {
    let home = Home::new(pool).await;
    let basils = home.app.workspace(BASIL).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/sync/ws", listener.local_addr().unwrap());
    let router = home.app.router.clone();
    tokio::spawn(async move { axum::serve(listener, router).await });

    let mut request = url.into_client_request().unwrap();
    let secret = home.app.session(OLIVE).await;
    let bearer = format!("Bearer {secret}").parse().unwrap();
    request.headers_mut().insert("authorization", bearer);
    let (mut socket, _) = connect_async(request).await.unwrap();
    assert_eq!(notice(&mut socket).await, Some(home.pull("").await.cursor));

    // The next notice is the one of the second write, so the first gave none.
    let write = async |workspace: &str, email: &str| {
        let body = Some(json!({"title": "a"}));
        let path = format!("{workspace}/tasks");
        let (status, _) = home.app.call("POST", &path, email, body).await;
        assert_eq!(status, StatusCode::CREATED);
    };
    write(&basils, BASIL).await;
    write(&home.workspace, OLIVE).await;
    assert_eq!(notice(&mut socket).await, Some(home.pull("").await.cursor));

    // A workspace that the user joins.
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(OLIVE)
        .fetch_one(&home.app.pool)
        .await
        .unwrap();
    let basils_id: Uuid = basils.rsplit('/').next().unwrap().parse().unwrap();
    sqlx::query(
        "INSERT INTO invitations (email, workspace_id, role, mailed, secret_hash, expires_at)
         VALUES ($1, $2, 'member', true, $3, now() + interval '1 day')",
    )
    .bind(OLIVE)
    .bind(basils_id)
    .bind(dorure_server::auth::digest("invited"))
    .execute(&home.app.pool)
    .await
    .unwrap();
    let body = Some(json!({"token": "invited"}));
    let (status, _) = home
        .app
        .call("POST", "/v1/auth/accept-invitation", OLIVE, body)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(notice(&mut socket).await, Some(home.pull("").await.cursor));

    sqlx::query("DELETE FROM tokens WHERE user_id = $1")
        .bind(user)
        .execute(&home.app.pool)
        .await
        .unwrap();
    write(&basils, BASIL).await;
    assert_eq!(notice(&mut socket).await, None);
}
