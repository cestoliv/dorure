//! What every write shares: its transaction, its events and the order of siblings.

use std::collections::BTreeSet;

use dorure_domain::{Hlc, clock_of, place};
use jiff::Timestamp;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sqlx::{
    PgConnection, Postgres, Transaction, postgres::PgArguments, query::QueryScalar, types::Json,
};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{
    AppState,
    auth::{Scope, find_scope},
    error::Error,
    routes::runs,
};

/// The id and `deleted_at` of a soft-deleted row, from `jsonb_build_array`.
pub type Deleted = Json<(Uuid, Timestamp)>;

/// One transaction that changes a workspace and logs what it changed. Dropping it rolls back.
pub struct Write {
    tx: Transaction<'static, Postgres>,
    workspace_id: Uuid,
    /// `None` when the server itself makes the change.
    actor_id: Option<Uuid>,
    /// The time of this write. The worker gives its own, so that a test can move it.
    pub(crate) now: Timestamp,
    /// When a device made the change, or `None` for a request that makes it now.
    pub(crate) clock: Option<Hlc>,
    commits: broadcast::Sender<()>,
}

/// The time on the clock of the server. Its counter is full, so it is after every other time of the
/// same millisecond.
pub fn server_time() -> u64 {
    Hlc::tick(0, Timestamp::now()) | 0xffff
}

/// Locks the workspace first, so the writes of a workspace run one after the other. Cycle checks,
/// positions and `seq` rely on it. After it, take times from `statement_timestamp()`: `now()` is
/// from before the wait, so it could be older than the write that this one waited for.
async fn lock(
    state: &AppState,
    workspace_id: Uuid,
) -> Result<Transaction<'static, Postgres>, Error> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT FROM workspaces WHERE id = $1 AND deleted_at IS NULL FOR UPDATE")
        .bind(workspace_id)
        .fetch_one(&mut *tx)
        .await?;
    Ok(tx)
}

