//! What the clock does: series, reminders and the time zone of a person.

// clippy.toml allows `unwrap` only inside `#[test]` functions, not in their helpers.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::Duration;

use axum::http::StatusCode;
use common::App;
use dorure_domain::{Hlc, HlcTime};
use dorure_server::{AppState, worker};
use jiff::{SignedDuration, Timestamp, ToSpan, civil::Date, tz::TimeZone};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";

/// One workspace, seen by its owner, and a clock for the worker.
struct Home {
    app: App,
    state: AppState,
    workspace: String,
    now: Timestamp,
}

impl Home {
    async fn new(pool: PgPool) -> Self {
        let state = App::state(&pool, "smtp://127.0.0.1:1");
        let app = App::new(pool);
        let workspace = app.workspace(OLIVE).await;
        Self {
            app,
            state,
            workspace,
            now: Timestamp::now(),
        }
    }

    /// Calls a path of the workspace, or one that starts with `/v1`.
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let path = if path.starts_with("/v1") {
            path.to_owned()
        } else {
            format!("{}{path}", self.workspace)
        };
        self.app.call(method, &path, OLIVE, body).await
    }

    async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, body) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {body}");
        body
    }

    async fn refused(&self, method: &str, path: &str, body: Value, code: &str) {
        let (status, error) = self.call(method, path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {error}");
        assert_eq!(error["code"], code, "{body}: {error}");
    }

    async fn task(&self, fields: Value) -> Value {
        self.ok("POST", "/tasks", Some(fields)).await
    }

    async fn get(&self, task: &Value) -> Value {
        self.ok("GET", &at(task), None).await
    }

    async fn patch(&self, task: &Value, patch: Value) -> Value {
        self.ok("PATCH", &at(task), Some(patch)).await
    }

    /// The open tasks.
    async fn open(&self) -> Vec<Value> {
        let tasks = self.ok("GET", "/tasks?status=todo", None).await;
        tasks.as_array().unwrap().clone()
    }

    /// The only open task.
    async fn only(&self) -> Value {
        let open = self.open().await;
        assert_eq!(open.len(), 1, "{open:?}");
        open[0].clone()
    }

    async fn zone(&self, name: &str) {
        let settings = json!({"time_zone": name});
        let saved = self.ok("PATCH", "/v1/me/settings", Some(settings.clone()));
        assert_eq!(saved.await, settings);
    }

    async fn tick(&mut self, now: Timestamp) {
        self.now = now;
        worker::tick(&self.state, now).await.unwrap();
    }

    /// The reminders that fired, as the task and what the event says.
    async fn reminded(&self) -> Vec<(Value, Value)> {
        let events = sqlx::query_as::<_, (Uuid, Value, bool)>(
            "SELECT entity_id, payload, actor_id IS NULL FROM events
             WHERE kind = 'task.reminded' ORDER BY seq",
        );
        let events = events.fetch_all(&self.app.pool).await.unwrap();
        assert!(events.iter().all(|(.., by_server)| *by_server));
        events
            .into_iter()
            .map(|(task, payload, _)| (json!(task), payload["reminder"]["new"].clone()))
            .collect()
    }
}

fn at(task: &Value) -> String {
    format!("/tasks/{}", task["id"].as_str().unwrap())
}

fn done() -> Value {
    json!({"status": "done", "close_reason": {"kind": "completed"}})
}

fn todo() -> Value {
    json!({"status": "todo"})
}

/// A day, counted from today in UTC.
fn day(days: i32) -> Date {
    let today = TimeZone::UTC.to_datetime(Timestamp::now()).date();
    today + days.days()
}

fn daily() -> Value {
    json!({"rule": "FREQ=DAILY"})
}

fn hours(hours: i64) -> SignedDuration {
    SignedDuration::from_hours(hours)
}

