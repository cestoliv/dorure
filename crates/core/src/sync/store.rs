//! The SQLite file: its rows, the queue, and what a sync does to them.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    ops::Deref,
};

use dorure_domain::{
    Command, EntityKind, Hlc, HlcTime, Operation, Pulled, PushResult, WorkspaceChanges,
};
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;
use uuid::Uuid;

use super::{Change, Error, Item};

/// Each one takes the store from the version of its index to the next one.
///
/// The rows and the queue hold the JSON of domain types. When such a type gets a new required field,
/// a migration has to rewrite the rows, or clear them and the cursor so that the next pull gives
/// them again. The queue has no other copy, so its commands must stay readable.
const MIGRATIONS: [&str; 3] = [
    include_str!("schema.sql"),
    include_str!("0002_bots.sql"),
    include_str!("0003_scheduler.sql"),
];

/// The most bytes of a command. The server takes a request of 2 MB, and one that it can never take
/// would keep the queue waiting.
const LARGEST: usize = 1_500_000;

pub(super) struct Store {
    db: Connection,
    client_id: Uuid,
    /// A test can set another date.
    pub(super) now: fn() -> Timestamp,
}

/// One transaction that changes the store. Dropping it rolls back.
pub(super) struct Write<'a> {
    tx: Transaction<'a>,
    now: Timestamp,
    /// What each row showed before this transaction.
    before: BTreeMap<Item, Option<String>>,
    /// The rows to name even when they show the same as before.
    named: Vec<Item>,
    pub(super) rejected: bool,
}

impl Deref for Write<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.tx
    }
}

fn migrate(db: &mut Connection) -> Result<(), Error> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let missing = MIGRATIONS
        .get(version as usize..)
        .ok_or_else(|| Error::Storage {
            message: "a newer version of the app made this store".to_owned(),
        })?;
    for migration in missing {
        tx.execute_batch(migration)?;
    }
    tx.pragma_update(
        None,
        "user_version",
        i64::try_from(MIGRATIONS.len()).map_err(corrupt)?,
    )?;
    tx.execute(
        "INSERT INTO meta (key, value) VALUES ('client_id', ?1), ('clock', ?2), ('cursor', '')
         ON CONFLICT DO NOTHING",
        [Uuid::now_v7().to_string(), HlcTime(0).to_string()],
    )?;
    tx.commit()?;
    Ok(())
}

fn meta(db: &Connection, key: &str) -> rusqlite::Result<String> {
    db.prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row([key], |row| row.get(0))
}

#[expect(clippy::needless_pass_by_value, reason = "`map_err` gives the error")]
fn corrupt(error: impl ToString) -> Error {
    Error::Storage {
        message: error.to_string(),
    }
}

/// Reads the columns `id, workspace_id, time, command`.
fn operation(row: &Row) -> Result<Operation, Error> {
    Ok(Operation {
        id: uuid(&row.get::<_, String>(0)?)?,
        workspace_id: uuid(&row.get::<_, String>(1)?)?,
        time: row.get::<_, String>(2)?.parse().map_err(corrupt)?,
        command: serde_json::from_str(&row.get::<_, String>(3)?)?,
    })
}

pub(super) fn uuid(text: &str) -> Result<Uuid, Error> {
    text.parse().map_err(corrupt)
}

/// Reads the columns `kind, id`.
pub(super) fn item(row: &Row) -> Result<Item, Error> {
    let kind: String = row.get(0)?;
    Ok(Item {
        kind: serde_json::from_value(kind.into())?,
        id: uuid(&row.get::<_, String>(1)?)?,
    })
}

/// The row that a command is about. A link that goes has no id, so that is its source.
pub(super) fn target(command: &Command) -> Item {
    let (kind, id) = match command {
        Command::CreateProject { id, .. }
        | Command::UpdateProject { id, .. }
        | Command::DeleteProject { id } => (EntityKind::Project, id),
        Command::CreateTask { id, .. }
        | Command::UpdateTask { id, .. }
        | Command::DeleteTask { id }
        | Command::DeleteLink { task_id: id, .. } => (EntityKind::Task, id),
        Command::CreateLabel { id, .. }
        | Command::UpdateLabel { id, .. }
        | Command::DeleteLabel { id } => (EntityKind::Label, id),
        Command::CreateLink { id, .. } => (EntityKind::Link, id),
        Command::CreateComment { id, .. }
        | Command::UpdateComment { id, .. }
        | Command::DeleteComment { id } => (EntityKind::Comment, id),
    };
    Item { kind, id: *id }
}

