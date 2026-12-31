//! What every write shares: its transaction, its events and the order of siblings.

use std::collections::BTreeSet;

use dorure_domain::{is_order_key, order_key};
use jiff::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{
    PgConnection, Postgres, Transaction, postgres::PgArguments, query::QueryScalar, types::Json,
};
use uuid::Uuid;

use crate::{AppState, auth::Scope, error::Error};

/// The id and `deleted_at` of a soft-deleted row, from `jsonb_build_array`.
pub type Deleted = Json<(Uuid, Timestamp)>;

/// One transaction that changes a workspace and logs what it changed. Dropping it rolls back.
pub struct Write {
    tx: Transaction<'static, Postgres>,
    workspace_id: Uuid,
    actor_id: Uuid,
}

impl Write {
    /// Locks the workspace first, so the writes of a workspace run one after the other. Cycle
    /// checks, positions and `seq` rely on it. After it, take times from `statement_timestamp()`:
    /// `now()` is from before the wait, so it could be older than the write that this one waited for.
    pub async fn begin(state: &AppState, scope: &Scope) -> Result<Self, Error> {
        let mut tx = state.pool.begin().await?;
        sqlx::query("SELECT FROM workspaces WHERE id = $1 AND deleted_at IS NULL FOR UPDATE")
            .bind(scope.workspace_id)
            .fetch_one(&mut *tx)
            .await?;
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
        Ok(Self::locked(tx, scope.workspace_id, scope.actor_id))
    }

    /// For a transaction that already holds the workspace lock, or that inserted the workspace.
    /// Nobody else sees a new row yet, so there is nothing to lock.
    pub(crate) fn locked(
        tx: Transaction<'static, Postgres>,
        workspace_id: Uuid,
        actor_id: Uuid,
    ) -> Self {
        Self {
            tx,
            workspace_id,
            actor_id,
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

    /// Hands the transaction on, still open.
    pub(crate) fn into_tx(self) -> Transaction<'static, Postgres> {
        self.tx
    }

    pub async fn commit(self) -> Result<(), Error> {
        Ok(self.tx.commit().await?)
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

/// The position to store for a row. `siblings` selects the positions of the other live rows under
/// the same parent, in order. Without a wanted position the row goes last. When a sibling holds the
/// wanted one, the row goes just after that sibling.
// ponytail: reads every sibling. Select only the last one or the next two when lists get long.
pub async fn position(
    conn: &mut PgConnection,
    siblings: QueryScalar<'_, Postgres, String, PgArguments>,
    wanted: Option<String>,
) -> Result<String, Error> {
    let siblings = siblings.fetch_all(conn).await?;
    let position = match wanted {
        None => order_key(siblings.last().map(String::as_str), None),
        Some(wanted) => match siblings.iter().position(|sibling| *sibling == wanted) {
            Some(i) => order_key(Some(&wanted), siblings.get(i + 1).map(String::as_str)),
            None => Some(wanted).filter(|wanted| is_order_key(wanted)),
        },
    };
    position.ok_or_else(|| {
        Error::unprocessable(
            "invalid",
            "a position has only ASCII letters and digits, and does not end in 0",
        )
    })
}
