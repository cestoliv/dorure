//! Members, invitations to a workspace, bots and their tokens.

mod common;

use std::{net::TcpListener, time::Duration};

use axum::http::StatusCode;
use common::{App, lock_wait, secret_of};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tokio::time::timeout;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const FERN: &str = "fern@example.com";
const ADMIN: &str = "admin@example.com";
const PASSWORD: &str = "correct horse";
const NO_ID: &str = "00000000-0000-0000-0000-000000000000";

async fn execute(app: &App, sql: &'static str) {
    sqlx::query(sql).execute(&app.pool).await.expect("no error");
}

/// Ends the minute in which an address gets no second mail.
async fn a_minute_passes(app: &App) {
    execute(
        app,
        "UPDATE invitations SET created_at = created_at - interval '61 seconds'",
    )
    .await;
}

async fn invite(app: &App, workspace: &str, from: &str, body: Value) -> (StatusCode, Value) {
    let path = format!("{workspace}/invitations");
    app.call("POST", &path, from, Some(body)).await
}

async fn sign_up(app: &App, token: &str) -> (StatusCode, Value) {
    let body =
        json!({"token": token, "display_name": "Basil", "password": PASSWORD, "time_zone": "UTC"});
    app.send("POST", "/v1/auth/sign-up", None, Some(body)).await
}

async fn accept(app: &App, email: &str, token: &str) -> (StatusCode, Value) {
    let body = Some(json!({"token": token}));
    app.call("POST", "/v1/auth/accept-invitation", email, body)
        .await
}

