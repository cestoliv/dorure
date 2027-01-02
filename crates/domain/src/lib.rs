//! Shared types and pure rules. No I/O and no async code.

#[cfg(feature = "uniffi")]
mod bindings;
mod model;
mod order;
mod recurrence;
mod rules;
mod sync;

pub use model::*;
pub use order::*;
pub use recurrence::*;
pub use rules::*;
pub use sync::*;

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();
