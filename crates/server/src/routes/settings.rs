//! What a person chose for themselves, in every workspace.

use axum::extract::State;
use dorure_domain::{Settings, SettingsPatch};
use jiff::tz::TimeZone;
use sqlx::types::Json as Row;

use crate::{AppState, auth::User, error::Error, extract::Json};

/// A time zone of the database. It is known, unless an update of the list dropped it.
pub(super) fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

/// The name as in the list, because any case finds it.
pub(super) fn known_zone(name: &str) -> Result<String, Error> {
    let zone = TimeZone::get(name).ok();
    let name = zone.and_then(|zone| zone.iana_name().map(str::to_owned));
    name.ok_or_else(|| {
        Error::unprocessable(
            "invalid_time_zone",
            "a time zone is an IANA name, such as Europe/Paris",
        )
    })
}

#[utoipa::path(get, path = "/v1/me/settings", responses(
    (status = 200, body = Settings),
    (status = "4XX", body = Error),
))]
pub async fn get_settings(
    State(state): State<AppState>,
    user: User,
) -> Result<Json<Row<Settings>>, Error> {
    let settings = sqlx::query_scalar(
        "SELECT jsonb_build_object('time_zone', time_zone) FROM users WHERE id = $1",
    )
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(settings))
}

/// The time zone decides when a start date comes, when an all-day date reminds, and the day and the
/// time on the clock of the next occurrence. It counts for the tasks whose assignee is the caller.
#[utoipa::path(patch, path = "/v1/me/settings", request_body = SettingsPatch, responses(
    (status = 200, body = Settings),
    (status = "4XX", body = Error),
))]
pub async fn update_settings(
    State(state): State<AppState>,
    user: User,
    Json(patch): Json<SettingsPatch>,
) -> Result<Json<Row<Settings>>, Error> {
    let time_zone = patch.time_zone.as_deref().map(known_zone).transpose()?;
    let settings = sqlx::query_scalar(
        "UPDATE users SET time_zone = coalesce($2, time_zone) WHERE id = $1
         RETURNING jsonb_build_object('time_zone', time_zone)",
    )
    .bind(user.id)
    .bind(time_zone)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(settings))
}
