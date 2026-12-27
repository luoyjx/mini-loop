//! Talking to a model.
//!
//! A [`Provider`] sends one request. [`Caller`] is what the rest of the program uses: it
//! waits for a free place, asks the budget, sends, and recovers from what can be recovered.

pub mod budget;
pub mod caller;
pub mod http;
pub mod scripted;
pub mod wire;

mod error;
mod progress;

use std::sync::Arc;

use ml_protocol::{Block, CancelToken, Json, Message, Object, Usage};

pub use budget::{Budget, ModelPermit};
pub use caller::{CallError, Caller, Host};
pub use error::{ErrorKind, ProviderError};

/// One request to a model.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// The model.
    pub model: String,
    /// The most tokens that the reply may have.
    pub max_tokens: u64,
    /// The system prompt: text, or a list of text blocks.
    pub system: Option<Json>,
    /// The conversation.
    pub messages: Vec<Arc<Message>>,
    /// The tool definitions: a list. `None` leaves the field out.
    pub tools: Option<Json>,
}

/// The whole reply to a request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    /// The provider's id for it.
    pub id: Option<String>,
    /// The model that answered. A compatible endpoint may serve another than was asked for.
    pub model: Option<String>,
    /// What it says.
    pub content: Vec<Block>,
    /// Why it ended.
    pub stop_reason: Option<String>,
    /// What it used, if the provider said so.
    pub usage: Option<Usage>,
}

/// A piece of a reply that is still being written. Only for showing: what counts is the
/// whole reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delta<'a> {
    /// Text of the answer.
    Text(&'a str),
    /// Text of the reasoning before it.
    Thinking(&'a str),
}

/// Something that answers requests.
pub trait Provider: Send + Sync {
    /// Sends `request` once and waits for the whole reply, passing on pieces of it.
    ///
    /// It takes a [`ModelPermit`] so that no request can be sent without asking the budget.
    /// If the work is told to stop, it ends the connection and returns
    /// [`ErrorKind::Cancelled`].
    fn send(
        &self,
        permit: &ModelPermit<'_>,
        request: &Request,
        progress: &mut dyn FnMut(Delta<'_>),
        cancel: &CancelToken,
    ) -> Result<Reply, ProviderError>;

    /// Who answers and where, without credentials.
    fn describe(&self) -> Object;
}
