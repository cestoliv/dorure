//! Who is calling, and as which member of the workspace in the path.

use std::fmt::Write as _;

use axum::{
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, request::Parts},
};
use dorure_domain::{CreatedToken, Role, TokenKind};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgExecutor, types::Json};
use uuid::Uuid;

use crate::{AppState, error::Error, extract::Path};

/// The condition on `tokens` that a token still works. Sessions and CLI tokens end after 90 days
/// without use.
macro_rules! live {
    () => {
        "(kind IN ('personal', 'bot') OR coalesce(last_used_at, created_at)
            > statement_timestamp() - interval '90 days')"
    };
}
/// The fields of `Token`.
macro_rules! columns {
    () => {
        "id, kind, name, last_four, created_by, created_at, last_used_at"
    };
}
pub(crate) use {columns, live};

/// The prefix, then 32 random bytes in hex.
pub fn secret(prefix: &str) -> String {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).expect("the system gives random bytes");
    bytes.iter().fold(prefix.to_owned(), |mut secret, byte| {
        write!(secret, "{byte:02x}").expect("a String takes any text");
        secret
    })
}

/// What the database stores in place of a secret.
pub fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret).into()
}

/// Who a new token acts as.
#[derive(Clone, Copy)]
pub enum Holder {
    User(Uuid),
    Bot {
        workspace_id: Uuid,
        bot_id: Uuid,
        created_by: Uuid,
    },
}

/// Makes a token. The answer holds the only copy of its secret.
///
/// For a user it locks the user row until the end of the transaction, so it runs before or after a
/// password reset, which deletes the tokens. A caller that relies on something that the reset
/// changes has to check it after this call, in the same transaction.
pub async fn issue(
    db: &mut PgConnection,
    kind: TokenKind,
    holder: Holder,
    name: &str,
) -> Result<CreatedToken, Error> {
    let (user_id, workspace_id, bot_id, created_by) = match holder {
        Holder::User(id) => {
            sqlx::query("SELECT FROM users WHERE id = $1 FOR SHARE")
                .bind(id)
                .fetch_one(&mut *db)
                .await?;
            (Some(id), None, None, id)
        }
        Holder::Bot {
            workspace_id,
            bot_id,
            created_by,
        } => (None, Some(workspace_id), Some(bot_id), created_by),
    };
    let secret = secret(match kind {
        TokenKind::Session => "dst_",
        TokenKind::Cli => "dct_",
        TokenKind::Personal => "dpt_",
        TokenKind::Bot => "dbt_",
    });
    let Json(token) = sqlx::query_scalar(concat!(
        "WITH r AS (
            INSERT INTO tokens
                (kind, secret_hash, last_four, name, user_id, workspace_id, bot_id, created_by)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING ",
        columns!(),
        ") SELECT to_jsonb(r) FROM r"
    ))
    .bind(kind.as_str())
    .bind(digest(&secret))
    .bind(&secret[secret.len() - 4..])
    .bind(name)
    .bind(user_id)
    .bind(workspace_id)
    .bind(bot_id)
    .bind(created_by)
    .fetch_one(db)
    .await?;
    Ok(CreatedToken { token, secret })
}

/// Whoever holds the token of the request.
pub enum Caller {
    User(User, TokenKind),
    Bot { actor_id: Uuid },
}

impl Caller {
    /// The user id or the bot id.
    fn ids(&self) -> (Option<Uuid>, Option<Uuid>) {
        match self {
            Self::User(user, _) => (Some(user.id), None),
            Self::Bot { actor_id } => (None, Some(*actor_id)),
        }
    }
}

#[derive(Deserialize)]
struct Bearer {
    id: Uuid,
    kind: TokenKind,
    user_id: Option<Uuid>,
    bot_id: Option<Uuid>,
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Error> {
        let secret = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, secret)| secret.trim())
            .ok_or_else(Error::unauthorized)?;
        // The update has the live condition of its own, so it never revives an ended token.
        let bearer: Option<Json<Bearer>> = sqlx::query_scalar(concat!(
            "WITH used AS (
                UPDATE tokens SET last_used_at = statement_timestamp()
                WHERE secret_hash = $1 AND ",
            live!(),
            " AND (last_used_at IS NULL
                    OR last_used_at < statement_timestamp() - interval '1 minute')
            )
            SELECT to_jsonb(r) FROM (
                SELECT id, kind, user_id, bot_id FROM tokens
                WHERE secret_hash = $1 AND ",
            live!(),
            ") r"
        ))
        .bind(digest(secret))
        .fetch_optional(&state.pool)
        .await?;
        match bearer {
            Some(Json(Bearer {
                id: token_id,
                kind,
                user_id: Some(id),
                ..
            })) => Ok(Self::User(User { id, token_id }, kind)),
            Some(Json(Bearer {
                bot_id: Some(actor_id),
                ..
            })) => Ok(Self::Bot { actor_id }),
            _ => Err(Error::unauthorized()),
        }
    }
}

/// A person, with any token of theirs.
pub struct User {
    pub id: Uuid,
    pub token_id: Uuid,
}

