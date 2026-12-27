//! What a tool call may do. No I/O: every function here answers from its arguments, and
//! asking a human is left to whoever implements [`Overseer`].

pub mod catalog;
pub mod fingerprint;
pub mod gate;
pub mod grant;
pub mod stuck;
pub mod tool;

pub use catalog::Catalog;
pub use gate::{Admitted, Gate, Mode, Overseer, Rule, Ruling, Situation, Verdict};
pub use grant::Grant;
pub use tool::{Risk, SubagentRole, ToolSpec};

/// Whether a call to `tool` runs a shell command, which it has under `command`.
fn is_shell(tool: &str) -> bool {
    matches!(tool, "bash" | "background_run")
}

/// The command of a shell call. An argument that is not a string never runs.
fn command(call: &ml_protocol::ToolCall) -> &str {
    call.str("command").unwrap_or("")
}
