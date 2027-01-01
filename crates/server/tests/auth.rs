//! Tokens, and what each caller may do.

mod common;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::{App, lock_wait};
use dorure_domain::{CreatedToken, TokenKind};
use dorure_server::auth::{Holder, issue};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const FERN: &str = "fern@example.com";
const NO_ID: &str = "00000000-0000-0000-0000-000000000000";

/// A new token of a user.
async fn token(app: &App, email: &str, kind: TokenKind) -> CreatedToken {
    app.session(email).await;
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(email)
        .fetch_one(&app.pool)
        .await
        .expect("a user");
    let mut tx = app.pool.begin().await.expect("a transaction");
    let token = issue(&mut tx, kind, Holder::User(user), "Test")
        .await
        .expect("a token");
    tx.commit().await.expect("a commit");
    token
}

/// The method and path of each operation under a workspace. Each other id is the nil id.
async fn workspace_routes(app: &App, workspace: &str) -> Vec<(String, String)> {
    let (_, api) = app.send("GET", "/v1/openapi.json", None, None).await;
    let mut routes = Vec::new();
    for (path, methods) in api["paths"].as_object().expect("paths") {
        let Some(rest) = path.strip_prefix("/v1/workspaces/{workspace_id}") else {
            continue;
        };
        let rest: Vec<&str> = rest
            .split('/')
            .map(|part| if part.starts_with('{') { NO_ID } else { part })
            .collect();
        for method in methods.as_object().expect("methods").keys() {
            let path = format!("{workspace}{}", rest.join("/"));
            routes.push((method.to_uppercase(), path));
        }
    }
    assert!(routes.len() > 15, "{routes:?}");
    routes
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_bad_token_is_401(pool: PgPool) {
    let app = App::new(pool);
    let secret = app.session(OLIVE).await;
    for (name, value) in [
        ("Accept", "*/*"),
        ("Authorization", "Basic x"),
        ("Authorization", "Bearer"),
        ("Authorization", "Bearer "),
        ("Authorization", "Bearer dst_unknown"),
        ("Authorization", secret.as_str()),
        ("X-Dorure-User", OLIVE),
    ] {
        for path in ["/v1/workspaces", "/v1/me"] {
            let request = Request::get(path).header(name, value).body(Body::empty());
            let (status, error) = app.request(request.unwrap()).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path} {name}: {value}");
            assert_eq!(error["code"], "unauthorized");
        }
    }
    let request = Request::get("/v1/me").header("Authorization", format!("bearer {secret}"));
    let (status, _) = app.request(request.body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn idle_sessions_end(pool: PgPool) {
    let app = App::new(pool);
    let age = async |token: &CreatedToken, used: Option<i32>, created: i32| {
        sqlx::query(
            "UPDATE tokens SET last_used_at = now() - make_interval(days => $2),
                created_at = now() - make_interval(days => $3) WHERE id = $1",
        )
        .bind(token.token.id)
        .bind(used)
        .bind(created)
        .execute(&app.pool)
        .await
        .unwrap();
    };
    let used_ago = async |token: &CreatedToken| -> f64 {
        sqlx::query_scalar(
            "SELECT extract(epoch FROM now() - last_used_at)::float8 FROM tokens WHERE id = $1",
        )
        .bind(token.token.id)
        .fetch_one(&app.pool)
        .await
        .unwrap()
    };
    let me =
        async |token: &CreatedToken| app.send("GET", "/v1/me", Some(&token.secret), None).await.0;

    for kind in [TokenKind::Session, TokenKind::Cli] {
        let token = token(&app, OLIVE, kind).await;
        // The second row is a token that nobody has used.
        for used in [Some(91), None] {
            age(&token, used, 91).await;
            for _ in 0..2 {
                assert_eq!(me(&token).await, StatusCode::UNAUTHORIZED, "{kind:?}");
            }
        }
        let (_, list) = app.call("GET", "/v1/tokens", OLIVE, None).await;
        let id = json!(token.token.id);
        assert!(list.as_array().unwrap().iter().all(|t| t["id"] != id));

        age(&token, Some(89), 200).await;
        assert_eq!(me(&token).await, StatusCode::OK, "{kind:?}");
        assert!(used_ago(&token).await < 60.0);
    }
    let personal = token(&app, OLIVE, TokenKind::Personal).await;
    age(&personal, Some(91), 91).await;
    assert_eq!(me(&personal).await, StatusCode::OK);
    let workspace = app.workspace(OLIVE).await;
    let (_, bot) = app.bot(&workspace).await;
    sqlx::query(
        "UPDATE tokens SET last_used_at = now() - interval '91 days',
            created_at = now() - interval '91 days' WHERE kind = 'bot'",
    )
    .execute(&app.pool)
    .await
    .unwrap();
    let (status, _) = app.send("GET", "/v1/me", Some(&bot), None).await;
    assert_eq!(status, StatusCode::OK);

    // At most one write a minute.
    for (seconds, written) in [(30.0, false), (90.0, true)] {
        sqlx::query(
            "UPDATE tokens SET last_used_at = now() - make_interval(secs => $2) WHERE id = $1",
        )
        .bind(personal.token.id)
        .bind(seconds)
        .execute(&app.pool)
        .await
        .unwrap();
        assert_eq!(me(&personal).await, StatusCode::OK);
        assert_eq!(used_ago(&personal).await < 30.0, written, "{seconds}");
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_token_reads_only_its_own_workspace(pool: PgPool) {
    let app = App::new(pool);
    let a = app.workspace(OLIVE).await;
    let b = app.workspace(BASIL).await;
    app.member(&a, FERN, "member").await;
    let member = app.session(FERN).await;
    let (_, bot) = app.bot(&a).await;
    for secret in [&member, &bot] {
        for list in ["", "/projects", "/tasks", "/labels"] {
            for (workspace, expected) in [(&a, StatusCode::OK), (&b, StatusCode::NOT_FOUND)] {
                let path = format!("{workspace}{list}");
                let (status, body) = app.send("GET", &path, Some(secret), None).await;
                assert_eq!(status, expected, "{path}: {body}");
            }
        }
    }

    // A removed member is no longer one.
    sqlx::query("UPDATE actors SET deactivated_at = now() WHERE role = 'member'")
        .execute(&app.pool)
        .await
        .unwrap();
    for secret in [&member, &bot] {
        let (status, _) = app.send("GET", &a, Some(secret), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn roles_and_bots_on_every_route(pool: PgPool) {
    const ADMIN: &str = "admin@example.com";
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    app.member(&workspace, FERN, "member").await;
    app.member(&workspace, ADMIN, "admin").await;
    let (bot_id, bot) = app.bot(&workspace).await;
    let (_, before) = app.call("GET", &workspace, OLIVE, None).await;
    let new = Some(json!({"title": "Cook"}));
    let (_, task) = app
        .call("POST", &format!("{workspace}/tasks"), OLIVE, new)
        .await;
    let events = app.events(&workspace).await;

    let stranger = app.session(BASIL).await;
    let member = app.session(FERN).await;
    let admin = app.session(ADMIN).await;
    let check = async |method: &str, path: &str, secret: Option<&str>, status: u16, code: &str| {
        let (actual, error) = app.send(method, path, secret, Some(json!({}))).await;
        assert_eq!(actual, status, "{method} {path}: {error}");
        assert_eq!(error["code"], code, "{method} {path}");
    };
    let comments = format!("{workspace}/tasks/{NO_ID}/comments");
    let attachments = format!("{workspace}/tasks/{NO_ID}/attachments");
    let comment = format!("{workspace}/comments/{NO_ID}");
    // The only GET routes that need more than a member.
    let private = [
        format!("{workspace}/invitations"),
        format!("{workspace}/bots/{NO_ID}/tokens"),
        format!("{workspace}/bots/{NO_ID}/secret"),
        format!("{workspace}/bots/{NO_ID}/deliveries"),
    ];
    // tests/runs.rs has the limits of a bot on tasks.
    let tasks = format!("{workspace}/tasks");
    let task_path = format!("{tasks}/{NO_ID}");
    let follow_ups = format!("{task_path}/follow-ups");
    for (method, path) in workspace_routes(&app, &workspace).await {
        check(&method, &path, None, 401, "unauthorized").await;
        check(&method, &path, Some(&stranger), 404, "not_found").await;
        let bot_may = (method == "GET" && !private.contains(&path))
            || (method == "POST"
                && [&comments, &attachments, &tasks, &follow_ups].contains(&&path))
            || (method == "PATCH" && [&comment, &task_path].contains(&&path));
        if bot_may {
            let (status, _) = app.send(&method, &path, Some(&bot), None).await;
            assert_ne!(status, StatusCode::FORBIDDEN, "{method} {path}");
        } else {
            check(&method, &path, Some(&bot), 403, "forbidden").await;
        }
    }
    for (method, secret) in [("PATCH", &member), ("DELETE", &member), ("DELETE", &admin)] {
        check(method, &workspace, Some(secret), 403, "forbidden").await;
    }
    for method in ["GET", "POST"] {
        check(method, "/v1/workspaces", Some(&bot), 403, "forbidden").await;
        check(method, "/v1/tokens", Some(&bot), 403, "forbidden").await;
    }
    let token = format!("/v1/tokens/{NO_ID}");
    check("DELETE", &token, Some(&bot), 403, "forbidden").await;
    assert_eq!(app.events(&workspace).await, events);
    let after = app.call("GET", &workspace, OLIVE, None).await;
    assert_eq!(after, (StatusCode::OK, before));

    // What each of them may do.
    let rename = Some(json!({"name": "Work"}));
    let (status, _) = app.send("PATCH", &workspace, Some(&admin), rename).await;
    assert_eq!(status, StatusCode::OK);
    let new = Some(json!({"name": "Garden"}));
    let projects = format!("{workspace}/projects");
    let (status, _) = app.send("POST", &projects, Some(&member), new).await;
    assert_eq!(status, StatusCode::CREATED);
    let comments = format!(
        "{workspace}/tasks/{}/comments",
        task["id"].as_str().unwrap()
    );
    let new = Some(json!({"body_md": "Done"}));
    let (status, comment) = app.send("POST", &comments, Some(&bot), new).await;
    assert_eq!(
        (status, &comment["author_id"]),
        (StatusCode::CREATED, &bot_id)
    );
    let comment = format!("{workspace}/comments/{}", comment["id"].as_str().unwrap());
    let edit = Some(json!({"body_md": "Not done"}));
    let (status, _) = app.send("PATCH", &comment, Some(&bot), edit).await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_personal_workspace_stays(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    sqlx::query("UPDATE workspaces SET kind = 'personal'")
        .execute(&app.pool)
        .await
        .unwrap();
    let (status, error) = app.call("DELETE", &workspace, OLIVE, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["code"], "personal_workspace");
    let (status, _) = app.call("GET", &workspace, OLIVE, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(app.events(&workspace).await.len(), 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn personal_tokens(pool: PgPool) {
    let app = App::new(pool);
    let new = Some(json!({"name": "Laptop"}));
    let (status, created) = app.call("POST", "/v1/tokens", OLIVE, new.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let secret = created["secret"].as_str().unwrap();
    let random = secret.strip_prefix("dpt_").unwrap();
    assert_eq!(random.len(), 64);
    assert!(random.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    assert_eq!(created["last_four"], secret[secret.len() - 4..]);
    assert_eq!(created["kind"], "personal");
    assert_eq!(created["name"], "Laptop");

    // It works, and the list shows it without its secret.
    let (status, list) = app.send("GET", "/v1/tokens", Some(secret), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!list.to_string().contains(secret));
    let mut listed = created.clone();
    listed.as_object_mut().unwrap().remove("secret");
    let list = list.as_array().unwrap();
    let kinds: Vec<&Value> = list.iter().map(|token| &token["kind"]).collect();
    assert_eq!(kinds, ["session", "personal"]);
    listed["last_used_at"] = list[1]["last_used_at"].clone();
    assert_eq!(list[1], listed);

    // Only a session makes tokens.
    let cli = token(&app, OLIVE, TokenKind::Cli).await;
    for secret in [secret, &cli.secret] {
        let (status, error) = app
            .send("POST", "/v1/tokens", Some(secret), new.clone())
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(error["code"], "forbidden");
    }
    for name in [String::new(), "x".repeat(256)] {
        let body = Some(json!({"name": name}));
        let (status, error) = app.call("POST", "/v1/tokens", OLIVE, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["code"], "invalid");
    }

    let path = format!("/v1/tokens/{}", created["id"].as_str().unwrap());
    let (status, _) = app.call("DELETE", &path, BASIL, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let deleted = app.call("DELETE", &path, OLIVE, None).await;
    assert_eq!(deleted, (StatusCode::NO_CONTENT, Value::Null));
    let (status, _) = app.call("DELETE", &path, OLIVE, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app.send("GET", "/v1/me", Some(secret), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// A password reset locks the user and deletes the tokens. A request that waited for it must not
/// leave a new token behind.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_revoked_session_makes_no_token(pool: PgPool) {
    let app = App::new(pool);
    let secret = app.session(OLIVE).await;
    let mut reset = app.pool.begin().await.unwrap();
    sqlx::query("UPDATE users SET password_hash = 'x'")
        .execute(&mut *reset)
        .await
        .unwrap();
    let body = Some(json!({"name": "Laptop"}));
    let create = app.send("POST", "/v1/tokens", Some(&secret), body);
    let revoke = async {
        lock_wait(&app).await;
        sqlx::query("DELETE FROM tokens")
            .execute(&mut *reset)
            .await
            .unwrap();
        reset.commit().await.unwrap();
    };
    let ((status, _), ()) = tokio::join!(create, revoke);
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tokens")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn me_names_the_caller(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    let (bot_id, bot) = app.bot(&workspace).await;
    let user: Value = sqlx::query_scalar("SELECT to_jsonb(id) FROM users")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let me = app.call("GET", "/v1/me", OLIVE, None).await;
    let expected = json!({
        "kind": "user", "id": user, "email": OLIVE, "display_name": OLIVE, "is_admin": false,
        "email_verified": false,
    });
    assert_eq!(me, (StatusCode::OK, expected));
    let me = app.send("GET", "/v1/me", Some(&bot), None).await;
    let expected = json!({
        "kind": "bot", "id": bot_id, "name": "Robot",
        "workspace_id": workspace.rsplit('/').next(),
    });
    assert_eq!(me, (StatusCode::OK, expected));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_write_that_waited_checks_the_role_again(pool: PgPool) {
    let app = App::new(pool);
    let workspace = app.workspace(OLIVE).await;
    app.member(&workspace, BASIL, "admin").await;
    for change in [
        "UPDATE actors SET role = 'member' WHERE role = 'admin'",
        "UPDATE actors SET deactivated_at = now() WHERE role = 'admin'",
    ] {
        sqlx::query("UPDATE actors SET role = 'admin' WHERE role = 'member'")
            .execute(&app.pool)
            .await
            .unwrap();
        let mut other = app.pool.begin().await.unwrap();
        sqlx::query("SELECT FROM workspaces FOR UPDATE")
            .execute(&mut *other)
            .await
            .unwrap();
        // The request still sees an admin, then waits for the workspace.
        let rename = app.call("PATCH", &workspace, BASIL, Some(json!({"name": "x"})));
        let demote = async {
            lock_wait(&app).await;
            sqlx::query(change).execute(&mut *other).await.unwrap();
            other.commit().await.unwrap();
        };
        let ((status, error), ()) = tokio::join!(rename, demote);
        assert_eq!(status, StatusCode::FORBIDDEN, "{change}");
        assert_eq!(error["code"], "forbidden");
    }
    assert_eq!(app.events(&workspace).await.len(), 1);
}
