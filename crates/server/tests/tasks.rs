//! Tasks, labels, links and comments.

mod common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::App;
use serde_json::{Value, json};
use sqlx::PgPool;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const NO_ID: &str = "00000000-0000-0000-0000-000000000000";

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

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let path = format!("{}{path}", self.workspace);
        self.app.call(method, &path, OLIVE, body).await
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call("GET", path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let (status, created) = self.call("POST", path, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{path}: {created}");
        created
    }

    async fn patch(&self, path: &str, body: Value) -> Value {
        let (status, patched) = self.call("PATCH", path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{path}: {patched}");
        patched
    }

    async fn delete(&self, path: &str) {
        let deleted = self.call("DELETE", path, None).await;
        assert_eq!(deleted, (StatusCode::NO_CONTENT, Value::Null), "{path}");
    }

    async fn project(&self, name: &str, parent: Option<&Value>) -> Value {
        let body = json!({"name": name, "parent_id": parent.map(|parent| &parent["id"])});
        self.post("/projects", body).await
    }

    async fn task(&self, project: &Value, title: &str) -> Value {
        let body = json!({"title": title, "project_id": project["id"]});
        self.post("/tasks", body).await
    }

    async fn subtask(&self, parent: &Value, title: &str) -> Value {
        let body = json!({"title": title, "parent_task_id": parent["id"]});
        self.post("/tasks", body).await
    }

    async fn draft(&self, project: &Value, title: &str) -> Value {
        let body = json!({"title": title, "project_id": project["id"], "status": "draft"});
        self.post("/tasks", body).await
    }

    async fn link(&self, source: &Value, kind: &str, target: &Value) -> Value {
        let body = json!({"kind": kind, "target_task_id": target["id"]});
        self.post(&format!("{}/links", at(source)), body).await
    }

    async fn status(&self, task: &Value) -> Value {
        self.get(&at(task)).await["status"].clone()
    }

    async fn close(&self, task: &Value) -> Value {
        self.patch(&at(task), done()).await
    }

    /// Expects a 422 that changes no event.
    async fn refused(&self, method: &str, path: &str, body: Value, code: &str) {
        let events = self.events().await;
        let (status, error) = self.call(method, path, Some(body.clone())).await;
        assert_eq!(
            (status, &error["code"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!(code)),
            "{method} {path} {body}: {error}"
        );
        assert_eq!(self.events().await, events, "{method} {path} {body}");
    }

    /// Expects a refused PATCH that leaves the task as it was.
    async fn patch_refused(&self, task: &Value, body: Value, code: &str) {
        let before = self.get(&at(task)).await;
        self.refused("PATCH", &at(task), body, code).await;
        assert_eq!(self.get(&at(task)).await, before);
    }

    async fn events(&self) -> Vec<(i64, String, Value, Value)> {
        self.app.events(&self.workspace).await
    }

    /// The kind and the entity id of the events from `seq` on. Checks that `seq` has no gap.
    async fn events_after(&self, seq: usize) -> Vec<(String, Value)> {
        let events = self.events().await;
        assert!(events.iter().zip(1..).all(|(event, seq)| event.0 == seq));
        let new = events.into_iter().skip(seq);
        new.map(|event| (event.1, event.2)).collect()
    }

    /// Adds an actor and returns its id. There is no route for it yet.
    async fn actor(&self, email: Option<&str>) -> Value {
        if email.is_some() {
            self.app.call("GET", "/v1/workspaces", email, None).await;
        }
        sqlx::query_scalar(
            "INSERT INTO actors (workspace_id, kind, user_id)
             SELECT $1::uuid, CASE WHEN $2 IS NULL THEN 'bot' ELSE 'user' END,
                (SELECT id FROM users WHERE email = $2)
             RETURNING to_jsonb(id)",
        )
        .bind(self.workspace.rsplit('/').next())
        .bind(email)
        .fetch_one(&self.app.pool)
        .await
        .expect("an actor")
    }
}

fn id(entity: &Value) -> &str {
    entity["id"].as_str().expect("an id")
}

fn at(task: &Value) -> String {
    format!("/tasks/{}", id(task))
}

fn done() -> Value {
    json!({"status": "done", "close_reason": {"kind": "completed"}})
}

fn duplicate_of(other: &Value) -> Value {
    json!({"status": "cancelled", "close_reason": {"kind": "duplicate", "other_task_id": other["id"]}})
}

fn updated(task: &Value) -> (String, Value) {
    ("task.updated".to_owned(), task["id"].clone())
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn task_crud_and_events(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let bot = home.actor(None).await;
    let label = home.post("/labels", json!({"name": "Errand"})).await;
    let created = home
        .post(
            "/tasks",
            json!({
                "title": "Buy milk", "project_id": project["id"], "description_md": "Oat",
                "priority": 2, "start_date": "2026-03-01", "start_time": "2026-03-01T08:00:00Z",
                "due_date": "2026-03-02", "due_time": "2026-03-02T09:30:00+02:00",
                "delegate_id": bot, "label_ids": [label["id"]],
            }),
        )
        .await;
    let owner = &created["created_by"];
    assert_eq!(
        created,
        json!({
            "id": created["id"], "workspace_id": project["workspace_id"],
            "project_id": project["id"], "parent_task_id": null, "title": "Buy milk",
            "description_md": "Oat", "priority": 2, "start_date": "2026-03-01",
            "start_time": "2026-03-01T08:00:00Z", "due_date": "2026-03-02",
            "due_time": "2026-03-02T07:30:00Z", "recurrence": null, "series_id": null,
            "reminders": [{"relative_to": "due", "minutes_before": 0}],
            "status": "todo", "close_reason": null,
            "closed_at": null, "closed_by": null, "assignee_id": owner, "delegate_id": bot,
            "label_ids": [label["id"]], "position": created["position"], "created_by": owner,
            "created_at": created["created_at"], "updated_at": created["updated_at"],
            "out_of_scope_label_ids": [],
        })
    );
    let plain = home.task(&project, "Plain").await;
    assert_eq!(
        (&plain["priority"], &plain["description_md"]),
        (&json!(4), &json!(""))
    );
    assert!(plain["position"].as_str() > created["position"].as_str());
    let child = home.subtask(&plain, "Child").await;
    assert_eq!(child["project_id"], project["id"]);
    let closed = json!({"title": "Closed", "project_id": project["id"], "status": "done",
        "close_reason": {"kind": "merged_pr", "url": "https://example.com/1"}});
    let closed = home.post("/tasks", closed).await;
    assert_eq!(closed["closed_by"], *owner);
    assert!(closed["closed_at"].is_string());

    for (filter, expected) in [
        ("", vec![&created, &plain, &closed, &child]),
        ("?status=done", vec![&closed]),
        (&format!("?parent_task_id={}", id(&plain)), vec![&child]),
        (
            &format!("?delegate_id={}", bot.as_str().unwrap()),
            vec![&created],
        ),
        (&format!("?assignee_id={NO_ID}"), vec![]),
        (
            &format!("?project_id={}&status=todo", id(&project)),
            vec![&created, &plain, &child],
        ),
    ] {
        assert_eq!(
            home.get(&format!("/tasks{filter}")).await,
            json!(expected),
            "{filter}"
        );
    }
    let (status, _) = home.call("GET", "/tasks?stauts=done", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let before = home.events().await.len();
    let patch = json!({"title": "Buy bread", "status": "in_progress", "label_ids": []});
    let patched = home.patch(&at(&created), patch.clone()).await;
    let mut expected = created.clone();
    expected["title"] = json!("Buy bread");
    expected["status"] = json!("in_progress");
    expected["label_ids"] = json!([]);
    expected["updated_at"] = patched["updated_at"].clone();
    assert_eq!(patched, expected);
    assert_ne!(patched["updated_at"], created["updated_at"]);
    for nothing in [
        patch,
        json!({}),
        json!({"project_id": project["id"], "parent_task_id": null}),
    ] {
        assert_eq!(home.patch(&at(&created), nothing).await, patched);
    }
    assert_eq!(home.get(&at(&created)).await, patched);

    home.delete(&at(&created)).await;
    for method in ["GET", "DELETE"] {
        assert_eq!(
            home.call(method, &at(&created), None).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let events = home.events().await;
    assert_eq!(events.len(), before + 2);
    assert_eq!(
        events[before].3,
        json!({
            "title": {"old": "Buy milk", "new": "Buy bread"},
            "status": {"old": "todo", "new": "in_progress"},
            "label_ids": {"old": [label["id"]], "new": []},
        })
    );
    assert_eq!(
        (&*events[before + 1].1, &events[before + 1].2),
        ("task.deleted", &created["id"])
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn label_crud_and_events(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let created = home
        .post(
            "/labels",
            json!({"name": "errand", "color": "red", "prompt": "Go", "scope_project_ids": [project["id"]]}),
        )
        .await;
    let second = home.post("/labels", json!({"name": "Deep"})).await;
    assert_eq!(
        (&second["prompt"], &second["scope_project_ids"]),
        (&json!(""), &json!([]))
    );
    assert_eq!(home.get("/labels").await, json!([second, created]));

    let path = format!("/labels/{}", id(&created));
    assert_eq!(home.patch(&path, json!({"name": "errand"})).await, created);
    let taken = home
        .call("PATCH", &path, Some(json!({"name": "DEEP"})))
        .await;
    assert_eq!(
        (taken.0, &taken.1["code"]),
        (StatusCode::CONFLICT, &json!("conflict"))
    );

    let mut patched = home
        .patch(&path, json!({"color": null, "scope_project_ids": []}))
        .await;
    assert_ne!(patched["updated_at"], created["updated_at"]);
    patched["updated_at"] = created["updated_at"].clone();
    let mut expected = created.clone();
    expected["color"] = Value::Null;
    expected["scope_project_ids"] = json!([]);
    assert_eq!(patched, expected);

    // A deleted label leaves the task, and its name is free again.
    let body = json!({"title": "a", "project_id": project["id"], "label_ids": [created["id"], second["id"]]});
    let task = home.post("/tasks", body).await;
    assert_eq!(
        task["label_ids"],
        json!([second["id"], created["id"]]),
        "ordered by name"
    );
    home.delete(&path).await;
    assert_eq!(home.call("GET", &path, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        home.get(&at(&task)).await["label_ids"],
        json!([second["id"]])
    );
    home.post("/labels", json!({"name": "Errand"})).await;

    // A client that has not seen the deletion can still send the label back.
    let stale = json!({"title": "b", "label_ids": task["label_ids"]});
    assert_eq!(
        home.patch(&at(&task), stale).await["label_ids"],
        json!([second["id"]])
    );

    let events = home.events().await;
    let of_label: Vec<_> = events
        .iter()
        .filter(|event| event.2 == created["id"])
        .collect();
    let kinds: Vec<_> = of_label.iter().map(|event| event.1.as_str()).collect();
    assert_eq!(kinds, ["label.created", "label.updated", "label.deleted"]);
    assert_eq!(
        of_label[1].3,
        json!({
            "color": {"old": "red", "new": null},
            "scope_project_ids": {"old": [project["id"]], "new": []},
        })
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn patch_distinguishes_absent_from_null(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let bot = home.actor(None).await;
    let body = json!({"title": "a", "project_id": project["id"], "delegate_id": bot,
        "start_date": "2026-03-01", "due_date": "2026-03-02", "due_time": "2026-03-02T09:00:00Z"});
    let task = home.post("/tasks", body).await;

    let renamed = home.patch(&at(&task), json!({"title": "b"})).await;
    for field in ["delegate_id", "start_date", "due_date", "due_time"] {
        assert_eq!(renamed[field], task[field], "{field}");
        assert!(renamed[field].is_string(), "{field}");
    }
    let cleared = home
        .patch(
            &at(&task),
            json!({"delegate_id": null, "due_date": null, "due_time": null}),
        )
        .await;
    for field in ["delegate_id", "due_date", "due_time"] {
        assert_eq!(cleared[field], Value::Null, "{field}");
    }
    assert_eq!(cleared["start_date"], "2026-03-01");
    home.patch_refused(&task, json!({"title": null}), "invalid")
        .await;
    // A time needs its date.
    home.patch_refused(
        &task,
        json!({"due_time": "2026-03-02T09:00:00Z"}),
        "invalid",
    )
    .await;
    // Postgres cannot store a null byte.
    home.patch_refused(&task, json!({"title": "a\0b"}), "invalid")
        .await;
}

/// Postgres keeps microseconds and would round the rest up, past the last time that jiff reads.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn times_are_cut_to_microseconds(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let last = json!({
        "start_date": "9999-12-30", "start_time": "9999-12-30T22:00:00.9999999Z",
        "due_date": "9999-12-30", "due_time": "9999-12-30T22:00:00.9999999Z",
    });
    let mut new = last.clone();
    new["title"] = json!("a");
    new["project_id"] = project["id"].clone();
    let created = home.post("/tasks", new).await;
    for field in ["start_time", "due_time"] {
        assert_eq!(created[field], "9999-12-30T22:00:00.999999Z", "{field}");
    }
    let task = home.task(&project, "b").await;
    let patched = home.patch(&at(&task), last).await;
    for field in ["start_time", "due_time"] {
        assert_eq!(patched[field], created[field], "{field}");
    }

    let times = json!({"start_time": "2026-03-01T08:00:00.123456789Z",
        "due_time": "2026-03-01T08:00:00.123456789Z"});
    let patched = home.patch(&at(&task), times.clone()).await;
    assert_eq!(patched["due_time"], "2026-03-01T08:00:00.123456Z");
    let events = home.events().await;
    assert_eq!(home.patch(&at(&task), times).await, patched);
    assert_eq!(home.events().await, events);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn deleted_references_are_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let gone_project = home.project("Gone", None).await;
    let gone_task = home.task(&project, "Gone").await;
    let gone_label = home.post("/labels", json!({"name": "Gone"})).await;
    let label = home.post("/labels", json!({"name": "Label"})).await;
    home.delete(&format!("/projects/{}", id(&gone_project)))
        .await;
    home.delete(&at(&gone_task)).await;
    home.delete(&format!("/labels/{}", id(&gone_label))).await;

    for body in [
        json!({"project_id": gone_project["id"]}),
        json!({"parent_task_id": gone_task["id"]}),
        json!({"label_ids": [gone_label["id"]]}),
        json!({"label_ids": [label["id"], gone_label["id"]]}),
        json!({"assignee_id": NO_ID}),
        json!({"delegate_id": NO_ID}),
        // The assignee is a user, never a delegate.
        json!({"delegate_id": task["assignee_id"]}),
        duplicate_of(&gone_task),
    ] {
        home.patch_refused(&task, body.clone(), "invalid_reference")
            .await;
        let mut new = body;
        new["title"] = json!("x");
        if new["project_id"].is_null() && new["parent_task_id"].is_null() {
            new["project_id"] = project["id"].clone();
        }
        home.refused("POST", "/tasks", new, "invalid_reference")
            .await;
    }
    let scope = json!({"name": "x", "scope_project_ids": [gone_project["id"]]});
    home.refused("POST", "/labels", scope.clone(), "invalid_reference")
        .await;
    let label_path = format!("/labels/{}", id(&label));
    home.refused("PATCH", &label_path, scope, "invalid_reference")
        .await;
    assert_eq!(home.get("/labels").await, json!([label]));
    let link = json!({"kind": "implemented_by", "target_task_id": gone_task["id"]});
    home.refused(
        "POST",
        &format!("{}/links", at(&task)),
        link,
        "invalid_reference",
    )
    .await;
    assert_eq!(home.get("/tasks").await, json!([task]));

    // A subtask has the project of its parent.
    let other = home.project("Other", None).await;
    let body = json!({"title": "x", "project_id": other["id"], "parent_task_id": task["id"]});
    home.refused("POST", "/tasks", body, "invalid").await;
    let second = home.task(&project, "Second").await;
    let body = json!({"project_id": other["id"], "parent_task_id": task["id"]});
    home.patch_refused(&second, body, "invalid").await;
}

/// A scope keeps its deleted projects, so the label does not start to apply everywhere.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn scope_keeps_a_deleted_project(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let gone = home.project("Gone", None).await;
    let label = json!({"name": "a", "scope_project_ids": [gone["id"]]});
    let label = home.post("/labels", label).await;
    home.delete(&format!("/projects/{}", id(&gone))).await;

    let path = format!("/labels/{}", id(&label));
    assert_eq!(home.get(&path).await, label);
    let scope = json!([gone["id"], project["id"]]);
    let widened = home.patch(&path, json!({"scope_project_ids": scope})).await;
    let mut ids: Vec<_> = widened["scope_project_ids"].as_array().unwrap().clone();
    ids.sort_by_key(|id| *id != gone["id"]);
    assert_eq!(json!(ids), scope);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn other_workspaces_are_invisible(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let other = home.task(&project, "Other").await;
    let label = home.post("/labels", json!({"name": "Label"})).await;
    let link = home.link(&task, "implemented_by", &other).await;
    let comments = format!("{}/comments", at(&task));
    let comment = home.post(&comments, json!({"body_md": "Hi"})).await;
    let links = format!("{}/links", at(&task));
    let events = home.events().await;

    // Basil uses the ids through his own workspace, and through one he is not a member of.
    let basil = home.app.workspace(BASIL).await;
    let label_path = format!("/labels/{}", id(&label));
    let link_path = format!("/links/{}", id(&link));
    let comment_path = format!("/comments/{}", id(&comment));
    let new_link = json!({"kind": "next_to_start", "target_task_id": other["id"]});
    for (method, path, body) in [
        ("GET", &at(&task), None),
        ("PATCH", &at(&task), Some(json!({"title": "x"}))),
        ("DELETE", &at(&task), None),
        ("GET", &label_path, None),
        ("PATCH", &label_path, Some(json!({"name": "x"}))),
        ("DELETE", &label_path, None),
        ("GET", &links, None),
        ("POST", &links, Some(new_link)),
        ("DELETE", &link_path, None),
        ("GET", &comments, None),
        ("POST", &comments, Some(json!({"body_md": "x"}))),
        ("PATCH", &comment_path, Some(json!({"body_md": "x"}))),
        ("DELETE", &comment_path, None),
    ] {
        for workspace in [&basil, &home.workspace] {
            let path = format!("{workspace}{path}");
            let (status, error) = home.app.call(method, &path, BASIL, body.clone()).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
            assert_eq!(error["code"], "not_found");
        }
    }
    for path in ["/tasks", "/labels"] {
        let list = home
            .app
            .call("GET", &format!("{basil}{path}"), BASIL, None)
            .await;
        assert_eq!(list, (StatusCode::OK, json!([])));
        let (status, _) = home
            .app
            .call("GET", &format!("{}{path}", home.workspace), BASIL, None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    // The ids in a body.
    let basil_home = home
        .app
        .call(
            "POST",
            &format!("{basil}/projects"),
            BASIL,
            Some(json!({"name": "x"})),
        )
        .await
        .1;
    let in_basil = |mut body: Value| {
        body["title"] = json!("x");
        body["project_id"] = basil_home["id"].clone();
        body
    };
    let basil_task = home
        .app
        .call(
            "POST",
            &format!("{basil}/tasks"),
            BASIL,
            Some(in_basil(json!({}))),
        )
        .await
        .1;
    let basil_label = home
        .app
        .call(
            "POST",
            &format!("{basil}/labels"),
            BASIL,
            Some(json!({"name": "x"})),
        )
        .await
        .1;
    let bot = home.actor(None).await;
    let basil_task_path = at(&basil_task);
    let basil_label_path = format!("/labels/{}", id(&basil_label));
    let basil_links = format!("{basil_task_path}/links");
    let new_label = json!({"name": "y", "scope_project_ids": [project["id"]]});
    let new_link = json!({"kind": "next_to_start", "target_task_id": task["id"]});
    let mut calls = vec![
        ("POST", "/labels", new_label.clone()),
        ("PATCH", &basil_label_path, new_label),
        ("POST", &basil_links, new_link),
    ];
    for body in [
        json!({"title": "x", "project_id": project["id"]}),
        json!({"title": "x", "parent_task_id": task["id"]}),
        in_basil(json!({"label_ids": [label["id"]]})),
        in_basil(json!({"assignee_id": task["assignee_id"]})),
        in_basil(json!({"delegate_id": bot})),
        in_basil(duplicate_of(&task)),
    ] {
        calls.push(("POST", "/tasks", body.clone()));
        calls.push(("PATCH", &basil_task_path, body));
    }
    let basil_events = home.app.events(&basil).await;
    for (method, path, body) in calls {
        let path = format!("{basil}{path}");
        let sent = Some(body.clone());
        let (status, error) = home.app.call(method, &path, BASIL, sent).await;
        assert_eq!(
            (status, &error["code"]),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!("invalid_reference")
            ),
            "{method} {path} {body}: {error}"
        );
    }
    for (path, entity) in [
        (basil_task_path, basil_task),
        (basil_label_path, basil_label),
    ] {
        let path = format!("{basil}{path}");
        let unchanged = home.app.call("GET", &path, BASIL, None).await;
        assert_eq!(unchanged, (StatusCode::OK, entity));
    }

    assert_eq!(home.app.events(&basil).await, basil_events);
    assert_eq!(home.events().await, events);
    assert_eq!(home.get(&at(&task)).await, task);
    assert_eq!(home.get(&label_path).await, label);
    assert_eq!(home.get(&links).await, json!([link]));
    assert_eq!(home.get(&comments).await, json!([comment]));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn close_without_reason_is_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let completed = json!({"kind": "completed"});
    for (body, code) in [
        (json!({"status": "done"}), "close_reason_required"),
        (
            json!({"status": "cancelled", "title": "x"}),
            "close_reason_required",
        ),
        (
            json!({"close_reason": completed}),
            "close_reason_on_open_task",
        ),
        (
            json!({"status": "done", "close_reason": {"kind": "completed", "other_task_id": task["id"]}}),
            "other_task_unexpected",
        ),
    ] {
        home.patch_refused(&task, body.clone(), code).await;
        let mut new = body;
        new["title"] = json!("x");
        new["project_id"] = project["id"].clone();
        home.refused("POST", "/tasks", new, code).await;
    }
    let body = json!({"title": "x", "project_id": project["id"], "status": "error"});
    home.refused("POST", "/tasks", body, "invalid_transition")
        .await;

    let closed = home.close(&task).await;
    home.patch_refused(
        &task,
        json!({"status": "in_progress"}),
        "invalid_transition",
    )
    .await;
    // Other fields of a closed task change without a new reason.
    let renamed = home
        .patch(&at(&task), json!({"title": "b", "status": "done"}))
        .await;
    assert_eq!(renamed["close_reason"], closed["close_reason"]);
    assert_eq!(
        closed["close_reason"],
        json!({"kind": "completed", "url": null, "note": null, "other_task_id": null})
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn duplicate_needs_and_links_the_other_task(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let other = home.task(&project, "Other").await;
    let missing = json!({"status": "done", "close_reason": {"kind": "duplicate"}});
    home.patch_refused(&task, missing, "other_task_required")
        .await;
    home.patch_refused(&task, duplicate_of(&task), "invalid")
        .await;

    let seq = home.events().await.len();
    let closed = home.patch(&at(&task), duplicate_of(&other)).await;
    assert_eq!(closed["close_reason"]["other_task_id"], other["id"]);
    let links = home.get(&format!("{}/links", at(&other))).await;
    let link = &links[0];
    assert_eq!(
        links,
        json!([{
            "id": link["id"], "workspace_id": task["workspace_id"], "source_task_id": task["id"],
            "target_task_id": other["id"], "kind": "superseded_by", "created_at": link["created_at"],
        }])
    );
    assert_eq!(
        home.events_after(seq).await,
        [
            updated(&task),
            ("link.created".to_owned(), link["id"].clone())
        ]
    );

    // A task that is created closed links too.
    let mut body = duplicate_of(&other);
    body["title"] = json!("Third");
    body["project_id"] = project["id"].clone();
    let third = home.post("/tasks", body).await;
    let links = home.get(&format!("{}/links", at(&third))).await;
    assert_eq!(links[0]["target_task_id"], other["id"]);

    // The other task can go away later without blocking the closed one.
    home.delete(&at(&other)).await;
    let renamed = home.patch(&at(&task), json!({"title": "b"})).await;
    assert_eq!(renamed["close_reason"], closed["close_reason"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn reopening_clears_the_reason_and_its_link(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let other = home.task(&project, "Other").await;
    let kept = home.link(&task, "implemented_by", &other).await;
    // The close reuses the link that exists, and reopening removes it all the same.
    let link = home.link(&task, "superseded_by", &other).await;
    let seq = home.events().await.len();
    home.patch(&at(&task), duplicate_of(&other)).await;
    assert_eq!(home.events_after(seq).await, [updated(&task)]);

    let reopened = home.patch(&at(&task), json!({"status": "todo"})).await;
    for field in ["close_reason", "closed_at", "closed_by"] {
        assert_eq!(reopened[field], Value::Null, "{field}");
    }
    let links = home.get(&format!("{}/links", at(&task))).await;
    assert_eq!(links, json!([kept]));
    assert_eq!(
        home.events_after(seq + 1).await,
        [
            updated(&task),
            ("link.deleted".to_owned(), link["id"].clone())
        ]
    );
    let removal = &home.events().await.pop().unwrap().3;
    assert_eq!(
        removal["target_task_id"],
        json!({"old": other["id"], "new": null})
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_link_that_the_reason_names_stays(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let other = home.task(&project, "Other").await;
    // The same two tasks, but another kind, and the same kind the other way round.
    let free = [
        home.link(&task, "implemented_by", &other).await,
        home.link(&other, "superseded_by", &task).await,
    ];
    home.patch(&at(&task), duplicate_of(&other)).await;
    let links = format!("{}/links", at(&task));
    let all = home.get(&links).await;
    let owned = all[2].clone();
    assert_eq!(owned["source_task_id"], task["id"]);

    let path = format!("/links/{}", id(&owned));
    let events = home.events().await;
    let (status, error) = home.call("DELETE", &path, None).await;
    assert_eq!(
        (status, &error["code"]),
        (StatusCode::UNPROCESSABLE_ENTITY, &json!("link_in_use"))
    );
    assert_eq!(home.get(&links).await, all);
    assert_eq!(home.events().await, events);
    for link in &free {
        home.delete(&format!("/links/{}", id(link))).await;
    }

    // Reopening removes it, also when the other task is gone.
    home.delete(&at(&other)).await;
    assert_eq!(
        home.call("DELETE", &path, None).await.0,
        StatusCode::NOT_FOUND
    );
    let seq = home.events().await.len();
    home.patch(&at(&task), json!({"status": "todo"})).await;
    assert_eq!(
        home.events_after(seq).await,
        [
            updated(&task),
            ("link.deleted".to_owned(), owned["id"].clone())
        ]
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn correcting_the_reason_moves_the_link(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let first = home.task(&project, "First").await;
    let second = home.task(&project, "Second").await;
    let closed = home.patch(&at(&task), duplicate_of(&first)).await;
    let links = format!("{}/links", at(&task));
    let old = home.get(&links).await[0].clone();

    // Another member corrects it. Who closed the task, and when, stays.
    home.actor(Some(BASIL)).await;
    let path = format!("{}{}", home.workspace, at(&task));
    let reason = json!({"close_reason": {"kind": "superseded", "other_task_id": second["id"]}});
    let seq = home.events().await.len();
    let (_, corrected) = home.app.call("PATCH", &path, BASIL, Some(reason)).await;
    assert_eq!(corrected["close_reason"]["kind"], "superseded");
    for field in ["status", "closed_at", "closed_by"] {
        assert_eq!(corrected[field], closed[field], "{field}");
    }
    let new = home.get(&links).await;
    assert_eq!(new.as_array().unwrap().len(), 1);
    assert_eq!(new[0]["target_task_id"], second["id"]);
    assert_eq!(
        home.events_after(seq).await,
        [
            updated(&task),
            ("link.deleted".to_owned(), old["id"].clone()),
            ("link.created".to_owned(), new[0]["id"].clone()),
        ]
    );

    home.patch(&at(&task), json!({"close_reason": {"kind": "wont_do"}}))
        .await;
    assert_eq!(home.get(&links).await, json!([]));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn cancelled_starts_the_follow_up(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    for (status, kind) in [("cancelled", "wont_do"), ("done", "completed")] {
        let task = home.task(&project, "Task").await;
        let first = home.draft(&project, "First").await;
        let second = home.draft(&project, "Second").await;
        let unrelated = home.draft(&project, "Unrelated").await;
        home.link(&task, "next_to_start", &second).await;
        home.link(&task, "next_to_start", &first).await;
        home.link(&task, "implemented_by", &unrelated).await;

        let seq = home.events().await.len();
        let body = json!({"status": status, "close_reason": {"kind": kind}});
        home.patch(&at(&task), body).await;
        assert_eq!(home.status(&first).await, "todo");
        assert_eq!(home.status(&second).await, "todo");
        assert_eq!(home.status(&unrelated).await, "draft");
        assert_eq!(
            home.events_after(seq).await,
            [updated(&task), updated(&first), updated(&second)]
        );
        let started = &home.events().await[seq + 1].3;
        assert_eq!(*started, json!({"status": {"old": "draft", "new": "todo"}}));
        let transactions: i64 =
            sqlx::query_scalar("SELECT count(DISTINCT xmin::text) FROM events WHERE seq > $1")
                .bind(i64::try_from(seq).unwrap())
                .fetch_one(&home.app.pool)
                .await
                .unwrap();
        assert_eq!(transactions, 1);
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn follow_up_waits_for_every_predecessor(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let first = home.task(&project, "First").await;
    let second = home.task(&project, "Second").await;
    let deleted = home.task(&project, "Deleted").await;
    let follow_up = home.draft(&project, "Follow-up").await;
    for task in [&first, &second, &deleted] {
        home.link(task, "next_to_start", &follow_up).await;
    }
    home.close(&first).await;
    assert_eq!(home.status(&follow_up).await, "draft");
    home.delete(&at(&deleted)).await;
    assert_eq!(home.status(&follow_up).await, "draft");
    home.close(&second).await;
    assert_eq!(home.status(&follow_up).await, "todo");

    // Only a close starts it. A correction of the reason does not.
    home.patch(&at(&follow_up), json!({"status": "draft"}))
        .await;
    home.patch(&at(&second), json!({"close_reason": {"kind": "failed"}}))
        .await;
    assert_eq!(home.status(&follow_up).await, "draft");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn follow_up_not_in_draft_is_untouched(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let started = home.task(&project, "Started").await;
    let started = home
        .patch(&at(&started), json!({"status": "in_progress"}))
        .await;
    let deleted = home.draft(&project, "Deleted").await;
    home.link(&task, "next_to_start", &started).await;
    home.link(&task, "next_to_start", &deleted).await;
    home.delete(&at(&deleted)).await;

    let seq = home.events().await.len();
    home.close(&task).await;
    assert_eq!(home.get(&at(&started)).await, started);
    assert_eq!(home.events_after(seq).await, [updated(&task)]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn subtask_cycle_is_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let a = home.task(&project, "A").await;
    let b = home.subtask(&a, "B").await;
    let c = home.subtask(&b, "C").await;
    for parent in [&a, &b, &c] {
        let body = json!({"title": "x", "parent_task_id": parent["id"]});
        home.patch_refused(&a, body, "cycle").await;
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn next_to_start_cycle_is_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let a = home.task(&project, "A").await;
    let b = home.task(&project, "B").await;
    let c = home.task(&project, "C").await;
    home.link(&a, "next_to_start", &b).await;
    let last = home.link(&b, "next_to_start", &c).await;
    let links = format!("{}/links", at(&c));
    for target in [&a, &b, &c] {
        let body = json!({"kind": "next_to_start", "target_task_id": target["id"]});
        home.refused("POST", &links, body, "cycle").await;
    }
    assert_eq!(home.get(&links).await, json!([last]));
    // The other kinds may loop, but not to the task itself.
    home.link(&c, "implemented_by", &a).await;
    let body = json!({"kind": "implemented_by", "target_task_id": c["id"]});
    home.refused("POST", &links, body, "invalid").await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn moving_a_task_moves_its_subtree(pool: PgPool) {
    let home = Home::new(pool).await;
    let from = home.project("From", None).await;
    let to = home.project("To", None).await;
    let a = home.task(&from, "A").await;
    let b = home.subtask(&a, "B").await;
    let c = home.subtask(&b, "C").await;
    let gone = home.subtask(&b, "Gone").await;
    home.delete(&at(&gone)).await;
    let stays = home.task(&from, "Stays").await;
    let target = home.task(&to, "Target").await;

    let seq = home.events().await.len();
    let moved = home
        .patch(&at(&a), json!({"title": "A2", "project_id": to["id"]}))
        .await;
    assert_eq!(
        (&moved["project_id"], &moved["title"]),
        (&to["id"], &json!("A2"))
    );
    assert!(moved["position"].as_str() > target["position"].as_str());
    for task in [&b, &c] {
        let now = home.get(&at(task)).await;
        assert_eq!(now["project_id"], to["id"]);
        for field in ["parent_task_id", "position"] {
            assert_eq!(now[field], task[field], "{field}");
        }
    }
    assert_eq!(home.get(&at(&stays)).await, stays);
    let gone_project: Value =
        sqlx::query_scalar("SELECT to_jsonb(project_id) FROM tasks WHERE title = 'Gone'")
            .fetch_one(&home.app.pool)
            .await
            .unwrap();
    assert_eq!(gone_project, to["id"]);
    assert_eq!(
        home.events_after(seq).await,
        [updated(&a), updated(&b), updated(&c)]
    );
    assert_eq!(
        home.events().await[seq + 1].3,
        json!({"project_id": {"old": from["id"], "new": to["id"]}})
    );

    // A parent in another project takes the subtree there. A move inside a project leaves it alone.
    let back = home
        .patch(&at(&a), json!({"parent_task_id": stays["id"]}))
        .await;
    assert_eq!(back["project_id"], from["id"]);
    let c = home.get(&at(&c)).await;
    assert_eq!(c["project_id"], from["id"]);
    let seq = home.events().await.len();
    home.patch(&at(&a), json!({"parent_task_id": null})).await;
    assert_eq!(home.events_after(seq).await, [updated(&a)]);
    assert_eq!(home.get(&at(&c)).await, c);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_task_without_a_project_is_in_the_inbox(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let scoped = json!({"name": "Scoped", "scope_project_ids": [project["id"]]});
    let scoped = home.post("/labels", scoped).await;
    let new = json!({"title": "A", "label_ids": [scoped["id"]]});
    let a = home.post("/tasks", new).await;
    assert_eq!(a["project_id"], Value::Null);
    assert_eq!(a["out_of_scope_label_ids"], json!([scoped["id"]]));
    let b = home.subtask(&a, "B").await;
    assert_eq!(b["project_id"], Value::Null);
    let c = home.post("/tasks", json!({"title": "C"})).await;
    assert!(c["position"].as_str() > a["position"].as_str());
    let d = home.task(&project, "D").await;
    assert_eq!(home.get("/tasks?inbox=true").await, json!([a, c, b]));
    assert_eq!(home.get("/tasks?inbox=false").await, json!([d]));

    let cycle = json!({"parent_task_id": b["id"]});
    home.patch_refused(&a, cycle, "cycle").await;
    let mixed = json!({"project_id": null, "parent_task_id": d["id"]});
    home.patch_refused(&c, mixed, "invalid").await;

    // The subtask follows its parent out of the Inbox and back.
    let seq = home.events().await.len();
    let moved = home
        .patch(&at(&a), json!({"project_id": project["id"]}))
        .await;
    assert_eq!(moved["out_of_scope_label_ids"], json!([]));
    assert_eq!(home.get(&at(&b)).await["project_id"], project["id"]);
    let events = home.events().await.split_off(seq);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].2, b["id"]);
    let change = json!({"project_id": {"old": null, "new": project["id"]}});
    assert_eq!(events[1].3, change);
    home.patch(&at(&a), json!({"project_id": null})).await;
    assert_eq!(
        home.get("/tasks?inbox=true")
            .await
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // On its own, the subtask leaves its parent.
    home.patch(&at(&a), json!({"project_id": project["id"]}))
        .await;
    let alone = home.patch(&at(&b), json!({"project_id": null})).await;
    assert_eq!(
        (&alone["project_id"], &alone["parent_task_id"]),
        (&Value::Null, &Value::Null)
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn moving_a_subtask_to_another_project_detaches_it(pool: PgPool) {
    let home = Home::new(pool).await;
    let from = home.project("From", None).await;
    let to = home.project("To", None).await;
    let parent = home.task(&from, "Parent").await;
    let child = home.subtask(&parent, "Child").await;
    let same = home
        .patch(&at(&child), json!({"project_id": from["id"]}))
        .await;
    assert_eq!(same, child);
    let moved = home
        .patch(&at(&child), json!({"project_id": to["id"]}))
        .await;
    assert_eq!(moved["project_id"], to["id"]);
    assert_eq!(moved["parent_task_id"], Value::Null);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn task_positions(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let a = home.task(&project, "A").await;
    let b = home.task(&project, "B").await;
    let c = home.task(&project, "C").await;
    let titles = async || {
        let list = home.get("/tasks").await;
        let list = list.as_array().unwrap().iter();
        list.map(|task| task["title"].as_str().unwrap().to_owned())
            .collect::<String>()
    };
    home.patch(&at(&c), json!({"position": a["position"]}))
        .await;
    assert_eq!(titles().await, "ACB");
    let body = json!({"title": "D", "project_id": project["id"], "position": a["position"]});
    home.post("/tasks", body).await;
    assert_eq!(titles().await, "ADCB");
    // One's own position is not taken.
    let same = home
        .patch(&at(&b), json!({"position": b["position"]}))
        .await;
    assert_eq!(same, b);
    home.patch_refused(&a, json!({"position": "V0"}), "invalid")
        .await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn deleting_a_task_takes_its_subtasks(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let a = home.task(&project, "A").await;
    let b = home.subtask(&a, "B").await;
    let c = home.subtask(&b, "C").await;
    let other = home.task(&project, "Other").await;
    let link = home.link(&other, "implemented_by", &c).await;
    let comments = format!("{}/comments", at(&c));
    let comment = home.post(&comments, json!({"body_md": "Hi"})).await;

    let seq = home.events().await.len();
    home.delete(&at(&a)).await;
    assert_eq!(home.get("/tasks").await, json!([other]));
    let deleted = |task: &Value| ("task.deleted".to_owned(), task["id"].clone());
    assert_eq!(
        home.events_after(seq).await,
        [deleted(&a), deleted(&b), deleted(&c)]
    );

    // The link and the comment go out of reach with the task.
    let links = home.get(&format!("{}/links", at(&other))).await;
    assert_eq!(links, json!([]));
    let body = Some(json!({"body_md": "x"}));
    for (method, path, body) in [
        ("GET", comments.clone(), None),
        ("POST", comments, body.clone()),
        ("PATCH", format!("/comments/{}", id(&comment)), body),
        ("DELETE", format!("/comments/{}", id(&comment)), None),
        ("GET", format!("{}/links", at(&c)), None),
        (
            "POST",
            format!("{}/links", at(&c)),
            Some(json!({"kind": "implemented_by", "target_task_id": other["id"]})),
        ),
        ("DELETE", format!("/links/{}", id(&link)), None),
    ] {
        let (status, _) = home.call(method, &path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
    }
    assert_eq!(home.events().await.len(), seq + 3);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn out_of_scope_label_stays_and_is_reported(pool: PgPool) {
    let home = Home::new(pool).await;
    let parent = home.project("Parent", None).await;
    let child = home.project("Child", Some(&parent)).await;
    let sibling = home.project("Sibling", None).await;
    let scoped = json!({"name": "Scoped", "scope_project_ids": [parent["id"]]});
    let scoped = home.post("/labels", scoped).await;
    let everywhere = home.post("/labels", json!({"name": "Everywhere"})).await;
    let labels = json!([everywhere["id"], scoped["id"]]);
    let task = json!({"title": "a", "project_id": child["id"], "label_ids": labels});
    let task = home.post("/tasks", task).await;
    assert_eq!(task["out_of_scope_label_ids"], json!([]));

    let moved = home
        .patch(&at(&task), json!({"project_id": sibling["id"]}))
        .await;
    assert_eq!(moved["label_ids"], labels);
    assert_eq!(moved["out_of_scope_label_ids"], json!([scoped["id"]]));
    assert_eq!(home.get("/tasks").await, json!([moved]));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_the_author_edits_a_comment(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let task = home.task(&project, "Task").await;
    let comments = format!("{}/comments", at(&task));
    let first = home.post(&comments, json!({"body_md": "First"})).await;
    let second = home.post(&comments, json!({"body_md": "Second"})).await;
    assert_eq!(
        (&first["edited_at"], &first["author_id"]),
        (&Value::Null, &task["created_by"])
    );
    assert_eq!(home.get(&comments).await, json!([first, second]));

    home.actor(Some(BASIL)).await;
    let path = format!("/comments/{}", id(&first));
    let events = home.events().await;
    let edit = json!({"body_md": "Edited"});
    let full_path = format!("{}{path}", home.workspace);
    let (status, error) = home
        .app
        .call("PATCH", &full_path, BASIL, Some(edit.clone()))
        .await;
    assert_eq!(
        (status, &error["code"]),
        (StatusCode::FORBIDDEN, &json!("not_the_author"))
    );
    assert_eq!(home.get(&comments).await, json!([first, second]));
    assert_eq!(home.events().await, events);
    home.refused("POST", &comments, json!({"body_md": " "}), "invalid")
        .await;

    let edited = home.patch(&path, edit.clone()).await;
    assert_eq!(edited["body_md"], "Edited");
    assert!(edited["edited_at"].is_string());
    assert_eq!(home.patch(&path, edit).await, edited);
    home.delete(&path).await;
    assert_eq!(home.get(&comments).await, json!([second]));
    let comment = |verb: &str| (format!("comment.{verb}"), first["id"].clone());
    assert_eq!(
        home.events_after(events.len()).await,
        [comment("updated"), comment("deleted")]
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn duplicate_link_is_409(pool: PgPool) {
    let home = Home::new(pool).await;
    let project = home.project("Home", None).await;
    let a = home.task(&project, "A").await;
    let b = home.task(&project, "B").await;
    let link = home.link(&a, "next_to_start", &b).await;
    let links = format!("{}/links", at(&a));
    let events = home.events().await;
    let body = json!({"kind": "next_to_start", "target_task_id": b["id"]});
    let (status, error) = home.call("POST", &links, Some(body)).await;
    assert_eq!(
        (status, &error["code"]),
        (StatusCode::CONFLICT, &json!("conflict"))
    );
    assert_eq!(home.get(&links).await, json!([link]));
    assert_eq!(home.events().await, events);

    let path = format!("/links/{}", id(&link));
    home.delete(&path).await;
    assert_eq!(
        home.call("DELETE", &path, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        home.events_after(events.len()).await,
        [("link.deleted".to_owned(), link["id"].clone())]
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_patch_with_the_same_labels_keeps_a_deleted_one(pool: PgPool) {
    let home = Home::new(pool).await;
    let live = home.post("/labels", json!({"name": "live"})).await["id"].clone();
    let dead = home.post("/labels", json!({"name": "dead"})).await["id"].clone();
    let body = json!({"title": "a", "label_ids": [live, dead]});
    let task = home.post("/tasks", body).await;
    home.delete(&format!("/labels/{}", dead.as_str().unwrap()))
        .await;
    let path = format!("/tasks/{}", id(&task));
    // A client that has not seen the delete still sends both.
    for labels in [json!([live]), json!([live, dead])] {
        let patched = home.patch(&path, json!({"label_ids": labels})).await;
        assert_eq!(patched["label_ids"], json!([live]));
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn openapi_lists_every_route(pool: PgPool) {
    let app = App::new(pool);
    let (status, api) = app.call("GET", "/v1/openapi.json", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let mut listed = BTreeSet::new();
    for (path, methods) in api["paths"].as_object().unwrap() {
        for method in methods.as_object().unwrap().keys() {
            listed.insert(format!("{method} {path}"));
        }
    }
    let workspace = "/v1/workspaces/{workspace_id}";
    let expected = [
        ("/v1/auth/sign-up".to_owned(), vec!["post"]),
        ("/v1/auth/sign-in".to_owned(), vec!["post"]),
        ("/v1/auth/sign-out".to_owned(), vec!["post"]),
        ("/v1/auth/verify-email".to_owned(), vec!["post"]),
        ("/v1/auth/forgot-password".to_owned(), vec!["post"]),
        ("/v1/auth/reset-password".to_owned(), vec!["post"]),
        ("/v1/auth/accept-invitation".to_owned(), vec!["post"]),
        ("/v1/oauth/device_authorization".to_owned(), vec!["post"]),
        ("/v1/oauth/token".to_owned(), vec!["post"]),
        ("/v1/oauth/device/approve".to_owned(), vec!["post"]),
        ("/v1/invitations".to_owned(), vec!["post"]),
        ("/v1/me".to_owned(), vec!["get"]),
        ("/v1/me/settings".to_owned(), vec!["get", "patch"]),
        ("/v1/search".to_owned(), vec!["get"]),
        ("/v1/sync/push".to_owned(), vec!["post"]),
        ("/v1/sync/pull".to_owned(), vec!["get"]),
        ("/v1/tokens".to_owned(), vec!["get", "post"]),
        ("/v1/tokens/{token_id}".to_owned(), vec!["delete"]),
        ("/v1/workspaces".to_owned(), vec!["get", "post"]),
        (workspace.to_owned(), vec!["get", "patch", "delete"]),
        (format!("{workspace}/members"), vec!["get"]),
        (
            format!("{workspace}/members/{{member_id}}"),
            vec!["patch", "delete"],
        ),
        (format!("{workspace}/invitations"), vec!["get", "post"]),
        (
            format!("{workspace}/invitations/{{invitation_id}}"),
            vec!["delete"],
        ),
        (format!("{workspace}/bots"), vec!["get", "post"]),
        (
            format!("{workspace}/bots/{{bot_id}}"),
            vec!["patch", "delete"],
        ),
        (
            format!("{workspace}/bots/{{bot_id}}/secret"),
            vec!["get", "post"],
        ),
        (
            format!("{workspace}/bots/{{bot_id}}/deliveries"),
            vec!["get"],
        ),
        (format!("{workspace}/bots/{{bot_id}}/test"), vec!["post"]),
        (
            format!("{workspace}/deliveries/{{delivery_id}}/redeliver"),
            vec!["post"],
        ),
        (format!("{workspace}/runs"), vec!["get"]),
        ("/v1/bots/me/inbox".to_owned(), vec!["get"]),
        ("/v1/runs/{run_id}/claim".to_owned(), vec!["post"]),
        ("/v1/runs/{run_id}/ack".to_owned(), vec!["post"]),
        ("/v1/runs/{run_id}/question".to_owned(), vec!["post"]),
        (
            format!("{workspace}/tasks/{{task_id}}/follow-ups"),
            vec!["post"],
        ),
        (
            format!("{workspace}/bots/{{bot_id}}/tokens"),
            vec!["get", "post"],
        ),
        (
            format!("{workspace}/bots/{{bot_id}}/tokens/{{token_id}}"),
            vec!["delete"],
        ),
        (format!("{workspace}/projects"), vec!["get", "post"]),
        (
            format!("{workspace}/projects/{{project_id}}"),
            vec!["get", "patch", "delete"],
        ),
        (format!("{workspace}/tasks"), vec!["get", "post"]),
        (
            format!("{workspace}/tasks/{{task_id}}"),
            vec!["get", "patch", "delete"],
        ),
        (format!("{workspace}/labels"), vec!["get", "post"]),
        (
            format!("{workspace}/labels/{{label_id}}"),
            vec!["get", "patch", "delete"],
        ),
        (
            format!("{workspace}/tasks/{{task_id}}/links"),
            vec!["get", "post"],
        ),
        (format!("{workspace}/links/{{link_id}}"), vec!["delete"]),
        (
            format!("{workspace}/tasks/{{task_id}}/comments"),
            vec!["get", "post"],
        ),
        (
            format!("{workspace}/comments/{{comment_id}}"),
            vec!["patch", "delete"],
        ),
        (
            format!("{workspace}/tasks/{{task_id}}/attachments"),
            vec!["post"],
        ),
        (
            format!("{workspace}/attachments/{{attachment_id}}"),
            vec!["get"],
        ),
    ];
    let expected: BTreeSet<String> = expected
        .iter()
        .flat_map(|(path, methods)| methods.iter().map(move |method| format!("{method} {path}")))
        .collect();
    assert_eq!(listed, expected);
}
