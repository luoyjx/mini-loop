//! Messages and content blocks.
//!
//! A block keeps every field it came with, known or not. The provider rejects a
//! `thinking` block that comes back without its signature, and the list of block types
//! only grows, so the default is to preserve.

use std::fmt;

use crate::json::{Json, Object, Style};
use crate::object;

/// Who a message is from, as far as the provider is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The person, a tool result, or the harness.
    User,
    /// The model.
    Assistant,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }
}

/// What a message says.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// Plain text.
    Text(String),
    /// Text, tool calls, tool results and whatever else the provider defines.
    Blocks(Vec<Block>),
}

/// One entry of a transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// Who it is from.
    pub role: Role,
    /// What it says.
    pub content: Content,
    /// Fields that this program does not know.
    rest: Object,
}

/// A stored value that is not a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotAMessage(&'static str);

impl fmt::Display for NotAMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a message: {}", self.0)
    }
}

impl std::error::Error for NotAMessage {}

impl Message {
    /// A message from the user role.
    pub fn user(content: impl Into<Content>) -> Message {
        Message {
            role: Role::User,
            content: content.into(),
            rest: Object::new(),
        }
    }

    /// A message from the assistant role.
    pub fn assistant(content: impl Into<Content>) -> Message {
        Message {
            role: Role::Assistant,
            content: content.into(),
            rest: Object::new(),
        }
    }

    /// Reads a message, keeping unknown fields.
    pub fn from_json(value: Json) -> Result<Message, NotAMessage> {
        let Json::Object(mut rest) = value else {
            return Err(NotAMessage("not an object"));
        };
        let role = match rest.remove("role").as_ref().and_then(Json::as_str) {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => return Err(NotAMessage("no known role")),
        };
        let content = match rest.remove("content") {
            Some(Json::Str(text)) => Content::Text(text),
            Some(Json::Array(items)) => Content::Blocks(
                items
                    .into_iter()
                    .map(Block::from_json)
                    .collect::<Result<_, _>>()?,
            ),
            _ => return Err(NotAMessage("no content")),
        };
        Ok(Message {
            role,
            content,
            rest,
        })
    }

    /// The message as it is stored and sent.
    pub fn to_json(&self) -> Json {
        let mut object = object! {"role" => self.role.name(), "content" => &self.content};
        for (key, value) in self.rest.iter() {
            object.insert(key, value.clone());
        }
        Json::Object(object)
    }

    /// The blocks, of which plain text has none.
    pub fn blocks(&self) -> &[Block] {
        match &self.content {
            Content::Text(_) => &[],
            Content::Blocks(blocks) => blocks,
        }
    }

    /// The ids of the tool calls in this message, if the model made any.
    pub fn tool_use_ids(&self) -> impl Iterator<Item = &str> {
        let blocks = if self.role == Role::Assistant {
            self.blocks()
        } else {
            &[]
        };
        blocks
            .iter()
            .filter_map(Block::tool_use)
            .map(|call| call.id)
            .filter(|id| !id.is_empty())
    }

    /// Whether this answers tool calls.
    pub fn has_tool_results(&self) -> bool {
        self.role == Role::User
            && self
                .blocks()
                .iter()
                .any(|block| block.kind() == "tool_result")
    }
}

impl From<&str> for Content {
    fn from(text: &str) -> Content {
        Content::Text(text.to_owned())
    }
}

impl From<String> for Content {
    fn from(text: String) -> Content {
        Content::Text(text)
    }
}

impl From<Vec<Block>> for Content {
    fn from(blocks: Vec<Block>) -> Content {
        Content::Blocks(blocks)
    }
}

impl From<&Content> for Json {
    fn from(content: &Content) -> Json {
        match content {
            Content::Text(text) => Json::from(text),
            Content::Blocks(blocks) => blocks.iter().map(|block| block.0.clone()).collect(),
        }
    }
}

/// One content block.
#[derive(Clone, Debug, PartialEq)]
pub struct Block(Object);

/// A tool call as the model wrote it.
#[derive(Clone, Copy, Debug)]
pub struct ToolUse<'a> {
    /// The id that the result has to carry. Empty if the provider sent none.
    pub id: &'a str,
    /// The tool.
    pub name: &'a str,
    /// The arguments. Meant to be an object, which a model does not always respect.
    pub input: &'a Json,
}

impl Block {
    /// Text.
    pub fn text(text: impl Into<String>) -> Block {
        Block(object! {"type" => "text", "text" => text.into()})
    }

    /// A tool call.
    pub fn new_tool_use(id: &str, name: &str, input: Object) -> Block {
        Block(object! {"type" => "tool_use", "id" => id, "name" => name, "input" => input})
    }

    /// The answer to a tool call.
    pub fn tool_result(tool_use_id: &str, content: impl Into<String>) -> Block {
        Block(
            object! {"type" => "tool_result", "tool_use_id" => tool_use_id, "content" => content.into()},
        )
    }

    /// Reads a block, whatever its type.
    pub fn from_json(value: Json) -> Result<Block, NotAMessage> {
        match value {
            Json::Object(object) => Ok(Block(object)),
            _ => Err(NotAMessage("a block that is not an object")),
        }
    }

