//! HTTP API, database migrations and webhook delivery.

use std::env;

use dorure_server::{AppState, MIGRATOR, app};
use sqlx::PgPool;
use tokio::{net::TcpListener, signal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().init();

    let database_url =
        env::var("DATABASE_URL").map_err(|error| format!("DATABASE_URL: {error}"))?;
    let listen = env::var("DORURE_LISTEN").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    let dev_auth = env::var("DORURE_DEV_AUTH").is_ok_and(|value| value == "1");
    if dev_auth {
        tracing::warn!("DORURE_DEV_AUTH is on: anyone can act as any user");
    }

    let pool = PgPool::connect(&database_url).await?;
    MIGRATOR.run(&pool).await?;

    let listener = TcpListener::bind(&listen).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(listener, app(AppState { pool, dev_auth }))
        .with_graceful_shutdown(async {
            if let Err(error) = signal::ctrl_c().await {
                tracing::error!("cannot listen for ctrl-c: {error}");
            }
        })
        .await?;
    Ok(())
}
