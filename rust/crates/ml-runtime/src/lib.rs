//! Sessions, turns, subagents and approvals: what holds the other crates together.

pub mod approvals;
pub mod benchmark;
pub mod builtins;
mod coordination;
pub mod extensions;
mod knowledge;
pub mod paths;
pub mod record;
pub mod runtime;
pub mod session;
pub mod settings;
pub mod tool;
pub mod transcript;
mod workflows;

mod agent;
mod assistant;
mod background;
mod call;
mod compact;
mod guardian;
mod instructions;
mod labels;
mod model;
pub(crate) mod proactive;
mod subagent;

pub use approvals::{Answer, Approvals};
pub use record::{CaughtUp, Frame, Watcher};
pub use runtime::{NewSession, Parts, Refusal, Runtime};
pub use session::{Session, Turn, TurnError};
pub use settings::Settings;
pub use tool::{Effect, Outcome, Tool, ToolContext, Toolbox};
