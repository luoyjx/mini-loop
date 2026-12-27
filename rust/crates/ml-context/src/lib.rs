//! What the model is shown. Pure functions: messages and text go in, messages and text
//! come out. Whoever calls them reads the files and talks to the provider.
//!
//! Messages are never changed in place. A function that shortens a transcript returns a
//! new list, in which every message that stayed is the same `Arc` as before.

pub mod cache;
pub mod instructions;
pub mod meter;
pub mod prompt;
pub mod retain;
pub mod shrink;
pub mod summary;
pub mod todo;

mod clip;

use std::sync::Arc;

use ml_protocol::{Content, Json, Message, message};

/// A transcript, or a part of one.
pub type Messages = Vec<Arc<Message>>;

fn estimated_tokens(messages: &[Arc<Message>]) -> usize {
    message::estimated_tokens(messages.iter().map(AsRef::as_ref))
}

/// Sets a field of one block of a message. Whoever else holds the message keeps it as it
/// was.
fn set_field(message: &mut Arc<Message>, block: usize, key: &str, value: impl Into<Json>) {
    if let Content::Blocks(blocks) = &mut Arc::make_mut(message).content {
        blocks[block] = blocks[block].clone().with(key, value);
    }
}
