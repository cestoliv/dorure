//! How devices send what they did offline, and fetch what changed.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use axum::{
    body::Bytes,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket, rejection::WebSocketUpgradeRejection},
    },
    http::StatusCode,
    response::Response,
};
use dorure_domain::{
    Command, Deleted, EntityKind, Hlc, HlcTime, Notice, Operation, Pulled, Push, PushResult,
    Pushed, Rejection, WorkspaceChanges,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{PgConnection, types::Json as Row};
use utoipa::IntoParams;
use uuid::Uuid;

use super::{bots, comments, labels, links, members, projects, runs, tasks, workspaces};
use crate::{
    AppState,
    auth::{Scope, User},
    db::{Write, server_time},
    error::Error,
    extract::{Json, Query},
};

/// `Push`, with operations that are read one by one. One that is broken, or from a newer device,
/// must not block the others.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    client_id: Uuid,
    operations: Vec<Value>,
}

/// Apply operations of a device, in order. Each one is settled on its own, and the answer says how.
/// Send the batch again when the request fails: nothing applies twice.
#[utoipa::path(post, path = "/v1/sync/push", request_body = Push, responses(
    (status = 200, body = Pushed),
    (status = "4XX", body = Error),
))]
pub async fn push(
    State(state): State<AppState>,
    user: User,
    Json(batch): Json<Batch>,
) -> Result<Json<Pushed>, Error> {
    let operations = batch
        .operations
        .into_iter()
        .map(|operation| {
            let id = Uuid::deserialize(&operation["id"]).map_err(|_| {
                Error::unprocessable("invalid", "an operation has no id that is a uuid")
            })?;
            let operation = serde_json::from_value::<Operation>(operation)
                .map_err(|error| Error::unprocessable("invalid", error.to_string()));
            Ok((id, operation))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let mut results = Vec::with_capacity(operations.len());
    for (id, operation) in operations {
        let rejection = match operation {
            Ok(operation) => settle(&state, user.id, batch.client_id, operation).await?,
            Err(error) => error.rejection(),
        };
        results.push(PushResult { id, rejection });
    }
    Ok(Json(Pushed { results }))
}

/// Applies an operation in a transaction of its own, unless it is settled already. Returns why it
/// was refused, or an error when it can work later.
async fn settle(
    state: &AppState,
    user_id: Uuid,
    client_id: Uuid,
    operation: Operation,
) -> Result<Option<Rejection>, Error> {
    let (mut write, scope) = match Write::for_user(state, user_id, operation.workspace_id).await {
        Err(error) if error.status() == StatusCode::NOT_FOUND => return Ok(error.rejection()),
        locked => locked?,
    };
    let settled: Option<(Option<Row<Rejection>>,)> = sqlx::query_as(
        "SELECT rejection FROM operations
         WHERE workspace_id = $1 AND actor_id = $2 AND operation_id = $3",
    )
    .bind(scope.workspace_id)
    .bind(scope.actor_id)
    .bind(operation.id)
    .fetch_optional(write.conn())
    .await?;
    if let Some((rejection,)) = settled {
        return Ok(rejection.map(|Row(rejection)| rejection));
    }

    write.clock = Some(Hlc {
        time: operation.time.0,
        node: client_id,
    });
    sqlx::raw_sql("SAVEPOINT operation")
        .execute(write.conn())
        .await?;
    let edit = edit(&operation.command);
    let rejection = match run(&mut write, &scope, operation.command).await {
        Ok(()) => None,
        Err(error) => {
            let Some(rejection) = error.rejection() else {
                return Err(error);
            };
            // A fault of the server is not on record, so that a fixed server can still apply it.
            if !error.status().is_client_error() {
                return Ok(Some(rejection));
            }
            roll_back(&mut write).await?;
            match edit {
                Some(edit) if error.status() == StatusCode::NOT_FOUND => {
                    Some(keep(&mut write, &scope, edit).await?.unwrap_or(rejection))
                }
                _ => Some(rejection),
            }
        }
    };
    sqlx::query(
        "INSERT INTO operations (workspace_id, actor_id, operation_id, rejection)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(scope.workspace_id)
    .bind(scope.actor_id)
    .bind(operation.id)
    .bind(rejection.as_ref().map(Row))
    .execute(write.conn())
    .await?;
    write.commit().await?;
    Ok(rejection)
}

/// Undoes the operation, and keeps the transaction and its lock.
async fn roll_back(write: &mut Write) -> Result<(), Error> {
    sqlx::raw_sql("ROLLBACK TO SAVEPOINT operation")
        .execute(write.conn())
        .await?;
    Ok(())
}

async fn run(write: &mut Write, scope: &Scope, command: Command) -> Result<(), Error> {
    match command {
        Command::CreateProject { id, fields } => {
            projects::create(write, scope, Some(id), fields).await?;
        }
        Command::UpdateProject { id, fields } => {
            projects::update(write, scope, id, fields).await?;
        }
        Command::DeleteProject { id } => unless_gone(projects::delete(write, scope, id).await)?,
        Command::CreateTask { id, fields } => {
            tasks::create(write, scope, Some(id), fields).await?;
        }
        Command::UpdateTask { id, fields } => {
            tasks::update(write, scope, id, fields).await?;
        }
        Command::DeleteTask { id } => unless_gone(tasks::delete(write, scope, id).await)?,
        Command::CreateLabel { id, fields } => {
            labels::create(write, scope, Some(id), fields).await?;
        }
        Command::UpdateLabel { id, fields } => {
            labels::update(write, scope, id, fields).await?;
        }
        Command::DeleteLabel { id } => unless_gone(labels::delete(write, scope, id).await)?,
        // A link that exists already is what the device wants.
        Command::CreateLink {
            id,
            task_id,
            fields,
        } => {
            links::create(write, scope, Some(id), task_id, fields).await?;
        }
        Command::DeleteLink { task_id, fields } => {
            let (target, kind) = (fields.target_task_id, fields.kind);
            let deleted = match links::between(write, scope, task_id, target, kind).await {
                Ok(id) => links::delete(write, scope, id).await,
                Err(error) => Err(error),
            };
            unless_gone(deleted)?;
        }
        Command::CreateComment {
            id,
            task_id,
            fields,
        } => {
            comments::create(write, scope, Some(id), task_id, fields).await?;
        }
        Command::UpdateComment { id, fields } => {
            comments::update(write, scope, id, fields).await?;
        }
        Command::DeleteComment { id } => unless_gone(comments::delete(write, scope, id).await)?,
    }
    Ok(())
}

/// A delete of something that is gone has nothing left to do.
fn unless_gone(deleted: Result<(), Error>) -> Result<(), Error> {
    match deleted {
        Err(error) if error.status() == StatusCode::NOT_FOUND => Ok(()),
        deleted => deleted,
    }
}

type Edit = (EntityKind, Uuid, Map<String, Value>);

/// What an update changes.
fn edit(command: &Command) -> Option<Edit> {
    fn fields(patch: &impl Serialize) -> Map<String, Value> {
        match serde_json::to_value(patch) {
            Ok(Value::Object(fields)) => fields,
            _ => unreachable!("a patch is an object with string keys"),
        }
    }
    match command {
        Command::UpdateProject { id, fields: patch } => {
            Some((EntityKind::Project, *id, fields(patch)))
        }
        Command::UpdateTask { id, fields: patch } => Some((EntityKind::Task, *id, fields(patch))),
        Command::UpdateLabel { id, fields: patch } => Some((EntityKind::Label, *id, fields(patch))),
        Command::UpdateComment { id, fields: patch } => {
            Some((EntityKind::Comment, *id, fields(patch)))
        }
        _ => None,
    }
}

/// Keeps an edit of something deleted in its history. `None` when the workspace never had it.
async fn keep(
    write: &mut Write,
    scope: &Scope,
    (kind, id, fields): Edit,
) -> Result<Option<Rejection>, Error> {
    let known: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM events WHERE workspace_id = $1 AND entity_type = $2 AND entity_id = $3
        )",
    )
    .bind(scope.workspace_id)
    .bind(kind.as_str())
    .bind(id)
    .fetch_one(write.conn())
    .await?;
    if !known {
        return Ok(None);
    }
    match write.overridden(kind.as_str(), id, fields).await {
        // The history cannot hold a NUL character either.
        Err(error) if error.status().is_client_error() => roll_back(write).await?,
        logged => logged?,
    }
    Ok(Some(Rejection {
        code: "deleted".to_owned(),
        message: "it was deleted before this edit arrived".to_owned(),
    }))
}

/// A live workspace of a user, and its last event.
#[derive(Deserialize)]
struct Place {
    #[serde(flatten)]
    scope: Scope,
    seq: i64,
    /// The end of the id of the event. A restored backup gives the same `seq` to another event.
    tail: String,
}

async fn places(db: &mut PgConnection, user_id: Uuid) -> Result<Vec<Place>, Error> {
    let places: Vec<Row<Place>> = sqlx::query_scalar(
        "SELECT to_jsonb(r) FROM (
            SELECT a.workspace_id, a.user_id, a.id AS actor_id, a.role, w.last_seq AS seq,
                coalesce(right(e.id::text, 8), '00000000') AS tail
            FROM actors a JOIN workspaces w ON w.id = a.workspace_id
            LEFT JOIN events e ON e.workspace_id = w.id AND e.seq = w.last_seq
            WHERE a.user_id = $1 AND a.deactivated_at IS NULL AND w.deleted_at IS NULL
        ) r ORDER BY r.workspace_id",
    )
    .bind(user_id)
    .fetch_all(db)
    .await?;
    Ok(unwrap(places))
}

