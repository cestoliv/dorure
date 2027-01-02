use axum::{extract::State, http::StatusCode};
use dorure_domain::{
    ForgotPassword, LinkToken, ResetPassword, Role, SignIn, SignUp, SignedIn, TokenKind, User,
    Workspace, WorkspaceKind,
};
use sqlx::{PgConnection, types::Json as Row};
use tokio::sync::Semaphore;
use uuid::Uuid;

use super::{
    invitations::{consume, join},
    settings::known_zone,
    workspaces,
};
use crate::{
    AppState,
    auth::{self, Holder, digest, issue, secret},
    error::Error,
    extract::Json,
    mail, password,
};

/// The fields of `User`.
macro_rules! columns {
    () => {
        "id, email, display_name, is_admin, email_verified_at IS NOT NULL AS email_verified"
    };
}
pub(super) use columns;

/// What a link in a mail to an account does.
#[derive(Clone, Copy)]
enum Purpose {
    Verify,
    Reset,
}

impl Purpose {
    fn kind(self) -> &'static str {
        match self {
            Self::Verify => "verify",
            Self::Reset => "reset",
        }
    }
}

/// Mails a link to the address of an account, at most once a minute for each purpose.
async fn send_link(
    state: &AppState,
    purpose: Purpose,
    user_id: Uuid,
    email: &str,
) -> Result<(), Error> {
    let (hours, page, subject, text, life) = match purpose {
        Purpose::Verify => (
            24,
            "verify-email",
            "Verify your email address",
            "To verify your email address for Dorure, open this link:",
            "24 hours",
        ),
        Purpose::Reset => (
            1,
            "reset-password",
            "Reset your password",
            "To choose a new password for Dorure, open this link:",
            "1 hour. If you did not ask for it, ignore this mail",
        ),
    };
    let mut tx = state.pool.begin().await?;
    // Two requests at once must not both find no recent link.
    sqlx::query("SELECT FROM users WHERE id = $1 FOR NO KEY UPDATE")
        .bind(user_id)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM email_links
         WHERE user_id = $1 AND kind = $2 AND expires_at <= statement_timestamp()",
    )
    .bind(user_id)
    .bind(purpose.kind())
    .execute(&mut *tx)
    .await?;
    let secret = secret("");
    let made = sqlx::query(
        "INSERT INTO email_links (secret_hash, kind, user_id, expires_at)
         SELECT $1, $2, $3, statement_timestamp() + make_interval(hours => $4)
         WHERE NOT EXISTS (
            SELECT FROM email_links WHERE user_id = $3 AND kind = $2
                AND created_at > statement_timestamp() - interval '1 minute'
         )",
    )
    .bind(digest(&secret))
    .bind(purpose.kind())
    .bind(user_id)
    .bind(hours)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    if made == 0 {
        return Ok(());
    }
    let link = mail::link(&state.config.public_url, page, &secret);
    let body = format!("{text}\n\n{link}\n\nIt works once, for {life}.\n");
    mail::send(state, email, subject, body).await
}

/// Bounds the memory and the connections that a flood of requests can take.
static BACKGROUND: Semaphore = Semaphore::const_new(64);

/// Runs work that the caller does not wait for, and cannot do anything about when it fails. When
/// too much of it runs, it is dropped, and the person can ask again.
fn in_background(work: impl Future<Output = Result<(), Error>> + Send + 'static) {
    let Ok(permit) = BACKGROUND.try_acquire() else {
        tracing::warn!("too much background work, a mail is dropped");
        return;
    };
    tokio::spawn(async move {
        let _permit = permit;
        if let Err(error) = work.await {
            tracing::error!("a link was not sent: {error}");
        }
    });
}

fn send_verification(state: AppState, user_id: Uuid, email: String) {
    in_background(async move { send_link(&state, Purpose::Verify, user_id, &email).await });
}

/// Uses a link up and verifies the address, which every link in a mail proves. It returns the id of
/// the user and the lower-cased email. The user row comes first, as in every transaction that
/// locks both: `issue` relies on that lock, and no two of them deadlock.
async fn use_link(
    db: &mut PgConnection,
    purpose: Purpose,
    token: &str,
) -> Result<(Uuid, String), Error> {
    let user = sqlx::query_as(
        "UPDATE users SET email_verified_at = coalesce(email_verified_at, statement_timestamp())
         WHERE id = (
            SELECT user_id FROM email_links
            WHERE secret_hash = $1 AND kind = $2 AND expires_at > statement_timestamp()
         )
         RETURNING id, lower(email)",
    )
    .bind(digest(token))
    .bind(purpose.kind())
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(Error::invalid_link)?;
    // Another request can have used the link while this one waited for the user row.
    sqlx::query("DELETE FROM email_links WHERE secret_hash = $1 RETURNING user_id")
        .bind(digest(token))
        .fetch_optional(db)
        .await?
        .ok_or_else(Error::invalid_link)?;
    Ok(user)
}

