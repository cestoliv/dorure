//! What Swift and Kotlin need besides the public items of this crate.

use dorure_domain::Status;
use jiff::{
    Timestamp,
    civil::{Date, DateTime, Time},
};
use uuid::Uuid;

use crate::{
    quickadd::{self, Context, QuickAdd, Span},
    sync::{self, Client, DropTarget, Error, TaskRow},
};

type CivilTime = Time;
type CivilDateTime = DateTime;

uniffi::use_remote_type!(dorure_domain::Uuid);
uniffi::use_remote_type!(dorure_domain::Date);
uniffi::use_remote_type!(dorure_domain::Timestamp);

uniffi::custom_type!(
    /// A time on the clock, as HH:MM:SS.
    CivilTime, String, {
        remote,
        lower: |time| time.to_string(),
        try_lift: |text| Ok(text.parse()?),
    }
);

uniffi::custom_type!(
    /// The date and the time on the user's clock, as YYYY-MM-DDTHH:MM. Seconds are optional.
    CivilDateTime, String, {
        remote,
        lower: |now| now.to_string(),
        try_lift: |text| Ok(date_time(&text)?),
    }
);

/// jiff also reads a date without a time, and drops an offset. Both give another time.
fn date_time(text: &str) -> Result<DateTime, Error> {
    text.parse()
        .ok()
        .filter(|_| {
            text.split_once('T')
                .is_some_and(|(_, time)| !time.contains(['+', '-', '[']))
        })
        .ok_or_else(|| {
            Error::refused(
                "invalid",
                "expected a date and a time as YYYY-MM-DDTHH:MM:SS",
            )
        })
}

#[uniffi::export(async_runtime = "tokio")]
impl Client {
    /// Keeps this device up to date until `stop`, or until the token ends, which is
    /// `Unauthorized`. It syncs at once, after each local change and when the server has something
    /// new, and it tries again after any other error.
    ///
    /// A `stop` counts only once `run` has started. One that comes before, while the task of the app
    /// still waits for its turn, does nothing. So an app must not start `run` after sign-out.
    ///
    /// In Swift, only `stop` ends it: to cancel the `Task` has no effect. In Kotlin, the work runs on
    /// the dispatcher of the caller, so call it on `Dispatchers.IO`.
    // It subscribes to `stop` at the first poll, because UniFFI has no hook before that.
    #[uniffi::method(name = "run")]
    async fn run_until_stopped(&self) -> Result<(), Error> {
        self.run().await
    }
}

/// Parses one line. It throws only when `now` is not a date and a time.
#[uniffi::export(name = "parse_quick_add")]
#[expect(
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps,
    reason = "without a `Result`, a wrong `now` would crash the app"
)]
fn parse(input: String, context: Context) -> Result<QuickAdd, Error> {
    Ok(quickadd::parse(&input, &context))
}

/// Moves plain spans to where the same text is after an edit. A span that the edit changed is
/// dropped.
#[uniffi::export]
#[expect(
    clippy::needless_pass_by_value,
    reason = "a binding gives owned values"
)]
fn rebase_plain(plain: Vec<Span>, old: String, new: String) -> Vec<Span> {
    quickadd::rebase_plain(&plain, &old, &new)
}

/// Where a row goes when it is dropped just below `after`, or on top without it. `rows` are those
/// on screen, in order, and can lack the rows that a filter hides. The rows below `id` in the tree
/// go along. Null when it cannot go there.
///
/// It knows only the rows on screen. So below a row that a hidden task joins to `id`, the edit can
/// still be refused with `cycle`.
#[uniffi::export]
#[expect(
    clippy::needless_pass_by_value,
    reason = "a binding gives owned values"
)]
fn drop_target(
    rows: Vec<TaskRow>,
    id: Uuid,
    after: Option<Uuid>,
    depth: i32,
) -> Option<DropTarget> {
    sync::drop_target(&rows, id, after, depth)
}

/// Whether the rules let a task go from one status to another. The same status is always allowed.
#[uniffi::export]
fn can_become(from: Status, to: Status) -> bool {
    from.can_become(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_clock_is_an_error() {
        let ten = jiff::civil::date(2026, 3, 1).at(10, 0, 0, 0);
        // Kotlin leaves out seconds that are zero.
        for text in ["2026-03-01T10:00:00", "2026-03-01T10:00"] {
            assert_eq!(date_time(text), Ok(ten));
        }
        for text in [
            "",
            "2026-03-01",
            "2026-02-30T10:00",
            "2026-03-01T10:00:00Z",
            "2026-03-01T10:00:00+02:00",
        ] {
            assert!(date_time(text).is_err(), "{text}");
        }
    }
}