/// The fields that stay from one occurrence to the next.
fn lasting(task: &Value) -> Value {
    let mut task = task.clone();
    for field in ["id", "position", "created_at", "updated_at", "due_date"] {
        task.as_object_mut().unwrap().remove(field);
    }
    task
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_late_close_makes_the_occurrence_of_tomorrow(pool: PgPool) {
    let home = Home::new(pool).await;
    let (bot, _) = home.app.bot(&home.workspace).await;
    let project = home
        .ok("POST", "/projects", Some(json!({"name": "House"})))
        .await;
    let label = home.ok("POST", "/labels", Some(json!({"name": "Green"})));
    let label = label.await;
    let first = home
        .task(json!({
            "title": "Water the plants", "description_md": "All of them", "priority": 2,
            "project_id": project["id"], "label_ids": [label["id"]], "delegate_id": bot,
            "due_date": day(-3), "recurrence": daily(),
            "reminders": [{"relative_to": "due", "minutes_before": 30}],
        }))
        .await;
    home.task(json!({"title": "Later", "project_id": project["id"], "status": "draft"}))
        .await;
    assert_eq!(
        first["recurrence"],
        json!({"rule": "FREQ=DAILY", "from_completion": false, "drives": "due", "anchor": day(-3)})
    );
    // An open occurrence blocks the next one.
    home.patch(&first, json!({"title": "Water the flowers"}))
        .await;
    let first = home.only().await;

    home.patch(&first, done()).await;
    let next = home.only().await;
    assert_ne!(next["id"], first["id"]);
    assert_eq!(next["due_date"], json!(day(1)));
    assert_eq!(lasting(&next), lasting(&first));
    assert!(next["series_id"].is_string());
    let tasks = home.ok("GET", "/tasks", None).await;
    let titles: Vec<_> = tasks
        .as_array()
        .unwrap()
        .iter()
        .map(|t| &t["title"])
        .collect();
    assert_eq!(titles, ["Water the flowers", "Water the flowers", "Later"]);

    // A new reason is no new close.
    let wont = json!({"status": "cancelled", "close_reason": {"kind": "wont_do"}});
    let note = json!({"close_reason": {"kind": "completed", "note": "At last"}});
    home.patch(&first, note).await;
    assert_eq!(home.only().await["id"], next["id"]);
    // Cancelled goes on too. Without the rule, the series ends.
    home.patch(&next, wont).await;
    let last = home.only().await;
    assert_eq!(last["due_date"], json!(day(2)));
    let ended = home.patch(&last, json!({"recurrence": null})).await;
    assert_eq!(ended["series_id"], first["series_id"]);
    home.patch(&last, done()).await;
    assert_eq!(home.open().await, [] as [Value; 0]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn every_with_a_mark_counts_from_the_close(pool: PgPool) {
    let home = Home::new(pool).await;
    let every = json!({"rule": "FREQ=DAILY;INTERVAL=3", "from_completion": true});
    for (title, due) in [("late", -5), ("early", 9)] {
        let task = json!({"title": title, "start_date": day(due - 1), "due_date": day(due),
            "recurrence": {"rule": every["rule"], "from_completion": true, "drives": "due"}});
        let task = home.task(task).await;
        home.patch(&task, done()).await;
        let next = home.only().await;
        assert_eq!(next["due_date"], json!(day(3)), "{title}");
        assert_eq!(next["start_date"], json!(day(2)), "{title}");
        home.ok("DELETE", &at(&next), None).await;
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_reopened_occurrence_takes_its_place_back(pool: PgPool) {
    let home = Home::new(pool).await;
    let new = json!({"title": "a", "due_date": day(0), "recurrence": daily()});
    let first = home.task(new).await;
    // Twice, because the deleted one must not count as an occurrence in between.
    for _ in 0..2 {
        home.patch(&first, done()).await;
        assert_eq!(home.only().await["due_date"], json!(day(1)));
        home.patch(&first, todo()).await;
        let open = home.only().await;
        assert_eq!(
            (&open["id"], &open["series_id"]),
            (&first["id"], &first["series_id"])
        );
        assert_eq!(open["recurrence"], first["recurrence"]);
    }

    // Someone who works on the next one keeps it, and the old one is a task of its own.
    home.patch(&first, done()).await;
    let second = home.only().await;
    let comment = json!({"body_md": "Two litres"});
    home.ok("POST", &format!("{}/comments", at(&second)), Some(comment))
        .await;
    let alone = home.patch(&first, todo()).await;
    assert_eq!(
        (&alone["series_id"], &alone["recurrence"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(home.open().await.len(), 2);
    home.patch(&first, done()).await;
    assert_eq!(home.only().await["id"], second["id"]);

    // An occurrence from before the last close does not take the open one away.
    home.patch(&second, done()).await;
    let third = home.only().await;
    home.patch(&third, done()).await;
    let fourth = home.only().await;
    let alone = home.patch(&second, todo()).await;
    assert_eq!(alone["series_id"], Value::Null);
    assert_eq!(home.get(&fourth).await["status"], "todo");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_next_occurrence_gets_the_subtasks_open_again(pool: PgPool) {
    let home = Home::new(pool).await;
    let under = async |parent: &Value, mut fields: Value| {
        fields["parent_task_id"] = parent["id"].clone();
        home.task(fields).await
    };
    let children = async |parent: &Value| {
        let tasks = home.ok("GET", "/tasks", None).await;
        let mut tasks = tasks.as_array().unwrap().clone();
        tasks.retain(|task| task["parent_task_id"] == parent["id"]);
        tasks.sort_by_key(|task| task["title"].to_string());
        tasks
    };
    let weekly = json!({"rule": "FREQ=WEEKLY"});
    let new = json!({"title": "Groceries", "due_date": day(0), "recurrence": weekly});
    let first = home.task(new).await;
    let milk = under(
        &first,
        json!({"title": "milk", "due_date": day(-1), "priority": 2}),
    )
    .await;
    under(&milk, json!({"title": "oat"})).await;
    under(&first, json!({"title": "bread"})).await;
    under(
        &first,
        json!({"title": "water", "due_date": day(0), "recurrence": daily()}),
    )
    .await;
    let again = under(&first, json!({"title": "milk again"})).await;
    let duplicate = json!({"status": "cancelled",
        "close_reason": {"kind": "duplicate", "other_task_id": milk["id"]}});
    home.patch(&again, duplicate).await;
    let gone = under(&first, json!({"title": "gone"})).await;
    home.ok("DELETE", &at(&gone), None).await;
    home.patch(&milk, done()).await;

    let next = async || {
        let open = home.open().await;
        let mut open = open
            .into_iter()
            .filter(|task| task["title"] == "Groceries" && task["id"] != first["id"]);
        (open.next(), open.next())
    };
    // Twice, because an untouched occurrence goes away with its subtasks.
    for _ in 0..2 {
        home.patch(&first, done()).await;
        let (second, more) = next().await;
        let second = second.unwrap();
        assert_eq!(more, None);
        let copies = children(&second).await;
        let titles: Vec<_> = copies.iter().map(|task| &task["title"]).collect();
        assert_eq!(titles, ["bread", "milk"]);
        let copy = &copies[1];
        assert_eq!(copy["status"], "todo");
        assert_eq!(copy["due_date"], json!(day(6)));
        assert_eq!(copy["priority"], 2);
        assert_eq!(copies[0]["due_date"], Value::Null);
        assert_eq!(children(copy).await[0]["title"], "oat");
        // The closed one keeps its own.
        assert_eq!(home.get(&milk).await["status"], "done");
        let reopened = home.patch(&first, todo()).await;
        assert!(reopened["recurrence"].is_object());
        assert_eq!(next().await.0, None);
        assert_eq!(children(&second).await, [] as [Value; 0]);
    }

    // A change deep in the copy keeps it.
    home.patch(&first, done()).await;
    let second = next().await.0.unwrap();
    let milk = children(&second).await.remove(1);
    let oat = children(&milk).await.remove(0);
    home.patch(&oat, done()).await;
    assert_eq!(home.patch(&first, todo()).await["recurrence"], Value::Null);
    assert_eq!(home.get(&oat).await["status"], "done");

    // So does a new link between two copies.
    let bread = children(&second).await.remove(0);
    home.patch(&second, done()).await;
    let open = home.open().await;
    let third = open
        .iter()
        .find(|task| task["recurrence"]["rule"] == "FREQ=WEEKLY");
    let steps = children(third.unwrap()).await;
    assert_ne!(steps[0]["id"], bread["id"]);
    let link = json!({"kind": "next_to_start", "target_task_id": steps[1]["id"]});
    home.ok("POST", &format!("{}/links", at(&steps[0])), Some(link))
        .await;
    assert_eq!(home.patch(&second, todo()).await["recurrence"], Value::Null);

    // And a new subtask.
    let second = third.unwrap().clone();
    home.patch(&second, done()).await;
    let third = home.open().await;
    let third = third
        .iter()
        .find(|task| task["recurrence"]["rule"] == "FREQ=WEEKLY")
        .unwrap();
    under(third, json!({"title": "eggs"})).await;
    assert_eq!(home.patch(&second, todo()).await["recurrence"], Value::Null);
    assert_eq!(children(third).await.len(), 3);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bot_does_the_copied_steps_in_order_and_on_their_day(pool: PgPool) {
    let mut home = Home::new(pool).await;
    let (bot, secret) = home.app.bot(&home.workspace).await;
    let new = json!({"title": "Report", "due_date": day(0), "recurrence": daily()});
    let first = home.task(new).await;
    let step = json!({"title": "collect", "parent_task_id": first["id"], "delegate_id": bot});
    let collect = home.task(step).await;
    let step = json!({"title": "write", "parent_task_id": first["id"], "delegate_id": bot});
    let path = format!("{}/follow-ups", at(&collect));
    let write = home.ok("POST", &path, Some(step)).await;
    // The report waits for its last step.
    let link = json!({"kind": "next_to_start", "target_task_id": first["id"]});
    home.ok("POST", &format!("{}/links", at(&write)), Some(link))
        .await;
    // What a bot adds while it works must not pile up.
    let own = json!({"title": "own", "parent_task_id": collect["id"]});
    let path = format!("{}/tasks", home.workspace);
    let (status, _) = home.app.send("POST", &path, Some(&secret), Some(own)).await;
    assert_eq!(status, StatusCode::CREATED);
    for task in [&collect, &write, &first] {
        home.patch(task, done()).await;
    }
    let inbox = async |home: &Home| {
        let path = "/v1/bots/me/inbox";
        let (_, runs) = home.app.send("GET", path, Some(&secret), None).await;
        let runs = runs.as_array().unwrap().clone();
        runs.iter()
            .map(|run| run["task_id"].clone())
            .collect::<Vec<_>>()
    };
    let tasks = home.ok("GET", "/tasks", None).await;
    let tasks = tasks.as_array().unwrap();
    let copy = |of: &Value| {
        let same = |task: &&Value| task["title"] == of["title"] && task["id"] != of["id"];
        tasks.iter().find(same).unwrap().clone()
    };
    let (collect, write) = (copy(&collect), copy(&write));
    assert_eq!(
        (&collect["status"], &write["status"]),
        (&json!("todo"), &json!("draft"))
    );
    home.tick(Timestamp::now()).await;
    assert_eq!(inbox(&home).await, [] as [Value; 0]);
    let midnight = TimeZone::UTC.to_timestamp(day(1).at(0, 0, 0, 0)).unwrap();
    home.tick(midnight).await;
    assert_eq!(inbox(&home).await, [collect["id"].clone()]);
    home.patch(&collect, done()).await;
    assert_eq!(home.get(&write).await["status"], "todo");
    let own = tasks.iter().filter(|task| task["title"] == "own");
    assert_eq!(own.count(), 1);
    let report = copy(&first);
    assert_eq!(report["status"], "todo");
    let links = home
        .ok("GET", &format!("{}/links", at(&report)), None)
        .await;
    assert_eq!(links[0]["source_task_id"], write["id"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_copied_step_of_a_bot_starts_with_its_occurrence(pool: PgPool) {
    let home = Home::new(pool).await;
    let (bot, _) = home.app.bot(&home.workspace).await;
    let weekly = json!({"rule": "FREQ=WEEKLY"});
    let early = json!({"rule": "FREQ=DAILY", "from_completion": true, "drives": "due"});
    let noon = |days| {
        TimeZone::UTC
            .to_timestamp(day(days).at(12, 0, 0, 0))
            .unwrap()
    };
    // It waits for a task that stays open.
    let other = home.task(json!({"title": "other"})).await;
    // The dates of the task and of its subtask, and the start of the copy.
    for (mut task, mut step, start) in [
        (
            json!({"due_date": day(4), "recurrence": weekly}),
            json!({"due_date": day(2)}),
            day(9),
        ),
        (
            json!({"due_date": day(4), "recurrence": weekly}),
            json!({}),
            day(11),
        ),
        (
            json!({"start_date": day(0), "due_date": day(4), "recurrence": early}),
            json!({"start_date": day(0)}),
            day(1),
        ),
        (
            json!({"start_date": day(0), "due_date": day(4), "recurrence": weekly}),
            json!({"start_date": day(2)}),
            day(9),
        ),
        (
            json!({"start_date": day(0), "start_time": noon(0), "recurrence": weekly}),
            json!({"start_date": day(0)}),
            day(7),
        ),
    ] {
        task["title"] = json!("task");
        let task = home.task(task).await;
        step["title"] = json!("step");
        step["parent_task_id"] = task["id"].clone();
        step["delegate_id"] = bot.clone();
        let step = home.task(step).await;
        home.patch(&step, done()).await;
        home.patch(&task, done()).await;
        let open = home.open().await;
        let copy = open.iter().find(|task| task["title"] == "step").unwrap();
        assert_eq!(copy["start_date"], json!(start), "{task}");
        let wanted = task["start_time"].is_string().then(|| noon(7));
        assert_eq!(copy["start_time"], json!(wanted), "{task}");
        for task in &open {
            if task["title"] == "task" {
                home.ok("DELETE", &at(task), None).await;
            }
        }
    }

    let task = json!({"title": "task", "due_date": day(0), "recurrence": weekly});
    let task = home.task(task).await;
    let step = json!({"title": "late", "parent_task_id": task["id"], "delegate_id": bot});
    let path = format!("{}/follow-ups", at(&other));
    home.ok("POST", &path, Some(step)).await;
    home.patch(&task, done()).await;
    let drafts = home.ok("GET", "/tasks?status=draft", None).await;
    assert_eq!(drafts.as_array().unwrap().len(), 2);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_close_of_a_device_counts_from_its_own_time(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = json!({"title": "a", "due_date": day(-9), "recurrence": daily()});
    let task = home.task(task).await;
    let workspace = home.workspace.rsplit('/').next().unwrap();
    // The edit of a device wins only over older ones.
    sqlx::query("DELETE FROM field_clocks")
        .execute(&home.app.pool)
        .await
        .unwrap();
    let push = async |client: u128, closed: Timestamp| {
        let time = HlcTime(Hlc::tick(0, closed));
        let command = json!({"type": "update_task", "id": task["id"], "fields": done()});
        let operation = json!({"id": Uuid::now_v7(), "workspace_id": workspace, "time": time,
            "command": command});
        let batch = json!({"client_id": Uuid::from_u128(client), "operations": [operation]});
        let pushed = home.ok("POST", "/v1/sync/push", Some(batch)).await;
        assert_eq!(pushed["results"][0]["rejection"], Value::Null, "{pushed}");
    };
    let closed = Timestamp::now() - hours(72);
    push(1, closed).await;
    let next = home.only().await;
    let closed_on = TimeZone::UTC.to_datetime(closed).date();
    assert_eq!(next["due_date"], json!(closed_on + 1.day()));
    // The same close from another device makes nothing more.
    push(2, Timestamp::now()).await;
    assert_eq!(home.only().await["id"], next["id"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_series_goes_on_without_its_assignee(pool: PgPool) {
    let home = Home::new(pool).await;
    let basil = home.app.member(&home.workspace, BASIL, "member").await;
    let task = json!({"title": "a", "due_date": day(0), "recurrence": daily(),
        "assignee_id": basil});
    let task = home.task(task).await;
    let path = format!("/members/{}", basil.as_str().unwrap());
    home.ok("DELETE", &path, None).await;
    home.patch(&task, done()).await;
    let next = home.only().await;
    assert_eq!(next["assignee_id"], task["created_by"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_series_goes_on_without_its_bot(pool: PgPool) {
    let home = Home::new(pool).await;
    let (bot, _) = home.app.bot(&home.workspace).await;
    let task = json!({"title": "a", "due_date": day(0), "recurrence": daily(),
        "delegate_id": bot});
    let task = home.task(task).await;
    home.patch(&task, done()).await;
    home.ok("DELETE", &at(&home.only().await), None).await;
    let path = format!("/bots/{}", bot.as_str().unwrap());
    home.ok("DELETE", &path, None).await;
    let open = home.patch(&task, todo()).await;
    assert_eq!(open["delegate_id"], bot);
    home.patch(&task, done()).await;
    assert_eq!(home.only().await["delegate_id"], Value::Null);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bot_waits_for_the_day_of_the_next_occurrence(pool: PgPool) {
    let mut home = Home::new(pool).await;
    let (bot, secret) = home.app.bot(&home.workspace).await;
    let task = json!({"title": "a", "due_date": day(0), "recurrence": daily(),
        "delegate_id": bot});
    let task = home.task(task).await;
    let inbox = async |home: &Home| {
        let path = "/v1/bots/me/inbox";
        let (status, runs) = home.app.send("GET", path, Some(&secret), None).await;
        assert_eq!(status, StatusCode::OK);
        let runs = runs.as_array().unwrap().clone();
        runs.iter()
            .map(|run| run["task_id"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(inbox(&home).await, [task["id"].clone()]);
    let path = format!("{}{}", home.workspace, at(&task));
    let (status, _) = home
        .app
        .send("PATCH", &path, Some(&secret), Some(done()))
        .await;
    assert_eq!(status, StatusCode::OK);
    let next = home.only().await;
    // Its rights on the series are those it had.
    assert_eq!(next["created_by"], task["created_by"]);
    home.tick(Timestamp::now()).await;
    assert_eq!(inbox(&home).await, [] as [Value; 0]);
    // The last occurrence waits for its day too.
    home.patch(&next, json!({"recurrence": null})).await;
    assert_eq!(inbox(&home).await, [] as [Value; 0]);
    let midnight = TimeZone::UTC.to_timestamp(day(1).at(0, 0, 0, 0)).unwrap();
    home.tick(midnight).await;
    assert_eq!(inbox(&home).await, [next["id"].clone()]);
    home.ok("DELETE", &at(&next), None).await;

    // Also when the start of an "every!" is as far before the due date as the rule goes.
    let ahead = json!({"title": "b", "start_date": day(-1), "due_date": day(0), "delegate_id": bot,
        "recurrence": {"rule": "FREQ=DAILY", "from_completion": true, "drives": "due"}});
    let ahead = home.task(ahead).await;
    assert_eq!(inbox(&home).await, [ahead["id"].clone()]);
    home.patch(&ahead, done()).await;
    home.tick(Timestamp::now()).await;
    assert_eq!(inbox(&home).await, [] as [Value; 0]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_day_starts_in_the_zone_of_the_assignee(pool: PgPool) {
    let mut home = Home::new(pool).await;
    let (bot, _) = home.app.bot(&home.workspace).await;
    // 14 hours ahead of UTC.
    let line = TimeZone::get("Pacific/Kiritimati").unwrap();
    home.zone("Pacific/Kiritimati").await;
    let today = line.to_datetime(home.now).date();
    let start = today + 2.days();
    let task = json!({"title": "a", "delegate_id": bot, "start_date": start,
        "reminders": [{"relative_to": "start", "minutes_before": 60}]});
    let task = home.task(task).await;
    let midnight = line.to_timestamp(start.at(0, 0, 0, 0)).unwrap();
    for (now, runs) in [(midnight - hours(1), 0), (midnight, 1)] {
        home.tick(now).await;
        let path = format!("/runs?task_id={}", task["id"].as_str().unwrap());
        let found = home.ok("GET", &path, None).await;
        assert_eq!(found.as_array().unwrap().len(), runs);
    }
    // An all-day date counts from 9:00.
    home.tick(midnight + hours(8) - SignedDuration::from_secs(1))
        .await;
    assert_eq!(home.reminded().await, []);
    home.tick(midnight + hours(8)).await;
    assert_eq!(home.reminded().await.len(), 1);

    // So does the day of a close.
    let daily = json!({"title": "b", "due_date": today, "recurrence": daily()});
    let daily = home.task(daily).await;
    let before = line.to_datetime(Timestamp::now()).date();
    home.patch(&daily, done()).await;
    let open = home.open().await;
    let next = open.iter().find(|task| task["title"] == "b").unwrap();
    assert!(next["due_date"].as_str().unwrap() > before.to_string().as_str());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_reminder_fires_once(pool: PgPool) {
    let mut home = Home::new(pool).await;
    let due: Timestamp = home.now.round(jiff::Unit::Second).unwrap() + hours(48);
    let on = |time: Timestamp| {
        let date = TimeZone::UTC.to_datetime(time).date();
        json!({"due_date": date, "due_time": time})
    };
    let mut fields = on(due);
    fields["title"] = json!("a");
    let task = home.task(fields.clone()).await;
    let at_due = json!({"relative_to": "due", "minutes_before": 0});
    assert_eq!(task["reminders"], json!([at_due]));
    let hour = json!({"relative_to": "due", "minutes_before": 60});
    home.patch(&task, json!({"reminders": [at_due, hour]}))
        .await;
    // Neither of these fires.
    fields["reminders"] = json!([]);
    home.task(fields.clone()).await;
    fields["reminders"] = json!([at_due]);
    let closed = home.task(fields).await;
    home.patch(&closed, done()).await;

    let fired = |minutes: i64| {
        let at = due - SignedDuration::from_mins(minutes);
        let reminder = json!({"relative_to": "due", "minutes_before": minutes, "at": at});
        (task["id"].clone(), reminder)
    };
    home.tick(due - hours(1) - SignedDuration::from_secs(1))
        .await;
    assert_eq!(home.reminded().await, []);
    home.tick(due - hours(1)).await;
    home.tick(due - hours(1)).await;
    assert_eq!(home.reminded().await, [fired(60)]);
    // A server that was down catches up.
    home.tick(due + hours(5)).await;
    home.tick(due + hours(6)).await;
    assert_eq!(home.reminded().await, [fired(60), fired(0)]);

    // Another edit does not fire it again, and another time does.
    home.patch(&task, json!({"title": "b", "reminders": [at_due]}))
        .await;
    home.tick(due + hours(6)).await;
    assert_eq!(home.reminded().await.len(), 2);
    home.patch(&task, on(due + hours(7))).await;
    home.tick(due + hours(7)).await;
    assert_eq!(home.reminded().await.len(), 3);

    // It commits nothing when nothing is due, because each commit wakes it.
    let mut lock = home.app.pool.begin().await.unwrap();
    sqlx::query("SELECT FROM workspaces FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let tick = worker::tick(&home.state, home.now);
    let idle = tokio::time::timeout(Duration::from_secs(5), tick).await;
    idle.expect("it waits for the lock").unwrap();
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_moment_that_is_past_when_written_is_silent(pool: PgPool) {
    let mut home = Home::new(pool).await;
    let due = home.now + hours(2);
    let date = TimeZone::UTC.to_datetime(due).date();
    let day_before = json!({"relative_to": "due", "minutes_before": 1440});
    let task = json!({"title": "a", "due_date": date, "due_time": due,
        "reminders": [day_before]});
    let task = home.task(task).await;
    home.tick(Timestamp::now()).await;
    assert_eq!(home.reminded().await, []);
    // Nor when it passed while the task was closed.
    let hour = json!({"relative_to": "due", "minutes_before": 60});
    home.patch(&task, json!({"reminders": [hour]})).await;
    home.patch(&task, done()).await;
    let past = Timestamp::now() - hours(1);
    sqlx::query("UPDATE tasks SET due_time = $1::timestamptz")
        .bind(past.to_string())
        .execute(&home.app.pool)
        .await
        .unwrap();
    home.patch(&task, todo()).await;
    home.tick(Timestamp::now()).await;
    assert_eq!(home.reminded().await, []);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_one_of_two_workers_fires_a_reminder(pool: PgPool) {
    let home = Home::new(pool).await;
    let due = home.now + hours(1);
    let date = TimeZone::UTC.to_datetime(due).date();
    home.task(json!({"title": "a", "due_date": date, "due_time": due}))
        .await;
    let (a, b) = tokio::join!(
        worker::tick(&home.state, due),
        worker::tick(&home.state, due)
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(home.reminded().await.len(), 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bad_schedule_is_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let with =
        |recurrence: Value| json!({"title": "a", "due_date": day(0), "recurrence": recurrence});
    let (status, error) = home
        .call(
            "POST",
            "/tasks",
            Some(with(json!({"rule": "FREQ=DAILY;COUNT=3"}))),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("only FREQ, INTERVAL, BYDAY"), "{message}");
    let never = with(json!({"rule": "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30"}));
    home.refused("POST", "/tasks", never, "recurrence_never")
        .await;
    let dateless = json!({"title": "a", "recurrence": daily()});
    home.refused("POST", "/tasks", dateless, "recurrence_needs_date")
        .await;
    let far = json!({"title": "a", "reminders": [{"relative_to": "due", "minutes_before": -1}]});
    home.refused("POST", "/tasks", far, "invalid_reminders")
        .await;

    let task = home.task(with(daily())).await;
    let path = at(&task);
    let undated = json!({"due_date": null});
    home.refused("PATCH", &path, undated, "recurrence_needs_date")
        .await;
    let both = json!({"due_date": null, "recurrence": null});
    let task = home.patch(&task, both).await;
    assert_eq!(task["recurrence"], Value::Null);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_person_has_a_time_zone(pool: PgPool) {
    let home = Home::new(pool).await;
    let path = "/v1/me/settings";
    assert_eq!(
        home.ok("GET", path, None).await,
        json!({"time_zone": "UTC"})
    );
    let saved = home.ok("PATCH", path, Some(json!({"time_zone": "europe/paris"})));
    assert_eq!(saved.await, json!({"time_zone": "Europe/Paris"}));
    for bad in ["", "Paris", "+02:00", "../etc/passwd"] {
        home.refused(
            "PATCH",
            path,
            json!({"time_zone": bad}),
            "invalid_time_zone",
        )
        .await;
    }
    let same = home.ok("PATCH", path, Some(json!({}))).await;
    assert_eq!(same, json!({"time_zone": "Europe/Paris"}));
    let (_, secret) = home.app.bot(&home.workspace).await;
    let (status, _) = home.app.send("GET", path, Some(&secret), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
