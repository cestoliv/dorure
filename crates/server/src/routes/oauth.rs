//! The device flow of RFC 8628, which signs the CLI in.
//!
//! The first two routes speak the language of OAuth: forms, and the errors of RFC 6749. The answer
//! of the person is a normal route of the API.

use std::fmt::Display;

use axum::{
    extract::{FromRequest, State, rejection::FormRejection},
    http::{StatusCode, header::CACHE_CONTROL},
    response::{IntoResponse, Response},
};
use dorure_domain::{DeviceAnswer, TokenKind};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{Holder, Session, digest, issue, secret},
    error::Error,
    extract::Json,
    mail,
};

const CLIENT_ID: &str = "dorure-cli";
const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:device_code";
const LIFE_SECS: i32 = 600;
const INTERVAL_SECS: i32 = 5;

/// An error in the shape of RFC 6749.
#[derive(Serialize, ToSchema)]
pub struct Refusal {
    #[serde(skip)]
    status: StatusCode,
    /// Stable, for programs.
    error: &'static str,
    /// For people. The RFC allows no quote and no backslash in it.
    error_description: &'static str,
}

impl Refusal {
    fn new(error: &'static str, error_description: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            error,
            error_description,
        }
    }

    fn invalid_request() -> Self {
        Self::new(
            "invalid_request",
            "send a form with each required parameter once",
        )
    }

    fn invalid_grant() -> Self {
        Self::new("invalid_grant", "this device code is unknown or used")
    }

    fn server_error(cause: impl Display) -> Self {
        tracing::error!("the device flow failed: {cause}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            ..Self::new("server_error", "internal error")
        }
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (self.status, Fresh(self)).into_response()
    }
}

impl From<FormRejection> for Refusal {
    fn from(_: FormRejection) -> Self {
        Self::invalid_request()
    }
}

impl From<sqlx::Error> for Refusal {
    fn from(error: sqlx::Error) -> Self {
        Self::server_error(error)
    }
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::server_error(error)
    }
}

/// A JSON answer that no cache keeps.
pub struct Fresh<T>(T);

impl<T: Serialize> IntoResponse for Fresh<T> {
    fn into_response(self) -> Response {
        ([(CACHE_CONTROL, "no-store")], axum::Json(self.0)).into_response()
    }
}

#[derive(FromRequest)]
#[from_request(via(axum::Form), rejection(Refusal))]
pub struct Form<T>(T);

// A parameter without a value counts as a missing one, so an empty default stands for both.
#[derive(Deserialize, ToSchema)]
pub struct DeviceAuthorizationRequest {
    /// `dorure-cli`
    #[serde(default)]
    #[schema(required = true)]
    client_id: String,
}

#[derive(Deserialize, ToSchema)]
pub struct TokenRequest {
    /// `urn:ietf:params:oauth:grant-type:device_code`
    #[serde(default)]
    #[schema(required = true)]
    grant_type: String,
    #[serde(default)]
    #[schema(required = true)]
    device_code: String,
    /// `dorure-cli`
    #[serde(default)]
    #[schema(required = true)]
    client_id: String,
}

#[derive(Serialize, ToSchema)]
pub struct DeviceAuthorization {
    device_code: String,
    user_code: String,
    verification_uri: String,
    verification_uri_complete: String,
    expires_in: i32,
    interval: i32,
}

#[derive(Serialize, ToSchema)]
pub struct AccessToken {
    access_token: String,
    token_type: &'static str,
}

fn check_client(client_id: &str) -> Result<(), Refusal> {
    match client_id {
        CLIENT_ID => Ok(()),
        "" => Err(Refusal::invalid_request()),
        _ => Err(Refusal {
            status: StatusCode::UNAUTHORIZED,
            ..Refusal::new("invalid_client", "this client is unknown")
        }),
    }
}