    /// The fields.
    pub fn as_object(&self) -> &Object {
        &self.0
    }

    /// The same block with one field set.
    pub fn with(mut self, key: &str, value: impl Into<Json>) -> Block {
        self.0.insert(key, value);
        self
    }

    /// The type, or nothing if the block does not say.
    pub fn kind(&self) -> &str {
        self.0.str("type").unwrap_or("")
    }

    /// The text of a text block.
    pub fn as_text(&self) -> Option<&str> {
        if self.kind() == "text" {
            self.0.str("text")
        } else {
            None
        }
    }

    /// The tool call, if this block is one.
    pub fn tool_use(&self) -> Option<ToolUse<'_>> {
        let field = |key| self.0.str(key).unwrap_or("");
        let input = self.0.get("input").unwrap_or(&Json::Null);
        (self.kind() == "tool_use").then(|| ToolUse {
            id: field("id"),
            name: field("name"),
            input,
        })
    }
}

/// A guess at how many tokens these messages take: a quarter of the characters of their
/// JSON text.
///
/// It is off by up to three times in either direction, depending on the kind of text. Use
/// what the provider counted where there is such a number.
pub fn estimated_tokens<'a>(messages: impl IntoIterator<Item = &'a Message>) -> usize {
    // What `len(json.dumps(messages)) // 4` counts. The text is ASCII, so its bytes are
    // characters, and between two messages stand a comma and a space.
    let sizes = messages
        .into_iter()
        .map(|message| message.to_json().write(Style::PYTHON).len() + 2);
    sizes.sum::<usize>().max(2) / 4
}

/// The text blocks of a reply, put together.
pub fn joined_text(blocks: &[Block]) -> String {
    blocks.iter().filter_map(Block::as_text).collect()
}

/// A tool call whose arguments are an object.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    /// The id that the result has to carry. Empty if the provider sent none.
    pub id: String,
    /// The tool.
    pub name: String,
    /// The arguments.
    pub input: Object,
}

impl ToolCall {
    /// The call, or `None` if the arguments are neither an object nor absent.
    pub fn from_use(call: ToolUse<'_>) -> Option<ToolCall> {
        let input = match call.input {
            Json::Object(input) => input.clone(),
            Json::Null => Object::new(),
            _ => return None,
        };
        Some(ToolCall {
            id: call.id.to_owned(),
            name: call.name.to_owned(),
            input,
        })
    }

    /// The argument `key` if it is a string.
    pub fn str(&self, key: &str) -> Option<&str> {
        self.input.str(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(text: &str) -> String {
        Message::from_json(Json::parse(text).unwrap())
            .unwrap()
            .to_json()
            .write(Style::PYTHON)
    }

    #[test]
    fn unknown_fields_and_blocks_survive() {
        for text in [
            r#"{"role": "user", "content": "hi"}"#,
            r#"{"role": "user", "content": "hi", "id": 7}"#,
            r#"{"role": "assistant", "content": [{"type": "thinking", "thinking": "", "signature": "s=="}, {"new": null}]}"#,
            r#"{"role": "assistant", "content": []}"#,
        ] {
            assert_eq!(round_trip(text), text);
        }
    }

    #[test]
    fn what_is_not_a_message_is_refused() {
        for text in [
            r#""hi""#,
            r#"{"content": "x"}"#,
            r#"{"role": "system", "content": "x"}"#,
            r#"{"role": "user"}"#,
            r#"{"role": "user", "content": null}"#,
            r#"{"role": "user", "content": ["x"]}"#,
        ] {
            assert!(
                Message::from_json(Json::parse(text).unwrap()).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn tool_calls_are_found_only_where_the_model_speaks() {
        let blocks = vec![
            Block::text("a"),
            Block::new_tool_use("t1", "bash", Object::new()),
            Block::text("b"),
            Block::new_tool_use("", "bash", Object::new()),
        ];
        assert_eq!(joined_text(&blocks), "ab");
        assert_eq!(
            Message::assistant(blocks.clone())
                .tool_use_ids()
                .collect::<Vec<_>>(),
            ["t1"]
        );
        assert_eq!(Message::user(blocks).tool_use_ids().count(), 0);
        assert!(Message::user(vec![Block::tool_result("t1", "ok")]).has_tool_results());
    }

    #[test]
    fn the_estimate_is_a_quarter_of_the_json_text() {
        // len(json.dumps([{"role": "user", "content": "é"}] * n)) for n = 0, 1, 2.
        let message = Message::user("é");
        for (count, length) in [(0, 2), (1, 39), (2, 78)] {
            assert_eq!(
                estimated_tokens(std::iter::repeat_n(&message, count)),
                length / 4
            );
        }
    }

    #[test]
    fn arguments_are_an_object_or_absent() {
        let call = |input: Json| {
            let block = Block::new_tool_use("t", "x", Object::new()).with("input", input);
            ToolCall::from_use(block.tool_use().unwrap())
        };
        assert_eq!(call(Json::Null).unwrap().input, Object::new());
        assert_eq!(
            call(Json::from(object! {"path" => "a"}))
                .unwrap()
                .str("path"),
            Some("a")
        );
        assert_eq!(call(Json::from(vec![Json::from(1)])), None);
        assert_eq!(call(Json::from("x")), None);
    }
}