impl Store {
    pub fn open(path: &str) -> Result<Self, Error> {
        let mut db = Connection::open(path)?;
        db.set_prepared_statement_cache_capacity(64);
        db.pragma_update(None, "journal_mode", "WAL")?;
        migrate(&mut db)?;
        let client_id = uuid(&meta(&db, "client_id")?)?;
        Ok(Self {
            db,
            client_id,
            now: Timestamp::now,
        })
    }

    pub fn db(&self) -> &Connection {
        &self.db
    }

    /// Commits only when `run` succeeds.
    pub fn write<T>(
        &mut self,
        run: impl FnOnce(&mut Write) -> Result<T, Error>,
    ) -> Result<(T, Change), Error> {
        let mut write = Write {
            // It takes the write lock at once, so that another process cannot write in between.
            tx: self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?,
            now: (self.now)(),
            before: BTreeMap::new(),
            named: Vec::new(),
            rejected: false,
        };
        let value = run(&mut write)?;
        let change = write.change()?;
        write.tx.commit()?;
        Ok((value, change))
    }
}

/// What a sync needs.
impl Store {
    /// The node of the clock of this device.
    pub fn client_id(&self) -> Uuid {
        self.client_id
    }

    /// Of the last pull, or empty before the first one.
    pub fn cursor(&self) -> Result<String, Error> {
        Ok(meta(&self.db, "cursor")?)
    }

    /// The last time zone that this device sent.
    pub fn sent_time_zone(&self) -> Result<Option<String>, Error> {
        Ok(meta(&self.db, "time_zone").optional()?)
    }

    pub fn set_sent_time_zone(&mut self, name: &str) -> Result<(), Error> {
        self.write(|write| write.set_meta("time_zone", name))?;
        Ok(())
    }

    /// The first operations that the server has not settled, at least one when there is any.
    pub fn pending(&mut self, limit: usize, max_bytes: usize) -> Result<Vec<Operation>, Error> {
        let mut statement = self.db.prepare_cached(
            "SELECT id, workspace_id, time, command FROM operations
             WHERE state = 'pending' ORDER BY seq",
        )?;
        let mut rows = statement.query([])?;
        let mut operations = Vec::new();
        let mut bytes = 0;
        while operations.len() < limit
            && let Some(row) = rows.next()?
        {
            let operation = operation(row)?;
            // The ids, the time and the names of the fields take less than 200 bytes.
            bytes += row.get_ref(3)?.as_str().map_err(corrupt)?.len() + 200;
            if bytes > max_bytes && !operations.is_empty() {
                break;
            }
            operations.push(operation);
        }
        Ok(operations)
    }

    /// Takes the answer to a push. An accepted operation still shows until the next pull, and a
    /// rejected one leaves the view.
    pub fn settle(&mut self, results: &[PushResult]) -> Result<Change, Error> {
        let ((), change) = self.write(|write| {
            for PushResult { id, rejection } in results {
                let (state, code, message) = match rejection {
                    None => ("sent", None, None),
                    Some(rejection) => {
                        ("rejected", Some(&rejection.code), Some(&rejection.message))
                    }
                };
                let command: Option<String> = write
                    .prepare_cached(
                        "UPDATE operations SET state = ?2, code = ?3, message = ?4
                         WHERE id = ?1 AND state = 'pending' RETURNING command",
                    )?
                    .query_row(params![id.to_string(), state, code, message], |row| {
                        row.get(0)
                    })
                    .optional()?;
                if let Some(command) = command {
                    write.named.push(target(&serde_json::from_str(&command)?));
                    write.rejected |= rejection.is_some();
                }
            }
            if write.rejected {
                write.rebase()?;
            }
            Ok(())
        })?;
        Ok(change)
    }

