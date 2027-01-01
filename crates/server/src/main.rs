//! HTTP API, database migrations and webhook delivery.

use std::env;

use dorure_server::{AppState, Config, MIGRATOR, S3, app, invite_admin, worker};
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
    match env::var(name) {
        // Docker Compose gives an empty value for a variable that is not set.
        Ok(value) if value.is_empty() => Err(format!("{name} is not set")),
        Ok(value) => Ok(value),
        Err(env::VarError::NotPresent) => Err(format!("{name} is not set")),
        // The value can hold a password.
        Err(env::VarError::NotUnicode(_)) => Err(format!("{name} is not valid text")),
    }
}

async fn database() -> Result<PgPool, Box<dyn std::error::Error>> {
    let pool = PgPool::connect(&var("DATABASE_URL")?).await?;
    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let region = var("DORURE_S3_REGION").unwrap_or_else(|_| "garage".to_owned());
    let s3 = S3::new(
        &var("DORURE_S3_ENDPOINT")?,
        &region,
        &var("DORURE_S3_BUCKET")?,
        &var("DORURE_S3_ACCESS_KEY_ID")?,
        &var("DORURE_S3_SECRET_ACCESS_KEY")?,
    )?;
    let mut config = Config::new(
        &var("DORURE_PUBLIC_URL")?,
        &var("DORURE_SMTP_URL")?,
        &var("DORURE_MAIL_FROM")?,
        s3,
    )?;
    config.private_webhooks = match var("DORURE_WEBHOOK_PRIVATE").as_deref() {
        Ok("true") => true,
        Ok("false") | Err(_) => false,
        Ok(_) => return Err("DORURE_WEBHOOK_PRIVATE: expected true or false".into()),
    };
    let listen = var("DORURE_LISTEN").unwrap_or_else(|_| "127.0.0.1:3000".to_owned());
    let state = AppState::new(database().await?, config);

    let listener = TcpListener::bind(&listen).await?;
    tracing::info!("listening on {}", listener.local_addr()?);
    tokio::spawn(worker::run(state.clone()));
    axum::serve(listener, app(state))
        .with_graceful_shutdown(async {
            if let Err(error) = signal::ctrl_c().await {
                tracing::error!("cannot listen for ctrl-c: {error}");
            }
        })
        .await?;
    Ok(())
}