async fn get(app: &App, path: &str) -> Value {
    let (status, body) = app.call("GET", path, OLIVE, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// The kind, entity id and payload of the newest event.
async fn last_event(app: &App, workspace: &str) -> (String, Value, Value) {
    let (_, kind, id, payload) = app.events(workspace).await.pop().expect("an event");
    (kind, id, payload)
}

fn id(row: &Value) -> &str {
    row["id"].as_str().expect("an id")
}

#[track_caller]
fn ok((status, body): (StatusCode, Value), expected: u16) -> Value {
    assert_eq!(status.as_u16(), expected, "{body}");
    body
}

#[track_caller]
fn refused((status, error): (StatusCode, Value), expected: u16, code: &str) {
    assert_eq!((status.as_u16(), &error["code"]), (expected, &json!(code)));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_owner_invites_a_member(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let invitations = format!("{home}/invitations");
    execute(&app, "UPDATE workspaces SET name = E'Café\r\nand garden'").await;
    execute(&app, "UPDATE users SET display_name = E'Zoé\nTree'").await;

    let body = json!({"email": " Basil@example.com ", "role": "admin"});
    let first = ok(invite(&app, &home, OLIVE, body.clone()).await, 201);
    assert_eq!(first["email"], "Basil@example.com");
    assert_eq!(first["role"], "admin");
    assert_eq!(first.as_object().unwrap().len(), 5, "{first}");
    assert_eq!(get(&app, &invitations).await, json!([first]));
    let mail = app.mail("Basil@example.com").await;
    assert!(mail.contains("https://dorure.test/invitation#"), "{mail}");
    // The body is UTF-8 as quoted-printable. Without the charset it reads as ASCII.
    assert!(mail.contains("charset=utf-8"), "{mail}");
    assert!(mail.contains("Zo=C3=A9 Tree"), "{mail}");
    assert!(mail.contains("Caf=C3=A9  and garden"), "{mail}");
    let subject = mail.lines().find(|line| line.starts_with("Subject:"));
    assert!(!subject.unwrap().contains("garden"), "{mail}");
    let first_link = secret_of(&mail);

    refused(
        invite(&app, &home, OLIVE, body).await,
        429,
        "too_many_attempts",
    );
    a_minute_passes(&app).await;
    // A second one replaces the first. The role is member by default.
    let second = ok(
        invite(&app, &home, OLIVE, json!({"email": BASIL})).await,
        201,
    );
    assert_eq!(second["role"], "member");
    assert_eq!(get(&app, &invitations).await, json!([second]));
    let second_link = app.link(BASIL).await;
    refused(sign_up(&app, &first_link).await, 403, "invalid_link");

    // A failed mail leaves no invitation, also not the one that it replaced, and no limit.
    a_minute_passes(&app).await;
    let no_mail = App {
        router: App::router(&app.pool, "smtp://127.0.0.1:1"),
        ..app.clone()
    };
    for email in [BASIL, FERN] {
        let answer = invite(&no_mail, &home, OLIVE, json!({"email": email})).await;
        refused(answer, 502, "mail_failed");
    }
    assert_eq!(get(&app, &invitations).await, json!([]));
    refused(sign_up(&app, &second_link).await, 403, "invalid_link");

    ok(
        invite(&app, &home, OLIVE, json!({"email": BASIL})).await,
        201,
    );
    let user = ok(sign_up(&app, &app.link(BASIL).await).await, 201);
    assert_eq!(get(&app, &invitations).await, json!([]));

    let members = get(&app, &format!("{home}/members")).await;
    assert_eq!(members.as_array().unwrap().len(), 2);
    let member = &members[1];
    let expected = json!({
        "id": member["id"], "user_id": user["id"], "email": BASIL, "display_name": "Basil",
        "role": "member", "created_at": member["created_at"], "deactivated_at": null,
    });
    assert_eq!(member, &expected);
    let (kind, entity, payload) = last_event(&app, &home).await;
    assert_eq!((kind.as_str(), &entity), ("member.created", &member["id"]));
    assert_eq!(payload["role"], json!({"old": null, "new": "member"}));

    for body in [
        json!({"email": "fern"}),
        json!({"email": FERN, "role": "x"}),
    ] {
        refused(invite(&app, &home, OLIVE, body).await, 422, "invalid");
    }
}

/// The mail server takes the connection and never answers. The only database connection of the
/// server stays free, and so does the workspace.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_slow_mail_blocks_no_other_write(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let one = PgPoolOptions::new()
        .max_connections(1)
        .connect_with((*app.pool.connect_options()).clone())
        .await
        .unwrap();
    let url = format!("smtp://{}", silent.local_addr().unwrap());
    let slow = App {
        router: App::router(&one, &url),
        ..app.clone()
    };
    let write = async {
        while get(&app, &format!("{home}/invitations")).await == json!([]) {
            tokio::task::yield_now().await;
        }
        let rename = Some(json!({"name": "Work"}));
        ok(slow.call("PATCH", &home, OLIVE, rename).await, 200);
    };
    let other = async {
        // Shorter than the time that the server gives a mail.
        timeout(Duration::from_secs(5), write).await.unwrap();
        drop(silent);
    };
    let (answer, ()) = tokio::join!(invite(&slow, &home, OLIVE, json!({"email": BASIL})), other);
    refused(answer, 502, "mail_failed");
    let list = get(&app, &format!("{home}/invitations")).await;
    assert_eq!(list, json!([]));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_active_member_is_not_invited(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let basil = app.member(&home, BASIL, "member").await;
    let body = json!({"email": " BASIL@example.com "});
    let answer = invite(&app, &home, OLIVE, body.clone()).await;
    refused(answer, 409, "already_member");
    assert!(app.mails.lock().unwrap().is_empty());
    let path = format!("{home}/members/{}", basil.as_str().unwrap());
    ok(app.call("DELETE", &path, OLIVE, None).await, 204);
    ok(invite(&app, &home, OLIVE, body).await, 201);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_revoked_invitation_is_refused(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let other = app.workspace(OLIVE).await;
    let body = json!({"email": BASIL});
    let invitation = ok(invite(&app, &home, OLIVE, body.clone()).await, 201);
    let link = app.link(BASIL).await;
    let path = |workspace: &str| format!("{workspace}/invitations/{}", id(&invitation));
    let answer = app.call("DELETE", &path(&other), OLIVE, None).await;
    refused(answer, 404, "not_found");
    let events = app.events(&home).await;
    ok(app.call("DELETE", &path(&home), OLIVE, None).await, 204);
    let answer = app.call("DELETE", &path(&home), OLIVE, None).await;
    refused(answer, 404, "not_found");
    let list = get(&app, &format!("{home}/invitations")).await;
    assert_eq!(list, json!([]));
    refused(sign_up(&app, &link).await, 403, "invalid_link");
    refused(accept(&app, BASIL, &link).await, 403, "invalid_link");
    // Invitations are not in the log that every member reads.
    assert_eq!(app.events(&home).await, events);

    // The limit on mails outlives the invitation, here and in another workspace.
    for workspace in [&home, &other] {
        let answer = invite(&app, workspace, OLIVE, body.clone()).await;
        refused(answer, 429, "too_many_attempts");
    }
    a_minute_passes(&app).await;
    ok(invite(&app, &home, OLIVE, body).await, 201);
    let link = app.link(BASIL).await;
    ok(accept(&app, BASIL, &link).await, 200);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_an_owner_of_a_shared_workspace_invites(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    app.member(&home, ADMIN, "admin").await;
    app.member(&home, FERN, "member").await;
    let list = format!("{home}/invitations");
    let one = format!("{list}/{NO_ID}");
    for email in [ADMIN, FERN] {
        let body = json!({"email": BASIL});
        refused(invite(&app, &home, email, body).await, 403, "forbidden");
        for (method, path) in [("GET", &list), ("DELETE", &one)] {
            let answer = app.call(method, path, email, None).await;
            refused(answer, 403, "forbidden");
        }
    }
    execute(&app, "UPDATE workspaces SET kind = 'personal'").await;
    let answer = invite(&app, &home, OLIVE, json!({"email": BASIL})).await;
    refused(answer, 422, "personal_workspace");
    assert!(app.mails.lock().unwrap().is_empty());
}

/// A password reset revokes the tokens and the invitations of the user. A request that waited for
/// it must not leave a new invitation behind.
#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_invitation_during_a_reset_is_not_sent(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let secret = app.session(OLIVE).await;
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
    let path = format!("{home}/invitations");
    let body = Some(json!({"email": BASIL}));
    let (answer, ()) = tokio::join!(app.send("POST", &path, Some(&secret), body), revoke);
    refused(answer, 401, "unauthorized");
    assert!(app.mails.lock().unwrap().is_empty());
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn roles_change_and_members_leave(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let basil = app.member(&home, BASIL, "member").await;
    let path = format!("{home}/members/{}", basil.as_str().unwrap());
    let patch = async |role: &str| {
        let body = Some(json!({"role": role}));
        app.call("PATCH", &path, OLIVE, body).await
    };

    let member = ok(patch("owner").await, 200);
    assert_eq!((&member["id"], &member["role"]), (&basil, &json!("owner")));
    let change = json!({"role": {"old": "member", "new": "owner"}});
    let event = ("member.updated".to_owned(), basil.clone(), change);
    assert_eq!(last_event(&app, &home).await, event);
    let events = app.events(&home).await;
    assert_eq!(ok(patch("owner").await, 200), member);
    assert_eq!(app.events(&home).await, events);
    refused(patch("boss").await, 422, "invalid");

    // A demotion cancels the invitations that they made, and no others. The limit on mails stays.
    let elsewhere = app.workspace(BASIL).await;
    let body = |email: &str| json!({"email": email});
    ok(
        invite(&app, &home, BASIL, body("one@example.com")).await,
        201,
    );
    ok(
        invite(&app, &home, OLIVE, body("two@example.com")).await,
        201,
    );
    ok(
        invite(&app, &elsewhere, BASIL, body("three@example.com")).await,
        201,
    );
    let pending = async || {
        sqlx::query_scalar::<_, String>(
            "SELECT email FROM invitations WHERE expires_at > now() ORDER BY id",
        )
        .fetch_all(&app.pool)
        .await
        .unwrap()
    };
    ok(patch("owner").await, 200);
    assert_eq!(pending().await.len(), 3);
    ok(patch("admin").await, 200);
    assert_eq!(pending().await, ["two@example.com", "three@example.com"]);
    let link = app.link("one@example.com").await;
    refused(sign_up(&app, &link).await, 403, "invalid_link");
    let answer = invite(&app, &home, OLIVE, body("one@example.com")).await;
    refused(answer, 429, "too_many_attempts");

    // A removal also cancels an invitation to their address. No route makes one for an active
    // member, so this one is changed by hand.
    ok(patch("owner").await, 200);
    ok(
        invite(&app, &home, BASIL, body("four@example.com")).await,
        201,
    );
    ok(
        invite(&app, &home, OLIVE, body("five@example.com")).await,
        201,
    );
    let link = app.link("five@example.com").await;
    execute(
        &app,
        "UPDATE invitations SET email = 'BASIL@example.com' WHERE email = 'five@example.com'",
    )
    .await;
    ok(app.call("DELETE", &path, OLIVE, None).await, 204);
    assert_eq!(pending().await, ["two@example.com", "three@example.com"]);
    refused(accept(&app, BASIL, &link).await, 403, "invalid_link");
    let answer = invite(&app, &home, OLIVE, body(BASIL)).await;
    refused(answer, 429, "too_many_attempts");
    refused(app.call("GET", &home, BASIL, None).await, 404, "not_found");
    ok(app.call("GET", &elsewhere, BASIL, None).await, 200);
    let members = get(&app, &format!("{home}/members")).await;
    assert_eq!(members[1]["id"], basil);
    assert!(members[1]["deactivated_at"].is_string(), "{members}");
    let (kind, entity, payload) = last_event(&app, &home).await;
    assert_eq!((kind.as_str(), &entity), ("member.deleted", &basil));
    let change = json!({"deactivated_at": {"old": null, "new": members[1]["deactivated_at"]}});
    assert_eq!(payload, change);

    // A removed member, a bot and a member of another workspace are not there to change.
    let (bot, _) = app.bot(&home).await;
    let stranger = app.member(&elsewhere, FERN, "member").await;
    for actor in [&basil, &bot, &stranger, &json!(NO_ID)] {
        let path = format!("{home}/members/{}", actor.as_str().unwrap());
        for method in ["PATCH", "DELETE"] {
            let body = Some(json!({"role": "admin"}));
            let answer = app.call(method, &path, OLIVE, body).await;
            refused(answer, 404, "not_found");
        }
    }
    assert_eq!(members, get(&app, &format!("{home}/members")).await);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn only_an_owner_changes_members(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    app.member(&home, ADMIN, "admin").await;
    let fern = app.member(&home, FERN, "member").await;
    let path = format!("{home}/members/{}", fern.as_str().unwrap());
    for email in [ADMIN, FERN] {
        for method in ["PATCH", "DELETE"] {
            let body = Some(json!({"role": "owner"}));
            refused(app.call(method, &path, email, body).await, 403, "forbidden");
        }
        let members = format!("{home}/members");
        ok(app.call("GET", &members, email, None).await, 200);
    }
    assert_eq!(app.events(&home).await.len(), 1);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn the_last_owner_stays(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let olive = get(&app, &format!("{home}/members")).await[0]["id"].clone();
    let basil = app.member(&home, BASIL, "member").await;
    let path = |actor: &Value| format!("{home}/members/{}", actor.as_str().unwrap());
    let demote = Some(json!({"role": "member"}));
    // A removed owner does not count.
    let fern = app.member(&home, FERN, "owner").await;
    ok(app.call("DELETE", &path(&fern), OLIVE, None).await, 204);
    for (method, body) in [("PATCH", demote.clone()), ("DELETE", None)] {
        let answer = app.call(method, &path(&olive), OLIVE, body).await;
        refused(answer, 422, "last_owner");
    }

    // Two owners who act on each other at once. Both have read their role when the first one writes.
    for method in ["PATCH", "DELETE"] {
        execute(
            &app,
            "UPDATE actors SET role = 'owner', deactivated_at = NULL
             WHERE user_id IN (SELECT id FROM users WHERE email <> 'fern@example.com')",
        )
        .await;
        let mut lock = app.pool.begin().await.unwrap();
        sqlx::query("SELECT FROM workspaces FOR UPDATE")
            .execute(&mut *lock)
            .await
            .unwrap();
        let release = async {
            let waiting = "SELECT count(*) FROM pg_stat_activity
                WHERE datname = current_database() AND wait_event_type = 'Lock'";
            while sqlx::query_scalar::<_, i64>(waiting)
                .fetch_one(&app.pool)
                .await
                .unwrap()
                < 2
            {
                tokio::task::yield_now().await;
            }
            lock.commit().await.unwrap();
        };
        let (olive_path, basil_path) = (path(&olive), path(&basil));
        let (a, b, ()) = tokio::join!(
            app.call(method, &basil_path, OLIVE, demote.clone()),
            app.call(method, &olive_path, BASIL, demote.clone()),
            release
        );
        let (won, lost) = if a.0.is_success() { (a, b) } else { (b, a) };
        assert!(won.0.is_success(), "{}", won.1);
        refused(lost, 403, "forbidden");
        let owners: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM actors WHERE role = 'owner' AND deactivated_at IS NULL",
        )
        .fetch_one(&app.pool)
        .await
        .unwrap();
        assert_eq!(owners, 1, "{method}");
    }
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_owner_leaves_when_another_one_stays(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let olive = get(&app, &format!("{home}/members")).await[0]["id"].clone();
    app.member(&home, BASIL, "owner").await;
    let path = format!("{home}/members/{}", olive.as_str().unwrap());
    let demote = Some(json!({"role": "admin"}));
    ok(app.call("PATCH", &path, OLIVE, demote).await, 200);
    refused(
        app.call("DELETE", &path, OLIVE, None).await,
        403,
        "forbidden",
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_member_editing_bots_gets_403(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    app.member(&home, FERN, "member").await;
    app.member(&home, ADMIN, "admin").await;
    let (_, secret) = app.bot(&home).await;
    let bots = format!("{home}/bots");
    let robot = get(&app, &bots).await[0].clone();
    let one = format!("{bots}/{}", id(&robot));
    let tokens = format!("{one}/tokens");
    let token = format!("{tokens}/{}", id(&get(&app, &tokens).await[0]));
    let events = app.events(&home).await;
    let fern = app.session(FERN).await;
    for secret in [&fern, &secret] {
        for (method, path) in [
            ("POST", &bots),
            ("PATCH", &one),
            ("GET", &tokens),
            ("POST", &tokens),
            ("DELETE", &token),
        ] {
            let body = Some(json!({"name": "Mine"}));
            let answer = app.send(method, path, Some(secret), body).await;
            refused(answer, 403, "forbidden");
        }
        let list = ok(app.send("GET", &bots, Some(secret), None).await, 200);
        assert_eq!(list, json!([robot]));
    }
    assert_eq!(app.events(&home).await, events);

    for email in [ADMIN, OLIVE] {
        let new = Some(json!({"name": "Helper"}));
        let bot = ok(app.call("POST", &bots, email, new).await, 201);
        let expected = json!({
            "id": bot["id"], "workspace_id": home.rsplit('/').next(), "name": "Helper",
            "icon": null, "color": null, "webhook_url": null, "ack_timeout_minutes": 5,
            "max_concurrent_runs": 3, "created_at": bot["created_at"],
            "updated_at": bot["updated_at"], "deactivated_at": null,
        });
        assert_eq!(bot, expected);
        let (kind, entity, payload) = last_event(&app, &home).await;
        assert_eq!((kind.as_str(), &entity), ("bot.created", &bot["id"]));
        assert_eq!(payload["name"], json!({"old": null, "new": "Helper"}));

        let one = format!("{bots}/{}", id(&bot));
        let rename = Some(json!({"name": "Scout"}));
        let renamed = ok(app.call("PATCH", &one, email, rename.clone()).await, 200);
        assert_eq!(renamed["name"], "Scout");
        let change = json!({"name": {"old": "Helper", "new": "Scout"}});
        let event = ("bot.updated".to_owned(), bot["id"].clone(), change);
        assert_eq!(last_event(&app, &home).await, event);
        // The same name again changes nothing.
        let events = app.events(&home).await;
        assert_eq!(
            ok(app.call("PATCH", &one, email, rename).await, 200),
            renamed
        );
        assert_eq!(app.events(&home).await, events);
        let listed = get(&app, &bots).await;
        assert_eq!(listed.as_array().unwrap().last(), Some(&renamed));
        for (field, value) in [
            ("name", json!(null)),
            ("name", json!(" ")),
            ("name", json!("x".repeat(256))),
            ("ack_timeout_minutes", json!(0)),
            ("ack_timeout_minutes", json!(61)),
            ("max_concurrent_runs", json!(0)),
            ("max_concurrent_runs", json!(11)),
            ("webhook_url", json!("ftp://example.com")),
            ("webhook_url", json!("https://user:pass@example.com")),
            (
                "webhook_url",
                json!(format!("https://x.test/{}", "x".repeat(2048))),
            ),
        ] {
            let mut body = json!({"name": "Scout"});
            body[field] = value;
            let body = Some(body);
            for (method, path) in [("POST", &bots), ("PATCH", &one)] {
                let answer = app.call(method, path, email, body.clone()).await;
                refused(answer, 422, "invalid");
            }
        }
    }

    // A bot of another workspace is not here.
    let other = app.workspace(OLIVE).await;
    let path = format!("{other}/bots/{}", id(&robot));
    let body = Some(json!({"name": "Mine"}));
    let answer = app.call("PATCH", &path, OLIVE, body).await;
    refused(answer, 404, "not_found");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn bot_tokens(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let other = app.workspace(OLIVE).await;
    app.member(&home, ADMIN, "admin").await;
    let mut bots = Vec::new();
    for workspace in [&home, &home, &other] {
        let new = Some(json!({"name": "Helper"}));
        let path = format!("{workspace}/bots");
        let bot = ok(app.call("POST", &path, OLIVE, new).await, 201);
        bots.push(format!("{path}/{}", id(&bot)));
    }
    let tokens = format!("{}/tokens", bots[0]);
    let events = app.events(&home).await;
    let new = Some(json!({"name": "Server"}));
    let created = ok(app.call("POST", &tokens, ADMIN, new.clone()).await, 201);
    let secret = created["secret"].as_str().unwrap();
    assert!(secret.starts_with("dbt_"));
    assert_eq!(created["kind"], "bot");
    let (_, me) = app.call("GET", "/v1/me", ADMIN, None).await;
    assert_eq!(created["created_by"], me["id"]);
    let mut listed = created.clone();
    listed.as_object_mut().unwrap().remove("secret");
    assert_eq!(get(&app, &tokens).await, json!([listed]));
    assert_eq!(app.events(&home).await, events);

    let read = async |path: &str| app.send("GET", path, Some(secret), None).await;
    ok(read(&home).await, 200);
    ok(read(&format!("{home}/members")).await, 200);
    refused(read(&other).await, 404, "not_found");

    for name in [json!(null), json!(""), json!("x".repeat(256))] {
        let body = Some(json!({"name": name}));
        let answer = app.call("POST", &tokens, OLIVE, body).await;
        refused(answer, 422, "invalid");
    }

    // The token belongs to one bot of one workspace.
    let bot = bots[0].rsplit('/').next().unwrap();
    let foreign = format!("{other}/bots/{bot}");
    for path in [&bots[1], &bots[2], &foreign] {
        let path = format!("{path}/tokens/{}", id(&created));
        let answer = app.call("DELETE", &path, OLIVE, None).await;
        refused(answer, 404, "not_found");
    }
    for bot in [foreign, format!("{home}/bots/{NO_ID}")] {
        for method in ["GET", "POST"] {
            let path = format!("{bot}/tokens");
            let answer = app.call(method, &path, OLIVE, new.clone()).await;
            refused(answer, 404, "not_found");
        }
    }
    ok(read(&home).await, 200);

    let path = format!("{tokens}/{}", id(&created));
    ok(app.call("DELETE", &path, ADMIN, None).await, 204);
    refused(read(&home).await, 401, "unauthorized");
    let answer = app.call("DELETE", &path, ADMIN, None).await;
    refused(answer, 404, "not_found");
    assert_eq!(get(&app, &tokens).await, json!([]));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_removed_member_gets_no_new_task(pool: PgPool) {
    let app = App::new(pool);
    let home = app.workspace(OLIVE).await;
    let basil = app.member(&home, BASIL, "member").await;
    let tasks = format!("{home}/tasks");
    let create = async |body: Value| app.call("POST", &tasks, OLIVE, Some(body)).await;
    let theirs = json!({"title": "Cook", "assignee_id": basil});
    let old = ok(create(theirs.clone()).await, 201);
    let free = ok(create(json!({"title": "Wash"})).await, 201);
    let path = format!("{home}/members/{}", basil.as_str().unwrap());
    ok(app.call("DELETE", &path, OLIVE, None).await, 204);

    refused(create(theirs).await, 422, "invalid_reference");
    let patch = async |task: &Value, body: Value| {
        let path = format!("{tasks}/{}", id(task));
        app.call("PATCH", &path, OLIVE, Some(body)).await
    };
    let answer = patch(&free, json!({"assignee_id": basil})).await;
    refused(answer, 422, "invalid_reference");
    // The tasks they have stay theirs, also when a client sends the assignee again.
    let body = json!({"title": "Bake", "assignee_id": basil});
    let task = ok(patch(&old, body).await, 200);
    assert_eq!(
        (&task["title"], &task["assignee_id"]),
        (&json!("Bake"), &basil)
    );
}