/// Eight letters. Without vowels they spell no word, and none looks like a digit.
fn user_code() -> String {
    const LETTERS: &[u8; 20] = b"BCDFGHJKLMNPQRSTVWXZ";
    let mut code = String::new();
    while code.len() < 8 {
        let mut byte = [0];
        getrandom::fill(&mut byte).expect("the system gives random bytes");
        // 240 is a multiple of 20. The bytes above it would make some letters more likely.
        if byte[0] < 240 {
            code.push(char::from(LETTERS[usize::from(byte[0] % 20)]));
        }
    }
    code
}

/// Ask for a device code, and for a user code that a person approves on the page of the server.
#[utoipa::path(post, path = "/v1/oauth/device_authorization",
    request_body(
        content = DeviceAuthorizationRequest,
        content_type = "application/x-www-form-urlencoded",
    ),
    responses(
        (status = 200, body = DeviceAuthorization),
        (status = "4XX", body = Refusal),
    ),
)]
pub async fn authorize_device(
    State(state): State<AppState>,
    Form(request): Form<DeviceAuthorizationRequest>,
) -> Result<Fresh<DeviceAuthorization>, Refusal> {
    check_client(&request.client_id)?;
    // A client that stopped polling left its grant. Skipping the locked ones avoids a deadlock with
    // another request that deletes several.
    sqlx::query(
        "DELETE FROM device_grants WHERE device_hash IN (
            SELECT device_hash FROM device_grants
            WHERE expires_at < statement_timestamp() - interval '1 day'
            FOR UPDATE SKIP LOCKED
         )",
    )
    .execute(&state.pool)
    .await?;
    let device_code = secret("");
    let code = loop {
        let code = user_code();
        let made = sqlx::query(
            "INSERT INTO device_grants (device_hash, user_code, interval_secs, expires_at)
             VALUES ($1, $2, $3, statement_timestamp() + make_interval(secs => $4))
             ON CONFLICT (user_code) DO NOTHING",
        )
        .bind(digest(&device_code))
        .bind(&code)
        .bind(INTERVAL_SECS)
        .bind(LIFE_SECS)
        .execute(&state.pool)
        .await?
        .rows_affected();
        if made == 1 {
            break code;
        }
    };
    let user_code = format!("{}-{}", &code[..4], &code[4..]);
    let verification_uri = mail::page(&state.config.public_url, "device");
    Ok(Fresh(DeviceAuthorization {
        device_code,
        verification_uri_complete: format!("{verification_uri}?user_code={user_code}"),
        user_code,
        verification_uri,
        expires_in: LIFE_SECS,
        interval: INTERVAL_SECS,
    }))
}

/// Trade an approved device code for a CLI token. The client polls until there is an answer.
#[utoipa::path(post, path = "/v1/oauth/token",
    request_body(
        content = TokenRequest,
        content_type = "application/x-www-form-urlencoded",
    ),
    responses(
        (status = 200, body = AccessToken),
        (status = "4XX", body = Refusal),
    ),
)]
pub async fn issue_token(
    State(state): State<AppState>,
    Form(request): Form<TokenRequest>,
) -> Result<Fresh<AccessToken>, Refusal> {
    check_client(&request.client_id)?;
    match request.grant_type.as_str() {
        GRANT_TYPE => {}
        "" => return Err(Refusal::invalid_request()),
        _ => {
            return Err(Refusal::new(
                "unsupported_grant_type",
                "this server supports only the device code grant",
            ));
        }
    }
    if request.device_code.is_empty() {
        return Err(Refusal::invalid_request());
    }
    let device_hash = digest(&request.device_code);
    check_answered(&state.pool, device_hash).await?;

    let mut tx = state.pool.begin().await?;
    // This takes no lock on the grant. A reset locks the user first and then the grant, so holding
    // the grant while `issue` waits for the user could deadlock.
    let user_id: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM device_grants WHERE device_hash = $1 AND user_id IS NOT NULL",
    )
    .bind(device_hash)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Refusal::invalid_grant)?;
    let created = issue(&mut tx, TokenKind::Cli, Holder::User(user_id), "Dorure CLI").await?;
    // A reset or another poll can have deleted the grant in the meantime.
    sqlx::query(
        "DELETE FROM device_grants
         WHERE device_hash = $1 AND user_id = $2 AND expires_at > statement_timestamp()
         RETURNING user_id",
    )
    .bind(device_hash)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(Refusal::invalid_grant)?;
    tx.commit().await?;
    Ok(Fresh(AccessToken {
        access_token: created.secret,
        token_type: "Bearer",
    }))
}