impl Write {
    pub async fn begin(state: &AppState, scope: &Scope) -> Result<Self, Error> {
        let mut tx = lock(state, scope.workspace_id).await?;
        // The extractor read the role before the wait, and the write that held the lock can have
        // changed it.
        let same_role: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT FROM actors
                WHERE workspace_id = $1 AND id = $2 AND role = $3 AND deactivated_at IS NULL
            )",
        )
        .bind(scope.workspace_id)
        .bind(scope.actor_id)
        .bind(scope.role.as_str())
        .fetch_one(&mut *tx)
        .await?;
        if !same_role {
            return Err(Error::forbidden());
        }
        Ok(Self::locked(state, tx, scope.workspace_id, scope.actor_id))
    }

    /// For a change that the server itself makes.
    pub(crate) async fn system(
        state: &AppState,
        workspace_id: Uuid,
        now: Timestamp,
    ) -> Result<Self, Error> {
        let tx = lock(state, workspace_id).await?;
        Ok(Self {
            actor_id: None,
            now,
            ..Self::locked(state, tx, workspace_id, Uuid::nil())
        })
    }

    /// For a route without a workspace in its path. Not found when the user is not in it.
    pub async fn for_user(
        state: &AppState,
        user_id: Uuid,
        workspace_id: Uuid,
    ) -> Result<(Self, Scope), Error> {
        let mut tx = lock(state, workspace_id).await?;
        let scope = find_scope(&mut *tx, workspace_id, Some(user_id), None).await?;
        Ok((Self::locked(state, tx, workspace_id, scope.actor_id), scope))
    }

    /// For a transaction that already holds the workspace lock, or that inserted the workspace.
    /// Nobody else sees a new row yet, so there is nothing to lock.
    pub(crate) fn locked(
        state: &AppState,
        tx: Transaction<'static, Postgres>,
        workspace_id: Uuid,
        actor_id: Uuid,
    ) -> Self {
        Self {
            tx,
            workspace_id,
            actor_id: Some(actor_id),
            now: Timestamp::now(),
            clock: None,
            commits: state.commits.clone(),
        }
    }

    pub fn conn(&mut self) -> &mut PgConnection {
        &mut self.tx
    }

    /// Logs the fields that differ, or nothing when they are all the same.
    pub async fn event(
        &mut self,
        entity_type: &str,
        entity_id: Uuid,
        verb: &str,
        before: Option<&impl Serialize>,
        after: Option<&impl Serialize>,
    ) -> Result<(), Error> {
        let payload = diff(before, after);
        if payload.is_empty() {
            return Ok(());
        }
        self.log(entity_type, &[entity_id], verb, payload).await
    }

    /// Logs `deleted` for each row that one statement has just soft-deleted, oldest row first.
    /// The rows stay in the database, so `deleted_at` is the only field that differs.
    pub async fn deleted(&mut self, entity_type: &str, rows: &[Deleted]) -> Result<(), Error> {
        // The rows share the time of their statement.
        let Some(Json((_, deleted_at))) = rows.first() else {
            return Ok(());
        };
        let payload = Map::from_iter([(
            "deleted_at".to_owned(),
            json!({"old": null, "new": deleted_at}),
        )]);
        let ids: Vec<Uuid> = rows.iter().map(|Json((id, _))| *id).collect();
        self.log(entity_type, &ids, "deleted", payload).await
    }

    /// Takes the clocks of the fields of a patch, and returns the patch without the fields that
    /// have a newer write. The history keeps what those would have been. A request always wins.
    pub async fn claim<P: Serialize + DeserializeOwned>(
        &mut self,
        entity_type: &str,
        id: Uuid,
        patch: P,
    ) -> Result<P, Error> {
        let Ok(Value::Object(fields)) = serde_json::to_value(patch) else {
            unreachable!("a patch is an object with string keys");
        };
        let mut clocks: BTreeSet<&str> = fields.keys().map(|field| clock_of(field)).collect();
        // The position of a move is for the new siblings, so it is lost with the move, and then it
        // leaves its clock alone.
        let placed = clocks.contains("parent") && clocks.remove("position");
        let mut won = self.win(id, clocks).await?;
        if placed && won.contains("parent") {
            won.extend(self.win(id, BTreeSet::from(["position"])).await?);
        }
        let (kept, lost): (Map<_, _>, Map<_, _>) = fields
            .into_iter()
            .partition(|(field, _)| won.contains(clock_of(field)));
        self.overridden(entity_type, id, lost).await?;
        Ok(serde_json::from_value(Value::Object(kept)).expect("a patch can leave out any field"))
    }

    /// Returns the clocks that this write takes. An equal one is from the same device, and a time
    /// that was cut to now can repeat, so the later write takes it.
    async fn win(&mut self, id: Uuid, clocks: BTreeSet<&str>) -> Result<BTreeSet<String>, Error> {
        let now = server_time();
        let clock = self.clock.map_or(
            Hlc {
                time: now,
                node: Uuid::nil(),
            },
            // A device whose clock is ahead must not win until that day comes.
            |clock| Hlc {
                time: clock.time.min(now),
                ..clock
            },
        );
        let won: Vec<String> = sqlx::query_scalar(
            "INSERT INTO field_clocks (workspace_id, entity_id, field, hlc)
             SELECT $1, $2, field, $4 FROM unnest($3) AS field
             ON CONFLICT (workspace_id, entity_id, field)
                DO UPDATE SET hlc = greatest(field_clocks.hlc, excluded.hlc)
                WHERE $5 OR field_clocks.hlc <= excluded.hlc
             RETURNING field",
        )
        .bind(self.workspace_id)
        .bind(id)
        .bind(Vec::from_iter(clocks))
        .bind(clock.to_string())
        .bind(self.clock.is_none())
        .fetch_all(self.conn())
        .await?;
        Ok(won.into_iter().collect())
    }

    /// Logs the values that did not apply, so that no text of a person disappears.
    pub async fn overridden(
        &mut self,
        entity_type: &str,
        id: Uuid,
        fields: Map<String, Value>,
    ) -> Result<(), Error> {
        if fields.is_empty() {
            return Ok(());
        }
        let payload = fields
            .into_iter()
            .map(|(field, value)| (field, json!({"lost": value})))
            .collect();
        self.log(entity_type, &[id], "overridden", payload).await
    }

    async fn log(
        &mut self,
        entity_type: &str,
        ids: &[Uuid],
        verb: &str,
        payload: Map<String, Value>,
    ) -> Result<(), Error> {
        sqlx::query(
            "WITH workspace AS (
                UPDATE workspaces SET last_seq = last_seq + cardinality($3)
                WHERE id = $1 RETURNING last_seq - cardinality($3) AS seq
            )
            INSERT INTO events (workspace_id, seq, actor_id, entity_type, entity_id, kind, payload)
            SELECT $1, workspace.seq + row_number() OVER (ORDER BY entity.id), $2, $4, entity.id, $5, $6
            FROM workspace, unnest($3) AS entity (id)",
        )
        .bind(self.workspace_id)
        .bind(self.actor_id)
        .bind(ids)
        .bind(entity_type)
        .bind(format!("{entity_type}.{verb}"))
        .bind(Value::Object(payload))
        .execute(self.conn())
        .await?;
        Ok(())
    }

    /// Hands the transaction on, still open. Whoever commits it tells `AppState::commits`.
    pub(crate) fn into_tx(self) -> Transaction<'static, Postgres> {
        self.tx
    }

    /// Every change of a task passes here, so this is where its runs follow.
    pub async fn commit(mut self) -> Result<(), Error> {
        let workspace_id = self.workspace_id;
        runs::settle(&mut self, workspace_id).await?;
        self.tx.commit().await?;
        // It fails when no socket is open.
        let _ = self.commits.send(());
        Ok(())
    }
}

/// `{field: {"old", "new"}}`. `updated_at` is left out, because it changes with every write.
fn diff(before: Option<&impl Serialize>, after: Option<&impl Serialize>) -> Map<String, Value> {
    let before = serde_json::to_value(before).expect("entities have string keys");
    let after = serde_json::to_value(after).expect("entities have string keys");
    let fields: BTreeSet<&String> = [&before, &after]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(Map::keys)
        .collect();
    fields
        .into_iter()
        .filter(|field| *field != "updated_at" && before[*field] != after[*field])
        .map(|field| {
            let change = json!({"old": before[field], "new": after[field]});
            (field.clone(), change)
        })
        .collect()
}

/// The position to store for a row, as in `place`. `siblings` selects the positions of the other live
/// rows under the same parent, in order.
// ponytail: reads every sibling. Select only the last one or the next two when lists get long.
pub async fn position(
    conn: &mut PgConnection,
    siblings: QueryScalar<'_, Postgres, String, PgArguments>,
    wanted: Option<String>,
) -> Result<String, Error> {
    let siblings = siblings.fetch_all(conn).await?;
    place(&siblings, wanted).ok_or_else(|| {
        Error::unprocessable(
            "invalid",
            "a position has only ASCII letters and digits, and does not end in 0",
        )
    })
}
