//! Client shared by the apps and the CLI: HTTP client, offline sync engine, SQLite store, quick-add parser.

pub mod account;
#[cfg(feature = "uniffi")]
mod bindings;
pub mod quickadd;
pub mod sync;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();
