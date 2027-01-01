//! HTTP API, database migrations and webhook delivery.

use std::{sync::Arc, time::Duration};

use lettre::{AsyncSmtpTransport, Tokio1Executor, message::Mailbox};
use tokio::sync::broadcast;

pub mod auth;
pub mod db;
pub mod error;
pub mod extract;
mod mail;
mod password;
mod routes;
mod s3;
mod webhook;
pub mod worker;

pub use routes::{app, invite_admin};
pub use s3::S3;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

#[derive(Clone)]
pub struct AppState {
    pub pool: sqlx::PgPool,
    pub config: Arc<Config>,
    attempts: Arc<password::Attempts>,
    webhooks: reqwest::Client,
    /// Tells the sockets that a workspace changed. A receiver that is late misses nothing, because
    /// it looks at the database.
    // ponytail: only this process hears it. Use LISTEN and NOTIFY for a second one.
    commits: broadcast::Sender<()>,
}

impl AppState {
    pub fn new(pool: sqlx::PgPool, config: Config) -> Self {
        Self {
            pool,
            webhooks: webhook::client(config.private_webhooks),
            config: Arc::new(config),
            attempts: Arc::default(),
            commits: broadcast::Sender::new(1),
        }
    }
}

/// It has no `Debug`, because the transport holds a password and `S3` a secret.
pub struct Config {
    pub public_url: String,
    pub smtp: AsyncSmtpTransport<Tokio1Executor>,
    pub mail_from: Mailbox,
    pub s3: S3,
    /// Lets webhooks go to loopback and private addresses. Any owner of a workspace can set a
    /// webhook and read its answers, so it opens the network of the server to them.
    pub private_webhooks: bool,
}

impl Config {
    /// An error names the variable. It does not show the SMTP URL or the cause, which can quote it,
    /// because the URL holds a password.
    pub fn new(public_url: &str, smtp_url: &str, mail_from: &str, s3: S3) -> Result<Self, String> {
        if !public_url.starts_with("https://") && !public_url.starts_with("http://") {
            return Err("DORURE_PUBLIC_URL: expected an http or https URL".to_owned());
        }
        let smtp = AsyncSmtpTransport::<Tokio1Executor>::from_url(smtp_url)
            .map_err(|_| "DORURE_SMTP_URL: expected an smtp or smtps URL")?
            // The request that invites someone waits for the mail.
            .timeout(Some(Duration::from_secs(10)))
            .build();
        let mail_from = mail_from
            .parse()
            .map_err(|error| format!("DORURE_MAIL_FROM: {error}"))?;
        Ok(Self {
            public_url: public_url.to_owned(),
            smtp,
            mail_from,
            s3,
            private_webhooks: false,
        })
    }
}