/// Refuses an unknown secret before the password is hashed, so that garbage takes no hash slot. The
/// transaction checks again.
async fn check_live(state: &AppState, sql: &'static str, token: &str) -> Result<(), Error> {
    let live: bool = sqlx::query_scalar(sql)
        .bind(digest(token))
        .fetch_one(&state.pool)
        .await?;
    if live {
        Ok(())
    } else {
        Err(Error::invalid_link())
    }
}

/// Create an account from an invitation, for the address that it was made for.
#[utoipa::path(post, path = "/v1/auth/sign-up", request_body = SignUp, responses(
    (status = 201, body = User),
    (status = "4XX", body = Error),
))]
pub async fn sign_up(
    State(state): State<AppState>,
    Json(new): Json<SignUp>,
) -> Result<(StatusCode, Json<User>), Error> {
    check_live(
        &state,
        "SELECT EXISTS (
            SELECT FROM invitations
            WHERE secret_hash = $1 AND expires_at > statement_timestamp()
        )",
        &new.token,
    )
    .await?;
    let time_zone = known_zone(&new.time_zone)?;
    // Before the transaction, which would hold its locks for as long as the hash takes.
    let password_hash = password::hash(new.password).await?;
    let mut tx = state.pool.begin().await?;
    let invited = consume(&mut tx, &new.token, None).await?;
    let Row(user): Row<User> = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO users (email, display_name, password_hash, is_admin, time_zone, email_verified_at)
            VALUES ($1, $2, $3, $4, $5, CASE WHEN $6 THEN statement_timestamp() END) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(invited.email)
    .bind(new.display_name)
    .bind(password_hash)
    .bind(invited.is_admin)
    .bind(time_zone)
    .bind(invited.mailed)
    .fetch_one(&mut *tx)
    .await
    .map_err(
        |error| match error.as_database_error().and_then(|e| e.constraint()) {
            // The page shows this message.
            Some("users_email_key") => Error::new(
                StatusCode::CONFLICT,
                "account_exists",
                "this address has an account, sign in and join",
            ),
            _ => error.into(),
        },
    )?;
    let (write, _) =
        workspaces::create(&state, tx, user.id, "Personal", WorkspaceKind::Personal).await?;
    let mut tx = write.into_tx();
    if let Some((workspace_id, role)) = invited.workspace_id.zip(invited.role) {
        tx = join(&state, tx, workspace_id, user.id, role).await?;
    }
    tx.commit().await?;
    let _ = state.commits.send(());
    if !user.email_verified {
        send_verification(state, user.id, user.email.clone());
    }
    Ok((StatusCode::CREATED, Json(user)))
}

