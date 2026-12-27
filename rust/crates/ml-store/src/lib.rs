//! What outlives the process: sessions with their transcripts and events, leases, the
//! journal of actions, trajectories, and output that was too long to show.
//!
//! Whatever is written here has passed the secret masker, and the types say so.

pub mod journal;
pub mod spill;
pub mod state;
pub mod trajectory;

mod features;
mod files;
mod inspect;
mod schema;
mod sqlite;

#[cfg(test)]
mod contracts;
#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod support;

pub use journal::{Action, Journal, JournalError, Status};
pub use spill::{Spill, Spilled};
pub use state::{ApprovalRow, SessionRow, Store, StoreError, StoredEvents};
pub use trajectory::{Trajectories, TrajectoryError, TrajectoryId};
