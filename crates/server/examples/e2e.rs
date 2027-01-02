//! A server for UI tests only. Never run it for real accounts: it drops its database at each start,
//! and its `/e2e` routes give an account to anyone.
//!
//! It reads `DATABASE_URL`, where it makes the database `dorure_e2e_<port>`, and `DORURE_LISTEN`. It
//! sends no mails and stores no attachments. Olive has an account: `olive@example.com` with the
//! password `correct horse battery`, and an empty project `Garden` in the personal workspace, because
//! the apps cannot make a project yet.
//!
//! - `POST /e2e/invitation` gives the link of an invitation for a new address.
//! - `POST /e2e/down` makes every `/v1` route answer 503, until `POST /e2e/up`. The routes in
//!   `/v1/auth` still work, so that a test can sign in to an app that cannot sync.

use std::{
    env,
    error::Error,
    fmt::Display,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{
        StatusCode,
        header::{AUTHORIZATION, CONTENT_TYPE},
    },
    middleware::{Next, from_fn},
    response::IntoResponse,
    routing::post,
};
use dorure_server::{AppState, Config, MIGRATOR, S3, app, invite_admin};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool, postgres::PgConnectOptions};
use tokio::net::TcpListener;
use tower::ServiceExt;

/// The link of an invitation that verifies its address, as if it came by mail.
async fn invite(pool: &PgPool, url: &str, email: &str) -> Result<String, Box<dyn Error>> {
    let said = invite_admin(pool, url, email)
        .await
        .map_err(|error| error.to_string())?;
    sqlx::query("UPDATE invitations SET mailed = true, is_admin = false WHERE email = $1")
        .bind(email)
        .execute(pool)
        .await?;
    Ok(said.lines().last().unwrap_or_default().to_owned())
}

/// Sends one request to the server without a network, and gives its answer. `token` can be empty.
async fn call(
    server: &Router,
    request: axum::http::request::Builder,
    token: &str,
    body: &Value,
) -> Result<Value, Box<dyn Error>> {
    let request = request
        .header(CONTENT_TYPE, "application/json")
        .header(AUTHORIZATION, format!("Bearer {token}"))
        .body(Body::from(body.to_string()))?;
    let what = request.uri().to_string();
    let response = server.clone().oneshot(request).await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    if !status.is_success() {
        let body = String::from_utf8_lossy(&body);
        return Err(format!("{what} answered {status}: {body}").into());
    }
    Ok(serde_json::from_slice(&body)?)
}

fn failed(error: impl Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

async fn new_database(port: u16) -> Result<PgPool, Box<dyn Error>> {
    let options: PgConnectOptions = env::var("DATABASE_URL")?.parse()?;
    let name = format!("dorure_e2e_{port}");
    let admin = PgPool::connect_with(options.clone()).await?;
    for sql in [
        format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"),
        format!("CREATE DATABASE {name}"),
    ] {
        sqlx::query(AssertSqlSafe(sql)).execute(&admin).await?;
    }
    admin.close().await;
    let pool = PgPool::connect_with(options.database(&name)).await?;
    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let listen = env::var("DORURE_LISTEN").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    // Before the database, so that a second start does not drop the one in use.
    let listener = TcpListener::bind(&listen).await?;
    let address = listener.local_addr()?;
    let url = format!("http://{address}");
    let pool = new_database(address.port()).await?;
    // Nothing listens at the mail server, and no test needs a file.
    let s3 = S3::new("http://127.0.0.1:1", "garage", "dorure", "none", "none")?;
    let config = Config::new(&url, "smtp://127.0.0.1:1", "dorure@example.com", s3)?;
    let server = app(AppState::new(pool.clone(), config));

    let link = invite(&pool, &url, "olive@example.com").await?;
    let (_, token) = link.split_once('#').ok_or("no token in the link")?;
    let olive = json!({
        "token": token,
        "display_name": "Olive",
        "password": "correct horse battery",
    });
    call(&server, Request::post("/v1/auth/sign-up"), "", &olive).await?;
    let sign_in = json!({
        "email": "olive@example.com",
        "password": "correct horse battery",
        "device_name": "e2e",
    });
    let olive = call(&server, Request::post("/v1/auth/sign-in"), "", &sign_in).await?;
    let secret = olive["secret"].as_str().ok_or("no secret")?;
    let workspaces = call(
        &server,
        Request::get("/v1/workspaces"),
        secret,
        &Value::Null,
    )
    .await?;
    let personal = workspaces[0]["id"].as_str().ok_or("no workspace")?;
    let projects = Request::post(format!("/v1/workspaces/{personal}/projects"));
    let garden = json!({"name": "Garden", "color": "pine", "icon": "plant"});
    call(&server, projects, secret, &garden).await?;

    let down = Arc::new(AtomicBool::new(false));
    let set_down = |value| {
        let down = down.clone();
        post(async move || {
            down.store(value, Ordering::Relaxed);
            StatusCode::NO_CONTENT
        })
    };
    let routes = Router::new()
        .route("/e2e/down", set_down(true))
        .route("/e2e/up", set_down(false))
        .route(
            "/e2e/invitation",
            post({
                let url = url.clone();
                async move || {
                    let name = getrandom::u64().map_err(failed)?;
                    let email = format!("{name:x}@example.com");
                    let link = invite(&pool, &url, &email).await.map_err(failed)?;
                    Ok::<_, (StatusCode, String)>(Json(json!({"link": link})))
                }
            }),
        );
    let server = server
        .layer(from_fn(move |request: Request, next: Next| {
            let path = request.uri().path();
            let down = down.load(Ordering::Relaxed)
                && path.starts_with("/v1/")
                && !path.starts_with("/v1/auth/");
            async move {
                if down {
                    StatusCode::SERVICE_UNAVAILABLE.into_response()
                } else {
                    next.run(request).await
                }
            }
        }))
        .merge(routes);
    println!("ready at {url}");
    axum::serve(listener, server).await?;
    Ok(())
}