/// Start a session. No other answer shows its secret.
#[utoipa::path(post, path = "/v1/auth/sign-in", request_body = SignIn, responses(
    (status = 201, body = SignedIn),
    (status = "4XX", body = Error),
))]
pub async fn sign_in(
    State(state): State<AppState>,
    Json(new): Json<SignIn>,
) -> Result<(StatusCode, Json<SignedIn>), Error> {
    let wrong = || {
        Error::new(
            StatusCode::UNAUTHORIZED,
            "invalid_credentials",
            "the email or the password is wrong",
        )
    };
    // The lower-cased email comes from the request also when there is an account, so that the limit
    // does not tell which emails have one.
    let (email, user, stored): (String, Option<Row<User>>, Option<String>) =
        sqlx::query_as(concat!(
            "SELECT typed.email, to_jsonb(r) - 'password_hash', r.password_hash
             FROM (SELECT lower($1) AS email) typed LEFT JOIN (SELECT ",
            columns!(),
            ", password_hash FROM users) r ON lower(r.email) = typed.email"
        ))
        .bind(new.email.trim())
        .fetch_one(&state.pool)
        .await?;
    let slot = password::slot().await?;
    state.attempts.check(&email)?;
    let matches = password::verify(slot, new.password, stored.clone()).await;
    let Some(Row(user)) = user.filter(|_| matches) else {
        return Err(wrong());
    };
    state.attempts.clear(&email);
    if !user.email_verified {
        send_verification(state, user.id, user.email);
        return Err(Error::new(
            StatusCode::FORBIDDEN,
            "email_not_verified",
            "open the link in the mail that we sent you",
        ));
    }
    let mut tx = state.pool.begin().await?;
    let created = issue(
        &mut tx,
        TokenKind::Session,
        Holder::User(user.id),
        &new.device_name,
    )
    .await?;
    // A reset can have changed the password while this request hashed or waited for the user row.
    sqlx::query("SELECT FROM users WHERE id = $1 AND password_hash = $2")
        .bind(user.id)
        .bind(stored)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(wrong)?;
    tx.commit().await?;
    let secret = created.secret;
    Ok((StatusCode::CREATED, Json(SignedIn { secret, user })))
}

/// Revoke the token of the request.
#[utoipa::path(post, path = "/v1/auth/sign-out", responses(
    (status = 204),
    (status = "4XX", body = Error),
))]
pub async fn sign_out(
    State(state): State<AppState>,
    user: auth::User,
) -> Result<StatusCode, Error> {
    sqlx::query("DELETE FROM tokens WHERE id = $1")
        .bind(user.token_id)
        .execute(&state.pool)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Use the link of a verification mail.
#[utoipa::path(post, path = "/v1/auth/verify-email", request_body = LinkToken, responses(
    (status = 204),
    (status = "4XX", body = Error),
))]
pub async fn verify_email(
    State(state): State<AppState>,
    Json(link): Json<LinkToken>,
) -> Result<StatusCode, Error> {
    let mut tx = state.pool.begin().await?;
    use_link(&mut tx, Purpose::Verify, &link.token).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Mail a link to choose a new password. The answer is the same for an unknown address.
#[utoipa::path(post, path = "/v1/auth/forgot-password", request_body = ForgotPassword, responses(
    (status = 204),
    (status = "4XX", body = Error),
))]
pub async fn forgot_password(
    State(state): State<AppState>,
    Json(forgot): Json<ForgotPassword>,
) -> StatusCode {
    // The lookup is in the background too, so that the time of the answer tells nothing.
    in_background(async move {
        let user: Option<(Uuid, String)> =
            sqlx::query_as("SELECT id, email FROM users WHERE lower(email) = lower($1)")
                .bind(forgot.email.trim())
                .fetch_optional(&state.pool)
                .await?;
        match user {
            Some((id, email)) => send_link(&state, Purpose::Reset, id, &email).await,
            None => Ok(()),
        }
    });
    StatusCode::NO_CONTENT
}

/// Choose a new password. It revokes every token, device and pending invitation of the user, because
/// an intruder can have made them.
#[utoipa::path(post, path = "/v1/auth/reset-password", request_body = ResetPassword, responses(
    (status = 204),
    (status = "4XX", body = Error),
))]
pub async fn reset_password(
    State(state): State<AppState>,
    Json(new): Json<ResetPassword>,
) -> Result<StatusCode, Error> {
    check_live(
        &state,
        "SELECT EXISTS (
            SELECT FROM email_links
            WHERE secret_hash = $1 AND kind = 'reset' AND expires_at > statement_timestamp()
        )",
        &new.token,
    )
    .await?;
    let password_hash = password::hash(new.password).await?;
    let mut tx = state.pool.begin().await?;
    let (user_id, email) = use_link(&mut tx, Purpose::Reset, &new.token).await?;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(user_id)
        .bind(password_hash)
        .execute(&mut *tx)
        .await?;
    for sql in [
        "DELETE FROM device_grants WHERE user_id = $1",
        "DELETE FROM email_links WHERE user_id = $1 AND kind = 'reset'",
        "DELETE FROM invitations WHERE created_by = $1",
        "DELETE FROM tokens WHERE user_id = $1",
    ] {
        sqlx::query(sql).bind(user_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    state.attempts.clear(&email);
    Ok(StatusCode::NO_CONTENT)
}

/// Join a workspace with an account that exists. The invitation has to be for its address.
#[utoipa::path(post, path = "/v1/auth/accept-invitation", request_body = LinkToken, responses(
    (status = 200, body = Workspace),
    (status = "4XX", body = Error),
))]
pub async fn accept_invitation(
    State(state): State<AppState>,
    user: auth::User,
    Json(link): Json<LinkToken>,
) -> Result<Json<Workspace>, Error> {
    let mut tx = state.pool.begin().await?;
    let invited = consume(&mut tx, &link.token, Some(user.id)).await?;
    let (workspace_id, role): (Uuid, Role) = invited
        .workspace_id
        .zip(invited.role)
        .ok_or_else(Error::invalid_link)?;
    let mut tx = join(&state, tx, workspace_id, user.id, role).await?;
    let workspace = workspaces::find(&mut *tx, workspace_id).await?;
    tx.commit().await?;
    let _ = state.commits.send(());
    Ok(Json(workspace))
}
