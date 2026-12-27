//! The request body and the event stream of the messages API, without any I/O.

mod partial;

use ml_protocol::{Block, Json, Object, Usage, object};

use crate::{Delta, ErrorKind, ProviderError, Reply, Request};

/// The body of a request, with `"stream": true`.
pub fn body(request: &Request) -> Object {
    let messages: Json = request.messages.iter().map(|it| it.to_json()).collect();
    let mut body = object! {
        "max_tokens" => request.max_tokens, "messages" => messages, "model" => &request.model,
    };
    if let Some(system) = &request.system {
        body.insert("system", system);
    }
    if let Some(tools) = &request.tools {
        body.insert("tools", tools);
    }
    body.insert("stream", true);
    body
}

/// Puts a reply together from the bytes of an event stream.
#[derive(Debug, Default)]
pub struct Stream {
    /// The beginning of a line, up to where the bytes stopped.
    line: Vec<u8>,
    /// Whether the last line ended with a carriage return. A line feed after it is part of
    /// the same line end.
    after_return: bool,
    /// The name of the event that is being read.
    event: Vec<u8>,
    /// Its data.
    data: Vec<u8>,
    draft: Option<Draft>,
    complete: bool,
}

/// A reply that is being written.
#[derive(Debug, Default)]
struct Draft {
    /// Everything but the content.
    reply: Reply,
    blocks: Vec<OpenBlock>,
}

#[derive(Debug)]
struct OpenBlock {
    fields: Object,
    /// The JSON text of a tool call's arguments, as far as it is there.
    arguments: String,
}

