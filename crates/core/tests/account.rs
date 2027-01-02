//! Sign-in, sign-up and sign-out against a real server, over TCP.

// clippy.toml allows `unwrap` only inside `#[test]` functions, not in their helpers.
#![allow(clippy::unwrap_used)]

#[path = "../../server/tests/common/mod.rs"]
mod common;

use axum::{
    Router,
    http::{StatusCode, header::LOCATION},
    response::IntoResponse,
};
use common::App;
use dorure_core::{
    account::{InvitationLink, Session, forgot_password, join, parse_invitation, sign_in, sign_up},
    sync::{Client, Error},
};
use dorure_server::invite_admin;
use serde_json::json;
use sqlx::PgPool;
use tokio::net::TcpListener;
use uuid::Uuid;

const OLIVE: &str = "olive@example.com";
const BASIL: &str = "basil@example.com";
const PASSWORD: &str = "correct horse battery";
const ZONE: &str = "Asia/Tokyo";

struct Server {
    app: App,
    url: String,
}

async fn listen(router: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    format!("http://{address}")
}

impl Server {
    async fn new(pool: PgPool) -> Self {
        let app = App::new(pool);
        // Behind a path, like behind a reverse proxy.
        let router = Router::new().nest("/dorure", app.router.clone());
        let url = listen(router).await + "/dorure";
        Self { app, url }
    }

    /// The link that Basil gets by mail for a new workspace of Olive, and the id of the workspace.
    async fn invite(&self) -> (InvitationLink, Uuid) {
        let workspace = self.app.workspace(OLIVE).await;
        let path = format!("{workspace}/invitations");
        let body = json!({"email": BASIL});
        let (status, answer) = self.app.call("POST", &path, OLIVE, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
        let mail = self.app.mail(BASIL).await;
        let link = mail.lines().find(|line| line.starts_with("https://"));
        let invitation = parse_invitation(link.unwrap().into()).ok().unwrap();
        assert_eq!(invitation.server_url, "https://dorure.test");
        let invitation = InvitationLink {
            server_url: self.url.clone(),
            token: invitation.token,
        };
        (invitation, workspace[15..].parse().unwrap())
    }

    /// Makes the account of Basil, and returns the link that it used up.
    async fn basil(&self) -> InvitationLink {
        let (invitation, _) = self.invite().await;
        let user = sign_up(
            invitation.clone(),
            "Basil".into(),
            PASSWORD.into(),
            ZONE.into(),
        )
        .await;
        assert_eq!(user.unwrap().email, BASIL);
        invitation
    }

    async fn sign_in(&self, password: &str) -> Result<Session, Error> {
        sign_in_at(&self.url, password).await
    }

    /// The zone of Basil on the server.
    async fn zone(&self) -> String {
        sqlx::query_scalar("SELECT time_zone FROM users WHERE email = $1")
            .bind(BASIL)
            .fetch_one(&self.app.pool)
            .await
            .unwrap()
    }

    async fn set_zone(&self, name: &str) {
        sqlx::query("UPDATE users SET time_zone = $2 WHERE email = $1")
            .bind(BASIL)
            .bind(name)
            .execute(&self.app.pool)
            .await
            .unwrap();
    }

    async fn tokens(&self, email: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM tokens t JOIN users u ON u.id = t.user_id WHERE u.email = $1",
        )
        .bind(email)
        .fetch_one(&self.app.pool)
        .await
        .unwrap()
    }
}

async fn sign_in_at(url: &str, password: &str) -> Result<Session, Error> {
    sign_in(url.into(), BASIL.into(), password.into(), "Phone".into()).await
}

/// The code of a refusal.
fn refused<T>(result: Result<T, Error>) -> String {
    match result.err() {
        Some(Error::Refused { code, .. }) => code,
        other => panic!("{other:?}"),
    }
}

