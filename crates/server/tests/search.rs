//! Search over every workspace of the caller.

mod common;

use axum::http::StatusCode;
use common::App;
use serde_json::{Value, json};
use sqlx::PgPool;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const NOTHING: [String; 0] = [];

fn url(text: &str) -> String {
    let bytes: Vec<String> = text.bytes().map(|byte| format!("%{byte:02X}")).collect();
    format!("/v1/search?q={}", bytes.concat())
}

async fn add(app: &App, path: &str, body: Value) -> Value {
    let (status, row) = app.call("POST", path, OLIVE, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{path}: {row}");
    row
}

async fn add_task(app: &App, workspace: &str, title: &str, description: &str) -> Value {
    let task = json!({"title": title, "description_md": description});
    add(app, &format!("{workspace}/tasks"), task).await
}

async fn add_comment(app: &App, workspace: &str, task: &Value, body: &str) -> Value {
    let path = format!("{workspace}/tasks/{}/comments", id(task));
    add(app, &path, json!({"body_md": body})).await
}

fn id(row: &Value) -> &str {
    row["id"].as_str().expect("an id")
}

async fn hits(app: &App, secret: &str, text: &str) -> Vec<Value> {
    let (status, hits) = app.send("GET", &url(text), Some(secret), None).await;
    assert_eq!(status, StatusCode::OK, "{text:?}: {hits}");
    hits.as_array().expect("a list").clone()
}

/// The titles of the hits, best first.
async fn found(app: &App, secret: &str, text: &str) -> Vec<String> {
    let hits = hits(app, secret, text).await.into_iter();
    hits.map(|hit| hit["task"]["title"].as_str().expect("a title").to_owned())
        .collect()
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn search_finds_tasks_and_comments(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let home = app.workspace(OLIVE).await;
    let shop = "Acheter du caf\u{e9} moulu";
    let task = add_task(
        &app,
        &home,
        shop,
        "Chez l'\u{e9}picier, au the\u{301}\u{e2}tre",
    )
    .await;
    let comment = add_comment(&app, &home, &task, "Deux paquets").await;
    let code = "See https://github.com/cestoliv/dorure and src/main.rs with foo_bar";
    add_task(&app, &home, "Code", code).await;

    for (text, title) in [
        ("cafe", shop),
        ("CAF\u{c9}", shop),
        ("cafe\u{301}", shop),
        ("ach mou", shop),
        ("l'epicier", shop),
        ("theatre", shop),
        ("cafe epic", shop),
        ("paquet", shop),
        ("dorure", "Code"),
        ("github.com/cestoliv", "Code"),
        ("main.rs", "Code"),
        ("src/main.r", "Code"),
        ("rs main", "Code"),
        ("foo_bar", "Code"),
        ("bar", "Code"),
    ] {
        assert_eq!(found(&app, &olive, text).await, [title], "{text}");
    }
    for text in ["oulu", "cafe code", "d'epicier", "rs.main", "cafe deux"] {
        assert_eq!(found(&app, &olive, text).await, NOTHING, "{text}");
    }

    // A hit has the shapes of the other routes.
    let path = format!("{home}/tasks/{}", id(&task));
    let (_, task) = app.call("GET", &path, OLIVE, None).await;
    let expected = json!({"task": task, "comment": null});
    assert_eq!(hits(&app, &olive, "cafe").await, [expected]);
    let expected = json!({"task": task, "comment": comment});
    assert_eq!(hits(&app, &olive, "deux").await, [expected]);

    // A phrase does not go from the title to the description.
    add_task(&app, &home, "Deploy main", "rs file").await;
    assert_eq!(found(&app, &olive, "main.rs").await, ["Code"]);
    assert_eq!(found(&app, &olive, "rs.file").await, ["Deploy main"]);

    // The title wins over newer rows. Between equals, the newest is first.
    add_task(&app, &home, "Basilic", "").await;
    add_task(&app, &home, "Old", "basilic").await;
    add_task(&app, &home, "New", "basilic").await;
    let expected = ["Basilic", "New", "Old"];
    assert_eq!(found(&app, &olive, "basilic").await, expected);

    // The index follows an edit.
    let edit = Some(json!({"title": "Tea"}));
    let (status, _) = app.call("PATCH", &path, OLIVE, edit).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(found(&app, &olive, "cafe").await, NOTHING);
    assert_eq!(found(&app, &olive, "tea").await, ["Tea"]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn search_covers_only_readable_workspaces(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let basil = app.session(BASIL).await;
    let (a, b) = (app.workspace(OLIVE).await, app.workspace(OLIVE).await);
    let gone = app.workspace(OLIVE).await;
    let member = app.member(&a, BASIL, "member").await;
    let (_, bot) = app.bot(&a).await;
    let task = add_task(&app, &a, "fig a", "").await;
    add_task(&app, &b, "fig b", "").await;
    add_task(&app, &gone, "fig gone", "").await;
    let comment = add_comment(&app, &a, &task, "plum").await;
    let dead = add_task(&app, &a, "fig dead", "").await;
    add_comment(&app, &a, &dead, "fig").await;
    for path in [gone, format!("{a}/tasks/{}", id(&dead))] {
        let (status, _) = app.call("DELETE", &path, OLIVE, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    assert_eq!(found(&app, &olive, "fig").await, ["fig b", "fig a"]);
    assert_eq!(found(&app, &basil, "fig").await, ["fig a"]);
    assert_eq!(found(&app, &bot, "fig").await, ["fig a"]);

    assert_eq!(found(&app, &olive, "plum").await, ["fig a"]);
    let path = format!("{a}/comments/{}", id(&comment));
    let (status, _) = app.call("DELETE", &path, OLIVE, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(found(&app, &olive, "plum").await, NOTHING);

    let path = format!("{a}/members/{}", member.as_str().expect("an id"));
    let (status, _) = app.call("DELETE", &path, OLIVE, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(found(&app, &basil, "fig").await, NOTHING);

    let (status, _) = app.send("GET", &url("fig"), None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// The texts of the test with the same name in `crates/core/src/sync/tests.rs`.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn search_takes_any_text(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let home = app.workspace(OLIVE).await;
    let all = "Rock AND roll (live) \"now\" \u{1f389} 100%";
    add_task(&app, &home, all, "").await;
    add_task(&app, &home, "Rock", "").await;
    for text in [
        "\"", "\"\"", "(", ")", "^", "-", ":", " ", "\0", "\u{301}", "\u{24b6}", "NEAR(", "title:",
        "%", "&", "!", "<->", "\\", "'",
    ] {
        hits(&app, &olive, text).await;
    }
    for text in [
        "AND",
        "AND roll",
        "(live)",
        "\"now\"",
        "\"now",
        "live*",
        "\u{1f389} rock roll",
        "rock\0roll",
        "100%",
    ] {
        assert_eq!(found(&app, &olive, text).await, [all], "{text:?}");
    }
    for text in ["", "*", "\u{1f389}", "NOT", "title:rock"] {
        assert_eq!(found(&app, &olive, text).await, NOTHING, "{text:?}");
    }

    hits(&app, &olive, &"\u{e9}".repeat(255)).await;
    let (status, error) = app
        .send("GET", &url(&"\u{e9}".repeat(256)), Some(&olive), None)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["code"], "invalid");

    for (limit, count) in [(1, 1), (1000, 2)] {
        let path = format!("{}&limit={limit}", url("rock"));
        let (status, hits) = app.send("GET", &path, Some(&olive), None).await;
        assert_eq!(status, StatusCode::OK, "{hits}");
        assert_eq!(hits.as_array().expect("a list").len(), count);
    }
}

/// Without a cut, the text passes the limit of `tsvector` and the write fails.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_very_long_description_still_saves(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let home = app.workspace(OLIVE).await;
    let words: Vec<String> = (100_000..290_000).map(|i| format!("w{i}")).collect();
    let text = words.join(" ");
    assert!(text.len() > 1_500_000);
    let task = add_task(&app, &home, "Long", &text).await;
    add_comment(&app, &home, &task, &text).await;
    assert_eq!(found(&app, &olive, "w100000").await, ["Long", "Long"]);
}