impl Stream {
    /// Takes the next bytes, wherever they are cut, and passes on the pieces that they
    /// complete.
    pub fn push(
        &mut self,
        mut bytes: &[u8],
        progress: &mut dyn FnMut(Delta<'_>),
    ) -> Result<(), ProviderError> {
        while !self.complete && !bytes.is_empty() {
            if std::mem::take(&mut self.after_return)
                && let Some(rest) = bytes.strip_prefix(b"\n")
            {
                bytes = rest;
                continue;
            }
            let end = bytes.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
            let Some(end) = end else {
                self.line.extend_from_slice(bytes);
                break;
            };
            self.line.extend_from_slice(&bytes[..end]);
            self.after_return = bytes[end] == b'\r';
            bytes = &bytes[end + 1..];
            let line = std::mem::take(&mut self.line);
            self.take_line(&line, progress)?;
        }
        Ok(())
    }

    /// Whether the reply has ended, so that nothing after it needs to be read.
    pub(crate) fn is_complete(&self) -> bool {
        self.complete
    }

    /// The reply, once the stream has ended. A stream that broke off is an error.
    pub fn finish(self) -> Result<Reply, ProviderError> {
        if !self.complete {
            return Err(ProviderError::new(
                ErrorKind::Unavailable,
                "the reply broke off before its end",
            ));
        }
        let Some(Draft { mut reply, blocks }) = self.draft else {
            return Err(malformed("the reply has no beginning"));
        };
        for OpenBlock {
            mut fields,
            arguments,
        } in blocks
        {
            if !arguments.is_empty() {
                let input = partial::parse(&arguments).map_err(|error| {
                    malformed(format!("the arguments of a tool call are {error}"))
                })?;
                fields.insert("input", input);
            }
            let block = Block::from_json(Json::Object(fields));
            reply
                .content
                .push(block.map_err(|error| malformed(error.to_string()))?);
        }
        Ok(reply)
    }

    fn take_line(
        &mut self,
        line: &[u8],
        progress: &mut dyn FnMut(Delta<'_>),
    ) -> Result<(), ProviderError> {
        if line.is_empty() {
            let event = std::mem::take(&mut self.event);
            let data = std::mem::take(&mut self.data);
            return self.take_event(&event, &data, progress);
        }
        let colon = line.iter().position(|byte| *byte == b':');
        let (field, value) = match colon {
            Some(at) => (&line[..at], &line[at + 1..]),
            None => (line, &line[line.len()..]),
        };
        let value = value.strip_prefix(b" ").unwrap_or(value);
        match field {
            b"event" => self.event = value.to_vec(),
            b"data" => {
                self.data.extend_from_slice(value);
                self.data.push(b'\n');
            }
            // A comment, whose field has no name, or a field that says nothing about the
            // reply.
            _ => {}
        }
        Ok(())
    }

    fn take_event(
        &mut self,
        name: &[u8],
        data: &[u8],
        progress: &mut dyn FnMut(Delta<'_>),
    ) -> Result<(), ProviderError> {
        match name {
            b"error" => return Err(ProviderError::reported(None, data, None)),
            b"message_stop" => {
                self.complete = true;
                return Ok(());
            }
            b"message_start"
            | b"content_block_start"
            | b"content_block_delta"
            | b"message_delta" => {}
            // The end of a block changes nothing. A name that is not known here may not
            // stop the reply.
            _ => return Ok(()),
        }
        let data = match Json::parse_bytes(data) {
            Ok(Json::Object(data)) => data,
            Ok(_) => return Err(malformed("an event is not an object")),
            Err(error) => return Err(malformed(format!("an event is {error}"))),
        };
        match (&mut self.draft, name) {
            (None, b"message_start") => self.draft = Some(Draft::start(data)?),
            (None, _) => return Err(malformed("the reply does not begin with message_start")),
            (Some(draft), b"content_block_start") => draft.open_block(data)?,
            (Some(draft), b"content_block_delta") => draft.continue_block(&data, progress)?,
            (Some(draft), b"message_delta") => draft.end(data),
            // A second beginning is ignored, as the provider's SDK does.
            (Some(_), _) => {}
        }
        Ok(())
    }
}

impl Draft {
    fn start(mut data: Object) -> Result<Draft, ProviderError> {
        let Some(Json::Object(mut message)) = data.remove("message") else {
            return Err(malformed("message_start has no message"));
        };
        let mut draft = Draft::default();
        if let Some(Json::Array(blocks)) = message.remove("content") {
            for block in blocks {
                draft.open_block(object! {"content_block" => block})?;
            }
        }
        if let Some(Json::Object(usage)) = message.remove("usage") {
            draft.reply.usage = Some(Usage(usage));
        }
        let text = |key| message.str(key).map(str::to_owned);
        draft.reply.id = text("id");
        draft.reply.model = text("model");
        draft.reply.stop_reason = text("stop_reason");
        Ok(draft)
    }

    fn open_block(&mut self, mut data: Object) -> Result<(), ProviderError> {
        let Some(Json::Object(fields)) = data.remove("content_block") else {
            return Err(malformed("a content block is not an object"));
        };
        self.blocks.push(OpenBlock {
            fields,
            arguments: String::new(),
        });
        Ok(())
    }

    fn continue_block(
        &mut self,
        data: &Object,
        progress: &mut dyn FnMut(Delta<'_>),
    ) -> Result<(), ProviderError> {
        let index = data.get("index").and_then(Json::as_u64);
        let block = index.and_then(|index| self.blocks.get_mut(usize::try_from(index).ok()?));
        let (Some(block), Some(delta)) = (block, data.get("delta").and_then(Json::as_object))
        else {
            return Err(malformed("a piece belongs to no content block"));
        };
        let piece = |key| delta.str(key).unwrap_or("");
        match delta.str("type").unwrap_or("") {
            "text_delta" => {
                append(&mut block.fields, "text", piece("text"));
                progress(Delta::Text(piece("text")));
            }
            "thinking_delta" => {
                append(&mut block.fields, "thinking", piece("thinking"));
                progress(Delta::Thinking(piece("thinking")));
            }
            "signature_delta" => {
                block.fields.insert("signature", piece("signature"));
            }
            "citations_delta" => {
                let citation = delta.get("citation").cloned().unwrap_or(Json::Null);
                match block.fields.get_mut("citations") {
                    Some(Json::Array(citations)) => citations.push(citation),
                    _ => {
                        block.fields.insert("citations", vec![citation]);
                    }
                }
            }
            "input_json_delta" => block.arguments.push_str(piece("partial_json")),
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, mut data: Object) {
        let reason = data.get("delta").and_then(|delta| delta.get("stop_reason"));
        self.reply.stop_reason = reason.and_then(Json::as_str).map(str::to_owned);
        // Counts are totals so far, not additions. Those that did not change may be left
        // out or null.
        if let Some(Json::Object(counted)) = data.remove("usage") {
            let usage = self.reply.usage.get_or_insert_default();
            for (key, value) in counted {
                if !value.is_null() {
                    usage.0.insert(key, value);
                }
            }
        }
    }
}

/// Adds `piece` to a string field.
fn append(fields: &mut Object, key: &str, piece: &str) {
    match fields.get_mut(key) {
        Some(Json::Str(text)) => text.push_str(piece),
        _ => {
            fields.insert(key, piece);
        }
    }
}

/// What arrived is no reply. Asking again would cost as much and most likely bring the same.
fn malformed(message: impl Into<String>) -> ProviderError {
    ProviderError::new(ErrorKind::Other, message)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ml_protocol::Message;
    use ml_protocol::json::Style;

    use super::*;

    /// What became of a stream, and the pieces that it passed on.
    type Outcome = (Result<Reply, ProviderError>, Vec<(bool, String)>);

    fn read<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> Outcome {
        let mut pieces = Vec::new();
        let mut progress = |piece: Delta<'_>| {
            pieces.push(match piece {
                Delta::Text(text) => (true, text.to_owned()),
                Delta::Thinking(text) => (false, text.to_owned()),
            });
        };
        let mut stream = Stream::default();
        for part in parts {
            if let Err(error) = stream.push(part, &mut progress) {
                return (Err(error), pieces);
            }
        }
        (stream.finish(), pieces)
    }

    fn event(name: &str, data: &str) -> String {
        format!("event: {name}\ndata: {data}\n\n")
    }

    fn delta(index: usize, fields: &str) -> String {
        let data = format!(r#"{{"index":{index},"delta":{{{fields}}}}}"#);
        event("content_block_delta", &data)
    }

    fn start(index: usize, block: &str) -> String {
        let data = format!(r#"{{"index":{index},"content_block":{block}}}"#);
        event("content_block_start", &data)
    }

    /// One of everything.
    fn everything() -> String {
        [
            ": a comment\n\n",
            &event("message_start", r#"{"message":{"id":"msg_1","model":"served","content":[],"stop_reason":null,"usage":{"input_tokens":25,"output_tokens":1,"service_tier":"standard"}}}"#),
            &start(0, r#"{"type":"thinking","thinking":"","signature":""}"#),
            &delta(0, r#""type":"thinking_delta","thinking":"let me 界""#),
            &delta(0, r#""type":"thinking_delta","thinking":" see""#),
            &delta(0, r#""type":"signature_delta","signature":"signed==""#),
            &event("content_block_stop", r#"{"index":0}"#),
            &event("ping", "not even JSON"),
            &start(1, r#"{"type":"redacted_thinking","data":"opaque"}"#),
            &start(2, r#"{"type":"text","text":"","extra":{"kept":[1,2.0]}}"#),
            "event: content_block_delta\r\ndata: {\"index\":2,\r\ndata: \"delta\":{\"type\":\"text_delta\",\r\ndata: \"text\":\"h\u{e9}\u{1f642}\"}}\r\n\r\n",
            &delta(2, r#""type":"text_delta","text":"llo\nyou""#),
            &delta(2, r#""type":"citations_delta","citation":{"cited_text":"q","n":1}"#),
            &delta(2, r#""type":"citations_delta","citation":{"cited_text":"r","n":2}"#),
            &event("something_new", r#"{"index":99}"#),
            &start(3, r#"{"type":"tool_use","id":"t1","name":"bash","input":{},"caller":{"type":"direct"}}"#),
            &delta(3, r#""type":"input_json_delta","partial_json":"""#),
            &delta(3, r#""type":"input_json_delta","partial_json":"{\"command\": \"ec""#),
            &delta(3, r#""type":"input_json_delta","partial_json":"ho 界\"}""#),
            &start(4, r#"{"type":"future_block","payload":{"deep":[null]}}"#),
            &delta(4, r#""type":"future_delta","value":1"#),
            "id: 7\nretry: 3\nevent: message_delta\ndata:{\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":15,\"input_tokens\":null}}\n\n",
            &event("message_stop", "{}"),
        ]
        .concat()
    }

    fn content(reply: &Reply) -> String {
        let blocks: Json = reply
            .content
            .iter()
            .map(|it| it.as_object().clone())
            .collect();
        blocks.write(Style::COMPACT)
    }

    #[test]
    fn the_body_is_what_the_sdk_sends() {
        let json = |text: &str| Json::parse(text).unwrap();
        let user = r#"{"role":"user","content":[{"type":"text","text":"héllo 😀 \"q\"\n\u2028","cache_control":{"type":"ephemeral"}}]}"#;
        let assistant = r#"{"role":"assistant","content":[{"type":"thinking","thinking":"t","signature":"s"},{"type":"tool_use","id":"t1","name":"bash","input":{"b":1.0,"a":1e16}}]}"#;
        let message = |text| Arc::new(Message::from_json(json(text)).unwrap());
        let mut request = Request {
            model: "m".into(),
            max_tokens: 8000,
            system: Some(json(
                r#"[{"type":"text","text":"sys","cache_control":{"type":"ephemeral"}}]"#,
            )),
            messages: vec![message(user), message(assistant)],
            tools: Some(json(
                r#"[{"name":"bash","description":"d","input_schema":{"type":"object","properties":{}}}]"#,
            )),
        };
        // Recorded from the SDK for Python, version 0.107.1.
        assert_eq!(
            body(&request).write(Style::COMPACT),
            "{\"max_tokens\":8000,\"messages\":[{\"role\":\"user\",\"content\":[{\"type\":\"text\",\
             \"text\":\"héllo 😀 \\\"q\\\"\\n\u{2028}\",\"cache_control\":{\"type\":\"ephemeral\"}}]},\
             {\"role\":\"assistant\",\"content\":[{\"type\":\"thinking\",\"thinking\":\"t\",\
             \"signature\":\"s\"},{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"bash\",\
             \"input\":{\"b\":1.0,\"a\":1e+16}}]}],\"model\":\"m\",\"system\":[{\"type\":\"text\",\
             \"text\":\"sys\",\"cache_control\":{\"type\":\"ephemeral\"}}],\"tools\":[{\"name\":\"bash\",\
             \"description\":\"d\",\"input_schema\":{\"type\":\"object\",\"properties\":{}}}],\
             \"stream\":true}"
        );
        (request.system, request.tools) = (None, None);
        request.messages.clear();
        assert_eq!(
            body(&request).write(Style::COMPACT),
            r#"{"max_tokens":8000,"messages":[],"model":"m","stream":true}"#
        );
    }

    #[test]
    fn a_reply_is_put_together_from_everything_that_can_come() {
        let (reply, pieces) = read([everything().as_bytes()]);
        let reply = reply.unwrap();
        assert_eq!(reply.id.as_deref(), Some("msg_1"));
        assert_eq!(reply.model.as_deref(), Some("served"));
        assert_eq!(reply.stop_reason.as_deref(), Some("tool_use"));
        assert_eq!(
            reply.usage.as_ref().unwrap().0.write(Style::COMPACT),
            r#"{"input_tokens":25,"output_tokens":15,"service_tier":"standard"}"#
        );
        assert_eq!(
            content(&reply),
            "[{\"type\":\"thinking\",\"thinking\":\"let me 界 see\",\"signature\":\"signed==\"},\
             {\"type\":\"redacted_thinking\",\"data\":\"opaque\"},\
             {\"type\":\"text\",\"text\":\"h\u{e9}\u{1f642}llo\\nyou\",\"extra\":{\"kept\":[1,2.0]},\
             \"citations\":[{\"cited_text\":\"q\",\"n\":1},{\"cited_text\":\"r\",\"n\":2}]},\
             {\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"bash\",\"input\":{\"command\":\"echo 界\"},\
             \"caller\":{\"type\":\"direct\"}},\
             {\"type\":\"future_block\",\"payload\":{\"deep\":[null]}}]"
        );
        let expected = [
            (false, "let me 界"),
            (false, " see"),
            (true, "h\u{e9}\u{1f642}"),
            (true, "llo\nyou"),
        ];
        assert_eq!(
            pieces,
            expected.map(|(text, piece)| (text, piece.to_owned()))
        );
    }

    #[test]
    fn it_does_not_matter_where_the_bytes_are_cut() {
        let text = everything();
        for text in [
            text.clone(),
            text.replace("\r\n", "\n").replace('\n', "\r\n"),
            text.replace("\r\n", "\n").replace('\n', "\r"),
        ] {
            let bytes = text.as_bytes();
            let whole = read([bytes]);
            assert_eq!(whole.0.as_ref().unwrap().content.len(), 5);
            assert_eq!(read(bytes.chunks(1)), whole);
            for at in 0..bytes.len() {
                let (first, second) = bytes.split_at(at);
                assert_eq!(read([first, second]), whole, "cut at {at}");
            }
        }
    }

    #[test]
    fn a_reply_without_its_end_is_no_reply() {
        let text = everything();
        let end = text.len() - 1;
        for at in 0..=end {
            let error = read([&text.as_bytes()[..at]]).0.unwrap_err();
            assert_eq!(
                error.kind,
                ErrorKind::Unavailable,
                "after {at} bytes: {error}"
            );
        }
        assert!(read([text.as_bytes()]).0.is_ok());
    }

    #[test]
    fn nothing_after_the_end_is_read() {
        let mut stream = Stream::default();
        let more = event(
            "error",
            r#"{"error":{"type":"overloaded_error","message":"no"}}"#,
        );
        let text = everything() + &more;
        stream.push(text.as_bytes(), &mut |_| {}).unwrap();
        stream
            .push(b"\xff\n\nevent: error\n\n", &mut |_| {})
            .unwrap();
        assert!(stream.is_complete());
        assert_eq!(stream.finish(), read([everything().as_bytes()]).0);
    }

    #[test]
    fn an_error_can_come_at_any_time() {
        let error = |kind: &str| {
            let data = format!(r#"{{"type":"error","error":{{"type":"{kind}","message":"no"}}}}"#);
            event("error", &data)
        };
        let begun = everything()
            .split("event: content_block_stop")
            .next()
            .unwrap()
            .to_owned();
        for before in ["", &begun] {
            for (name, kind) in [
                ("overloaded_error", ErrorKind::Overloaded),
                ("rate_limit_error", ErrorKind::RateLimited),
                ("api_error", ErrorKind::Unavailable),
                ("invalid_request_error", ErrorKind::Other),
            ] {
                let text = format!("{before}{}", error(name));
                let failure = read([text.as_bytes()]).0.unwrap_err();
                assert_eq!((failure.kind, failure.status), (kind, None));
                assert_eq!(failure.message, format!("{name}: no"));
            }
        }
        let bare = read([event("error", "the engine is overloaded").as_bytes()]).0;
        assert_eq!(bare.unwrap_err().kind, ErrorKind::Overloaded);
    }

    #[test]
    fn what_is_no_reply_is_not_asked_for_again() {
        let begin = event("message_start", r#"{"message":{}}"#);
        let end = event("message_stop", "{}");
        let text = start(0, r#"{"type":"text","text":""}"#);
        for text in [
            end.clone(),
            event("message_start", "{}"),
            event("message_start", r#"{"message":[]}"#),
            event("message_start", "[]"),
            event("message_start", "{"),
            event("message_start", ""),
            event("message_start", r#"{"message":{"content":[1]}}"#),
            text.clone(),
            format!("{begin}{}", event("content_block_start", "{}")),
            format!("{begin}{}", delta(0, r#""type":"text_delta","text":"a""#)),
            format!(
                "{begin}{text}{}",
                delta(1, r#""type":"text_delta","text":"a""#)
            ),
            format!(
                "{begin}{text}{}",
                event("content_block_delta", r#"{"index":0}"#)
            ),
            format!(
                "{begin}{text}{}",
                event("content_block_delta", r#"{"index":-1,"delta":{}}"#)
            ),
            format!(
                "{begin}{}{}{end}",
                start(0, "{}"),
                delta(0, r#""type":"input_json_delta","partial_json":"{,""#)
            ),
        ] {
            let error = read([text.as_bytes()]).0.unwrap_err();
            assert_eq!(error.kind, ErrorKind::Other, "{text}: {error}");
        }
        let not_text = [
            begin.as_bytes(),
            b"event: message_delta\ndata: {\"a\":\"\xff\"}\n\n",
        ];
        assert_eq!(read(not_text).0.unwrap_err().kind, ErrorKind::Other);
    }

    #[test]
    fn a_reply_needs_no_more_than_a_beginning_and_an_end() {
        let text = event("message_start", r#"{"message":{}}"#) + &event("message_stop", "");
        assert_eq!(read([text.as_bytes()]).0, Ok(Reply::default()));
    }

    #[test]
    fn counts_come_with_the_beginning_or_the_end() {
        let read = |first: &str, last: &str| {
            let text = [
                event("message_start", &format!(r#"{{"message":{{{first}}}}}"#)),
                event("message_delta", &format!(r#"{{"delta":{{}}{last}}}"#)),
                event("message_stop", "{}"),
            ];
            let reply = read([text.concat().as_bytes()]).0.unwrap();
            reply.usage.map(|usage| usage.0.write(Style::COMPACT))
        };
        let first = r#""usage":{"input_tokens":3,"output_tokens":1}"#;
        let last = r#","usage":{"output_tokens":9,"cache_read_input_tokens":null}"#;
        let both = r#"{"input_tokens":3,"output_tokens":9}"#;
        assert_eq!(read(first, last).as_deref(), Some(both));
        assert_eq!(read("", last).as_deref(), Some(r#"{"output_tokens":9}"#));
        assert_eq!(read(r#""usage":null"#, ""), None);
        assert_eq!(read(r#""usage":7"#, r#","usage":[]"#), None);
    }

    #[test]
    fn whatever_arrives_is_read_the_same_in_any_pieces() {
        // The generator of George Marsaglia: the same numbers in every run.
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state >> 1).unwrap() % below
        };
        let whole = everything().into_bytes();
        let mut replies = 0;
        for _ in 0..2_000 {
            let mut bytes = whole.clone();
            for _ in 0..=random(3) {
                let at = random(bytes.len());
                match random(4) {
                    0 => drop(bytes.remove(at)),
                    1 => bytes[at] = b"\n\r:{}\"\\, \xff"[random(10)],
                    2 => bytes.insert(at, b"\n\r:{}\"\\, \xff"[random(10)]),
                    _ => {
                        let end = (at + random(200)).min(bytes.len());
                        let copy = bytes[at..end].to_vec();
                        bytes.splice(at..at, copy);
                    }
                }
            }
            let expected = read([&bytes[..]]);
            let size = random(40) + 1;
            assert_eq!(read(bytes.chunks(size)), expected);
            replies += usize::from(expected.0.is_ok());
        }
        assert!(
            (100..1_900).contains(&replies),
            "{replies} of 2000 were replies"
        );
    }
}
