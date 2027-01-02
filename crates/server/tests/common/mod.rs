//! Calls the API in process, without a socket.

pub mod smtp;

use std::time::Duration;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{
        Request, StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
};
use dorure_domain::TokenKind;
use dorure_server::{
    AppState, Config, S3, app,
    auth::{Holder, digest, issue},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Clone)]
pub struct App {
    pub pool: PgPool,
    pub router: Router,
    pub mails: smtp::Mails,
}

// Not every test file uses every helper.
#[allow(dead_code)]
impl App {
    pub fn new(pool: PgPool) -> Self {
        let (smtp_url, mails) = smtp::start();
        Self {
            router: Self::router(&pool, &smtp_url),
            pool,
            mails,
        }
    }

    pub fn router(pool: &PgPool, smtp_url: &str) -> Router {
        app(Self::state(pool, smtp_url))
    }

    pub fn state(pool: &PgPool, smtp_url: &str) -> AppState {
        let mut config = Config::new(
            "https://dorure.test/",
            smtp_url,
            "Dorure <dorure@dorure.test>",
            s3().expect("an S3"),
        )
        .expect("a config");
        // The receiver of the webhooks is on this machine.
        config.private_webhooks = true;
        AppState::new(pool.clone(), config)
    }

    /// Waits for the next message to the address and removes it.
    pub async fn mail(&self, to: &str) -> String {
        for _ in 0..500 {
            {
                let mut mails = self.mails.lock().expect("no panic");
                if let Some(i) = mails.iter().position(|(address, _)| address == to) {
                    return mails.remove(i).1;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no mail to {to}")
    }

    /// The secret in the link of the next message to the address.
    pub async fn link(&self, to: &str) -> String {
        secret_of(&self.mail(to).await)
    }

    /// Makes sure that the user and a session of theirs exist, and returns the secret of the
    /// session. It is the same one for each call with the same email.
    pub async fn session(&self, email: &str) -> String {
        let secret = format!("dst_{email}");
        sqlx::query(
            "INSERT INTO users (email, display_name, time_zone) VALUES ($1, $1, 'UTC') ON CONFLICT DO NOTHING",
        )
        .bind(email)
        .execute(&self.pool)
        .await
        .expect("a user");
        sqlx::query(
            "INSERT INTO tokens (kind, secret_hash, last_four, name, user_id, created_by)
             SELECT 'session', $2, right($1, 4), 'Test', id, id FROM users
             WHERE lower(email) = lower($1)
             ON CONFLICT DO NOTHING",
        )
        .bind(email)
        .bind(digest(&secret))
        .execute(&self.pool)
        .await
        .expect("a session");
        secret
    }

    /// Calls the API with a session of the user.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        user_email: impl Into<Option<&str>>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let secret = match user_email.into() {
            Some(email) => Some(self.session(email).await),
            None => None,
        };
        self.send(method, path, secret.as_deref(), body).await
    }

    pub async fn send(
        &self,
        method: &str,
        path: &str,
        secret: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(secret) = secret {
            request = request.header(AUTHORIZATION, format!("Bearer {secret}"));
        }
        let body = match body {
            Some(body) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        self.request(request.body(body).expect("a valid request"))
            .await
    }

    pub async fn request(&self, request: Request<Body>) -> (StatusCode, Value) {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("no error");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("a body");
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&bytes)))
        };
        (status, body)
    }

    /// Creates a workspace and returns its path.
    pub async fn workspace(&self, user_email: &str) -> String {
        let (status, workspace) = self
            .call(
                "POST",
                "/v1/workspaces",
                user_email,
                Some(json!({"name": "Home"})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{workspace}");
        format!(
            "/v1/workspaces/{}",
            workspace["id"].as_str().expect("an id")
        )
    }

    /// Adds a user to a workspace path and returns the actor id.
    pub async fn member(&self, workspace: &str, email: &str, role: &str) -> Value {
        self.session(email).await;
        sqlx::query_scalar(
            "INSERT INTO actors (workspace_id, kind, user_id, role)
             SELECT $1::uuid, 'user', id, $3 FROM users WHERE lower(email) = lower($2)
             RETURNING to_jsonb(id)",
        )
        .bind(workspace.rsplit('/').next())
        .bind(email)
        .bind(role)
        .fetch_one(&self.pool)
        .await
        .expect("a member")
    }

    /// Adds a bot to a workspace path and returns its actor id and the secret of a token.
    pub async fn bot(&self, workspace: &str) -> (Value, String) {
        let (workspace_id, bot_id, created_by): (Uuid, Uuid, Uuid) = sqlx::query_as(
            "WITH actor AS (
                INSERT INTO actors (workspace_id, kind) VALUES ($1::uuid, 'bot')
                RETURNING workspace_id, id
            ), bot AS (
                INSERT INTO bots (workspace_id, actor_id, name)
                SELECT workspace_id, id, 'Robot' FROM actor
                RETURNING workspace_id, actor_id
            )
            SELECT bot.workspace_id, bot.actor_id, owner.user_id
            FROM bot JOIN actors owner ON owner.workspace_id = bot.workspace_id
            WHERE owner.role = 'owner'",
        )
        .bind(workspace.rsplit('/').next())
        .fetch_one(&self.pool)
        .await
        .expect("a bot");
        let holder = Holder::Bot {
            workspace_id,
            bot_id,
            created_by,
        };
        let mut db = self.pool.acquire().await.expect("a connection");
        let token = issue(&mut db, TokenKind::Bot, holder, "Test")
            .await
            .expect("a token");
        (json!(bot_id), token.secret)
    }

    /// The events of a workspace path, in order: seq, kind, entity id and payload.
    pub async fn events(&self, workspace: &str) -> Vec<(i64, String, Value, Value)> {
        sqlx::query_as(
            "SELECT seq, kind, to_jsonb(entity_id), payload FROM events
             WHERE workspace_id = $1::uuid ORDER BY seq",
        )
        .bind(workspace.rsplit('/').next())
        .fetch_all(&self.pool)
        .await
        .expect("events")
    }
}

/// The bucket of the Garage container that `CLAUDE.md` describes.
pub fn s3() -> Result<S3, String> {
    let endpoint = std::env::var("DORURE_S3_ENDPOINT");
    S3::new(
        endpoint.as_deref().unwrap_or("http://127.0.0.1:3900"),
        "garage",
        "dorure",
        &format!("GK{}", "0".repeat(32)),
        &"0".repeat(64),
    )
}

/// The secret in the first link of a text.
#[allow(dead_code)]
pub fn secret_of(text: &str) -> String {
    let (_, rest) = text.split_once('#').expect("a link");
    rest.split_whitespace().next().expect("a secret").to_owned()
}

/// Returns once a request waits for a lock.
#[allow(dead_code)]
pub async fn lock_wait(app: &App) {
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