fn unwrap<T>(rows: Vec<Row<T>>) -> Vec<T> {
    rows.into_iter().map(|Row(row)| row).collect()
}

fn cursor(places: &[Place]) -> String {
    let parts: Vec<String> = places
        .iter()
        .map(|Place { scope, seq, tail }| format!("{}-{seq}-{tail}", scope.workspace_id.simple()))
        .collect();
    parts.join(".")
}

/// The `seq` and the tail of each workspace in a cursor.
fn read_cursor(cursor: &str) -> Option<BTreeMap<Uuid, (i64, &str)>> {
    if cursor.is_empty() {
        return Some(BTreeMap::new());
    }
    cursor
        .split('.')
        .map(|part| {
            let [id, seq, tail] = part.split('-').collect::<Vec<_>>().try_into().ok()?;
            let is_tail = tail.len() == 8 && tail.bytes().all(|byte| byte.is_ascii_hexdigit());
            let seen = is_tail.then_some((seq.parse().ok()?, tail))?;
            Some((Uuid::try_parse(id).ok()?, seen))
        })
        .collect()
}

#[derive(Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct Since {
    /// From the last pull. Without it, the answer has everything.
    cursor: Option<String>,
}

/// What changed in the workspaces of the caller since a cursor.
// ponytail: no pagination, so the answer can hold whole workspaces. Add a limit to the cursor when
// a workspace passes a few thousand tasks.
#[utoipa::path(get, path = "/v1/sync/pull", params(Since), responses(
    (status = 200, body = Pulled),
    (status = "4XX", body = Error),
))]
pub async fn pull(
    State(state): State<AppState>,
    user: User,
    Query(since): Query<Since>,
) -> Result<Json<Pulled>, Error> {
    let since = since.cursor.unwrap_or_default();
    let mut seen = read_cursor(&since)
        .ok_or_else(|| Error::unprocessable("invalid_cursor", "this is not a cursor of a pull"))?;
    // One snapshot, so that the rows and the cursor agree.
    let mut tx = state
        .pool
        .begin_with("BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .await?;
    let places = places(&mut tx, user.id).await?;
    // The first query takes the snapshot, so this is after every clock in it.
    let time = HlcTime(server_time());
    let mut changed = Vec::new();
    for place in &places {
        let known = match seen.remove(&place.scope.workspace_id) {
            Some((seq, tail)) if (seq, tail) == (place.seq, place.tail.as_str()) => continue,
            Some((seq, tail)) => same_history(&mut tx, &place.scope, seq, tail)
                .await?
                .then_some(seq),
            None => None,
        };
        changed.push(changes(&mut tx, &place.scope, known).await?);
    }
    Ok(Json(Pulled {
        cursor: cursor(&places),
        time,
        workspaces: changed,
        removed_workspace_ids: seen.into_keys().collect(),
    }))
}

/// Whether the event that a cursor names is still there.
async fn same_history(
    db: &mut PgConnection,
    scope: &Scope,
    seq: i64,
    tail: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT FROM events WHERE workspace_id = $1 AND seq = $2 AND right(id::text, 8) = $3
        )",
    )
    .bind(scope.workspace_id)
    .bind(seq)
    .bind(tail)
    .fetch_one(db)
    .await?)
}

