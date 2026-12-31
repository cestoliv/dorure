//! The one error shape of the API.

use std::fmt;

use axum::{
    Json,
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        ws::rejection::WebSocketUpgradeRejection,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use dorure_domain::{Rejection, RuleError};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Serialize, ToSchema)]
pub struct Error {
    #[serde(skip)]
    status: StatusCode,
    /// The database refuses the statement itself, so a retry gives the same error.
    #[serde(skip)]
    permanent: bool,
    /// Stable, for programs.
    code: &'static str,
    /// For people. It can change.
    message: String,
}

impl Error {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            permanent: false,
            code,
            message: message.into(),
        }
    }

    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// The answer to an operation that can never apply, or `None` when a retry can work.
    pub fn rejection(&self) -> Option<Rejection> {
        (self.status.is_client_error() || self.permanent).then(|| Rejection {
            code: self.code.to_owned(),
            message: self.message.clone(),
        })
    }

    pub fn unprocessable(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
    }

    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "not found")
    }

    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "sign in to continue",
        )
    }

    pub fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "you are not allowed to do this",
        )
    }

    /// For a link that is unknown, used or expired, without saying which.
    pub fn invalid_link() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "invalid_link",
            "this link does not work, or no longer does",
        )
    }

    pub fn too_many_attempts() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_attempts",
            "too many attempts, try again later",
        )
    }

    fn rejected(status: StatusCode, message: String) -> Self {
        let code = match status {
            StatusCode::UNPROCESSABLE_ENTITY => "invalid",
            _ => "bad_request",
        };
        Self::new(status, code, message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.status, Json(self)).into_response()
    }
}

impl From<RuleError> for Error {
    fn from(error: RuleError) -> Self {
        Self::unprocessable(error.code(), error.to_string())
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::not_found();
        }
        let mut permanent = false;
        if let sqlx::Error::Database(refusal) = &error {
            let message = refusal.constraint().unwrap_or(refusal.message());
            match refusal.code().as_deref() {
                Some("23505") => return Self::new(StatusCode::CONFLICT, "conflict", message),
                Some("23503") => return Self::unprocessable("invalid_reference", message),
                Some("23514" | "23502") => return Self::unprocessable("invalid", message),
                Some(code) if code.starts_with("22") => {
                    return Self::unprocessable("invalid", message);
                }
                // Lost connections, conflicts between transactions, limits, locks, shutdowns and
                // faults of the system go away.
                Some(code) => {
                    permanent = !["08", "25", "40", "53", "55", "57", "58", "XX"]
                        .iter()
                        .any(|class| code.starts_with(class));
                }
                None => {}
            }
        }
        tracing::error!("database error: {error}");
        Self {
            permanent,
            ..Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error",
            )
        }
    }
}

impl From<JsonRejection> for Error {
    fn from(rejection: JsonRejection) -> Self {
        Self::rejected(rejection.status(), rejection.body_text())
    }
}

impl From<PathRejection> for Error {
    fn from(rejection: PathRejection) -> Self {
        Self::rejected(rejection.status(), rejection.body_text())
    }
}

impl From<WebSocketUpgradeRejection> for Error {
    fn from(rejection: WebSocketUpgradeRejection) -> Self {
        Self::rejected(rejection.status(), rejection.body_text())
    }
}

impl From<QueryRejection> for Error {
    fn from(rejection: QueryRejection) -> Self {
        Self::rejected(rejection.status(), rejection.body_text())
    }
}
