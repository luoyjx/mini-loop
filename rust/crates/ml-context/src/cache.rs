//! Where a request marks the places up to which the provider may cache it.
//!
//! The provider caches a request by its beginning. From each mark it looks back a limited
//! number of blocks for what it already has, and one round with many tool calls can add
//! more than that. So the marks keep a distance that is within reach of each other, and
//! do not just sit on the newest messages.

use std::sync::Arc;

use ml_protocol::{Content, Json, Message, Role, object};

use crate::{Messages, set_field};

/// How many marks the provider accepts in one request.
const MARKS: usize = 4;
/// Blocks from one mark to the next. The provider looks back 20 blocks.
const DISTANCE: usize = 15;

/// The system prompt and the messages of a request with cache breakpoints: one on the
/// system prompt, which covers the tools as well, and the rest on the messages. An empty
/// system prompt stays an empty string.
pub fn annotate(system: &str, messages: &[Arc<Message>]) -> (Json, Messages) {
    let control = Json::from(object! {"type" => "ephemeral"});
    let mut left = MARKS;
    let mut prompt = Json::from(system);
    if !system.is_empty() {
        let block = object! {"type" => "text", "text" => system, "cache_control" => &control};
        prompt = Json::from(vec![Json::from(block)]);
        left -= 1;
    }
    let mut messages = messages.to_vec();
    // The newest block that can have a mark gets one.
    let mut passed = DISTANCE;
    for message in messages.iter_mut().rev() {
        let blocks = match &message.content {
            Content::Text(_) => 1,
            Content::Blocks(blocks) => blocks.len(),
        };
        // The model's own blocks go back to the provider exactly as they came, and text
        // without a block has no place for a mark.
        if message.role == Role::Assistant || message.blocks().is_empty() {
            passed += blocks;
            continue;
        }
        for block in (0..blocks).rev() {
            if passed < DISTANCE || left == 0 {
                passed += 1;
                continue;
            }
            set_field(message, block, "cache_control", &control);
            passed = 0;
            left -= 1;
        }
    }
    (prompt, messages)
}

#[cfg(test)]
mod tests {
    use ml_protocol::{Block, Object};

    use super::*;

    fn texts(count: usize) -> Vec<Block> {
        (0..count).map(|_| Block::text("t")).collect()
    }

    /// The marked blocks, as numbers of the message and of the block in it.
    fn marks(system: &str, messages: &[Arc<Message>]) -> Vec<(usize, usize)> {
        let (_, marked) = annotate(system, messages);
        let mut marks = Vec::new();
        for (at, message) in marked.iter().enumerate() {
            for (nth, block) in message.blocks().iter().enumerate() {
                if block.as_object().contains_key("cache_control") {
                    marks.push((at, nth));
                }
            }
        }
        for (at, (old, new)) in messages.iter().zip(&marked).enumerate() {
            let marked = marks.iter().any(|(message, _)| *message == at);
            assert_eq!(Arc::ptr_eq(old, new), !marked, "{at}");
        }
        marks
    }

    #[test]
    fn marks_are_fifteen_blocks_apart() {
        let results = [Arc::new(Message::user(texts(60)))];
        assert_eq!(marks("s", &results), [(0, 27), (0, 43), (0, 59)]);
        assert_eq!(marks("", &results), [(0, 11), (0, 27), (0, 43), (0, 59)]);
        for (between, count) in [(14, 1), (15, 2)] {
            let messages = [
                Arc::new(Message::user(texts(1))),
                Arc::new(Message::assistant(texts(between - 1))),
                Arc::new(Message::user("plain text is one block")),
                Arc::new(Message::user(texts(1))),
            ];
            assert_eq!(marks("s", &messages).len(), count, "{between}");
        }
    }

    #[test]
    fn only_blocks_of_the_user_role_are_marked() {
        let messages = [
            Arc::new(Message::user(texts(2))),
            Arc::new(Message::user(Vec::new())),
            Arc::new(Message::assistant(texts(40))),
            Arc::new(Message::user("plain")),
        ];
        assert_eq!(marks("s", &messages), [(0, 1)]);
        assert_eq!(marks("s", &messages[1..]), []);
        assert_eq!(marks("s", &[]), []);
    }

    #[test]
    fn a_mark_is_the_last_field_of_its_block() {
        let result = Block::tool_result("t", "x");
        let (prompt, messages) = annotate("be brief", &[Arc::new(Message::user(vec![result]))]);
        assert_eq!(
            prompt.write(ml_protocol::Style::COMPACT),
            r#"[{"type":"text","text":"be brief","cache_control":{"type":"ephemeral"}}]"#
        );
        let block: &Object = messages[0].blocks()[0].as_object();
        assert_eq!(
            block.write(ml_protocol::Style::COMPACT),
            r#"{"type":"tool_result","tool_use_id":"t","content":"x","cache_control":{"type":"ephemeral"}}"#
        );
        assert_eq!(annotate("", &[]).0, Json::from(""));
    }
}
