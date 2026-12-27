//! The hashes by which a tool call is recognised.
//!
//! The Python runtime writes the same ones into the same database, so both are over text
//! that must match it byte for byte.

use ml_protocol::{ActionId, Json, MessageId, Object, SessionId, Style, ToolCall, ids, sha256};

/// Names a tool call. A restarted process that sees the same call again gets the same
/// name and finds what became of it.
///
/// The arguments are not part of it: running the tests again after a change is a new
/// call with an id of its own. A call to which the provider gave no id cannot be
/// recognised and gets a random name.
pub fn action_id(session: &SessionId, message: &MessageId, call: &ToolCall) -> ActionId {
    if call.id.is_empty() {
        return ActionId::new(format!("act_{}", ids::random_hex(16)));
    }
    let identity = [session.as_str(), message.as_str(), &call.id, &call.name].join("\0");
    ActionId::new(format!("act_{}", sha256::hex(identity)))
}

/// Shows whether a call that is replayed under the same name has the same arguments.
pub fn input_hash(input: &Object) -> String {
    sha256::hex(input.write(Style::CANONICAL))
}

/// A short key for telling whether two inputs or outputs are the same.
pub(crate) fn step_hash(value: &Json) -> String {
    sha256::hex(value.write(Style::UNICODE.sorted()))[..16].to_owned()
}
