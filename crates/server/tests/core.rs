//! Workspaces, projects and what every route shares.

mod common;

use axum::http::StatusCode;
use common::App;
use dorure_server::{AppState, app};
use jiff::Timestamp;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::task::JoinSet;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";

async fn project(app: &App, workspace: &str, body: Value) -> Value {
    let (status, project) = app
        .call("POST", &format!("{workspace}/projects"), OLIVE, Some(body))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    project
}

fn path(workspace: &str, project: &Value) -> String {
    format!(
        "{workspace}/projects/{}",
        project["id"].as_str().expect("an id")
    )
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn auth_stub(pool: PgPool) {
    let on = App::new(pool.clone());
    let off = App {
        router: app(AppState {
            pool: pool.clone(),
            dev_auth: false,
        }),
        pool,
    };
    for (app, email) in [
        (&off, Some(OLIVE)),
        (&on, None),
        (&on, Some("  ")),
        (&on, Some("olive")),
    ] {
        let (status, body) = app.call("GET", "/v1/workspaces", email, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{email:?}");
        assert_eq!(body["code"], "unauthorized");
    }
    let users = "SELECT count(*) FROM users";
    let count: i64 = sqlx::query_scalar(users).fetch_one(&on.pool).await.unwrap();
    assert_eq!(count, 0);

    // The first requests of a new user race to create it.
    let mut calls = JoinSet::new();
    for email in [OLIVE, " olive@example.com ", "OLIVE@example.com", OLIVE] {
        let app = on.clone();
        calls.spawn(async move { app.call("GET", "/v1/workspaces", email, None).await });
    }
    for (status, body) in calls.join_all().await {
        assert_eq!((status, body), (StatusCode::OK, json!([])));
    }
    let count: i64 = sqlx::query_scalar(users).fetch_one(&on.pool).await.unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn workspace_crud_and_events(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let (_, created) = app.call("GET", &workspace, OLIVE, None).await;
    assert_eq!(created["kind"], "shared");
    let owner: (String, String) =
        sqlx::query_as("SELECT a.role, u.email FROM actors a JOIN users u ON u.id = a.user_id")
            .fetch_one(&app.pool)
            .await
            .unwrap();
    assert_eq!(owner, ("owner".to_owned(), OLIVE.to_owned()));

    let rename = Some(json!({"name": "Work"}));
    let (status, renamed) = app.call("PATCH", &workspace, OLIVE, rename.clone()).await;
    assert_eq!((status, &renamed["name"]), (StatusCode::OK, &json!("Work")));
    let same = app.call("PATCH", &workspace, OLIVE, rename).await;
    assert_eq!(same, (StatusCode::OK, renamed.clone()));
    let list = app.call("GET", "/v1/workspaces", OLIVE, None).await;
    assert_eq!(list, (StatusCode::OK, json!([renamed])));

    let deleted = app.call("DELETE", &workspace, OLIVE, None).await;
    assert_eq!(deleted, (StatusCode::NO_CONTENT, Value::Null));
    let list = app.call("GET", "/v1/workspaces", OLIVE, None).await;
    assert_eq!(list, (StatusCode::OK, json!([])));
    for method in ["GET", "DELETE"] {
        let (status, _) = app.call(method, &workspace, OLIVE, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    let events = app.events(&workspace).await;
    let kinds: Vec<_> = events.iter().map(|e| (e.0, e.1.as_str())).collect();
    assert_eq!(
        kinds,
        [
            (1, "workspace.created"),
            (2, "workspace.updated"),
            (3, "workspace.deleted")
        ]
    );
    assert_eq!(events[0].3["name"], json!({"old": null, "new": "Home"}));
    assert_eq!(events[1].3, json!({"name": {"old": "Home", "new": "Work"}}));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn other_workspaces_are_invisible(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.workspace(OLIVE).await;
    let basil = app.workspace(BASIL).await;
    let home = project(&app, &olive, json!({"name": "Home"})).await;
    let nothing = "/v1/workspaces/00000000-0000-0000-0000-000000000000".to_owned();

    // The workspace of someone else, and an id used through one's own workspace.
    let id = home["id"].as_str().unwrap();
    for (method, path, body) in [
        ("GET", olive.clone(), None),
        ("PATCH", olive.clone(), Some(json!({"name": "x"}))),
        ("DELETE", olive.clone(), None),
        ("GET", nothing, None),
        ("GET", format!("{olive}/projects"), None),
        (
            "POST",
            format!("{olive}/projects"),
            Some(json!({"name": "x"})),
        ),
        ("GET", format!("{olive}/projects/{id}"), None),
        (
            "PATCH",
            format!("{olive}/projects/{id}"),
            Some(json!({"name": "x"})),
        ),
        ("DELETE", format!("{olive}/projects/{id}"), None),
        ("GET", format!("{basil}/projects/{id}"), None),
        (
            "PATCH",
            format!("{basil}/projects/{id}"),
            Some(json!({"name": "x"})),
        ),
        ("DELETE", format!("{basil}/projects/{id}"), None),
    ] {
        let (status, error) = app.call(method, &path, BASIL, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(error["code"], "not_found");
    }
    let (status, error) = app
        .call(
            "POST",
            &format!("{basil}/projects"),
            BASIL,
            Some(json!({"name": "x", "parent_id": id})),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["code"], "invalid_reference");

    let unchanged = app.call("GET", &path(&olive, &home), OLIVE, None).await;
    assert_eq!(unchanged, (StatusCode::OK, home));
    assert_eq!(app.events(&olive).await.len(), 2);
    assert_eq!(app.events(&basil).await.len(), 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn project_crud_and_events(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let created = project(
        &app,
        &workspace,
        json!({"name": "Home", "color": "#ff0000", "icon": "house"}),
    )
    .await;
    let path = path(&workspace, &created);

    let patch = Some(json!({"name": "House", "color": null, "archived": true}));
    let (status, patched) = app.call("PATCH", &path, OLIVE, patch.clone()).await;
    assert_eq!(status, StatusCode::OK, "{patched}");
    let mut expected = created.clone();
    expected["name"] = json!("House");
    expected["color"] = Value::Null;
    expected["archived_at"] = patched["archived_at"].clone();
    expected["updated_at"] = patched["updated_at"].clone();
    assert_eq!(patched, expected);
    assert!(patched["archived_at"].is_string());
    assert_ne!(patched["updated_at"], created["updated_at"]);

    for nothing in [patch, Some(json!({}))] {
        let same = app.call("PATCH", &path, OLIVE, nothing).await;
        assert_eq!(same, (StatusCode::OK, patched.clone()));
    }
    let list = app
        .call("GET", &format!("{workspace}/projects"), OLIVE, None)
        .await;
    assert_eq!(list, (StatusCode::OK, json!([patched])));

    let (_, restored) = app
        .call("PATCH", &path, OLIVE, Some(json!({"archived": false})))
        .await;
    assert_eq!(restored["archived_at"], Value::Null);
    let deleted = app.call("DELETE", &path, OLIVE, None).await;
    assert_eq!(deleted, (StatusCode::NO_CONTENT, Value::Null));
    for method in ["GET", "DELETE"] {
        let (status, _) = app.call(method, &path, OLIVE, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    let events = app.events(&workspace).await;
    let kinds: Vec<_> = events.iter().map(|e| (e.0, e.1.as_str())).collect();
    assert_eq!(
        kinds,
        [
            (1, "workspace.created"),
            (2, "project.created"),
            (3, "project.updated"),
            (4, "project.updated"),
            (5, "project.deleted"),
        ]
    );
    assert!(events[1..].iter().all(|event| event.2 == created["id"]));
    let archived_at = &patched["archived_at"];
    assert_eq!(
        events[1].3,
        json!({
            "id": {"old": null, "new": created["id"]},
            "workspace_id": {"old": null, "new": created["workspace_id"]},
            "name": {"old": null, "new": "Home"},
            "color": {"old": null, "new": "#ff0000"},
            "icon": {"old": null, "new": "house"},
            "position": {"old": null, "new": created["position"]},
            "created_at": {"old": null, "new": created["created_at"]},
        })
    );
    assert_eq!(
        events[2].3,
        json!({
            "name": {"old": "Home", "new": "House"},
            "color": {"old": "#ff0000", "new": null},
            "archived_at": {"old": null, "new": archived_at},
        })
    );
    assert_eq!(
        events[3].3,
        json!({"archived_at": {"old": archived_at, "new": null}})
    );
    let deletion = events[4].3.as_object().unwrap();
    assert_eq!(deletion.len(), 1);
    assert_eq!(deletion["deleted_at"]["old"], Value::Null);
    assert!(deletion["deleted_at"]["new"].is_string());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn cycle_making_move_is_refused(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let a = project(&app, &workspace, json!({"name": "A"})).await;
    let b = project(&app, &workspace, json!({"name": "B", "parent_id": a["id"]})).await;
    let c = project(&app, &workspace, json!({"name": "C", "parent_id": b["id"]})).await;

    for parent in [&c, &b, &a] {
        let (status, error) = app
            .call(
                "PATCH",
                &path(&workspace, &a),
                OLIVE,
                Some(json!({"name": "x", "parent_id": parent["id"]})),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["code"], "cycle");
    }
    let unchanged = app.call("GET", &path(&workspace, &a), OLIVE, None).await;
    assert_eq!(unchanged, (StatusCode::OK, a));
    assert_eq!(app.events(&workspace).await.len(), 4);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn positions(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let projects = format!("{workspace}/projects");
    let a = project(&app, &workspace, json!({"name": "A"})).await;
    let b = project(&app, &workspace, json!({"name": "B"})).await;
    let c = project(&app, &workspace, json!({"name": "C"})).await;
    let names = async || {
        let (_, list) = app.call("GET", &projects, OLIVE, None).await;
        let list = list.as_array().unwrap().iter();
        list.map(|project| project["name"].as_str().unwrap().to_owned())
            .collect::<String>()
    };
    assert_eq!(names().await, "ABC");

    // A taken position in a create, then in a move, then at the end of the list.
    let taken = json!({"name": "D", "position": a["position"]});
    let d = project(&app, &workspace, taken).await;
    assert_eq!(names().await, "ADBC");
    let move_to = async |project: &Value, body: Value| {
        let path = path(&workspace, project);
        app.call("PATCH", &path, OLIVE, Some(body)).await
    };
    move_to(&c, json!({"position": d["position"]})).await;
    assert_eq!(names().await, "ADCB");
    move_to(&a, json!({"position": b["position"]})).await;
    assert_eq!(names().await, "DCBA");

    // A free position is kept as sent. One's own position is not taken.
    let (_, moved) = move_to(&a, json!({"position": "zz"})).await;
    assert_eq!(moved["position"], "zz");
    let same = move_to(&a, json!({"position": "zz"})).await;
    assert_eq!(same, (StatusCode::OK, moved));

    // A new parent appends. Naming the current parent does not move the project.
    let e = project(&app, &workspace, json!({"name": "E", "parent_id": b["id"]})).await;
    let (_, moved) = move_to(&d, json!({"parent_id": b["id"]})).await;
    assert!(moved["position"].as_str() > e["position"].as_str());
    let (_, same) = move_to(&e, json!({"parent_id": b["id"]})).await;
    assert_eq!(same, e);

    for position in ["", "V0", "a b", "é"] {
        let body = json!({"name": "x", "position": position});
        let created = app.call("POST", &projects, OLIVE, Some(body)).await;
        let moved = move_to(&a, json!({"position": position})).await;
        for (status, error) in [created, moved] {
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{position}");
            assert_eq!(error["code"], "invalid");
        }
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn delete_takes_the_subtree(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let a = project(&app, &workspace, json!({"name": "A"})).await;
    let b = project(&app, &workspace, json!({"name": "B", "parent_id": a["id"]})).await;
    let c = project(&app, &workspace, json!({"name": "C", "parent_id": b["id"]})).await;
    let other = project(&app, &workspace, json!({"name": "Other"})).await;
    // No route creates tasks yet. One task per project, and one that is already deleted.
    sqlx::raw_sql(
        "INSERT INTO tasks (workspace_id, project_id, title, priority, status, assignee_id, position, created_by)
         SELECT p.workspace_id, p.id, 'in ' || p.name, 4, 'todo', a.id, 'V', a.id
         FROM projects p JOIN actors a USING (workspace_id);
         INSERT INTO tasks (workspace_id, project_id, title, priority, status, assignee_id, position, created_by, deleted_at)
         SELECT p.workspace_id, p.id, 'gone', 4, 'todo', a.id, 'V', a.id, '2026-01-01T00:00Z'
         FROM projects p JOIN actors a USING (workspace_id) WHERE p.name = 'C'",
    )
    .execute(&app.pool)
    .await
    .unwrap();

    let (status, _) = app.call("DELETE", &path(&workspace, &a), OLIVE, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let list = app
        .call("GET", &format!("{workspace}/projects"), OLIVE, None)
        .await;
    assert_eq!(list, (StatusCode::OK, json!([other])));
    let live: Vec<String> = sqlx::query_scalar("SELECT title FROM tasks WHERE deleted_at IS NULL")
        .fetch_all(&app.pool)
        .await
        .unwrap();
    assert_eq!(live, ["in Other"]);

    let events = app.events(&workspace).await;
    let seqs: Vec<i64> = events.iter().map(|event| event.0).collect();
    assert_eq!(seqs, (1..=11).collect::<Vec<_>>());
    let deleted: Vec<_> = events[5..].iter().map(|e| (e.1.as_str(), &e.2)).collect();
    assert_eq!(
        deleted[..3],
        [&a, &b, &c].map(|project| ("project.deleted", &project["id"]))
    );
    assert!(deleted[3..].iter().all(|event| event.0 == "task.deleted"));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn bad_text_is_422(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let long = "z".repeat(256);
    for (body, message) in [
        (json!({"name": " "}), "projects_name_not_blank"),
        (
            json!({"name": "x", "position": long}),
            "projects_position_length",
        ),
        // Postgres cannot store a null byte.
        (json!({"name": "a\0b"}), "0x00"),
    ] {
        let (status, error) = app
            .call("POST", &format!("{workspace}/projects"), OLIVE, Some(body))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert_eq!(error["code"], "invalid");
        assert!(error["message"].as_str().unwrap().contains(message));
    }
    assert_eq!(app.events(&workspace).await.len(), 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn unknown_field_is_refused(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let home = project(&app, &workspace, json!({"name": "Home"})).await;
    for (method, path) in [
        ("POST", "/v1/workspaces".to_owned()),
        ("PATCH", workspace.clone()),
        ("POST", format!("{workspace}/projects")),
        ("PATCH", path(&workspace, &home)),
    ] {
        let body = json!({"name": "x", "colour": "red"});
        let (status, error) = app.call(method, &path, OLIVE, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {path}");
        assert_eq!(error["code"], "invalid");
    }
    assert_eq!(app.events(&workspace).await.len(), 2);
}

/// `call` fails on a body that is not JSON.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn every_error_has_a_code_and_a_message(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let projects = format!("{workspace}/projects");
    for (method, path, body, status, code) in [
        ("GET", "/", None, 404, "not_found"),
        ("PUT", "/v1/workspaces", None, 405, "method_not_allowed"),
        ("POST", "/v1/openapi.json", None, 405, "method_not_allowed"),
        ("GET", "/v1/workspaces/x", None, 400, "bad_request"),
        ("GET", &format!("{projects}/x"), None, 400, "bad_request"),
        // No content type.
        ("POST", "/v1/workspaces", None, 415, "bad_request"),
        ("POST", "/v1/workspaces", Some(json!("x")), 422, "invalid"),
        (
            "PATCH",
            &workspace,
            Some(json!({"name": null})),
            422,
            "invalid",
        ),
    ] {
        let (actual, error) = app.call(method, path, OLIVE, body).await;
        assert_eq!(actual, status, "{method} {path}");
        assert_eq!(error["code"], code, "{method} {path}");
        assert!(error["message"].is_string());
    }

    // A failure of the server gives no detail.
    sqlx::query("DROP TABLE events")
        .execute(&app.pool)
        .await
        .unwrap();
    let body = Some(json!({"name": "x"}));
    let failure = app.call("POST", &projects, OLIVE, body).await;
    let expected = json!({"code": "internal", "message": "internal error"});
    assert_eq!(failure, (StatusCode::INTERNAL_SERVER_ERROR, expected));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn concurrent_writes_keep_seq_gapless(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let mut calls = JoinSet::new();
    for n in 0..20 {
        let (app, workspace) = (app.clone(), workspace.clone());
        calls.spawn(async move { project(&app, &workspace, json!({"name": n.to_string()})).await });
    }
    let created = calls.join_all().await;
    let seqs: Vec<i64> = app.events(&workspace).await.iter().map(|e| e.0).collect();
    assert_eq!(seqs, (1..=21).collect::<Vec<_>>());

    for pair in created.chunks(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let nest = async |child: &Value, parent: &Value| {
            let body = Some(json!({"parent_id": parent["id"]}));
            app.call("PATCH", &path(&workspace, child), OLIVE, body)
                .await
        };
        let (a_under_b, b_under_a) = tokio::join!(nest(a, b), nest(b, a));
        let mut results =
            [a_under_b, b_under_a].map(|(status, body)| (status, body["code"].clone()));
        results.sort_by_key(|result| result.0);
        let expected = [
            (StatusCode::OK, Value::Null),
            (StatusCode::UNPROCESSABLE_ENTITY, json!("cycle")),
        ];
        assert_eq!(results, expected);
    }
}

/// Returns once a request waits for a lock.
async fn lock_wait(app: &App) {
    let waiting = "SELECT EXISTS (SELECT FROM pg_stat_activity
        WHERE datname = current_database() AND wait_event_type = 'Lock')";
    while !sqlx::query_scalar::<_, bool>(waiting)
        .fetch_one(&app.pool)
        .await
        .expect("an answer")
    {
        tokio::task::yield_now().await;
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn write_in_a_workspace_deleted_meanwhile_is_404(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let mut deletion = app.pool.begin().await.unwrap();
    sqlx::query("UPDATE workspaces SET deleted_at = now()")
        .execute(&mut *deletion)
        .await
        .unwrap();

    // The request still sees the workspace, then waits for its lock.
    let projects = format!("{workspace}/projects");
    let create = app.call("POST", &projects, OLIVE, Some(json!({"name": "x"})));
    let delete = async {
        lock_wait(&app).await;
        deletion.commit().await.unwrap();
    };
    let ((status, _), ()) = tokio::join!(create, delete);
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(app.events(&workspace).await.len(), 1);
}

fn time(value: &Value) -> Timestamp {
    value.as_str().expect("a text").parse().expect("a time")
}

/// Sends a request while another write holds the workspace. Returns the answer, after a check that
/// the new events and the fields `times` of the answer are later than that other write.
async fn call_after_a_wait(
    app: &App,
    (method, path, body): (&str, &str, Option<Value>),
    times: &[&str],
) -> Value {
    let mut other = app.pool.begin().await.expect("a transaction");
    let seq: i64 = sqlx::query_scalar("SELECT last_seq FROM workspaces FOR UPDATE")
        .fetch_one(&mut *other)
        .await
        .expect("an answer");
    let write = async {
        lock_wait(app).await;
        let written: Value = sqlx::query_scalar("SELECT to_jsonb(clock_timestamp())")
            .fetch_one(&mut *other)
            .await
            .expect("an answer");
        other.commit().await.expect("a commit");
        written
    };
    let ((status, answer), written) = tokio::join!(app.call(method, path, OLIVE, body), write);
    assert!(status.is_success(), "{method} {path}: {answer}");

    for field in times {
        let late = time(&answer[*field]) > time(&written);
        assert!(late, "{method} {path}: {field}");
    }
    let events: Vec<(Value, Value)> = sqlx::query_as(
        "SELECT to_jsonb(created_at), payload FROM events WHERE seq > $1 ORDER BY seq",
    )
    .bind(seq)
    .fetch_all(&app.pool)
    .await
    .expect("an answer");
    assert_ne!(events, [], "{method} {path}");
    for (created_at, payload) in events {
        assert!(time(&created_at) > time(&written), "{method} {path}");
        if method == "DELETE" && payload["deleted_at"].is_object() {
            let deleted_at = time(&payload["deleted_at"]["new"]);
            assert!(deleted_at > time(&written), "{method} {path}");
        }
    }
    answer
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_write_that_waited_has_later_times(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let created = ["created_at", "updated_at"];
    let create = async |path: &str, body: Value, times: &[&str]| {
        let path = format!("{workspace}{path}");
        call_after_a_wait(&app, ("POST", &path, Some(body)), times).await
    };
    let patch = async |path: &str, body: Value, times: &[&str]| {
        let path = format!("{workspace}{path}");
        call_after_a_wait(&app, ("PATCH", &path, Some(body)), times).await
    };
    let at = |list: &str, entity: &Value| format!("/{list}/{}", entity["id"].as_str().unwrap());

    patch("", json!({"name": "Work"}), &["updated_at"]).await;
    let project = create("/projects", json!({"name": "a"}), &created).await;
    let project_path = at("projects", &project);
    let archive = json!({"archived": true});
    patch(&project_path, archive, &["updated_at", "archived_at"]).await;
    let label = create("/labels", json!({"name": "a"}), &created).await;
    let label_path = at("labels", &label);
    patch(&label_path, json!({"name": "b"}), &["updated_at"]).await;

    let new = json!({"title": "a", "project_id": project["id"]});
    let task = create("/tasks", new, &created).await;
    let new = json!({"title": "b", "project_id": project["id"], "status": "draft"});
    let follow_up = create("/tasks", new, &created).await;
    let task_path = at("tasks", &task);
    let new = json!({"kind": "next_to_start", "target_task_id": follow_up["id"]});
    let link = create(&format!("{task_path}/links"), new, &["created_at"]).await;
    let new = json!({"body_md": "a"});
    let comment = create(&format!("{task_path}/comments"), new, &["created_at"]).await;
    let comment_path = at("comments", &comment);
    patch(&comment_path, json!({"body_md": "b"}), &["edited_at"]).await;
    let done = json!({"status": "done", "close_reason": {"kind": "completed"}});
    let closed = patch(&task_path, done.clone(), &["updated_at", "closed_at"]).await;
    let started = format!("{workspace}{}", at("tasks", &follow_up));
    let (_, started) = app.call("GET", &started, OLIVE, None).await;
    assert_eq!(started["status"], "todo");
    assert!(time(&started["updated_at"]) >= time(&closed["updated_at"]));
    let mut new = done;
    new["title"] = json!("c");
    new["project_id"] = project["id"].clone();
    create("/tasks", new, &["created_at", "updated_at", "closed_at"]).await;

    for path in [
        &at("links", &link),
        &comment_path,
        &label_path,
        &task_path,
        &project_path,
        "",
    ] {
        let path = format!("{workspace}{path}");
        call_after_a_wait(&app, ("DELETE", &path, None), &[]).await;
    }

    // The log of a deletion has the time that the row has.
    let wrong: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events e
         JOIN (
            SELECT id, deleted_at, updated_at FROM workspaces
            UNION ALL SELECT id, deleted_at, updated_at FROM projects
            UNION ALL SELECT id, deleted_at, updated_at FROM tasks
            UNION ALL SELECT id, deleted_at, updated_at FROM labels
            UNION ALL SELECT id, deleted_at, deleted_at FROM comments
         ) r ON r.id = e.entity_id
         WHERE e.kind LIKE '%.deleted' AND (
            r.deleted_at IS DISTINCT FROM (e.payload->'deleted_at'->>'new')::timestamptz
            OR r.updated_at IS DISTINCT FROM r.deleted_at
         )",
    )
    .fetch_one(&app.pool)
    .await
    .unwrap();
    assert_eq!(wrong, 0);
}
