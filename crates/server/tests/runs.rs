//! Bots at work: runs, webhooks, the inbox and what a bot may do.

// clippy.toml allows `unwrap` only inside `#[test]` functions, not in their helpers.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    http::{HeaderMap, StatusCode},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use common::{App, lock_wait};
use dorure_server::{AppState, Config, worker};
use hmac::{Hmac, KeyInit, Mac};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use sha2::Sha256;
use sqlx::PgPool;
use tokio::{net::TcpListener, sync::Notify};

const OLIVE: &str = "olive@example.com";
const NONE: [Value; 0] = [];

/// A webhook of a bot, on a local port.
#[derive(Clone)]
struct Receiver {
    url: String,
    status: Arc<Mutex<u16>>,
    got: Arc<Mutex<Vec<(HeaderMap, String)>>>,
    /// Holds the answers back while it is set.
    gate: Arc<Mutex<Option<Arc<Notify>>>>,
    arrived: Arc<Notify>,
}

impl Receiver {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let receiver = Self {
            url: format!("http://{}/hook", listener.local_addr().unwrap()),
            status: Arc::new(Mutex::new(200)),
            got: Arc::default(),
            gate: Arc::default(),
            arrived: Arc::default(),
        };
        let this = receiver.clone();
        let hook = async move |headers: HeaderMap, body: String| {
            this.got.lock().unwrap().push((headers, body));
            this.arrived.notify_one();
            let gate = this.gate.lock().unwrap().clone();
            if let Some(gate) = gate {
                gate.notified().await;
            }
            let status = *this.status.lock().unwrap();
            (StatusCode::from_u16(status).unwrap(), "said \0 so")
        };
        let router = Router::new().fallback(hook);
        tokio::spawn(async move { axum::serve(listener, router).await });
        receiver
    }

    /// 0 closes the connection without an answer.
    fn answer(&self, status: u16) {
        *self.status.lock().unwrap() = status;
    }

    fn take(&self) -> Vec<(HeaderMap, String)> {
        std::mem::take(&mut self.got.lock().unwrap())
    }

    fn is_quiet(&self) -> bool {
        self.take().is_empty()
    }

    /// The only request since the last look.
    fn one(&self) -> (HeaderMap, Value) {
        let mut got = self.take();
        assert_eq!(got.len(), 1);
        let (headers, body) = got.pop().unwrap();
        (headers, serde_json::from_str(&body).unwrap())
    }
}

/// One workspace with one bot, and a clock for the worker.
struct Home {
    app: App,
    state: AppState,
    workspace: String,
    bot: Value,
    secret: String,
    now: Timestamp,
}

impl Home {
    async fn new(pool: PgPool, webhook: Option<&Receiver>) -> Self {
        let state = App::state(&pool, "smtp://127.0.0.1:1");
        let app = App::new(pool);
        let workspace = app.workspace(OLIVE).await;
        let (bot, secret) = app.bot(&workspace).await;
        let now = Timestamp::now();
        let home = Self {
            app,
            state,
            workspace,
            bot,
            secret,
            now,
        };
        if let Some(webhook) = webhook {
            home.set_bot(json!({"webhook_url": webhook.url})).await;
        }
        home
    }

    async fn set_bot(&self, changes: Value) {
        let path = format!("/bots/{}", text(&self.bot));
        self.ok("PATCH", &path, Some(changes)).await;
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let path = format!("{}{path}", self.workspace);
        self.app.call(method, &path, OLIVE, body).await
    }

