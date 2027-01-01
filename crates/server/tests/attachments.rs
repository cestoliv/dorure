//! Files of tasks and comments, against a real S3.

mod common;

use std::{
    io::{Read, Write},
    net::TcpStream,
};

use axum::http::StatusCode;
use common::App;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const TEXT: &str = "text/plain; charset=utf-8";

fn text(id: &Value) -> &str {
    id.as_str().expect("an id")
}

fn file(file_name: &str, mime_type: &str, size_bytes: i64) -> Value {
    json!({"file_name": file_name, "mime_type": mime_type, "size_bytes": size_bytes})
}

/// Sends a request to S3 as a client does. Returns the status, the head and the body.
// The clients in the workspace want a TLS provider, even for plain HTTP.
fn s3(method: &str, url: &Value, mime_type: &str, body: &str) -> (u16, String, String) {
    let url = url.as_str().expect("a URL");
    let (host, path) = url
        .strip_prefix("http://")
        .and_then(|rest| rest.split_once('/'))
        .expect("a plain http URL");
    let mut stream = TcpStream::connect(host).expect("the Garage container runs");
    let length = body.len();
    write!(
        stream,
        "{method} /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\
         Content-Type: {mime_type}\r\nContent-Length: {length}\r\n\r\n{body}"
    )
    .expect("a request");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("an answer");
    let (head, body) = answer.split_once("\r\n\r\n").expect("a head");
    let status = head.split(' ').nth(1).expect("a status");
    let status = status.parse().expect("a number");
    (status, head.to_owned(), body.to_owned())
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

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let path = format!("{}{path}", self.workspace);
        self.app.call(method, &path, OLIVE, body).await
    }

    async fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, answer) = self.call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {answer}");
        answer
    }

    async fn task(&self) -> String {
        let task = self.ok("POST", "/tasks", Some(json!({"title": "a"}))).await;
        text(&task["id"]).to_owned()
    }

    /// Adds a file to a task, without its bytes, and returns its id.
    async fn attach(&self, task: &str) -> String {
        let path = format!("/tasks/{task}/attachments");
        let upload = self.ok("POST", &path, Some(file("a.txt", TEXT, 5))).await;
        text(&upload["attachment"]["id"]).to_owned()
    }

    async fn comment_of(&self, attachment: &str) -> Value {
        let path = format!("/attachments/{attachment}");
        self.ok("GET", &path, None).await["attachment"]["comment_id"].clone()
    }

    #[track_caller]
    fn refused((status, error): (StatusCode, Value), constraint: &str) {
        let expected = json!({"code": "invalid", "message": constraint});
        assert_eq!((status.as_u16(), error), (422, expected));
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn upload_and_download(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task().await;
    let path = format!("/tasks/{task}/attachments");
    let name = "Été \"1\"/\r\n.txt";
    let (status, upload) = home.call("POST", &path, Some(file(name, TEXT, 5))).await;
    assert_eq!(status, StatusCode::CREATED, "{upload}");
    let attachment = &upload["attachment"];
    assert_eq!(attachment["task_id"], json!(task));
    assert_eq!(attachment["comment_id"], Value::Null);
    assert_eq!(attachment["file_name"], name);
    assert_eq!(attachment["mime_type"], TEXT);
    assert_eq!(attachment["size_bytes"], 5);
    let (status, _, body) = s3("PUT", &upload["upload_url"], TEXT, "hello");
    assert_eq!(status, 200, "{body}");

    let id = &attachment["id"];
    let download = home
        .ok("GET", &format!("/attachments/{}", text(id)), None)
        .await;
    assert_eq!(download["attachment"], *attachment);
    let (status, head, body) = s3("GET", &download["download_url"], "", "");
    assert_eq!((status, body.as_str()), (200, "hello"), "{head}");
    for line in [
        "content-type: text/plain; charset=utf-8",
        "content-disposition: attachment; filename*=UTF-8''%C3%89t%C3%A9%20%221%22%2F%0D%0A%2Etxt",
    ] {
        assert!(head.lines().any(|header| header == line), "{head}");
    }

    let events = home.app.events(&home.workspace).await;
    let (_, kind, entity, payload) = events.last().expect("an event");
    assert_eq!((kind.as_str(), entity), ("attachment.created", id));
    assert_eq!(payload["file_name"], json!({"old": null, "new": name}));
    assert!(!payload.to_string().contains("http"), "{payload}");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_file_above_the_limit_is_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let path = format!("/tasks/{}/attachments", home.task().await);
    for size in [-1, 0, 104_857_601] {
        let answer = home.call("POST", &path, Some(file("a", TEXT, size))).await;
        Home::refused(answer, "attachments_size_range");
    }
    home.ok("POST", &path, Some(file("a", TEXT, 104_857_600)))
        .await;

    // S3 holds the client to what it declared.
    let upload = home.ok("POST", &path, Some(file("a", TEXT, 5))).await;
    let url = &upload["upload_url"];
    assert_eq!(s3("PUT", url, TEXT, "hello!").0, 403);
    assert_eq!(s3("PUT", url, "text/html", "hello").0, 403);
    let path = format!("/attachments/{}", text(&upload["attachment"]["id"]));
    let download = home.ok("GET", &path, None).await;
    assert_eq!(s3("GET", &download["download_url"], "", "").0, 404);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn bad_names_and_types_are_refused(pool: PgPool) {
    let home = Home::new(pool).await;
    let path = format!("/tasks/{}/attachments", home.task().await);
    let long = "é".repeat(256);
    let long_type = "a".repeat(256);
    for (name, mime_type, constraint) in [
        (" \n", TEXT, "attachments_file_name_not_blank"),
        (&long, TEXT, "attachments_file_name_length"),
        ("a", "", "attachments_mime_type_printable"),
        ("a", "text/plain\r\nx: y", "attachments_mime_type_printable"),
        ("a", "text/plain\n", "attachments_mime_type_printable"),
        ("a", "text/plain ", "attachments_mime_type_printable"),
        ("a", " text/plain", "attachments_mime_type_printable"),
        ("a", "text/é", "attachments_mime_type_printable"),
        ("a", &long_type, "attachments_mime_type_length"),
    ] {
        let answer = home
            .call("POST", &path, Some(file(name, mime_type, 1)))
            .await;
        Home::refused(answer, constraint);
    }
    let longest = Some(file(&long[2..], &long_type[1..], 1));
    home.ok("POST", &path, longest).await;
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn another_workspace_cannot_reach_a_file(pool: PgPool) {
    let home = Home::new(pool).await;
    let app = &home.app;
    let task = home.task().await;
    let id = home.attach(&task).await;
    let post = format!("/tasks/{task}/attachments");
    let get = format!("/attachments/{id}");
    let new = Some(file("a.txt", TEXT, 5));
    let status = async |workspace: &str, email: Option<&str>| {
        let (posted, _) = app
            .call("POST", &format!("{workspace}{post}"), email, new.clone())
            .await;
        let (got, _) = app
            .call("GET", &format!("{workspace}{get}"), email, None)
            .await;
        [posted.as_u16(), got.as_u16()]
    };
    assert_eq!(status(&home.workspace, Some(OLIVE)).await, [201, 200]);
    assert_eq!(status(&home.workspace, Some(BASIL)).await, [404, 404]);
    assert_eq!(status(&home.workspace, None).await, [401, 401]);
    let other = app.workspace(OLIVE).await;
    assert_eq!(status(&other, Some(OLIVE)).await, [404, 404]);

    let (bot, secret) = app.bot(&home.workspace).await;
    let path = format!("{}{post}", home.workspace);
    let (status, upload) = app.send("POST", &path, Some(&secret), new.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{upload}");
    assert_eq!(upload["attachment"]["uploaded_by"], bot);
    let path = format!("{}{get}", home.workspace);
    let (status, _) = app.send("GET", &path, Some(&secret), None).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_comment_takes_its_files(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task().await;
    let names = |ids: &[&str]| {
        let ids = ids
            .iter()
            .map(|id| format!("![](dorure://attachment/{id})"));
        json!({"body_md": Vec::from_iter(ids).join(" and ")})
    };
    let [created, edited, synced] = [
        home.attach(&task).await,
        home.attach(&task).await,
        home.attach(&task).await,
    ];
    let elsewhere = home.attach(&home.task().await).await;
    let nothing = Uuid::nil().to_string();

    let comments = format!("/tasks/{task}/comments");
    let body = names(&[&created, &elsewhere, &nothing]);
    let first = home.ok("POST", &comments, Some(body)).await["id"].clone();
    assert_eq!(home.comment_of(&created).await, first);
    assert_eq!(home.comment_of(&elsewhere).await, Value::Null);
    assert_eq!(home.comment_of(&edited).await, Value::Null);

    // The edit no longer names the first file, and does not let go of it.
    let first_path = format!("/comments/{}", text(&first));
    home.ok("PATCH", &first_path, Some(names(&[&edited]))).await;
    assert_eq!(home.comment_of(&edited).await, first);
    assert_eq!(home.comment_of(&created).await, first);

    let second = Uuid::from_u128(7);
    let push = json!({"client_id": Uuid::from_u128(1), "operations": [{
        "id": Uuid::from_u128(2),
        "workspace_id": home.workspace.rsplit('/').next(),
        "time": "0000000000000001",
        "command": {"type": "create_comment", "id": second, "task_id": task,
            "fields": names(&[&synced, &created])},
    }]});
    let (status, pushed) = home
        .app
        .call("POST", "/v1/sync/push", OLIVE, Some(push))
        .await;
    assert_eq!(status, StatusCode::OK, "{pushed}");
    assert_eq!(pushed["results"][0]["rejection"], Value::Null);
    assert_eq!(home.comment_of(&synced).await, json!(second));
    assert_eq!(home.comment_of(&created).await, first);

    // Another text can name the file, so it outlives its comment, but not its task.
    home.ok("DELETE", &first_path, None).await;
    assert_eq!(home.comment_of(&created).await, first);
    home.ok("DELETE", &format!("/tasks/{task}"), None).await;
    let (status, _) = home
        .call("GET", &format!("/attachments/{created}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = home
        .call(
            "POST",
            &format!("/tasks/{task}/attachments"),
            Some(file("a", TEXT, 1)),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_pull_names_no_attachment(pool: PgPool) {
    let home = Home::new(pool).await;
    let task = home.task().await;
    let pull = async |cursor: &str| {
        let path = format!("/v1/sync/pull?cursor={cursor}");
        let (status, pulled) = home.app.call("GET", &path, OLIVE, None).await;
        assert_eq!(status, StatusCode::OK, "{pulled}");
        pulled
    };
    let before = pull("").await;
    let id = home.attach(&task).await;
    let after = pull(text(&before["cursor"])).await;
    assert_eq!(after["workspaces"][0]["deleted"], json!([]));
    assert!(!after.to_string().contains(&id), "{after}");
}
