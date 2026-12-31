//! HTTP API, database migrations and webhook delivery.

pub mod auth;
pub mod db;
pub mod error;
pub mod extract;
mod routes;

pub use routes::app;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!();

#[derive(Clone)]
pub struct AppState {
    pub pool: sqlx::PgPool,
    /// Trust the `X-Dorure-User` header. For development only.
    pub dev_auth: bool,
}
