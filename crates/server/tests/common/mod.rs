//! Calls the API in process, without a socket.

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header::CONTENT_TYPE},
};
use dorure_server::{AppState, app};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

#[derive(Clone)]
pub struct App {
    pub pool: PgPool,
    pub router: Router,
}

impl App {
    pub fn new(pool: PgPool) -> Self {
        let router = app(AppState {
            pool: pool.clone(),
            dev_auth: true,
        });
        Self { pool, router }
    }

    pub async fn call(
        &self,
        method: &str,
        path: &str,
        user_email: impl Into<Option<&str>>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        if let Some(email) = user_email.into() {
            request = request.header("X-Dorure-User", email);
        }
        let body = match body {
            Some(body) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Body::from(body.to_string())
            }
            None => Body::empty(),
        };
        let request = request.body(body).expect("a valid request");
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
