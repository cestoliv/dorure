//! The pages behind the links in mails and behind the device flow. They call the JSON API.

use axum::{
    Router,
    http::header::{
        CONTENT_SECURITY_POLICY, CONTENT_TYPE, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
    },
    response::IntoResponse,
    routing::get,
};

use crate::AppState;

const POLICY: &str = "default-src 'none'; script-src 'self'; connect-src 'self'; \
    style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn serve(content_type: &'static str, body: &'static str) -> impl IntoResponse {
    let headers = [
        (CONTENT_TYPE, content_type),
        (CONTENT_SECURITY_POLICY, POLICY),
        (REFERRER_POLICY, "no-referrer"),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, body)
}

/// One file serves every page. Its script shows the section that has the name of the path.
async fn page() -> impl IntoResponse {
    serve("text/html; charset=utf-8", include_str!("page.html"))
}

async fn script() -> impl IntoResponse {
    serve("text/javascript; charset=utf-8", include_str!("page.js"))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/device", get(page))
        .route("/invitation", get(page))
        .route("/verify-email", get(page))
        .route("/reset-password", get(page))
        .route("/page.js", get(script))
}
