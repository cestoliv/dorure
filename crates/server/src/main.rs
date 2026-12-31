//! HTTP API, database migrations and webhook delivery.

use std::env;

use dorure_server::{AppState, Config, MIGRATOR, app, invite_admin};
use sqlx::PgPool;
use tokio::{net::TcpListener, signal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().init();

    let args: Vec<String> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => serve().await,
        ["invite", email] => {
            let public_url = var("DORURE_PUBLIC_URL")?;
            let said = invite_admin(&database().await?, &public_url, email).await;
            println!("{}", said.map_err(|error| error.to_string())?);
            Ok(())
        }
        _ => Err("usage: dorure-server [invite <email>]".into()),
    }
}

fn var(name: &str) -> Result<String, String> {
    env::var(name).map_err(|error| match error {
        env::VarError::NotPresent => format!("{name} is not set"),
        // The value can hold a password.
        env::VarError::NotUnicode(_) => format!("{name} is not valid text"),
    })
}

async fn database() -> Result<PgPool, Box<dyn std::error::Error>> {
    let pool = PgPool::connect(&var("DATABASE_URL")?).await?;
    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::new(
        &var("DORURE_PUBLIC_URL")?,
        &var("DORURE_SMTP_URL")?,
        &var("DORURE_MAIL_FROM")?,
    )?;
    let listen = env::var("DORURE_LISTEN").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    let state = AppState::new(database().await?, config);

    let listener = TcpListener::bind(&listen).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(listener, app(state))
        .with_graceful_shutdown(async {
            if let Err(error) = signal::ctrl_c().await {
                tracing::error!("cannot listen for ctrl-c: {error}");
            }
        })
        .await?;
    Ok(())
}
