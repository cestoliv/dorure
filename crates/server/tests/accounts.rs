//! Sign-up, sign-in, the links in mails, and invitations.

mod common;

use std::time::Duration;

use axum::http::StatusCode;
use common::{App, lock_wait, secret_of};
use dorure_domain::TokenKind;
use dorure_server::{
    Config, S3,
    auth::{Holder, digest, issue},
    invite_admin,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::time::sleep;
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const FERN: &str = "fern@example.com";
const ADMIN: &str = "admin@example.com";
const PASSWORD: &str = "correct horse";
const NEW_PASSWORD: &str = "battery staple";

async fn post(app: &App, path: &str, secret: Option<&str>, body: Value) -> (StatusCode, Value) {
    app.send("POST", path, secret, Some(body)).await
}

async fn sign_up(app: &App, token: &str, password: &str) -> (StatusCode, Value) {
    let body = json!({"token": token, "display_name": "Olive", "password": password,
        "time_zone": "europe/paris"});
    post(app, "/v1/auth/sign-up", None, body).await
}

async fn sign_in(app: &App, email: &str, password: &str) -> (StatusCode, Value) {
    let body = json!({"email": email, "password": password, "device_name": "Phone"});
    post(app, "/v1/auth/sign-in", None, body).await
}

async fn forgot(app: &App, email: &str) {
    let answer = post(
        app,
        "/v1/auth/forgot-password",
        None,
        json!({"email": email}),
    )
    .await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
}

async fn reset(app: &App, token: &str, password: &str) -> (StatusCode, Value) {
    let body = json!({"token": token, "password": password});
    post(app, "/v1/auth/reset-password", None, body).await
}

async fn accept(app: &App, email: &str, token: &str) -> (StatusCode, Value) {
    let body = Some(json!({"token": token}));
    app.call("POST", "/v1/auth/accept-invitation", email, body)
        .await
}

/// Invites to the server as a server admin.
async fn invite(app: &App, email: &str) -> (StatusCode, Value) {
    app.session(ADMIN).await;
    execute(
        app,
        "UPDATE users SET is_admin = true WHERE email = 'admin@example.com'",
    )
    .await;
    let body = Some(json!({"email": email}));
    app.call("POST", "/v1/invitations", ADMIN, body).await
}

/// An account with `PASSWORD`, made through the API.
async fn account(app: &App, email: &str) {
    invite_by_sql(app, None, email, email).await;
    let (status, user) = sign_up(app, email, PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED, "{user}");
}

/// A mailed invitation with that secret. It gives the role admin in a workspace.
async fn invite_by_sql(app: &App, workspace: Option<&str>, email: &str, secret: &str) {
    sqlx::query(
        "INSERT INTO invitations (email, workspace_id, role, mailed, secret_hash, expires_at)
         VALUES ($1, $2::uuid, CASE WHEN $2 IS NOT NULL THEN 'admin' END, true, $3,
            now() + interval '7 days')",
    )
    .bind(email)
    .bind(workspace.and_then(|path| path.rsplit('/').next()))
    .bind(digest(secret))
    .execute(&app.pool)
    .await
    .expect("an invitation");
}

async fn execute(app: &App, sql: &'static str) {
    sqlx::query(sql).execute(&app.pool).await.expect("no error");
}

async fn count(app: &App, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&app.pool)
        .await
        .expect("a count")
}

#[track_caller]
fn refused((status, error): (StatusCode, Value), expected: u16, code: &str) {
    assert_eq!((status.as_u16(), &error["code"]), (expected, &json!(code)));
}