/// The rows that changed after an event, or every row.
async fn changes(
    db: &mut PgConnection,
    scope: &Scope,
    since: Option<i64>,
) -> Result<WorkspaceChanges, Error> {
    let named = match since {
        Some(seq) => Some(changed_since(db, scope, seq).await?),
        None => None,
    };
    let ids = |kind| -> Option<Vec<Uuid>> {
        let ids = named.as_ref()?.iter().filter(|(k, _)| *k == kind);
        Some(ids.map(|(_, id)| *id).collect())
    };
    macro_rules! rows {
        ($module:ident, $kind:ident) => {
            unwrap($module::rows(&mut *db, scope, ids(EntityKind::$kind).as_deref()).await?)
        };
    }
    let mut changes = WorkspaceChanges {
        workspace: workspaces::find(&mut *db, scope.workspace_id).await?,
        actor_id: scope.actor_id,
        full: since.is_none(),
        members: rows!(members, Member),
        bots: rows!(bots, Bot),
        projects: rows!(projects, Project),
        labels: rows!(labels, Label),
        tasks: rows!(tasks, Task),
        links: rows!(links, Link),
        comments: rows!(comments, Comment),
        runs: rows!(runs, Run),
        deleted: Vec::new(),
    };
    // What changed and has no live row is gone, also a run that no longer waits for an answer. The
    // workspace, its members and its bots stay, and a device holds no attachments.
    let mut gone = named.unwrap_or_default();
    gone.retain(|(kind, _)| {
        !matches!(
            kind,
            EntityKind::Workspace | EntityKind::Member | EntityKind::Bot | EntityKind::Attachment
        )
    });
    macro_rules! live {
        ($field:ident, $kind:ident) => {
            for row in &changes.$field {
                gone.remove(&(EntityKind::$kind, row.id));
            }
        };
    }
    live!(projects, Project);
    live!(labels, Label);
    live!(tasks, Task);
    live!(links, Link);
    live!(comments, Comment);
    live!(runs, Run);
    changes.deleted = gone
        .into_iter()
        .map(|(kind, id)| Deleted { kind, id })
        .collect();
    Ok(changes)
}

