//! The local store of an account, which works offline: every read and every change stays on the
//! device, and `sync` or `run` exchanges the changes with the server.

mod apply;
mod edit;
mod lists;
mod net;
mod query;
mod store;
#[cfg(test)]
mod tests;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicBool},
};

pub use dorure_domain::SearchHit;
use dorure_domain::{EntityKind, RuleError};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

pub use edit::{LabelEdit, ProjectEdit, Spot, TaskEdit};
pub use lists::{
    BoardColumn, DropTarget, FilterCounts, TaskFilter, TaskList, TaskPlace, TaskRow, Undo,
    drop_target,
};
pub(crate) use net::{Net, server};
pub use query::{Rejected, TaskQuery};
use store::{Store, Write};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error), uniffi(name = "CoreError"))]
pub enum Error {
    #[error("it does not exist")]
    NotFound,
    /// A rule does not allow the change, and nothing is saved.
    #[error("{message}")]
    Refused {
        /// Stable, for programs. The server uses the same codes.
        code: String,
        /// For people. It can change.
        message: String,
    },
    #[error("sign in to continue")]
    Unauthorized,
    #[error("no connection to the server: {message}")]
    Offline { message: String },
    #[error("the server failed: {message}")]
    Server { message: String },
    #[error("the local store failed: {message}")]
    Storage { message: String },
}

impl Error {
    pub(crate) fn refused(code: &str, message: &str) -> Self {
        Self::Refused {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }
}

impl From<RuleError> for Error {
    fn from(error: RuleError) -> Self {
        Self::refused(error.code(), &error.to_string())
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Storage {
            message: error.to_string(),
        }
    }
}

/// For the JSON that the store itself wrote.
impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Storage {
            message: error.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Item {
    pub kind: EntityKind,
    pub id: Uuid,
}

/// What one transaction changed, or a sync that failed or worked again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Change {
    /// The rows that show something else, are new or are gone, and those with a change that went
    /// into the queue or that the server settled. A label or a project here can change the
    /// `TaskView` of any task: the order, the scope and the presence of its labels.
    pub items: Vec<Item>,
    /// Whether the list of rejections changed.
    pub rejected: bool,
    /// Whether `is_offline` or `is_broken` changed. It comes alone.
    pub connection: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export(foreign))]
pub trait Listener: Send + Sync {
    /// Runs after each transaction that changed something and after a sync that changed
    /// `is_offline` or `is_broken`, on the thread that did it. It can call the client. It must not
    /// throw or panic: the change is saved already, and the call that made it would fail.
    fn changed(&self, change: Change);
}

#[derive(Default)]
struct Listeners {
    last: u64,
    list: BTreeMap<u64, Arc<dyn Listener>>,
}

/// One account on one device. Each account has its own file.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Client {
    // ponytail: one connection, so a read waits for a long pull to be applied. Add a second one for
    // reads when a first pull makes an app wait.
    store: Mutex<Store>,
    listeners: Mutex<Listeners>,
    net: Net,
    offline: AtomicBool,
    broken: AtomicBool,
    /// Held during a sync. Take it before the lock of the store.
    turn: tokio::sync::Mutex<()>,
    /// These tell the loop to sync, and keep one call for a loop that is busy.
    writes: Notify,
    wakes: Notify,
    stops: watch::Sender<()>,
}

/// A panic leaves nothing half done behind these locks, because the transaction rolls back.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Client {
    /// Opens the store at `path`, or makes it. It does not need the server, which can be under a
    /// path, like `https://example.com/dorure`.
    #[expect(
        clippy::needless_pass_by_value,
        reason = "a binding gives owned values"
    )]
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn open(path: String, server_url: String, token: String) -> Result<Arc<Self>, Error> {
        let net = Net::new(&server_url, Some(&token))?;
        Ok(Arc::new(Self {
            store: Mutex::new(Store::open(&path)?),
            listeners: Mutex::default(),
            net,
            offline: AtomicBool::default(),
            broken: AtomicBool::default(),
            turn: tokio::sync::Mutex::default(),
            writes: Notify::new(),
            wakes: Notify::new(),
            stops: watch::Sender::default(),
        }))
    }

    /// Returns the number that `unsubscribe` takes.
    pub fn subscribe(&self, listener: Arc<dyn Listener>) -> u64 {
        let mut listeners = lock(&self.listeners);
        listeners.last += 1;
        let id = listeners.last;
        listeners.list.insert(id, listener);
        id
    }

    pub fn unsubscribe(&self, subscription: u64) {
        lock(&self.listeners).list.remove(&subscription);
    }
}

impl Client {
    fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    /// Runs one transaction, then tells the listeners and the loop.
    fn write<T>(&self, run: impl FnOnce(&mut Write) -> Result<T, Error>) -> Result<T, Error> {
        let (value, change) = self.store().write(run)?;
        self.writes.notify_one();
        self.notify(&change);
        Ok(value)
    }

    /// Call it without a lock, because a listener can call the client.
    fn notify(&self, change: &Change) {
        if *change == Change::default() {
            return;
        }
        let listeners: Vec<_> = lock(&self.listeners).list.values().cloned().collect();
        for listener in listeners {
            listener.changed(change.clone());
        }
    }
}
