//! The reminders of a task, and which of them are due.

use dorure_domain::{Reminder, Task};
use jiff::{Timestamp, civil::Date};
use serde::Deserialize;
use serde_json::json;
use sqlx::{PgConnection, types::Json as Row};
use uuid::Uuid;

use super::settings::zone;
use crate::{auth::Scope, db::Write, error::Error};

/// A reminder whose moment has come, for a date that it has not handled.
#[derive(Deserialize)]
pub(crate) struct Due {
    pub workspace_id: Uuid,
    task_id: Uuid,
    #[serde(flatten)]
    of: Moment,
}

#[derive(Deserialize)]
struct Moment {
    reminder: Reminder,
    date: Date,
    time: Option<Timestamp>,
    /// The one of the assignee.
    time_zone: String,
}

impl Moment {
    fn at(&self) -> Option<Timestamp> {
        self.reminder
            .at(Some(self.date), self.time, &zone(&self.time_zone))
    }
}

/// Replaces the reminders of a task. Those that stay keep what they have handled.
pub(super) async fn set(
    write: &mut Write,
    scope: &Scope,
    task: Uuid,
    reminders: &[Reminder],
) -> Result<(), Error> {
    sqlx::query(
        "WITH sent AS (
            SELECT relative_to, minutes_before
            FROM jsonb_to_recordset($3) AS sent (relative_to text, minutes_before integer)
         ), gone AS (
            DELETE FROM task_reminders WHERE workspace_id = $1 AND task_id = $2
                AND (relative_to, minutes_before) NOT IN (SELECT * FROM sent)
         )
         INSERT INTO task_reminders (workspace_id, task_id, relative_to, minutes_before)
         SELECT $1, $2, relative_to, minutes_before FROM sent ON CONFLICT DO NOTHING",
    )
    .bind(scope.workspace_id)
    .bind(task)
    .bind(Row(reminders))
    .execute(write.conn())
    .await?;
    Ok(())
}

/// The due reminders of open tasks: of one task, of one workspace, or of all the live ones.
// ponytail: it reads every reminder whose day is near or past and that is not handled. Store the
// moment in a column with an index when there are many thousands.
pub(crate) async fn due(
    db: &mut PgConnection,
    workspace_id: Option<Uuid>,
    task_id: Option<Uuid>,
    now: Timestamp,
) -> Result<Vec<Due>, Error> {
    // An all-day date counts from 9:00 in its time zone, which is never before 19:00 UTC of the day
    // before. The exact moment needs the time zone, so the filter below finds it.
    let near: Vec<Row<Due>> = sqlx::query_scalar(
        "SELECT to_jsonb(r) FROM (
            SELECT t.workspace_id, t.id AS task_id, d.date, d.time, u.time_zone,
                jsonb_build_object('relative_to', m.relative_to, 'minutes_before', m.minutes_before)
                    AS reminder
            FROM task_reminders m
            JOIN tasks t ON t.workspace_id = m.workspace_id AND t.id = m.task_id
            CROSS JOIN LATERAL (SELECT
                CASE m.relative_to WHEN 'due' THEN t.due_date ELSE t.start_date END AS date,
                CASE m.relative_to WHEN 'due' THEN t.due_time ELSE t.start_time END AS time
            ) d
            JOIN workspaces w ON w.id = t.workspace_id AND w.deleted_at IS NULL
            JOIN actors a ON a.workspace_id = t.workspace_id AND a.id = t.assignee_id
            JOIN users u ON u.id = a.user_id
            WHERE ($1::uuid IS NULL OR t.workspace_id = $1) AND ($2::uuid IS NULL OR t.id = $2)
                AND t.deleted_at IS NULL AND t.status NOT IN ('done', 'cancelled')
                AND d.date IS NOT NULL
                AND (d.date, d.time) IS DISTINCT FROM (m.handled_date, m.handled_time)
                AND coalesce(d.time, (d.date - 1)::timestamp AT TIME ZONE 'UTC')
                    - make_interval(mins => m.minutes_before) <= $3::timestamptz
            ORDER BY t.id, m.relative_to, m.minutes_before DESC
        ) r",
    )
    .bind(workspace_id)
    .bind(task_id)
    .bind(now.to_string())
    .fetch_all(db)
    .await?;
    let near = near.into_iter().map(|Row(due)| due);
    Ok(near
        .filter(|due| due.of.at().is_some_and(|at| at <= now))
        .collect())
}

/// Keeps a reminder from firing again for the date that the task has now.
async fn handle(write: &mut Write, due: &Due) -> Result<(), Error> {
    sqlx::query(
        "UPDATE task_reminders SET handled_date = $5::date, handled_time = $6::timestamptz
         WHERE workspace_id = $1 AND task_id = $2 AND relative_to = $3 AND minutes_before = $4",
    )
    .bind(due.workspace_id)
    .bind(due.task_id)
    .bind(due.of.reminder.relative_to.as_str())
    .bind(due.of.reminder.minutes_before)
    .bind(due.of.date.to_string())
    .bind(due.of.time.map(|time| time.to_string()))
    .execute(write.conn())
    .await?;
    Ok(())
}

/// Silences what is past already when someone writes the dates or the reminders of a task.
pub(super) async fn skip_past(write: &mut Write, task: &Task) -> Result<(), Error> {
    let now = write.now;
    let past = due(write.conn(), Some(task.workspace_id), Some(task.id), now).await?;
    for due in past {
        handle(write, &due).await?;
    }
    Ok(())
}

/// Logs a `task.reminded` event, once for each date of the task.
pub(crate) async fn fire(write: &mut Write, due: &Due) -> Result<(), Error> {
    handle(write, due).await?;
    let Reminder {
        relative_to,
        minutes_before,
    } = due.of.reminder;
    let reminder = json!({
        "relative_to": relative_to, "minutes_before": minutes_before, "at": due.of.at(),
    });
    let after = json!({"reminder": reminder});
    write
        .event("task", due.task_id, "reminded", None::<&Task>, Some(&after))
        .await
}
