//! The device flow of RFC 8628, and the pages.

mod common;

use axum::{
    body::{Body, to_bytes},
    http::{Request, Response, StatusCode, header::CONTENT_TYPE},
};
use common::{App, lock_wait};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const AUTHORIZE: &str = "/v1/oauth/device_authorization";
const TOKEN: &str = "/v1/oauth/token";
const APPROVE: &str = "/v1/oauth/device/approve";
const FORM: &str = "application/x-www-form-urlencoded";
const GRANT: &str = "grant_type=urn:ietf:params:oauth:grant-type:device_code&client_id=dorure-cli";

async fn respond(app: &App, request: Request<Body>) -> Response<Body> {
    app.router.clone().oneshot(request).await.expect("no error")
}

async fn text(response: Response<Body>) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("no error");
    String::from_utf8(bytes.to_vec()).expect("no error")
}

/// Every answer of the two OAuth routes forbids a cache, so this checks it each time.
async fn post(app: &App, path: &str, content_type: &str, body: String) -> (u16, Value) {
    let request = Request::post(path)
        .header(CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .expect("no error");
    let response = respond(app, request).await;
    assert_eq!(response.headers()["cache-control"], "no-store");
    let status = response.status().as_u16();
    (
        status,
        serde_json::from_str(&text(response).await).expect("no error"),
    )
}

/// Starts a flow and returns the device code and the user code.
async fn authorize(app: &App) -> (String, String) {
    let (status, grant) = post(app, AUTHORIZE, FORM, "client_id=dorure-cli".to_owned()).await;
    assert_eq!(status, 200, "{grant}");
    let code = |name: &str| grant[name].as_str().expect("no error").to_owned();
    (code("device_code"), code("user_code"))
}

async fn poll(app: &App, device_code: &str) -> (u16, Value) {
    post(
        app,
        TOKEN,
        FORM,
        format!("{GRANT}&device_code={device_code}"),
    )
    .await
}

async fn answer(app: &App, secret: &str, user_code: &str, approve: bool) -> (StatusCode, Value) {
    let body = json!({"user_code": user_code, "approve": approve});
    app.send("POST", APPROVE, Some(secret), Some(body)).await
}

async fn execute(app: &App, sql: &'static str) {
    sqlx::query(sql).execute(&app.pool).await.expect("no error");
}

async fn count(app: &App, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&app.pool)
        .await
        .expect("no error")
}