    /// Takes the answer to a pull that came after every operation in the state `sent`. The same
    /// answer can come again. `latest` is not before the clock that the server has now.
    pub fn apply_pull(&mut self, pulled: &Pulled, latest: HlcTime) -> Result<Change, Error> {
        let ((), change) = self.write(|write| {
            for changes in &pulled.workspaces {
                write.pull_workspace(changes)?;
            }
            for id in &pulled.removed_workspace_ids {
                write.remove_workspace(*id)?;
            }
            write.execute("DELETE FROM operations WHERE state = 'sent'", [])?;
            // The clock of the server is right. No queued time is after it from here on, so the
            // clock can also go back, and a wrong date does no harm once it is set right.
            write.execute(
                "UPDATE operations SET time = min(time, ?1) WHERE state = 'pending'",
                [latest.to_string()],
            )?;
            // Not `latest`, which can be ahead: the next edit would then beat a newer one.
            write.execute(
                "UPDATE meta SET value = max(?1, coalesce(
                     (SELECT max(time) FROM operations WHERE state = 'pending'), ''))
                 WHERE key = 'clock'",
                [pulled.time.to_string()],
            )?;
            write.set_meta("cursor", &pulled.cursor)?;
            write.rebase()
        })?;
        Ok(change)
    }
}