impl User {
    /// Checks that the token still works. A password reset can have revoked it while the request
    /// waited for a lock on the user row, or while a socket was open.
    pub async fn check(&self, db: &mut PgConnection) -> Result<(), Error> {
        sqlx::query(concat!("SELECT FROM tokens WHERE id = $1 AND ", live!()))
            .bind(self.token_id)
            .fetch_optional(db)
            .await?
            .ok_or_else(Error::unauthorized)?;
        Ok(())
    }
}

impl FromRequestParts<AppState> for User {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Error> {
        match Caller::from_request_parts(parts, state).await? {
            Caller::User(user, _) => Ok(user),
            Caller::Bot { .. } => Err(Error::forbidden()),
        }
    }
}

/// A person who signed in. Only a session can create personal tokens and approve devices.
pub struct Session(pub User);

impl FromRequestParts<AppState> for Session {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Error> {
        match Caller::from_request_parts(parts, state).await? {
            Caller::User(user, TokenKind::Session) => Ok(Self(user)),
            _ => Err(Error::forbidden()),
        }
    }
}

/// A bot, in its workspace. For the routes that have no workspace in their path.
pub struct Robot(pub Scope);

impl FromRequestParts<AppState> for Robot {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Error> {
        let caller = Caller::from_request_parts(parts, state).await?;
        if let Caller::User(..) = caller {
            return Err(Error::forbidden());
        }
        let scope = scopes(&state.pool, &caller).await?.pop();
        scope.map(Self).ok_or_else(Error::not_found)
    }
}

/// Proof that the caller is a member of the live workspace in the path. Routes learn a workspace
/// id only from here. It is not an extractor, so each route has to name its level: `Anyone`,
/// `Person`, `Admin` or `Owner`.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Scope {
    pub workspace_id: Uuid,
    pub actor_id: Uuid,
    pub role: Role,
    /// `None` for a bot.
    pub user_id: Option<Uuid>,
}

#[derive(Deserialize)]
struct WorkspacePath {
    workspace_id: Uuid,
}

async fn scope(parts: &mut Parts, state: &AppState) -> Result<Scope, Error> {
    let (user_id, bot_id) = Caller::from_request_parts(parts, state).await?.ids();
    let Path(WorkspacePath { workspace_id }) = Path::from_request_parts(parts, state).await?;
    find_scope(&state.pool, workspace_id, user_id, bot_id).await
}

/// Selects the `Scope` of the user `$1` or the bot `$2` in each live workspace. More conditions can
/// follow.
macro_rules! select_scopes {
    () => {
        "SELECT to_jsonb(r) FROM (
            SELECT a.workspace_id, a.user_id, a.id AS actor_id, a.role
            FROM actors a JOIN workspaces w ON w.id = a.workspace_id
            WHERE (a.user_id = $1 OR a.id = $2)
                AND a.deactivated_at IS NULL AND w.deleted_at IS NULL
        ) r WHERE true"
    };
}

/// Every live workspace of the caller. A bot has one.
pub(crate) async fn scopes(db: impl PgExecutor<'_>, caller: &Caller) -> Result<Vec<Scope>, Error> {
    let (user_id, bot_id) = caller.ids();
    let scopes: Vec<Json<Scope>> = sqlx::query_scalar(select_scopes!())
        .bind(user_id)
        .bind(bot_id)
        .fetch_all(db)
        .await?;
    Ok(scopes.into_iter().map(|Json(scope)| scope).collect())
}

/// Not found when the workspace is deleted or the caller is not in it.
pub(crate) async fn find_scope(
    db: impl PgExecutor<'_>,
    workspace_id: Uuid,
    user_id: Option<Uuid>,
    bot_id: Option<Uuid>,
) -> Result<Scope, Error> {
    let Json(scope) = sqlx::query_scalar(concat!(select_scopes!(), " AND r.workspace_id = $3"))
        .bind(user_id)
        .bind(bot_id)
        .bind(workspace_id)
        .fetch_one(db)
        .await?;
    Ok(scope)
}

macro_rules! levels {
    ($($(#[$doc:meta])* $level:ident: $allows:expr;)*) => {$(
        $(#[$doc])*
        pub struct $level(pub Scope);

        impl FromRequestParts<AppState> for $level {
            type Rejection = Error;

            async fn from_request_parts(
                parts: &mut Parts,
                state: &AppState,
            ) -> Result<Self, Error> {
                let allows: fn(&Scope) -> bool = $allows;
                let scope = scope(parts, state).await?;
                if allows(&scope) {
                    Ok(Self(scope))
                } else {
                    Err(Error::forbidden())
                }
            }
        }
    )*};
}
levels! {
    /// Members and bots.
    Anyone: |_| true;
    /// Members, but no bot.
    Person: |scope| scope.user_id.is_some();
    /// Admins and owners. The database refuses a bot with these roles.
    Admin: |scope| matches!(scope.role, Role::Admin | Role::Owner);
    /// Owners.
    Owner: |scope| scope.role == Role::Owner;
}