/// Refuses a grant that is pending, denied or expired. Each statement commits on its own, because
/// its change has to stay although the answer is an error.
async fn check_answered(pool: &PgPool, device_hash: [u8; 32]) -> Result<(), Refusal> {
    let slowed: Option<bool> = sqlx::query_scalar(
        "UPDATE device_grants SET
            interval_secs = interval_secs + CASE
                WHEN last_polled_at
                    > statement_timestamp() - make_interval(secs => interval_secs - 1)
                THEN 5 ELSE 0 END,
            last_polled_at = statement_timestamp()
         WHERE device_hash = $1 AND user_id IS NULL AND NOT denied
            AND expires_at > statement_timestamp()
         RETURNING new.interval_secs > old.interval_secs",
    )
    .bind(device_hash)
    .fetch_optional(pool)
    .await?;
    match slowed {
        Some(true) => {
            return Err(Refusal::new(
                "slow_down",
                "wait 5 seconds longer between two polls",
            ));
        }
        Some(false) => {
            return Err(Refusal::new(
                "authorization_pending",
                "nobody has approved the device yet",
            ));
        }
        None => {}
    }
    let denied: Option<bool> = sqlx::query_scalar(
        "DELETE FROM device_grants
         WHERE device_hash = $1 AND (denied OR expires_at <= statement_timestamp())
         RETURNING denied",
    )
    .bind(device_hash)
    .fetch_optional(pool)
    .await?;
    match denied {
        Some(true) => Err(Refusal::new("access_denied", "the device was denied")),
        Some(false) => Err(Refusal::new("expired_token", "the device code expired")),
        None => Ok(()),
    }
}

/// Approve or deny a device. Only a session can.
#[utoipa::path(post, path = "/v1/oauth/device/approve", request_body = DeviceAnswer, responses(
    (status = 204),
    (status = "4XX", body = Error),
))]
pub async fn answer_device(
    State(state): State<AppState>,
    Session(user): Session,
    Json(answer): Json<DeviceAnswer>,
) -> Result<StatusCode, Error> {
    let unknown = || {
        Error::new(
            StatusCode::NOT_FOUND,
            "not_found",
            "this code is wrong, expired or already used",
        )
    };
    let mut user_code = answer.user_code;
    user_code.retain(|c| !c.is_whitespace() && c != '-');
    // A link can fill the code in, so other text is refused. It could hide the code from the person.
    if user_code.len() != 8 || !user_code.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return Err(unknown());
    }
    user_code.make_ascii_uppercase();
    let mut tx = state.pool.begin().await?;
    // The lock makes this run before a reset, which then deletes the grant, or after it, which has
    // then deleted the session.
    sqlx::query("SELECT FROM users WHERE id = $1 FOR SHARE")
        .bind(user.id)
        .fetch_one(&mut *tx)
        .await?;
    user.check(&mut tx).await?;
    sqlx::query(
        "UPDATE device_grants SET user_id = CASE WHEN $2 THEN $3 END, denied = NOT $2
         WHERE user_code = $1 AND user_id IS NULL AND NOT denied
            AND expires_at > statement_timestamp()
         RETURNING user_code",
    )
    .bind(user_code)
    .bind(answer.approve)
    .bind(user.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(unknown)?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