#[test]
fn a_bad_config_names_the_variable_only() {
    let smtp = "smtps://dorure:hunter2@mail.example.com";
    let from = "Dorure <dorure@example.com>";
    let s3 = || common::s3().unwrap();
    assert!(Config::new("https://dorure.test", smtp, from, s3()).is_ok());
    for (url, smtp, from, name) in [
        ("dorure.test", smtp, from, "DORURE_PUBLIC_URL"),
        (
            "https://dorure.test",
            "dorure:hunter2@mail",
            from,
            "DORURE_SMTP_URL",
        ),
        (
            "https://dorure.test",
            "hunter2://mail",
            from,
            "DORURE_SMTP_URL",
        ),
        ("https://dorure.test", smtp, "Dorure", "DORURE_MAIL_FROM"),
    ] {
        let error = Config::new(url, smtp, from, s3()).err().unwrap();
        assert!(error.starts_with(name), "{error}");
        assert!(!error.contains("hunter2"), "{error}");
    }
    for endpoint in ["", "s3.example.com", "s3://bucket", "http://"] {
        let error = S3::new(endpoint, "garage", "dorure", "id", "hunter2").err();
        let expected = "DORURE_S3_ENDPOINT: expected an http or https URL";
        assert_eq!(error.as_deref(), Some(expected), "{endpoint}");
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn sign_up_without_an_invitation_is_refused(pool: PgPool) {
    let app = App::new(pool);
    refused(
        sign_up(&app, "unknown", PASSWORD).await,
        403,
        "invalid_link",
    );
    // The link is checked before the password.
    refused(sign_up(&app, "unknown", "short").await, 403, "invalid_link");
    refused(reset(&app, "unknown", "short").await, 403, "invalid_link");
    let body = json!({"display_name": "Olive", "password": PASSWORD, "time_zone": "UTC"});
    refused(
        post(&app, "/v1/auth/sign-up", None, body).await,
        422,
        "invalid",
    );
    invite_by_sql(&app, None, OLIVE, "expired").await;
    execute(&app, "UPDATE invitations SET expires_at = now()").await;
    refused(
        sign_up(&app, "expired", PASSWORD).await,
        403,
        "invalid_link",
    );
    assert_eq!(count(&app, "SELECT count(*) FROM users").await, 0);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn sign_up_from_an_invitation(pool: PgPool) {
    let app = App::new(pool);
    let answer = invite(&app, "Olive@example.com").await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    let mail = app.mail("Olive@example.com").await;
    assert!(
        mail.contains("https://dorure.test/invitation#"),
        "no link: {mail}"
    );
    let link = secret_of(&mail);
    // A day starts at the wrong time without a zone, so it is not optional.
    let mut body = json!({"token": link, "display_name": "Olive", "password": PASSWORD});
    for (zone, code) in [(None, "invalid"), (Some("Mars"), "invalid_time_zone")] {
        if let Some(zone) = zone {
            body["time_zone"] = json!(zone);
        }
        let answer = post(&app, "/v1/auth/sign-up", None, body.clone()).await;
        refused(answer, 422, code);
    }
    let (status, user) = sign_up(&app, &link, PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED, "{user}");
    let zone: String = sqlx::query_scalar("SELECT time_zone FROM users WHERE lower(email) = $1")
        .bind(OLIVE)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(zone, "Europe/Paris");
    let expected = json!({
        "id": user["id"], "email": "Olive@example.com", "display_name": "Olive",
        "is_admin": false, "email_verified": true,
    });
    assert_eq!(user, expected);
    refused(sign_up(&app, &link, PASSWORD).await, 403, "invalid_link");

    let (status, signed_in) = sign_in(&app, " OLIVE@Example.com ", PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED, "{signed_in}");
    assert_eq!(signed_in["user"], user);
    let secret = signed_in["secret"].as_str();
    assert!(secret.unwrap().starts_with("dst_"));
    let (_, workspaces) = app.send("GET", "/v1/workspaces", secret, None).await;
    let [workspace] = workspaces.as_array().unwrap().as_slice() else {
        panic!("{workspaces}")
    };
    assert_eq!(workspace["name"], "Personal");
    assert_eq!(workspace["kind"], "personal");
    let role: String = sqlx::query_scalar("SELECT role FROM actors")
        .fetch_one(&app.pool)
        .await
        .unwrap();
    assert_eq!(role, "owner");

    // An invitation to a workspace also joins it. An address with an account is refused, and
    // keeps its invitation.
    let shared = app.workspace(ADMIN).await;
    invite_by_sql(&app, Some(&shared), BASIL, "shared").await;
    let (status, _) = sign_up(&app, "shared", PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = app.call("GET", &shared, BASIL, None).await;
    assert_eq!(status, StatusCode::OK);
    let (_, workspaces) = app.call("GET", "/v1/workspaces", BASIL, None).await;
    assert_eq!(workspaces.as_array().unwrap().len(), 2);
    invite_by_sql(&app, Some(&shared), OLIVE, "again").await;
    refused(
        sign_up(&app, "again", PASSWORD).await,
        409,
        "account_exists",
    );
    let (status, _) = accept(&app, "Olive@example.com", "again").await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn two_sign_ups_on_one_invitation(pool: PgPool) {
    let app = App::new(pool);
    let shared = app.workspace(ADMIN).await;
    invite_by_sql(&app, Some(&shared), OLIVE, "link").await;
    let (a, b) = tokio::join!(
        sign_up(&app, "link", PASSWORD),
        sign_up(&app, "link", PASSWORD)
    );
    let (won, lost) = if a.0 == StatusCode::CREATED {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(won.0, StatusCode::CREATED, "{}", won.1);
    refused(lost, 403, "invalid_link");
    let users = "SELECT count(*) FROM users WHERE email = 'olive@example.com'";
    assert_eq!(count(&app, users).await, 1);
    let personal = "SELECT count(*) FROM workspaces WHERE kind = 'personal'";
    assert_eq!(count(&app, personal).await, 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_a_server_admin_invites_to_the_server(pool: PgPool) {
    let app = App::new(pool);
    let body = json!({"email": BASIL});
    let path = "/v1/invitations";
    refused(
        app.call("POST", path, OLIVE, Some(body.clone())).await,
        403,
        "forbidden",
    );
    refused(post(&app, path, None, body).await, 401, "unauthorized");

    for email in ["", "basil", "basil@", "Basil <basil@example.com>"] {
        refused(invite(&app, email).await, 422, "invalid");
    }
    let answer = invite(&app, BASIL).await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    let first = app.link(BASIL).await;
    refused(
        invite(&app, " BASIL@example.com ").await,
        429,
        "too_many_attempts",
    );
    // An invitation from a workspace counts too.
    let shared = app.workspace(OLIVE).await;
    invite_by_sql(&app, Some(&shared), FERN, "shared").await;
    refused(invite(&app, FERN).await, 429, "too_many_attempts");

    // A new one replaces the pending one, a minute later.
    execute(
        &app,
        "UPDATE invitations SET created_at = now() - interval '61 seconds'",
    )
    .await;
    // A failed mail leaves no invitation, also not the pending one, and no limit.
    let no_mail = App {
        router: App::router(&app.pool, "smtp://127.0.0.1:1"),
        ..app.clone()
    };
    refused(invite(&no_mail, BASIL).await, 502, "mail_failed");
    assert_eq!(count(&app, "SELECT count(*) FROM invitations").await, 1);
    let (status, _) = invite(&app, BASIL).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let second = app.link(BASIL).await;
    refused(sign_up(&app, &first, PASSWORD).await, 403, "invalid_link");
    let (status, _) = sign_up(&app, &second, PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_printed_admin_link_needs_a_verified_email(pool: PgPool) {
    let app = App::new(pool);
    let printed = invite_admin(&app.pool, "https://dorure.test/", OLIVE)
        .await
        .unwrap();
    assert!(
        printed.contains("https://dorure.test/invitation#"),
        "{printed}"
    );
    let (status, user) = sign_up(&app, &secret_of(&printed), PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(user["email_verified"], false);
    refused(
        sign_in(&app, OLIVE, PASSWORD).await,
        403,
        "email_not_verified",
    );
    refused(
        sign_in(&app, OLIVE, NEW_PASSWORD).await,
        401,
        "invalid_credentials",
    );
    let mail = app.mail(OLIVE).await;
    assert!(
        mail.contains("https://dorure.test/verify-email#"),
        "no link: {mail}"
    );
    let link = json!({"token": secret_of(&mail)});
    let path = "/v1/auth/verify-email";
    // A link does only what it was made for.
    refused(
        reset(&app, &secret_of(&mail), NEW_PASSWORD).await,
        403,
        "invalid_link",
    );
    let (status, _) = post(&app, path, None, link.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    refused(post(&app, path, None, link).await, 403, "invalid_link");
    let (status, signed_in) = sign_in(&app, OLIVE, PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(signed_in["user"]["is_admin"], true);
    assert_eq!(signed_in["user"]["email_verified"], true);

    // An existing account becomes an admin, without a link.
    account(&app, BASIL).await;
    let said = invite_admin(&app.pool, "https://dorure.test", "BASIL@example.com")
        .await
        .unwrap();
    assert!(!said.contains('#'), "{said}");
    let (_, me) = app.call("GET", "/v1/me", BASIL, None).await;
    assert_eq!(me["is_admin"], true);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn sign_in_sends_a_new_verification_link(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    execute(&app, "UPDATE users SET email_verified_at = NULL").await;
    refused(
        sign_in(&app, OLIVE, PASSWORD).await,
        403,
        "email_not_verified",
    );
    let link = app.link(OLIVE).await;
    execute(&app, "UPDATE email_links SET expires_at = now()").await;
    let body = json!({"token": link});
    refused(
        post(&app, "/v1/auth/verify-email", None, body).await,
        403,
        "invalid_link",
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn sign_in_does_not_tell_which_part_is_wrong(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    let wrong = sign_in(&app, OLIVE, NEW_PASSWORD).await;
    assert_eq!(wrong, sign_in(&app, BASIL, PASSWORD).await);
    refused(wrong, 401, "invalid_credentials");

    // The right password starts the count again.
    let (status, _) = sign_in(&app, OLIVE, PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
    for _ in 0..10 {
        refused(
            sign_in(&app, " OLIVE@example.com", NEW_PASSWORD).await,
            401,
            "invalid_credentials",
        );
    }
    refused(
        sign_in(&app, OLIVE, PASSWORD).await,
        429,
        "too_many_attempts",
    );
    forgot(&app, OLIVE).await;
    let link = app.link(OLIVE).await;
    let (status, _) = reset(&app, &link, NEW_PASSWORD).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = sign_in(&app, OLIVE, NEW_PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
}

/// Postgres decides which spellings are one account, and its answer depends on the locale. Every
/// spelling that signs in has to share the count, and an unknown address has one too.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn each_spelling_of_an_email_shares_the_limit(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    for spelling in ["olİve@example.com", "OLIVE@EXAMPLE.COM"] {
        let (status, _) = sign_in(&app, spelling, PASSWORD).await;
        let same_account = status == StatusCode::CREATED;
        println!("{spelling} signs in: {same_account}");
        for _ in 0..10 {
            sign_in(&app, spelling, NEW_PASSWORD).await;
        }
        refused(
            sign_in(&app, spelling, PASSWORD).await,
            429,
            "too_many_attempts",
        );
        let (status, _) = sign_in(&app, OLIVE, PASSWORD).await;
        assert_eq!(
            status == StatusCode::TOO_MANY_REQUESTS,
            same_account,
            "{spelling}"
        );
        if same_account {
            forgot(&app, spelling).await;
            let link = app.link(OLIVE).await;
            let (status, _) = reset(&app, &link, PASSWORD).await;
            assert_eq!(status, StatusCode::NO_CONTENT);
            let (status, _) = sign_in(&app, spelling, PASSWORD).await;
            assert_eq!(status, StatusCode::CREATED);
        }
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_reset_link_works_once(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    account(&app, BASIL).await;
    let shared = app.workspace(OLIVE).await;
    let (_, bot) = app.bot(&shared).await;
    let other = app.session(BASIL).await;
    let user: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(OLIVE)
        .fetch_one(&app.pool)
        .await
        .unwrap();
    let mut secrets = Vec::new();
    for kind in [TokenKind::Session, TokenKind::Cli, TokenKind::Personal] {
        let mut db = app.pool.acquire().await.unwrap();
        let token = issue(&mut db, kind, Holder::User(user), "Test").await;
        secrets.push(token.unwrap().secret);
    }
    invite_by_sql(&app, Some(&shared), FERN, "by olive").await;
    sqlx::query("UPDATE invitations SET created_by = $1")
        .bind(user)
        .execute(&app.pool)
        .await
        .unwrap();
    invite_by_sql(&app, None, FERN, "by nobody").await;
    sqlx::query(
        "INSERT INTO device_grants (device_hash, user_code, user_id, expires_at)
         VALUES ('a', 'A', $1, now() + interval '1 hour'),
            ('b', 'B', NULL, now() + interval '1 hour')",
    )
    .bind(user)
    .execute(&app.pool)
    .await
    .unwrap();

    // Two requests in a minute send one mail. An unknown address gets none.
    forgot(&app, "nobody@example.com").await;
    // The lock makes both reach the limit at the same time.
    let mut lock = app.pool.begin().await.unwrap();
    sqlx::query("SELECT FROM users FOR UPDATE")
        .execute(&mut *lock)
        .await
        .unwrap();
    tokio::join!(forgot(&app, OLIVE), forgot(&app, " OLIVE@example.com "));
    sleep(Duration::from_millis(300)).await;
    lock.rollback().await.unwrap();
    let mail = app.mail(OLIVE).await;
    // Time for a second mail that must not come.
    sleep(Duration::from_millis(300)).await;
    assert!(app.mails.lock().unwrap().is_empty());
    assert!(
        mail.contains("https://dorure.test/reset-password#"),
        "no link: {mail}"
    );
    execute(
        &app,
        "UPDATE email_links SET created_at = now() - interval '61 seconds'",
    )
    .await;
    forgot(&app, OLIVE).await;
    let newer = app.link(OLIVE).await;
    assert_eq!(count(&app, "SELECT count(*) FROM email_links").await, 2);
    assert!(app.mails.lock().unwrap().is_empty());

    execute(&app, "UPDATE users SET email_verified_at = NULL").await;
    let link = secret_of(&mail);
    let (a, b) = tokio::join!(
        reset(&app, &link, NEW_PASSWORD),
        reset(&app, &link, NEW_PASSWORD)
    );
    let (won, lost) = if a.0 == StatusCode::NO_CONTENT {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(won, (StatusCode::NO_CONTENT, Value::Null));
    refused(lost, 403, "invalid_link");
    for link in [&link, &newer] {
        refused(reset(&app, link, PASSWORD).await, 403, "invalid_link");
    }
    for secret in &secrets {
        let answer = app.send("GET", "/v1/me", Some(secret), None).await;
        refused(answer, 401, "unauthorized");
    }
    for secret in [&bot, &other] {
        let (status, _) = app.send("GET", "/v1/me", Some(secret), None).await;
        assert_eq!(status, StatusCode::OK);
    }
    let grants: Vec<String> = sqlx::query_scalar("SELECT user_code FROM device_grants")
        .fetch_all(&app.pool)
        .await
        .unwrap();
    assert_eq!(grants, ["B"]);
    refused(
        sign_up(&app, "by olive", PASSWORD).await,
        403,
        "invalid_link",
    );
    let (status, _) = sign_up(&app, "by nobody", PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);

    // The reset proved the address, so the new password signs in.
    refused(
        sign_in(&app, OLIVE, PASSWORD).await,
        401,
        "invalid_credentials",
    );
    let (status, _) = sign_in(&app, OLIVE, NEW_PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_expired_reset_link_is_refused(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    forgot(&app, OLIVE).await;
    let link = app.link(OLIVE).await;
    execute(&app, "UPDATE email_links SET expires_at = now()").await;
    refused(reset(&app, &link, NEW_PASSWORD).await, 403, "invalid_link");
    let (status, _) = sign_in(&app, OLIVE, PASSWORD).await;
    assert_eq!(status, StatusCode::CREATED);
}

/// A sign-in that checked the old password must not leave a session behind a reset.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_sign_in_during_a_reset_gives_no_session(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    let mut reset = app.pool.begin().await.unwrap();
    sqlx::query("UPDATE users SET password_hash = 'x'")
        .execute(&mut *reset)
        .await
        .unwrap();
    let commit = async {
        lock_wait(&app).await;
        reset.commit().await.unwrap();
    };
    let (answer, ()) = tokio::join!(sign_in(&app, OLIVE, PASSWORD), commit);
    refused(answer, 401, "invalid_credentials");
    assert_eq!(count(&app, "SELECT count(*) FROM tokens").await, 0);
}

/// The same for an invitation, which the reset deletes too.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_invitation_during_a_reset_is_not_sent(pool: PgPool) {
    let app = App::new(pool);
    let secret = app.session(ADMIN).await;
    execute(&app, "UPDATE users SET is_admin = true").await;
    let mut reset = app.pool.begin().await.unwrap();
    sqlx::query("UPDATE users SET password_hash = 'x'")
        .execute(&mut *reset)
        .await
        .unwrap();
    let revoke = async {
        lock_wait(&app).await;
        sqlx::query("DELETE FROM tokens")
            .execute(&mut *reset)
            .await
            .unwrap();
        reset.commit().await.unwrap();
    };
    let body = json!({"email": BASIL});
    let (answer, ()) = tokio::join!(post(&app, "/v1/invitations", Some(&secret), body), revoke);
    refused(answer, 401, "unauthorized");
    assert_eq!(count(&app, "SELECT count(*) FROM invitations").await, 0);
    assert!(app.mails.lock().unwrap().is_empty());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_existing_user_accepts_an_invitation(pool: PgPool) {
    let app = App::new(pool);
    let shared = app.workspace(OLIVE).await;
    invite_by_sql(&app, Some(&shared), "Basil@Example.com", "first").await;
    refused(accept(&app, FERN, "first").await, 403, "invalid_link");
    let (status, workspace) = accept(&app, BASIL, "first").await;
    assert_eq!(status, StatusCode::OK, "{workspace}");
    let (_, expected) = app.call("GET", &shared, OLIVE, None).await;
    assert_eq!(workspace, expected);
    refused(accept(&app, BASIL, "first").await, 403, "invalid_link");
    let events = app.events(&shared).await;
    let (_, kind, member_id, payload) = events.last().unwrap();
    assert_eq!(kind, "member.created");
    assert_eq!(payload["role"], json!({"old": null, "new": "admin"}));
    assert_eq!(payload["email"], json!({"old": null, "new": BASIL}));

    // The role of the invitation counts.
    let rename = Some(json!({"name": "Work"}));
    let (status, _) = app.call("PATCH", &shared, BASIL, rename).await;
    assert_eq!(status, StatusCode::OK);

    invite_by_sql(&app, Some(&shared), BASIL, "second").await;
    refused(accept(&app, BASIL, "second").await, 409, "already_member");

    execute(
        &app,
        "UPDATE actors SET deactivated_at = now(), role = 'member' WHERE role = 'admin'",
    )
    .await;
    let (status, _) = accept(&app, BASIL, "second").await;
    assert_eq!(status, StatusCode::OK);
    let events = app.events(&shared).await;
    let (_, kind, id, payload) = events.last().unwrap();
    assert_eq!((kind.as_str(), id), ("member.updated", member_id));
    assert_eq!(payload["role"], json!({"old": "member", "new": "admin"}));
    assert_eq!(payload["deactivated_at"]["new"], Value::Null);
    assert_eq!(payload.as_object().unwrap().len(), 2);

    // A link to the server only has nothing to join.
    invite_by_sql(&app, None, FERN, "server").await;
    refused(accept(&app, FERN, "server").await, 403, "invalid_link");

    invite_by_sql(&app, Some(&shared), FERN, "deleted").await;
    let (status, _) = app.call("DELETE", &shared, OLIVE, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    refused(accept(&app, FERN, "deleted").await, 403, "invalid_link");
}

/// Two people who join at once wait for each other, without a deadlock.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn two_people_join_at_once(pool: PgPool) {
    let app = App::new(pool);
    let shared = app.workspace(OLIVE).await;
    app.session(BASIL).await;
    app.session(FERN).await;
    invite_by_sql(&app, Some(&shared), BASIL, "basil").await;
    invite_by_sql(&app, Some(&shared), FERN, "fern").await;
    let (a, b) = tokio::join!(accept(&app, BASIL, "basil"), accept(&app, FERN, "fern"));
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    let seqs: Vec<i64> = app.events(&shared).await.iter().map(|e| e.0).collect();
    assert_eq!(seqs, [1, 2, 3]);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn short_passwords_are_refused(pool: PgPool) {
    let app = App::new(pool);
    invite_by_sql(&app, None, OLIVE, "link").await;
    // Two bytes each, because characters count and not bytes.
    let of = |length| "é".repeat(length);
    for length in [11, 257] {
        refused(sign_up(&app, "link", &of(length)).await, 422, "invalid");
    }
    let (status, _) = sign_up(&app, "link", &of(12)).await;
    assert_eq!(status, StatusCode::CREATED);

    forgot(&app, OLIVE).await;
    let link = app.link(OLIVE).await;
    for length in [11, 257] {
        refused(reset(&app, &link, &of(length)).await, 422, "invalid");
    }
    let (status, _) = reset(&app, &link, &of(256)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = sign_in(&app, OLIVE, &of(256)).await;
    assert_eq!(status, StatusCode::CREATED);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn sign_out_ends_the_session(pool: PgPool) {
    let app = App::new(pool);
    account(&app, OLIVE).await;
    let (_, phone) = sign_in(&app, OLIVE, PASSWORD).await;
    let (_, laptop) = sign_in(&app, OLIVE, PASSWORD).await;
    let phone = phone["secret"].as_str();
    let answer = app.send("POST", "/v1/auth/sign-out", phone, None).await;
    assert_eq!(answer, (StatusCode::NO_CONTENT, Value::Null));
    let answer = app.send("GET", "/v1/me", phone, None).await;
    refused(answer, 401, "unauthorized");
    let laptop = laptop["secret"].as_str();
    let (status, _) = app.send("GET", "/v1/me", laptop, None).await;
    assert_eq!(status, StatusCode::OK);
}