/// What the events after `seq` name, and what changes along without an event of its own: the tasks
/// that carry a changed label, and the links and comments that a deleted task takes along.
async fn changed_since(
    db: &mut PgConnection,
    scope: &Scope,
    seq: i64,
) -> Result<BTreeSet<(EntityKind, Uuid)>, Error> {
    let changed: Vec<Row<(EntityKind, Uuid)>> = sqlx::query_scalar(
        "WITH named AS (
            SELECT DISTINCT entity_type AS kind, entity_id AS id FROM events
            WHERE workspace_id = $1 AND seq > $2
        ), gone AS (
            SELECT t.id FROM named
            JOIN tasks t ON t.workspace_id = $1 AND t.id = named.id AND t.deleted_at IS NOT NULL
            WHERE named.kind = 'task'
        )
        SELECT jsonb_build_array(kind, id) FROM (
            SELECT kind, id FROM named
            UNION
            SELECT 'task', t.id FROM named
            JOIN task_labels tl ON tl.workspace_id = $1 AND tl.label_id = named.id
            JOIN tasks t ON t.workspace_id = $1 AND t.id = tl.task_id AND t.deleted_at IS NULL
            WHERE named.kind = 'label'
            UNION
            SELECT 'link', l.id FROM gone
            JOIN task_links l ON l.workspace_id = $1
                AND gone.id IN (l.source_task_id, l.target_task_id)
            UNION
            SELECT 'comment', c.id FROM gone
            JOIN comments c ON c.workspace_id = $1 AND c.task_id = gone.id
                AND c.deleted_at IS NULL
        ) changed",
    )
    .bind(scope.workspace_id)
    .bind(seq)
    .fetch_all(db)
    .await?;
    Ok(changed.into_iter().map(|Row(entity)| entity).collect())
}

/// A socket that sends the cursor of the user, then each new one. The device then pulls.
pub async fn watch(
    State(state): State<AppState>,
    user: User,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Result<Response, Error> {
    // A device has nothing to say on it.
    let upgrade = upgrade?.max_message_size(1024).max_frame_size(1024);
    Ok(upgrade.on_upgrade(async move |mut socket| {
        if let Err(error) = notify(&state, &user, &mut socket).await {
            tracing::debug!("a socket ends: {error}");
        }
        // It fails when the device has gone.
        let _ = socket.send(Message::Close(None)).await;
    }))
}

/// Runs until the device goes away, or the token stops working.
async fn notify(state: &AppState, user: &User, socket: &mut WebSocket) -> Result<(), Error> {
    // It starts before the first look at the database, so no commit falls in between.
    let mut commits = state.commits.subscribe();
    // The first tick is at once.
    let mut ticks = tokio::time::interval(Duration::from_secs(30));
    let mut sent = None;
    loop {
        tokio::select! {
            received = socket.recv() => match received {
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return Ok(()),
            },
            _ = ticks.tick() => {
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    return Ok(());
                }
            }
            // An error says that it missed some, and the look below covers them.
            _ = commits.recv() => {}
        }
        // ponytail: each commit makes each socket look. Send the workspace id along when there are
        // hundreds of sockets.
        let cursor = {
            let mut db = state.pool.acquire().await?;
            user.check(&mut db).await?;
            cursor(&places(&mut db, user.id).await?)
        };
        if sent.as_ref() == Some(&cursor) {
            continue;
        }
        let notice = Notice { cursor };
        let text = serde_json::to_string(&notice).expect("a notice is JSON");
        if socket.send(Message::text(text)).await.is_err() {
            return Ok(());
        }
        sent = Some(notice.cursor);
    }
}