impl Write<'_> {
    fn set_meta(&self, key: &str, value: &str) -> Result<(), Error> {
        self.prepare_cached("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)")?
            .execute([key, value])?;
        Ok(())
    }

    /// Checks a command, shows it and puts it in the queue.
    pub fn run(&mut self, workspace_id: Uuid, command: &Command) -> Result<(), Error> {
        let text = serde_json::to_string(command)?;
        if text.len() > LARGEST {
            return Err(Error::refused("too_large", "the text is too long"));
        }
        // Postgres cannot store it. In JSON a pair of backslashes is one of the text itself.
        if text.split(r"\\").any(|part| part.contains(r"\u0000")) {
            return Err(Error::refused(
                "invalid",
                "a text cannot hold a NUL character",
            ));
        }
        // What shows is what the server reads, and it reads times without their nanoseconds.
        let command = serde_json::from_str(&text)
            .map_err(|error| Error::refused("invalid", &error.to_string()))?;
        self.named.push(target(&command));
        let last: HlcTime = meta(self, "clock")?.parse().map_err(corrupt)?;
        let operation = Operation {
            id: Uuid::now_v7(),
            workspace_id,
            time: HlcTime(Hlc::tick(last.0, self.now)),
            command,
        };
        let time = operation.time.to_string();
        self.set_meta("clock", &time)?;
        self.prepare_cached(
            "INSERT INTO operations (id, workspace_id, time, command) VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute([
            operation.id.to_string(),
            workspace_id.to_string(),
            time,
            text,
        ])?;
        self.apply(operation, false)
    }

    /// Notes what a row shows, before the first change to it.
    fn remember(&mut self, item: Item) -> Result<(), Error> {
        if !self.before.contains_key(&item) {
            let view = self.view(item)?;
            self.before.insert(item, view);
        }
        Ok(())
    }

    fn view(&self, Item { kind, id }: Item) -> Result<Option<String>, Error> {
        let view = self
            .prepare_cached("SELECT view FROM entities WHERE kind = ?1 AND id = ?2")?
            .query_row([kind.as_str(), &id.to_string()], |row| row.get(0))
            .optional()?;
        Ok(view.flatten())
    }

    /// Shows a new row, or new values of a row.
    pub fn show(
        &mut self,
        kind: EntityKind,
        workspace_id: Uuid,
        id: Uuid,
        view: &impl Serialize,
    ) -> Result<(), Error> {
        self.remember(Item { kind, id })?;
        self.prepare_cached(
            "INSERT INTO entities (kind, id, workspace_id, view, dirty) VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT (kind, id) DO UPDATE SET view = excluded.view, dirty = 1",
        )?
        .execute([
            kind.as_str(),
            &id.to_string(),
            &workspace_id.to_string(),
            &serde_json::to_string(view)?,
        ])?;
        Ok(())
    }

    pub fn hide(&mut self, kind: EntityKind, id: Uuid) -> Result<(), Error> {
        self.remember(Item { kind, id })?;
        self.prepare_cached(
            "UPDATE entities SET view = NULL, dirty = 1 WHERE kind = ?1 AND id = ?2",
        )?
        .execute([kind.as_str(), &id.to_string()])?;
        Ok(())
    }

    fn pull_workspace(&mut self, changes: &WorkspaceChanges) -> Result<(), Error> {
        let workspace_id = changes.workspace.id;
        self.execute(
            "INSERT INTO actors (workspace_id, actor_id) VALUES (?1, ?2)
             ON CONFLICT DO UPDATE SET actor_id = excluded.actor_id",
            [workspace_id.to_string(), changes.actor_id.to_string()],
        )?;
        if changes.full {
            self.forget(workspace_id)?;
        }
        self.pull_row(
            EntityKind::Workspace,
            workspace_id,
            workspace_id,
            &changes.workspace,
        )?;
        macro_rules! pull {
            ($($field:ident: $kind:ident),*) => {$(
                for row in &changes.$field {
                    self.pull_row(EntityKind::$kind, workspace_id, row.id, row)?;
                }
            )*};
        }
        pull!(
            members: Member, bots: Bot, projects: Project, labels: Label, tasks: Task,
            links: Link, comments: Comment
        );
        for deleted in &changes.deleted {
            self.prepare_cached(
                "UPDATE entities SET base = NULL, dirty = 1 WHERE kind = ?1 AND id = ?2",
            )?
            .execute([deleted.kind.as_str(), &deleted.id.to_string()])?;
        }
        Ok(())
    }

    /// The view follows in `rebase`.
    fn pull_row(
        &self,
        kind: EntityKind,
        workspace_id: Uuid,
        id: Uuid,
        row: &impl Serialize,
    ) -> Result<(), Error> {
        self.prepare_cached(
            "INSERT INTO entities (kind, id, workspace_id, base, dirty) VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT (kind, id) DO UPDATE SET base = excluded.base, dirty = 1",
        )?
        .execute([
            kind.as_str(),
            &id.to_string(),
            &workspace_id.to_string(),
            &serde_json::to_string(row)?,
        ])?;
        Ok(())
    }

    /// Drops what the server said about a workspace.
    fn forget(&self, workspace_id: Uuid) -> Result<(), Error> {
        self.execute(
            "UPDATE entities SET base = NULL, dirty = 1 WHERE workspace_id = ?1",
            [workspace_id.to_string()],
        )?;
        Ok(())
    }

    /// The user is no longer in the workspace. What they had not sent stays in the rejections.
    fn remove_workspace(&mut self, id: Uuid) -> Result<(), Error> {
        self.forget(id)?;
        self.execute(
            "DELETE FROM actors WHERE workspace_id = ?1",
            [id.to_string()],
        )?;
        let rejected = self.execute(
            "UPDATE operations SET state = 'rejected', code = 'not_found',
                message = 'you are no longer in this workspace'
             WHERE state = 'pending' AND workspace_id = ?1",
            [id.to_string()],
        )?;
        self.rejected |= rejected > 0;
        Ok(())
    }

    /// Shows the rows of the server again, then replays the queue on top of them.
    // ponytail: replays the whole queue, about 20 ms for 100 operations. Replay only those that
    // touch a pulled row when devices stay offline for thousands of changes.
    fn rebase(&mut self) -> Result<(), Error> {
        let mut dirty = Vec::new();
        {
            let mut statement =
                self.prepare_cached("SELECT kind, id, view FROM entities WHERE dirty")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                dirty.push((item(row)?, row.get(2)?));
            }
        }
        for (item, view) in dirty {
            if let Entry::Vacant(entry) = self.before.entry(item) {
                entry.insert(view);
            }
        }
        self.execute("DELETE FROM entities WHERE dirty AND base IS NULL", [])?;
        self.execute("UPDATE entities SET view = base, dirty = 0 WHERE dirty", [])?;

        let operations = {
            let mut statement = self.prepare_cached(
                "SELECT id, workspace_id, time, command FROM operations
                 WHERE state <> 'rejected' ORDER BY seq",
            )?;
            let mut rows = statement.query([])?;
            let mut operations = Vec::new();
            while let Some(row) = rows.next()? {
                operations.push(operation(row)?);
            }
            operations
        };
        for operation in operations {
            self.execute_batch("SAVEPOINT operation")?;
            match self.apply(operation, true) {
                Ok(()) => {}
                // It no longer applies here, and the server decides about it.
                Err(Error::NotFound | Error::Refused { .. }) => {
                    self.execute_batch("ROLLBACK TO operation")?;
                }
                Err(error) => return Err(error),
            }
            self.execute_batch("RELEASE operation")?;
        }
        Ok(())
    }

    fn change(&mut self) -> Result<Change, Error> {
        let mut items = std::mem::take(&mut self.named);
        for (item, before) in std::mem::take(&mut self.before) {
            if self.view(item)? != before {
                items.push(item);
            }
        }
        items.sort_unstable();
        items.dedup();
        Ok(Change {
            items,
            rejected: self.rejected,
            connection: false,
        })
    }
}