#[track_caller]
fn refused((status, error): (u16, Value), expected: u16, code: &str) {
    assert_eq!((status, &error["error"]), (expected, &json!(code)));
    assert!(error["error_description"].is_string(), "{error}");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_device_flow_works_end_to_end(pool: PgPool) {
    let app = App::new(pool);
    let (status, grant) = post(&app, AUTHORIZE, FORM, "client_id=dorure-cli".to_owned()).await;
    assert_eq!(status, 200, "{grant}");
    let user_code = grant["user_code"].as_str().unwrap();
    let (left, right) = user_code.split_once('-').unwrap();
    for half in [left, right] {
        assert_eq!(half.len(), 4);
        assert!(half.chars().all(|c| "BCDFGHJKLMNPQRSTVWXZ".contains(c)));
    }
    let device_code = grant["device_code"].as_str().unwrap();
    assert_eq!(
        grant,
        json!({
            "device_code": device_code,
            "user_code": user_code,
            "verification_uri": "https://dorure.test/device",
            "verification_uri_complete":
                format!("https://dorure.test/device?user_code={user_code}"),
            "expires_in": 600,
            "interval": 5,
        })
    );

    refused(poll(&app, device_code).await, 400, "authorization_pending");
    let olive = app.session(OLIVE).await;
    let typed = user_code.replace('-', "").to_lowercase();
    assert_eq!(
        answer(&app, &olive, &typed, true).await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    let (status, token) = poll(&app, device_code).await;
    assert_eq!(status, 200, "{token}");
    let secret = token["access_token"].as_str().unwrap();
    assert!(secret.starts_with("dct_"));
    assert_eq!(
        token,
        json!({"access_token": secret, "token_type": "Bearer"})
    );

    let (status, _) = app.send("GET", "/v1/workspaces", Some(secret), None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, tokens) = app.send("GET", "/v1/tokens", Some(secret), None).await;
    let cli = &tokens[1];
    assert_eq!(
        (&cli["kind"], &cli["name"]),
        (&json!("cli"), &json!("Dorure CLI"))
    );
    refused(poll(&app, device_code).await, 400, "invalid_grant");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn polling_too_fast_slows_down(pool: PgPool) {
    let app = App::new(pool);
    let (device_code, user_code) = authorize(&app).await;
    let (one, two) = tokio::join!(poll(&app, &device_code), poll(&app, &device_code));
    let (first, second) = if one.1["error"] == "slow_down" {
        (two, one)
    } else {
        (one, two)
    };
    refused(first, 400, "authorization_pending");
    refused(second, 400, "slow_down");
    let interval = "SELECT interval_secs::bigint FROM device_grants";
    assert_eq!(count(&app, interval).await, 10);

    // Up to a second early is fine, more is not.
    execute(
        &app,
        "UPDATE device_grants SET last_polled_at = now() - interval '9.5 s'",
    )
    .await;
    refused(poll(&app, &device_code).await, 400, "authorization_pending");
    execute(
        &app,
        "UPDATE device_grants SET last_polled_at = now() - interval '8 s'",
    )
    .await;
    refused(poll(&app, &device_code).await, 400, "slow_down");
    assert_eq!(count(&app, interval).await, 15);

    // The pace does not matter once there is an answer.
    let olive = app.session(OLIVE).await;
    answer(&app, &olive, &user_code, true).await;
    assert_eq!(poll(&app, &device_code).await.0, 200);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_denied_or_expired_code_gives_no_token(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (denied, user_code) = authorize(&app).await;
    let (status, _) = answer(&app, &olive, &user_code, false).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    refused(poll(&app, &denied).await, 400, "access_denied");
    refused(poll(&app, &denied).await, 400, "invalid_grant");

    let (pending, unanswered) = authorize(&app).await;
    let (approved, user_code) = authorize(&app).await;
    answer(&app, &olive, &user_code, true).await;
    execute(&app, "UPDATE device_grants SET expires_at = now()").await;
    let (status, _) = answer(&app, &olive, &unanswered, true).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for code in [pending, approved] {
        refused(poll(&app, &code).await, 400, "expired_token");
        refused(poll(&app, &code).await, 400, "invalid_grant");
    }
    let tokens = "SELECT count(*) FROM tokens WHERE kind = 'cli'";
    assert_eq!(count(&app, tokens).await, 0);
}

/// A client that stopped polling leaves its grant behind.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_new_flow_deletes_old_grants(pool: PgPool) {
    let app = App::new(pool);
    let (recent, _) = authorize(&app).await;
    execute(
        &app,
        "UPDATE device_grants SET expires_at = now() - interval '23 hours'",
    )
    .await;
    let (old, _) = authorize(&app).await;
    execute(
        &app,
        "UPDATE device_grants SET expires_at = now() - interval '25 hours'
         WHERE expires_at > now()",
    )
    .await;
    authorize(&app).await;
    refused(poll(&app, &old).await, 400, "invalid_grant");
    refused(poll(&app, &recent).await, 400, "expired_token");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_a_session_approves(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (_, personal) = app
        .call("POST", "/v1/tokens", OLIVE, Some(json!({"name": "Script"})))
        .await;
    let (device_code, user_code) = authorize(&app).await;
    answer(&app, &olive, &user_code, true).await;
    let (_, cli) = poll(&app, &device_code).await;
    let home = app.workspace(OLIVE).await;
    let (_, bot) = app.bot(&home).await;

    let (device_code, user_code) = authorize(&app).await;
    for secret in [
        personal["secret"].as_str().unwrap(),
        cli["access_token"].as_str().unwrap(),
        &bot,
    ] {
        let (status, error) = answer(&app, secret, &user_code, true).await;
        assert_eq!(
            (status, &error["code"]),
            (StatusCode::FORBIDDEN, &json!("forbidden"))
        );
    }
    let body = json!({"user_code": user_code, "approve": true});
    let (status, _) = app.send("POST", APPROVE, None, Some(body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = answer(&app, &olive, &user_code, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let basil = app.session(BASIL).await;
    for (code, approve) in [
        (user_code.as_str(), true),
        (user_code.as_str(), false),
        ("BBBB-BBBB", true),
        ("", true),
        ("\0", true),
    ] {
        let (status, error) = answer(&app, &basil, code, approve).await;
        assert_eq!(
            (status, &error["code"]),
            (StatusCode::NOT_FOUND, &json!("not_found"))
        );
    }
    let (_, token) = poll(&app, &device_code).await;
    let (_, me) = app
        .send("GET", "/v1/me", token["access_token"].as_str(), None)
        .await;
    assert_eq!(me["email"], OLIVE);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn oauth_errors_have_the_oauth_shape(pool: PgPool) {
    let app = App::new(pool);
    for (path, body, status, code) in [
        (AUTHORIZE, "", 400, "invalid_request"),
        (AUTHORIZE, "client_id=", 400, "invalid_request"),
        (
            AUTHORIZE,
            "client_id=dorure-cli&client_id=dorure-cli",
            400,
            "invalid_request",
        ),
        (AUTHORIZE, "client_id=other", 401, "invalid_client"),
        (
            TOKEN,
            "client_id=dorure-cli&device_code=x",
            400,
            "invalid_request",
        ),
        (TOKEN, GRANT, 400, "invalid_request"),
        (
            TOKEN,
            &format!("{GRANT}&device_code=x&device_code=x"),
            400,
            "invalid_request",
        ),
        (
            TOKEN,
            "grant_type=password&client_id=dorure-cli",
            400,
            "unsupported_grant_type",
        ),
        (
            TOKEN,
            &format!("{}&device_code=x", GRANT.replace("dorure-cli", "other")),
            401,
            "invalid_client",
        ),
        (
            TOKEN,
            &format!("{GRANT}&device_code=x"),
            400,
            "invalid_grant",
        ),
        // A parameter that the server does not know is ignored.
        (
            TOKEN,
            &format!("{GRANT}&device_code=x&more=1"),
            400,
            "invalid_grant",
        ),
    ] {
        refused(post(&app, path, FORM, body.to_owned()).await, status, code);
    }
    for path in [AUTHORIZE, TOKEN] {
        let body = json!({"client_id": "dorure-cli"}).to_string();
        let answer = post(&app, path, "application/json", body).await;
        refused(answer, 400, "invalid_request");
    }

    app.pool.close().await;
    let body = "client_id=dorure-cli".to_owned();
    refused(post(&app, AUTHORIZE, FORM, body).await, 500, "server_error");
    refused(poll(&app, "x").await, 500, "server_error");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_token_is_issued_once(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (device_code, user_code) = authorize(&app).await;
    answer(&app, &olive, &user_code, true).await;
    // Both polls read the approved grant before either can use it up.
    let mut lock = app.pool.begin().await.unwrap();
    sqlx::query("SELECT FROM users FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let release = async {
        let waiting = "SELECT count(*) FROM pg_stat_activity
            WHERE datname = current_database() AND wait_event_type = 'Lock'";
        while count(&app, waiting).await < 2 {
            tokio::task::yield_now().await;
        }
        lock.commit().await.unwrap();
    };
    let (one, two, ()) = tokio::join!(poll(&app, &device_code), poll(&app, &device_code), release);
    let (won, lost) = if one.0 == 200 { (one, two) } else { (two, one) };
    assert_eq!(won.0, 200, "{}", won.1);
    refused(lost, 400, "invalid_grant");
    let tokens = "SELECT count(*) FROM tokens WHERE kind = 'cli'";
    assert_eq!(count(&app, tokens).await, 1);
}

/// A link can fill the code in. Text around the code could hide it from the person who approves.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_code_with_other_characters_is_refused(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (device_code, user_code) = authorize(&app).await;
    for typed in [
        format!("Ｖｅｒｉｆｉｅｄ ✓{}{user_code}", " ".repeat(80)),
        format!("{user_code}1"),
        format!("{user_code}."),
        format!("{user_code}\0"),
        format!("{user_code}B"),
        user_code[..8].to_owned(),
    ] {
        let (status, error) = answer(&app, &olive, &typed, true).await;
        assert_eq!(
            (status, &error["code"]),
            (StatusCode::NOT_FOUND, &json!("not_found")),
            "{typed}"
        );
    }
    refused(poll(&app, &device_code).await, 400, "authorization_pending");
    let typed = format!(" {} ", user_code.replace('-', " - ").to_lowercase());
    let (status, _) = answer(&app, &olive, &typed, true).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_denial_is_final(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (device_code, user_code) = authorize(&app).await;
    answer(&app, &olive, &user_code, false).await;
    let (status, _) = answer(&app, &olive, &user_code, true).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    refused(poll(&app, &device_code).await, 400, "access_denied");
}

/// Runs a request that has to wait for a reset, which takes its locks in the order of the real one.
async fn during_a_reset<T>(app: &App, request: impl Future<Output = T>) -> T {
    let mut reset = app.pool.begin().await.expect("no error");
    sqlx::query("UPDATE users SET password_hash = 'x'")
        .execute(&mut *reset)
        .await
        .expect("no error");
    let revoke = async {
        lock_wait(app).await;
        for sql in [
            "DELETE FROM device_grants WHERE user_id IS NOT NULL",
            "DELETE FROM tokens",
        ] {
            sqlx::query(sql)
                .execute(&mut *reset)
                .await
                .expect("no error");
        }
        reset.commit().await.expect("no error");
    };
    tokio::join!(request, revoke).0
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_poll_during_a_reset_gives_no_token(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (device_code, user_code) = authorize(&app).await;
    answer(&app, &olive, &user_code, true).await;
    let polled = during_a_reset(&app, poll(&app, &device_code)).await;
    refused(polled, 400, "invalid_grant");
    assert_eq!(count(&app, "SELECT count(*) FROM tokens").await, 0);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_approval_during_a_reset_changes_nothing(pool: PgPool) {
    let app = App::new(pool);
    let olive = app.session(OLIVE).await;
    let (device_code, user_code) = authorize(&app).await;
    let (status, _) = during_a_reset(&app, answer(&app, &olive, &user_code, true)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    refused(poll(&app, &device_code).await, 400, "authorization_pending");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn pages_forbid_frames_and_inline_scripts(pool: PgPool) {
    let app = App::new(pool);
    let get = async |path: &str| {
        let response = respond(&app, Request::get(path).body(Body::empty()).unwrap()).await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let headers = response.headers();
        assert_eq!(
            headers["content-security-policy"],
            "default-src 'none'; script-src 'self'; connect-src 'self'; \
             style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'"
        );
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        let content_type = headers[CONTENT_TYPE].to_str().unwrap().to_owned();
        (content_type, text(response).await)
    };
    for path in ["/device", "/invitation", "/verify-email", "/reset-password"] {
        let (content_type, html) = get(path).await;
        assert_eq!(content_type, "text/html; charset=utf-8");
        assert!(html.contains(&format!("<section id=\"{}\"", &path[1..])));
        assert_eq!(html.matches("<script").count(), 1);
        assert!(html.contains("<script src=\"page.js\""));
    }
    let (content_type, _) = get("/page.js").await;
    assert_eq!(content_type, "text/javascript; charset=utf-8");
}