    async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, body) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {body}");
        body
    }

    /// Calls a path of the workspace, or one that starts with `/v1`, as the bot.
    async fn as_bot(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let path = if path.starts_with("/v1") {
            path.to_owned()
        } else {
            format!("{}{path}", self.workspace)
        };
        let body = (method != "GET").then_some(body);
        self.app.send(method, &path, Some(&self.secret), body).await
    }

    async fn bot_ok(&self, method: &str, path: &str, body: Value) -> Value {
        let (status, body) = self.as_bot(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {body}");
        body
    }

    async fn bot_refused(&self, method: &str, path: &str, body: Value, status: u16, code: &str) {
        let (actual, error) = self.as_bot(method, path, body.clone()).await;
        assert_eq!(
            (actual.as_u16(), &error["code"]),
            (status, &json!(code)),
            "{method} {path} {body}: {error}"
        );
    }

    /// A task for the bot.
    async fn task(&self, title: &str) -> Value {
        let body = json!({"title": title, "delegate_id": self.bot});
        self.ok("POST", "/tasks", Some(body)).await
    }

    async fn status(&self, task: &Value) -> Value {
        let task = self.ok("GET", &at(task), None).await;
        task["status"].clone()
    }

    async fn patch(&self, task: &Value, patch: Value) -> Value {
        self.ok("PATCH", &at(task), Some(patch)).await
    }

    /// The runs of a task, newest first.
    async fn runs(&self, task: &Value) -> Vec<Value> {
        let path = format!("/runs?task_id={}", text(&task["id"]));
        self.ok("GET", &path, None)
            .await
            .as_array()
            .unwrap()
            .clone()
    }

    /// The state of the newest run of a task.
    async fn state(&self, task: &Value) -> Value {
        self.runs(task).await[0]["state"].clone()
    }

    async fn inbox(&self) -> Vec<Value> {
        let runs = self.bot_ok("GET", "/v1/bots/me/inbox", Value::Null).await;
        runs.as_array().unwrap().clone()
    }

    async fn deliveries(&self) -> Vec<Value> {
        let path = format!("/bots/{}/deliveries", text(&self.bot));
        let all = self.ok("GET", &path, None).await;
        all.as_array().unwrap().clone()
    }

    async fn comments(&self, task: &Value) -> Vec<Value> {
        let path = format!("{}/comments", at(task));
        let all = self.ok("GET", &path, None).await;
        all.as_array().unwrap().clone()
    }

    /// Moves the clock, and lets the worker do what is due.
    async fn later(&mut self, seconds: i64) {
        // The requests of a test use the real clock, which also moves.
        self.now = self.now.max(Timestamp::now()) + SignedDuration::from_secs(seconds);
        worker::tick(&self.state, self.now).await.unwrap();
    }

    /// Takes the newest run of a task to In progress.
    async fn start(&self, task: &Value) -> String {
        let run = text(&self.runs(task).await[0]["id"]).to_owned();
        self.bot_ok("POST", &format!("/v1/runs/{run}/ack"), json!({}))
            .await;
        self.bot_ok("PATCH", &at(task), json!({"status": "in_progress"}))
            .await;
        assert_eq!(self.state(task).await, "active");
        run
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn at(task: &Value) -> String {
    format!("/tasks/{}", text(&task["id"]))
}

fn done() -> Value {
    json!({"status": "done", "close_reason": {"kind": "completed"}})
}

fn signature(secret: &Value, headers: &HeaderMap, body: &str) -> String {
    let header = |name| headers[name].to_str().unwrap();
    let key = text(secret).strip_prefix("whsec_").unwrap();
    let key = BASE64_STANDARD.decode(key).unwrap();
    assert_eq!(key.len(), 32);
    let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
    let signed = format!(
        "{}.{}.{body}",
        header("webhook-id"),
        header("webhook-timestamp")
    );
    mac.update(signed.as_bytes());
    format!("v1,{}", BASE64_STANDARD.encode(mac.finalize().into_bytes()))
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_webhook_is_signed_and_has_the_full_context(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let project = async |name: &str, parent: Option<&Value>| {
        let body = json!({"name": name, "parent_id": parent.map(|parent| &parent["id"])});
        home.ok("POST", "/projects", Some(body)).await
    };
    let root = project("Overload", None).await;
    let mobile = project("Mobile", Some(&root)).await;
    let other = project("Other", None).await;
    let mut labels = Vec::new();
    for (name, scope) in [
        ("everywhere", None),
        ("here", Some(&root)),
        ("not here", Some(&other)),
    ] {
        let scope: Vec<&Value> = scope.iter().map(|project| &project["id"]).collect();
        let body =
            json!({"name": name, "prompt": format!("Do {name}"), "scope_project_ids": scope});
        labels.push(home.ok("POST", "/labels", Some(body)).await["id"].clone());
    }
    let body = json!({"title": "Cook", "status": "draft", "delegate_id": home.bot,
        "project_id": mobile["id"], "label_ids": labels});
    let task = home.ok("POST", "/tasks", Some(body)).await;
    let body = json!({"title": "Shop", "parent_task_id": task["id"]});
    home.ok("POST", "/tasks", Some(body)).await;
    let next = home
        .ok(
            "POST",
            &format!("{}/follow-ups", at(&task)),
            Some(json!({"title": "Eat"})),
        )
        .await;
    assert_eq!(next["status"], "draft");
    assert_eq!(next["project_id"], mobile["id"]);
    let file = json!({"file_name": "a.txt", "mime_type": "text/plain", "size_bytes": 1});
    home.ok("POST", &format!("{}/attachments", at(&task)), Some(file))
        .await;
    let comment = json!({"body_md": "With salt"});
    home.ok("POST", &format!("{}/comments", at(&task)), Some(comment))
        .await;

    home.later(0).await;
    assert!(hook.is_quiet(), "a draft is not for a bot");
    home.patch(&task, json!({"status": "todo"})).await;
    home.later(0).await;

    let (headers, body) = hook.take().pop().unwrap();
    let path = format!("/bots/{}/secret", text(&home.bot));
    let secret = home.ok("GET", &path, None).await;
    assert_eq!(
        headers["webhook-signature"],
        signature(&secret["secret"], &headers, &body)
    );
    let run = home.runs(&task).await.remove(0);
    assert_eq!(run["state"], "delivered");
    let payload: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(payload["version"], 1);
    assert_eq!(payload["type"], "task.ready");
    assert_eq!(payload["bot_id"], home.bot);
    assert_eq!(payload["workspace"]["name"], "Home");
    assert_eq!(payload["run"]["id"], run["id"]);
    assert_eq!(payload["task"]["title"], "Cook");
    assert_eq!(payload["project_path"], json!(["Overload", "Mobile"]));
    let prompts: Vec<&Value> = payload["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|label| &label["prompt"])
        .collect();
    assert_eq!(prompts, ["Do everywhere", "Do here"]);
    assert_eq!(payload["subtasks"][0]["title"], "Shop");
    assert_eq!(payload["comments"][0]["body_md"], "With salt");
    assert_eq!(payload["comments"][0]["author_name"], OLIVE);
    assert_eq!(payload["comments"][0]["author_is_bot"], false);
    assert_eq!(payload["links"][0]["kind"], "next_to_start");
    assert_eq!(payload["links"][0]["other_task"]["title"], "Eat");
    let file = &payload["attachments"][0];
    assert_eq!(file["attachment"]["file_name"], "a.txt");
    assert!(text(&file["download_url"]).contains("X-Amz-Signature"));
    let url = format!("https://dorure.test/t/{}", text(&task["id"]));
    assert_eq!(payload["url"], url);

    // The log has the same body, the status and the answer.
    let log = home.deliveries().await.remove(0);
    assert_eq!(log["id"], headers["webhook-id"].to_str().unwrap());
    assert_eq!(
        (&log["status"], &log["event"]),
        (&json!("delivered"), &json!("task.ready"))
    );
    assert_eq!((&log["body"], &log["task_id"]), (&json!(body), &task["id"]));
    assert_eq!(log["attempts"][0]["status"], 200);
    assert_eq!(log["attempts"][0]["response"], "said  so");
    assert!(log["attempts"][0]["latency_ms"].is_i64());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_failed_webhook_is_sent_again_with_the_same_id(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    hook.answer(500);
    let task = home.task("a").await;
    home.later(0).await;
    let (first, _) = hook.one();
    assert_eq!(home.state(&task).await, "pending");
    home.later(20).await;
    assert!(hook.is_quiet(), "it waits 30 seconds");
    hook.answer(204);
    home.later(15).await;
    let (second, _) = hook.one();
    assert_eq!(first["webhook-id"], second["webhook-id"]);
    assert_eq!(home.state(&task).await, "delivered");
    let log = home.deliveries().await.remove(0);
    let statuses: Vec<&Value> = log["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|attempt| &attempt["status"])
        .collect();
    assert_eq!(statuses, [500, 204]);
    home.later(3).await;
    assert!(hook.is_quiet());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_last_failure_ends_in_error_and_a_person_can_retry(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    hook.answer(503);
    let task = home.task("a").await;
    home.later(0).await;
    for wait in [30, 120, 300, 600, 780, 900] {
        assert_eq!(home.status(&task).await, "todo");
        home.later(wait + 1).await;
    }
    assert_eq!(hook.take().len(), 7);
    assert_eq!(home.status(&task).await, "error");
    let run = home.runs(&task).await.remove(0);
    let reason = "The webhook failed 7 times. The last answer was 503.";
    assert_eq!(
        (&run["state"], &run["error"]),
        (&json!("error"), &json!(reason))
    );
    let comment = home.comments(&task).await.remove(0);
    assert_eq!(
        (&comment["body_md"], &comment["author_id"]),
        (&json!(reason), &home.bot)
    );
    // The server made these events, and the push service reads them later.
    let made: Vec<(String, bool)> =
        sqlx::query_as("SELECT kind, actor_id IS NULL FROM events ORDER BY seq DESC LIMIT 3")
            .fetch_all(&home.app.pool)
            .await
            .unwrap();
    let kinds = ["comment.created", "task.updated", "run.failed"];
    assert_eq!(made, kinds.map(|kind| (kind.to_owned(), true)));
    home.later(10_000).await;
    assert!(hook.is_quiet());

    // Redeliver puts the task back, with a new run and a new window.
    hook.answer(200);
    let delivery = home.deliveries().await.remove(0);
    assert_eq!(delivery["status"], "failed");
    let path = format!("/deliveries/{}/redeliver", text(&delivery["id"]));
    let again = home.ok("POST", &path, None).await;
    assert_ne!(again["id"], run["id"]);
    assert_eq!(home.status(&task).await, "todo");
    home.later(0).await;
    let (headers, _) = hook.one();
    assert_ne!(
        json!(headers["webhook-id"].to_str().unwrap()),
        delivery["id"]
    );
    assert_eq!(home.state(&task).await, "delivered");
    assert_eq!(home.runs(&task).await.len(), 2);

    // The run of the first delivery is over now.
    home.start(&task).await;
    let (status, error) = home.call("POST", &path, None).await;
    assert_eq!(
        (status, &error["code"]),
        (StatusCode::CONFLICT, &json!("nothing_to_redeliver"))
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_run_without_an_acknowledgement_fails_in_time(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let late = home.task("late").await;
    home.later(0).await;
    home.later(4 * 60).await;
    assert_eq!(home.status(&late).await, "todo");
    let before = Timestamp::now().as_millisecond() << 16;
    home.later(61).await;
    assert_eq!(home.status(&late).await, "error");
    // A device syncs an older edit.
    let push = json!({"client_id": home.bot, "operations": [{
        "id": home.bot, "workspace_id": home.workspace.rsplit('/').next(),
        "time": format!("{before:016x}"),
        "command": {"type": "update_task", "id": late["id"], "fields": {"status": "draft"}},
    }]});
    let (_, pushed) = home
        .app
        .call("POST", "/v1/sync/push", OLIVE, Some(push))
        .await;
    assert_eq!(pushed["results"][0]["rejection"], Value::Null, "{pushed}");
    assert_eq!(home.status(&late).await, "error");
    let reason = "The bot did not acknowledge the task within 5 min.";
    assert_eq!(home.runs(&late).await[0]["error"], reason);
    assert_eq!(home.comments(&late).await[0]["body_md"], reason);

    // Each bot has its own time, and an acknowledgement stops the clock.
    home.set_bot(json!({"ack_timeout_minutes": 2})).await;
    let (late, good) = (home.task("late").await, home.task("good").await);
    home.later(0).await;
    let run = text(&home.runs(&good).await[0]["id"]).to_owned();
    for _ in 0..2 {
        let path = format!("/v1/runs/{run}/ack");
        let run = home.bot_ok("POST", &path, json!({})).await;
        assert_eq!(
            (&run["state"], &run["ack_by"]),
            (&json!("acknowledged"), &Value::Null)
        );
    }
    home.later(125).await;
    assert_eq!(home.status(&late).await, "error");
    assert_eq!(
        (home.status(&good).await, home.state(&good).await),
        (json!("todo"), json!("acknowledged"))
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_fourth_task_waits_in_the_queue(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let mut tasks = Vec::new();
    for title in ["a", "b", "c", "d", "e"] {
        tasks.push(home.task(title).await);
    }
    home.later(0).await;
    let titles = |got: Vec<(HeaderMap, String)>| -> BTreeSet<String> {
        let title = |body: &str| {
            let body: Value = serde_json::from_str(body).unwrap();
            text(&body["task"]["title"]).to_owned()
        };
        got.iter().map(|(_, body)| title(body)).collect()
    };
    let set = |titles: &[&str]| titles.iter().map(|&title| title.to_owned()).collect();
    assert_eq!(titles(hook.take()), set(&["a", "b", "c"]));
    for (task, place) in tasks.iter().zip([None, None, None, Some(1), Some(2)]) {
        assert_eq!(home.runs(task).await[0]["queue_position"], json!(place));
    }
    assert_eq!(home.inbox().await, NONE, "the bot is full");
    let queued = text(&home.runs(&tasks[3]).await[0]["id"]).to_owned();
    for (action, code) in [("claim", "bot_is_full"), ("ack", "not_claimed")] {
        let path = format!("/v1/runs/{queued}/{action}");
        home.bot_refused("POST", &path, json!({}), 409, code).await;
    }
    let start = json!({"status": "in_progress"});
    home.bot_refused("PATCH", &at(&tasks[3]), start, 409, "not_claimed")
        .await;

    // A run that waits for a person keeps its slot. One that ends gives it back.
    home.later(0).await;
    assert!(hook.is_quiet());
    home.bot_ok("PATCH", &at(&tasks[1]), done()).await;
    assert_eq!(home.state(&tasks[1]).await, "done");
    home.later(0).await;
    assert_eq!(titles(hook.take()), set(&["d"]));
    // A lower limit lets the running ones finish.
    home.set_bot(json!({"max_concurrent_runs": 1})).await;
    home.patch(&tasks[0], done()).await;
    home.later(0).await;
    assert!(hook.is_quiet());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_one_of_two_workers_claims_a_run(pool: PgPool) {
    let mut home = Home::new(pool, None).await;
    let task = home.task("a").await;
    home.later(0).await;
    let run = home.inbox().await.remove(0);
    assert_eq!(
        (&run["task_id"], &run["state"]),
        (&task["id"], &json!("pending"))
    );

    // The lock makes both ask at the same time.
    let mut lock = home.app.pool.begin().await.unwrap();
    sqlx::query("SELECT FROM workspaces FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let path = format!("/v1/runs/{}/claim", text(&run["id"]));
    let release = async {
        lock_wait(&home.app).await;
        lock.commit().await.unwrap();
    };
    let (one, two, ()) = tokio::join!(
        home.as_bot("POST", &path, json!({})),
        home.as_bot("POST", &path, json!({})),
        release,
    );
    let (won, lost) = if one.0 == StatusCode::OK {
        (one, two)
    } else {
        (two, one)
    };
    assert_eq!(won.0, StatusCode::OK, "{}", won.1);
    assert_eq!(
        (lost.0, &lost.1["code"]),
        (StatusCode::CONFLICT, &json!("not_claimable"))
    );
    assert_eq!(won.1["type"], "task.ready");
    assert_eq!(won.1["run"]["state"], "delivered");
    assert!(won.1["run"]["ack_by"].is_string());
    assert_eq!(home.inbox().await, NONE);

    // The inbox has the same deadline as a webhook.
    home.later(301).await;
    assert_eq!(home.status(&task).await, "error");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_answer_goes_back_to_the_bot(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let task = home.task("a").await;
    home.later(0).await;
    hook.take();
    let run = text(&home.runs(&task).await[0]["id"]).to_owned();
    let path = format!("/v1/runs/{run}/question");
    for choices in [
        json!(["a", "b", "c", "d"]),
        json!([" "]),
        json!(["x".repeat(256)]),
    ] {
        let question = json!({"body_md": "Which one?", "choices": choices});
        home.bot_refused("POST", &path, question, 422, "invalid")
            .await;
    }
    let question = json!({"body_md": "Which one?", "choices": ["Red", "Blue"]});
    let asked = home.bot_ok("POST", &path, question).await;
    assert_eq!(asked["state"], "awaiting_input");
    assert_eq!(asked["choices"], json!(["Red", "Blue"]));
    assert!(asked["acknowledged_at"].is_string());
    assert_eq!(home.status(&task).await, "in_progress");
    let question = home.comments(&task).await.remove(0);
    assert_eq!(
        (&question["id"], &question["author_id"]),
        (&asked["question_comment_id"], &home.bot)
    );

    // A comment of a bot is no answer, and there is no deadline for a person.
    let comments = format!("{}/comments", at(&task));
    home.bot_ok("POST", &comments, json!({"body_md": "Hello?"}))
        .await;
    home.later(100_000).await;
    assert!(hook.is_quiet());
    assert_eq!(home.state(&task).await, "awaiting_input");

    // It comes from a device.
    let workspace = home.workspace.rsplit('/').next();
    let push = async |id: &str, text: &str, time: i64| {
        let push = json!({"client_id": home.bot, "operations": [{
            "id": id, "workspace_id": workspace, "time": format!("{:016x}", time << 16),
            "command": {"type": "create_comment", "id": id, "task_id": task["id"],
                "fields": {"body_md": text}},
        }]});
        let path = "/v1/sync/push";
        let (_, pushed) = home.app.call("POST", path, OLIVE, Some(push)).await;
        assert_eq!(pushed["results"][0]["rejection"], Value::Null, "{pushed}");
    };
    // This one is from before the question.
    push("00000000-0000-0000-0000-0000000000aa", "Hm", 1).await;
    assert_eq!(home.state(&task).await, "awaiting_input");
    let now = Timestamp::now().as_millisecond() + 1;
    push("00000000-0000-0000-0000-0000000000ab", "Blue", now).await;
    assert_eq!(home.state(&task).await, "pending");
    home.later(0).await;
    let (_, payload) = hook.one();
    assert_eq!(payload["type"], "task.answered");
    assert_eq!(payload["answer"]["body_md"], "Blue");
    assert_eq!(payload["run"]["id"], run.as_str());
    assert_eq!(home.status(&task).await, "in_progress");
    let run = home
        .bot_ok("POST", &format!("/v1/runs/{run}/ack"), json!({}))
        .await;
    assert_eq!(run["state"], "active");

    // Another question, answered to a bot that is gone.
    let question = json!({"body_md": "Sure?"});
    let asked = home.bot_ok("POST", &path, question).await;
    assert_eq!(
        (&asked["answer_comment_id"], &asked["choices"]),
        (&Value::Null, &json!([]))
    );
    home.ok("POST", &comments, Some(json!({"body_md": "Yes"})))
        .await;
    home.set_bot(json!({"webhook_url": null})).await;
    home.later(0).await;
    assert_eq!(home.inbox().await.len(), 1, "the answer waits in the inbox");
    let claim = format!("/v1/runs/{}/claim", text(&asked["id"]));
    let payload = home.bot_ok("POST", &claim, json!({})).await;
    assert_eq!(
        (&payload["type"], &payload["answer"]["body_md"]),
        (&json!("task.answered"), &json!("Yes"))
    );
    home.later(301).await;
    assert_eq!(home.status(&task).await, "error");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_late_acknowledgement_does_not_hide_an_answer(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let task = home.task("a").await;
    home.later(0).await;
    hook.take();
    let run = home.start(&task).await;
    let repeat = async |home: &Home, state: &str| {
        home.bot_ok("POST", &format!("/v1/runs/{run}/ack"), json!({}))
            .await;
        assert_eq!(home.state(&task).await, state);
        home.bot_ok("PATCH", &at(&task), json!({"status": "in_progress"}))
            .await;
        assert_eq!(home.state(&task).await, state);
    };
    let question = format!("/v1/runs/{run}/question");
    let ask = json!({"body_md": "Which one?"});
    let answer = async |home: &Home| {
        let path = format!("{}/comments", at(&task));
        home.ok("POST", &path, Some(json!({"body_md": "Blue"})))
            .await;
    };
    home.bot_ok("POST", &question, ask.clone()).await;
    repeat(&home, "awaiting_input").await;

    // The first attempt fails.
    hook.answer(500);
    answer(&home).await;
    home.later(0).await;
    hook.take();
    repeat(&home, "pending").await;
    home.bot_refused("POST", &question, ask.clone(), 409, "answer_waiting")
        .await;
    hook.answer(200);
    home.later(31).await;
    assert_eq!(hook.one().1["answer"]["body_md"], "Blue");
    repeat(&home, "active").await;

    // The bot has the answer before its webhook answers.
    home.bot_ok("POST", &question, ask.clone()).await;
    answer(&home).await;
    let (gate, tick) = hold(&home, &hook).await;
    repeat(&home, "active").await;
    gate.notify_one();
    tick.await.unwrap();
    assert_eq!(home.state(&task).await, "active");

    // The bot has the answer, and its webhook never answers.
    home.bot_ok("POST", &question, ask.clone()).await;
    answer(&home).await;
    hook.answer(0);
    home.later(0).await;
    hook.take();
    hook.answer(500);
    home.later(31).await;
    hook.take();
    assert_eq!(home.state(&task).await, "pending");
    repeat(&home, "active").await;
    hook.answer(200);
    home.later(3600).await;
    assert!(hook.is_quiet());

    // Nobody has claimed this one.
    home.set_bot(json!({"webhook_url": null})).await;
    home.bot_ok("POST", &question, ask).await;
    answer(&home).await;
    repeat(&home, "pending").await;
    assert_eq!(home.inbox().await.len(), 1);
    home.bot_ok("POST", &format!("/v1/runs/{run}/claim"), json!({}))
        .await;
    repeat(&home, "active").await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bot_cannot_start_without_a_run(pool: PgPool) {
    let mut home = Home::new(pool, None).await;
    let start = json!({"status": "in_progress"});
    let new = json!({"title": "a", "delegate_id": home.bot, "start_date": "2999-01-01"});
    let task = home.ok("POST", "/tasks", Some(new)).await;
    home.bot_refused("PATCH", &at(&task), start.clone(), 409, "no_run")
        .await;
    // A task that the bot made for another bot, or for itself.
    let parent = home.task("parent").await;
    let (other, _) = home.app.bot(&home.workspace).await;
    let new = json!({"title": "c", "parent_task_id": parent["id"], "delegate_id": other});
    let task = home.bot_ok("POST", "/tasks", new.clone()).await;
    home.bot_refused("PATCH", &at(&task), start.clone(), 409, "no_run")
        .await;
    assert_eq!(home.state(&task).await, "pending");
    for path in ["/tasks".to_owned(), format!("{}/follow-ups", at(&parent))] {
        let mut new = new.clone();
        new["status"] = json!("in_progress");
        new["delegate_id"] = home.bot.clone();
        home.bot_refused("POST", &path, new, 409, "no_run").await;
    }
    home.ok("DELETE", &at(&parent), None).await;
    // The run failed in the meantime.
    let task = home.task("b").await;
    let run = text(&home.inbox().await[0]["id"]).to_owned();
    home.bot_ok("POST", &format!("/v1/runs/{run}/claim"), json!({}))
        .await;
    home.later(301).await;
    home.bot_refused("PATCH", &at(&task), start, 409, "no_run")
        .await;
    assert_eq!(home.status(&task).await, "error");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bot_does_only_what_it_is_allowed_to(pool: PgPool) {
    let mut home = Home::new(pool, None).await;
    let task = home.task("a").await;
    let other = home.ok("POST", "/tasks", Some(json!({"title": "b"}))).await;
    home.later(0).await;
    let run = text(&home.inbox().await[0]["id"]).to_owned();
    home.bot_ok("POST", &format!("/v1/runs/{run}/claim"), json!({}))
        .await;

    let events = home.app.events(&home.workspace).await.len();
    for patch in [
        json!({"title": "x"}),
        json!({"status": "todo"}),
        json!({"status": "draft"}),
        json!({"status": "in_progress", "priority": 1}),
        json!({"delegate_id": null}),
        json!({"assignee_id": home.bot}),
        json!({"label_ids": []}),
        json!({"due_date": null}),
        json!({"description_md": ""}),
    ] {
        home.bot_refused("PATCH", &at(&task), patch, 403, "forbidden")
            .await;
    }
    let inbox_task = json!({"title": "c"});
    let under_other = json!({"title": "c", "parent_task_id": other["id"]});
    for (method, path, body) in [
        ("PATCH", at(&other), json!({"status": "in_progress"})),
        ("PATCH", at(&other), done()),
        ("DELETE", at(&task), json!({})),
        ("POST", "/tasks".to_owned(), inbox_task.clone()),
        ("POST", "/tasks".to_owned(), under_other.clone()),
        ("POST", format!("{}/follow-ups", at(&other)), inbox_task),
        ("POST", format!("{}/follow-ups", at(&task)), under_other),
        (
            "POST",
            format!("{}/links", at(&task)),
            json!({"kind": "implemented_by", "target_task_id": other["id"]}),
        ),
        (
            "PATCH",
            format!("/bots/{}", text(&home.bot)),
            json!({"name": "x"}),
        ),
        ("DELETE", format!("/bots/{}", text(&home.bot)), json!({})),
        (
            "GET",
            format!("/bots/{}/secret", text(&home.bot)),
            json!({}),
        ),
        (
            "GET",
            format!("/bots/{}/deliveries", text(&home.bot)),
            json!({}),
        ),
    ] {
        home.bot_refused(method, &path, body, 403, "forbidden")
            .await;
    }
    assert_eq!(home.app.events(&home.workspace).await.len(), events);

    // To start acknowledges the run too.
    home.bot_ok("PATCH", &at(&task), json!({"status": "in_progress"}))
        .await;
    assert_eq!(home.state(&task).await, "active");
    let body = json!({"title": "part", "parent_task_id": task["id"]});
    let part = home.bot_ok("POST", "/tasks", body).await;
    assert_eq!(
        (&part["created_by"], &part["assignee_id"]),
        (&home.bot, &task["assignee_id"])
    );
    home.bot_ok("PATCH", &at(&part), done()).await;
    let body = json!({"title": "next", "delegate_id": home.bot});
    let path = format!("{}/follow-ups", at(&task));
    let next = home.bot_ok("POST", &path, body.clone()).await;
    assert_eq!(
        (&next["status"], &next["assignee_id"]),
        (&json!("draft"), &task["assignee_id"])
    );
    assert_eq!(home.runs(&next).await, NONE);
    let reason = json!({"kind": "merged_pr", "url": "https://example.com/1", "note": "Green"});
    let close = json!({"status": "done", "close_reason": reason});
    let closed = home.bot_ok("PATCH", &at(&task), close).await;
    assert_eq!(closed["closed_by"], home.bot);
    assert_eq!(home.state(&task).await, "done");

    // The follow-up started, and the bot gets it.
    assert_eq!(home.status(&next).await, "todo");
    assert_eq!(home.inbox().await[0]["task_id"], next["id"]);
    // A follow-up of a closed task has nothing to wait for.
    assert_eq!(home.bot_ok("POST", &path, body).await["status"], "todo");
    home.bot_ok("PATCH", &at(&next), json!({"status": "error"}))
        .await;
    assert_eq!(home.state(&next).await, "error");

    // The routes of a bot are not for people.
    for (method, path) in [
        ("GET", "/v1/bots/me/inbox".to_owned()),
        ("POST", format!("/v1/runs/{run}/ack")),
    ] {
        let (status, _) = home.app.call(method, &path, OLIVE, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    // A run is only for its own bot.
    let (_, colleague) = home.app.bot(&home.workspace).await;
    let elsewhere = home.app.workspace("basil@example.com").await;
    let (_, stranger) = home.app.bot(&elsewhere).await;
    for secret in [colleague, stranger] {
        for action in ["claim", "ack", "question"] {
            let path = format!("/v1/runs/{run}/{action}");
            let body = Some(json!({"body_md": "x"}));
            let (status, _) = home.app.send("POST", &path, Some(&secret), body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
        }
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_person_takes_a_task_back(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    for patch in [
        json!({"delegate_id": null}),
        json!({"status": "draft"}),
        json!({"status": "in_progress"}),
        json!({"start_date": "2999-01-01"}),
    ] {
        hook.answer(500);
        let task = home.task("a").await;
        home.later(0).await;
        hook.take();
        home.patch(&task, patch.clone()).await;
        assert_eq!(home.state(&task).await, "cancelled", "{patch}");
        assert_eq!(home.deliveries().await[0]["status"], "cancelled");
        home.later(3600).await;
        assert!(hook.is_quiet());
        home.ok("DELETE", &at(&task), None).await;
    }
    hook.answer(200);

    // Also after the bot acknowledged it and got it again.
    for received in [false, true] {
        let task = home.task("a").await;
        home.later(0).await;
        hook.take();
        let run = text(&home.runs(&task).await[0]["id"]).to_owned();
        home.bot_ok("POST", &format!("/v1/runs/{run}/ack"), json!({}))
            .await;
        let delivery = text(&home.deliveries().await[0]["id"]).to_owned();
        home.ok("POST", &format!("/deliveries/{delivery}/redeliver"), None)
            .await;
        if received {
            home.later(0).await;
            hook.take();
        }
        home.patch(&task, json!({"status": "in_progress"})).await;
        assert_eq!(home.state(&task).await, "cancelled", "{received}");
        home.later(3600).await;
        assert!(hook.is_quiet());
        assert_eq!(home.status(&task).await, "in_progress");
    }

    // Nobody can start before a predecessor ends.
    let first = home
        .ok("POST", "/tasks", Some(json!({"title": "first"})))
        .await;
    let task = home.task("a").await;
    let link = json!({"kind": "next_to_start", "target_task_id": task["id"]});
    home.ok("POST", &format!("{}/links", at(&first)), Some(link))
        .await;
    assert_eq!(home.state(&task).await, "cancelled");
    home.ok("DELETE", &at(&first), None).await;
    assert_eq!(home.state(&task).await, "pending");

    // Back to Todo starts the work over, and a deleted task ends it.
    home.later(0).await;
    home.start(&task).await;
    home.patch(&task, json!({"status": "todo"})).await;
    let states: Vec<Value> = home
        .runs(&task)
        .await
        .iter()
        .map(|run| run["state"].clone())
        .collect();
    assert_eq!(states, ["pending", "cancelled", "cancelled"]);
    home.ok("DELETE", &at(&task), None).await;
    assert_eq!(home.state(&task).await, "cancelled");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_undo_of_a_close_gives_the_run_back(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let task = home.task("a").await;
    let run = async |home: &Home| {
        let runs = home.runs(&task).await;
        assert_eq!(runs.len(), 1);
        let mut run = runs[0].clone();
        // The deadline moves by the time that the task was closed.
        run["ack_by"] = json!(run["ack_by"].is_string());
        run
    };
    let undo = async |home: &Home| {
        let (status, before) = (home.status(&task).await, run(home).await);
        home.patch(&task, done()).await;
        assert_eq!(run(home).await["state"], "done");
        home.patch(&task, json!({"status": status})).await;
        assert_eq!(run(home).await, before);
    };

    // The queue, and then a delivery that the close cancelled.
    undo(&home).await;
    hook.answer(500);
    home.later(0).await;
    hook.one();
    undo(&home).await;
    hook.answer(200);
    home.later(0).await;
    hook.one();
    assert_eq!(home.state(&task).await, "delivered");
    undo(&home).await;
    // A close just before the deadline, and an Undo after it.
    home.set_bot(json!({"ack_timeout_minutes": 1})).await;
    sqlx::query("UPDATE bot_runs SET ack_by = now() + interval '30 seconds'")
        .execute(&home.app.pool)
        .await
        .unwrap();
    home.patch(&task, done()).await;
    sqlx::query("UPDATE bot_runs SET ended_at = ended_at - interval '2 minutes'")
        .execute(&home.app.pool)
        .await
        .unwrap();
    home.patch(&task, json!({"status": "todo"})).await;
    home.later(60).await;
    assert_eq!(home.state(&task).await, "delivered");
    let id = text(&run(&home).await["id"]).to_owned();
    home.bot_ok("POST", &format!("/v1/runs/{id}/ack"), json!({}))
        .await;
    undo(&home).await;
    home.start(&task).await;
    undo(&home).await;
    let question = json!({"body_md": "Which?", "choices": ["a", "b"]});
    let ask = format!("/v1/runs/{id}/question");
    home.bot_ok("POST", &ask, question.clone()).await;
    undo(&home).await;
    home.later(0).await;
    assert!(hook.is_quiet(), "the bot hears nothing of it");
    home.bot_ok("POST", &ask, question).await;

    // A bot that is late does not open the task again.
    home.patch(&task, done()).await;
    let error = json!({"status": "error"});
    home.bot_refused("PATCH", &at(&task), error, 422, "invalid_transition")
        .await;
    // Another status starts the work over.
    home.patch(&task, json!({"status": "todo"})).await;
    let states = async |home: &Home| {
        let runs = home.runs(&task).await;
        let states = runs.iter().map(|run| text(&run["state"]).to_owned());
        states.collect::<Vec<_>>()
    };
    assert_eq!(states(&home).await, ["pending", "done"]);

    // This close ends no run, and the older one stays over.
    home.patch(&task, json!({"status": "in_progress"})).await;
    home.patch(&task, done()).await;
    home.patch(&task, json!({"status": "in_progress"})).await;
    assert_eq!(states(&home).await, ["cancelled", "done"]);
    home.patch(&task, json!({"status": "todo"})).await;

    // Later, or after a close of the bot, the run stays over.
    home.later(0).await;
    home.start(&task).await;
    home.patch(&task, done()).await;
    sqlx::query("UPDATE bot_runs SET ended_at = ended_at - interval '6 minutes'")
        .execute(&home.app.pool)
        .await
        .unwrap();
    home.patch(&task, json!({"status": "in_progress"})).await;
    assert_eq!(states(&home).await, ["done", "cancelled", "done"]);
    home.patch(&task, json!({"status": "todo"})).await;
    home.later(0).await;
    home.start(&task).await;
    home.bot_ok("PATCH", &at(&task), done()).await;
    home.patch(&task, json!({"status": "in_progress"})).await;
    assert_eq!(states(&home).await, ["done", "done", "cancelled", "done"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_task_starts_when_its_day_comes(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let day = (home.now + SignedDuration::from_hours(48)).strftime("%F");
    let new = json!({"title": "a", "delegate_id": home.bot, "start_date": day.to_string()});
    let task = home.ok("POST", "/tasks", Some(new.clone())).await;
    let blocked = home.ok("POST", "/tasks", Some(new)).await;
    let first = home.ok("POST", "/tasks", Some(json!({"title": "b"}))).await;
    let link = json!({"kind": "next_to_start", "target_task_id": blocked["id"]});
    home.ok("POST", &format!("{}/links", at(&first)), Some(link))
        .await;
    home.later(0).await;
    assert_eq!(home.runs(&task).await, NONE);
    home.later(48 * 3600).await;
    assert_eq!(hook.one().1["task"]["id"], task["id"]);
    assert_eq!(home.runs(&blocked).await, NONE);

    // Each commit wakes the worker, so it makes none when nothing is due. This lock would hold one.
    let mut lock = home.app.pool.begin().await.unwrap();
    sqlx::query("SELECT FROM workspaces FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let tick = worker::tick(&home.state, home.now);
    let idle = tokio::time::timeout(Duration::from_secs(5), tick).await;
    idle.expect("it waits for the lock").unwrap();
}

/// Starts a tick whose webhook has arrived and does not answer before the gate opens.
async fn hold(home: &Home, hook: &Receiver) -> (Arc<Notify>, tokio::task::JoinHandle<()>) {
    let gate = Arc::new(Notify::new());
    *hook.gate.lock().unwrap() = Some(gate.clone());
    // An earlier request can have left its permit.
    let _ = tokio::time::timeout(Duration::from_millis(1), hook.arrived.notified()).await;
    let (state, now) = (home.state.clone(), Timestamp::now());
    let tick = tokio::spawn(async move { worker::tick(&state, now).await.unwrap() });
    hook.arrived.notified().await;
    *hook.gate.lock().unwrap() = None;
    (gate, tick)
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn what_happens_while_a_webhook_is_on_its_way(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    // The bot acknowledges before it answers.
    let task = home.task("a").await;
    let (gate, tick) = hold(&home, &hook).await;
    let (_, payload) = hook.one();
    // Another worker does not send it too.
    worker::tick(&home.state, Timestamp::now()).await.unwrap();
    assert!(hook.is_quiet());
    let run = text(&payload["run"]["id"]).to_owned();
    home.bot_ok("POST", &format!("/v1/runs/{run}/ack"), json!({}))
        .await;
    gate.notify_one();
    tick.await.unwrap();
    assert_eq!(home.state(&task).await, "acknowledged");
    assert_eq!(home.deliveries().await[0]["status"], "delivered");
    home.patch(&task, done()).await;

    // A person asks for another attempt, and this one fails.
    let task = home.task("c").await;
    let (gate, tick) = hold(&home, &hook).await;
    let id = hook.one().0["webhook-id"].to_str().unwrap().to_owned();
    hook.answer(500);
    home.ok("POST", &format!("/deliveries/{id}/redeliver"), None)
        .await;
    gate.notify_one();
    tick.await.unwrap();
    hook.answer(200);
    home.later(0).await;
    assert_eq!(hook.one().0["webhook-id"], id.as_str());
    home.patch(&task, done()).await;

    // A person starts over, and the old answer does not touch the new run.
    let task = home.task("b").await;
    let (gate, tick) = hold(&home, &hook).await;
    hook.take();
    home.patch(&task, json!({"status": "draft"})).await;
    home.patch(&task, json!({"status": "todo"})).await;
    gate.notify_one();
    tick.await.unwrap();
    assert_eq!(home.state(&task).await, "pending");
    home.later(0).await;
    assert_eq!(hook.one().1["run"]["id"], home.runs(&task).await[0]["id"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn redeliver_and_test_events(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, None).await;
    let test = format!("/bots/{}/test", text(&home.bot));
    let (status, error) = home.call("POST", &test, None).await;
    assert_eq!(
        (status.as_u16(), &error["code"]),
        (422, &json!("no_webhook"))
    );
    home.set_bot(json!({"webhook_url": hook.url})).await;
    hook.answer(401);
    let sent = home.ok("POST", &test, None).await;
    assert_eq!(
        (&sent["status"], &sent["event"]),
        (&json!("failed"), &json!("test.ping"))
    );
    assert_eq!(sent["attempts"][0]["status"], 401);
    assert_eq!(hook.one().1["type"], "test.ping");
    let again = format!("/deliveries/{}/redeliver", text(&sent["id"]));
    let (status, _) = home.call("POST", &again, None).await;
    assert_eq!(status.as_u16(), 422);

    // A delivery that waits goes out at once.
    let task = home.task("a").await;
    home.later(0).await;
    let (first, _) = hook.one();
    hook.answer(200);
    let path = |id: &str| format!("/deliveries/{id}/redeliver");
    let id = first["webhook-id"].to_str().unwrap();
    home.ok("POST", &path(id), None).await;
    home.later(0).await;
    assert_eq!(hook.one().0["webhook-id"], first["webhook-id"]);
    // One that the bot lost goes out with another id.
    home.ok("POST", &path(id), None).await;
    home.later(0).await;
    assert_ne!(hook.one().0["webhook-id"], first["webhook-id"]);
    assert_eq!(home.state(&task).await, "delivered");
    // So does one that the bot acknowledged and never started.
    let run = format!("/v1/runs/{}/ack", text(&home.runs(&task).await[0]["id"]));
    home.bot_ok("POST", &run, json!({})).await;
    home.ok("POST", &path(id), None).await;
    home.later(0).await;
    assert_eq!(hook.one().1["type"], "task.ready");
    assert_eq!(home.state(&task).await, "delivered");

    // Without a webhook, a run that waits stays in the inbox.
    hook.answer(500);
    let task = home.task("b").await;
    home.later(0).await;
    home.set_bot(json!({"webhook_url": null})).await;
    home.later(60).await;
    hook.take();
    assert_eq!(home.inbox().await[0]["task_id"], task["id"]);
    // Old entries of the log go away.
    home.later(31 * 24 * 3600).await;
    assert_eq!(home.deliveries().await, NONE);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn both_secrets_sign_for_a_day(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    let path = format!("/bots/{}/secret", text(&home.bot));
    let old = home.ok("GET", &path, None).await;
    assert_eq!(
        (&old["rotated_at"], &old["previous_secret"]),
        (&Value::Null, &Value::Null)
    );
    let new = home.ok("POST", &path, None).await;
    assert_ne!(new["secret"], old["secret"]);
    assert_eq!(new["previous_secret"], old["secret"]);
    assert_eq!(home.ok("GET", &path, None).await, new);

    home.task("a").await;
    home.later(0).await;
    let (headers, body) = hook.take().pop().unwrap();
    let sign = |answer: &Value| signature(&answer["secret"], &headers, &body);
    assert_eq!(
        headers["webhook-signature"],
        format!("{} {}", sign(&new), sign(&old))
    );
    home.task("b").await;
    home.later(24 * 3600).await;
    let (headers, body) = hook.take().pop().unwrap();
    assert_eq!(
        headers["webhook-signature"],
        signature(&new["secret"], &headers, &body)
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_deleted_bot_leaves_its_tasks(pool: PgPool) {
    let mut home = Home::new(pool, None).await;
    let (open, closed) = (home.task("open").await, home.task("closed").await);
    home.patch(&closed, done()).await;
    home.later(0).await;
    let bot = format!("/bots/{}", text(&home.bot));
    home.ok("DELETE", &bot, None).await;
    assert_eq!(home.state(&open).await, "cancelled");
    assert_eq!(
        home.ok("GET", &at(&open), None).await["delegate_id"],
        Value::Null
    );
    assert_eq!(
        home.ok("GET", &at(&closed), None).await["delegate_id"],
        home.bot
    );
    let (status, _) = home.as_bot("GET", "/v1/bots/me/inbox", Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let bots = home.ok("GET", "/bots", None).await;
    assert!(bots[0]["deactivated_at"].is_string());
    for (method, path) in [
        ("DELETE", bot.clone()),
        ("GET", format!("{bot}/secret")),
        ("POST", format!("{bot}/tokens")),
    ] {
        let (status, _) = home.call(method, &path, Some(json!({"name": "x"}))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
    }
    let again = json!({"delegate_id": home.bot});
    let (status, error) = home.call("PATCH", &at(&open), Some(again)).await;
    assert_eq!(
        (status.as_u16(), &error["code"]),
        (422, &json!("invalid_reference"))
    );
    // A closed task keeps it, and gets no run when it opens again.
    home.patch(&closed, json!({"status": "todo"})).await;
    assert_eq!(home.runs(&closed).await.len(), 1);
    assert_eq!(home.state(&closed).await, "done");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_deleted_workspace_sends_nothing(pool: PgPool) {
    let hook = Receiver::start().await;
    let mut home = Home::new(pool, Some(&hook)).await;
    hook.answer(500);
    home.task("a").await;
    home.later(0).await;
    home.task("b").await;
    hook.take();
    home.ok("DELETE", "", None).await;
    home.later(3600).await;
    assert!(hook.is_quiet());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_private_address_needs_the_setting(pool: PgPool) {
    let hook = Receiver::start().await;
    let home = Home::new(pool, Some(&hook)).await;
    let from = "Dorure <dorure@dorure.test>";
    let s3 = common::s3().unwrap();
    let config = Config::new("https://dorure.test", "smtp://127.0.0.1:1", from, s3).unwrap();
    let strict = App {
        router: dorure_server::app(AppState::new(home.app.pool.clone(), config)),
        ..home.app.clone()
    };
    let bot = format!("{}/bots/{}", home.workspace, text(&home.bot));
    let port = hook.url.rsplit(':').next().unwrap();
    for host in ["127.0.0.1", "localhost", "[::1]", "0x7f.1"] {
        home.set_bot(json!({"webhook_url": format!("http://{host}:{port}")}))
            .await;
        let (_, sent) = strict
            .call("POST", &format!("{bot}/test"), OLIVE, None)
            .await;
        let error = text(&sent["attempts"][0]["error"]);
        assert!(error.contains("private address"), "{host}: {sent}");
    }
    assert!(hook.is_quiet());
    for url in ["ftp://example.com", "example.com", ""] {
        let body = Some(json!({"webhook_url": url}));
        let (status, _) = strict.call("PATCH", &bot, OLIVE, body).await;
        assert_eq!(status.as_u16(), 422, "{url}");
    }
}
