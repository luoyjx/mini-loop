//! One session at a time: its model, a client that sees everything, and a check that a
//! provider would accept the conversation.

use std::sync::Arc;

use ml_protocol::{Block, Content, Json, Message, Role, RunContext};
use ml_provider::scripted::Scripted;
use ml_runtime::{Frame, NewSession, Runtime, Session, TurnError, Watcher};

use super::{LONG, Lab, anonymous, received};

/// What a provider objects to in the form of a conversation, if anything. It begins with
/// the user, no message is empty, every call is answered exactly once and at once in the
/// next message, before anything else that this says, and nothing else is answered.
pub fn objection(messages: &[Arc<Message>]) -> Option<String> {
    if messages
        .first()
        .is_none_or(|first| first.role != Role::User)
    {
        return Some("the first message is not from the user".to_owned());
    }
    let ids = |at: usize, kind: &str, field: &str| {
        let blocks = messages.get(at).map_or(&[][..], |message| message.blocks());
        let blocks = blocks.iter().filter(|block| block.kind() == kind);
        let ids = blocks.map(|block| block.as_object().str(field).unwrap_or("").to_owned());
        let mut ids: Vec<String> = ids.collect();
        ids.sort();
        ids
    };
    let silent = |text: &str| text.trim().is_empty();
    messages.iter().enumerate().find_map(|(at, message)| {
        let blocks = message.blocks();
        let is_empty = match &message.content {
            Content::Text(text) => silent(text),
            Content::Blocks(_) => blocks.iter().all(|block| block.kind() == "thinking"),
        };
        let unsigned = |block: &Block| {
            let signature = block.as_object().str("signature");
            block.kind() == "thinking" && signature.is_none_or(str::is_empty)
        };
        let asked = match message.role {
            Role::User if at > 0 => ids(at - 1, "tool_use", "id"),
            _ => Vec::new(),
        };
        let answers = ids(at, "tool_result", "tool_use_id");
        let mut others = blocks.iter().skip(answers.len());
        let problem = if is_empty {
            "says nothing"
        } else if blocks.iter().filter_map(Block::as_text).any(silent) {
            "has a text without a word"
        } else if blocks.iter().any(unsigned) {
            "has reasoning without its signature"
        } else if answers != asked {
            return Some(format!(
                "message {at} answers {answers:?}, but {asked:?} was called"
            ));
        } else if others.any(|block| block.kind() == "tool_result") {
            "says something before its answers"
        } else if at + 1 == messages.len() && !ids(at, "tool_use", "id").is_empty() {
            "is the last one, and nobody answers its calls"
        } else {
            return None;
        };
        Some(format!("message {at} {problem}"))
    })
}

/// A session, the model that a test has written for it, and a client.
pub struct Bench {
    pub provider: Arc<Scripted>,
    pub runtime: Runtime,
    pub session: Arc<Session>,
    pub watcher: Watcher,
}

impl Bench {
    pub fn new(lab: &Lab, provider: Scripted) -> Bench {
        Bench::with(lab, provider, anonymous())
    }

    pub fn with(lab: &Lab, provider: Scripted, new: NewSession) -> Bench {
        let provider = Arc::new(provider);
        let runtime = lab.runtime_with(provider.clone());
        let session = runtime.create(new).unwrap();
        Bench {
            provider,
            runtime,
            watcher: session.watch(false),
            session,
        }
    }

    /// Runs a turn to its end.
    pub fn run(&self, message: &str) -> Result<String, TurnError> {
        let turn = self.session.submit(message, RunContext::untrusted())?;
        turn.wait_for(LONG).expect("the turn never ended")
    }

    /// What the client got since the last time.
    pub fn events(&self) -> Vec<Frame> {
        received(&self.watcher)
    }

    /// The conversation of every request, without the marks for the cache.
    pub fn shown(&self) -> Vec<Vec<Arc<Message>>> {
        let plain = |message: &Arc<Message>| {
            let mut message = Message::clone(message);
            if let Content::Blocks(blocks) = &mut message.content {
                for block in blocks {
                    let mut fields = block.as_object().clone();
                    fields.remove("cache_control");
                    *block = Block::from_json(Json::from(fields)).unwrap();
                }
            }
            Arc::new(message)
        };
        let requests = self.provider.requests();
        let shown = requests
            .iter()
            .map(|request| request.messages.iter().map(plain));
        shown.map(Iterator::collect).collect()
    }

    /// Checks that a provider accepts every request that was made, and that whatever
    /// happened, one more turn is accepted as well.
    pub fn check(&self) {
        let before = self.provider.requests().len();
        // It may fail, but not because of the form of the request.
        let _ = self.run("and now?");
        let shown = self.shown();
        assert!(shown.len() > before, "the model was not asked again");
        for (at, shown) in shown.iter().enumerate() {
            assert_eq!(objection(shown), None, "request {at}: {shown:#?}");
        }
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.runtime.stop();
    }
}