/// The workspaces that the session syncs, and the client.
async fn synced(session: Session) -> (Vec<Uuid>, std::sync::Arc<Client>, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("dorure.db").display().to_string();
    let client = Client::open(path, session.server_url, session.token).unwrap();
    client.sync().await.unwrap();
    let workspaces = client.workspaces().unwrap().into_iter();
    (workspaces.map(|found| found.id).collect(), client, folder)
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn signs_in_and_opens_a_client(pool: PgPool) {
    let server = Server::new(pool).await;
    server.basil().await;
    let url = format!(" {}/ ", server.url);
    let session = sign_in_at(&url, PASSWORD).await.ok().unwrap();
    assert_eq!(session.server_url, server.url);
    assert_eq!(session.user.email, BASIL);
    let (_, client, _folder) = synced(session).await;
    client.sign_out().await.unwrap();
    assert_eq!(client.sync().await, Err(Error::Unauthorized));
    assert_eq!(server.tokens(BASIL).await, 0);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_device_sends_each_new_time_zone_once(pool: PgPool) {
    let server = Server::new(pool).await;
    server.basil().await;
    assert_eq!(server.zone().await, ZONE);
    let session = server.sign_in(PASSWORD).await.ok().unwrap();
    let (_, client, folder) = synced(session.clone()).await;
    // Without one, the client sends nothing.
    assert_eq!(server.zone().await, ZONE);
    client.set_time_zone("Europe/Paris".into());
    client.sync().await.unwrap();
    assert_eq!(server.zone().await, "Europe/Paris");
    // Another device moved since. This one did not, also after a restart.
    server.set_zone("America/New_York").await;
    client.sync().await.unwrap();
    drop(client);
    let path = folder.path().join("dorure.db").display().to_string();
    let client = Client::open(path, session.server_url, session.token).unwrap();
    client.set_time_zone("Europe/Paris".into());
    client.sync().await.unwrap();
    assert_eq!(server.zone().await, "America/New_York");
    // A zone that the server does not know does not stop the sync.
    client.set_time_zone("GMT+02:30".into());
    assert_eq!(client.sync().await, Ok(()));
    assert_eq!(server.zone().await, "America/New_York");
    client.set_time_zone("Europe/Paris".into());
    client.sync().await.unwrap();
    assert_eq!(server.zone().await, "Europe/Paris");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_wrong_password_is_refused(pool: PgPool) {
    let server = Server::new(pool).await;
    server.basil().await;
    let answer = server.sign_in("wrong horse battery").await;
    assert_eq!(refused(answer), "invalid_credentials");
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_invitation_makes_an_account(pool: PgPool) {
    let server = Server::new(pool).await;
    let (invitation, workspace) = server.invite().await;
    let user = sign_up(invitation, "Basil".into(), PASSWORD.into(), ZONE.into()).await;
    let user = user.unwrap();
    assert_eq!((&*user.email, &*user.display_name), (BASIL, "Basil"));
    let session = server.sign_in(PASSWORD).await.ok().unwrap();
    assert_eq!(session.user, user);
    let (workspaces, ..) = synced(session).await;
    assert!(workspaces.contains(&workspace));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn an_unverified_address_is_refused(pool: PgPool) {
    let server = Server::new(pool).await;
    let said = invite_admin(&server.app.pool, &server.url, BASIL).await;
    let said = said.unwrap();
    let invitation = parse_invitation(said.lines().last().unwrap().into());
    let invitation = invitation.ok().unwrap();
    assert_eq!(invitation.server_url, server.url);
    let user = sign_up(invitation, "Basil".into(), PASSWORD.into(), ZONE.into()).await;
    assert!(!user.unwrap().email_verified);
    assert_eq!(
        refused(server.sign_in(PASSWORD).await),
        "email_not_verified"
    );
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn joins_a_workspace(pool: PgPool) {
    let server = Server::new(pool).await;
    server.basil().await;
    let (invitation, workspace) = server.invite().await;
    let session = join(invitation, BASIL.into(), PASSWORD.into(), "Phone".into()).await;
    let (workspaces, ..) = synced(session.ok().unwrap()).await;
    assert!(workspaces.contains(&workspace));
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_failed_join_leaves_no_session(pool: PgPool) {
    let server = Server::new(pool).await;
    let used = server.basil().await;
    let session = join(used, BASIL.into(), PASSWORD.into(), "Phone".into()).await;
    assert_eq!(refused(session), "invalid_link");
    assert_eq!(server.tokens(BASIL).await, 0);
}

#[sqlx::test(migrator = "dorure_server::MIGRATOR")]
async fn a_forgotten_password_gets_a_mail(pool: PgPool) {
    let server = Server::new(pool).await;
    server.basil().await;
    for email in ["nobody@example.com", BASIL] {
        let url = format!(" {}/ ", server.url);
        assert_eq!(forgot_password(url, email.into()).await, Ok(()), "{email}");
    }
    let mail = server.app.mail(BASIL).await;
    assert!(mail.contains("/reset-password#"), "{mail}");
}

#[tokio::test]
async fn a_server_that_does_not_answer_is_offline() {
    let error = sign_in_at("http://127.0.0.1:1", PASSWORD).await.err();
    assert!(matches!(error, Some(Error::Offline { .. })), "{error:?}");
    assert!(!format!("{error:?}").contains(PASSWORD));
}

#[tokio::test]
async fn an_answer_of_something_else_is_a_server_error() {
    for answer in [
        (StatusCode::OK, "<h1>Hotel</h1>").into_response(),
        (StatusCode::UNAUTHORIZED, "<h1>Hotel</h1>").into_response(),
        (StatusCode::FOUND, [(LOCATION, "/login")]).into_response(),
        (StatusCode::BAD_GATEWAY, r#"{"code": "a", "message": "b"}"#).into_response(),
    ] {
        let (parts, body) = answer.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let url = listen(Router::new().fallback(async move || (parts, body))).await;
        let error = sign_in_at(&url, PASSWORD).await.err();
        assert!(matches!(error, Some(Error::Server { .. })), "{error:?}");
    }
}
