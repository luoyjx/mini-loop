//! A model that gives prepared answers, for tests and for trying the program without a key.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ml_protocol::json::Style;
use ml_protocol::{Block, CancelToken, Content, Json, Object, Usage, object, text};

use crate::{Delta, ErrorKind, ModelPermit, Provider, ProviderError, Reply, Request};

/// So many places in one request may be marked for the cache.
const CACHE_MARKS: usize = 4;

type Answer = dyn Fn(&Request) -> Result<Reply, ProviderError> + Send + Sync;

/// Gives the next answer of a script to each request, and remembers the requests.
///
/// It passes on the text of an answer in about three pieces, and looks at the
/// [`CancelToken`] before each of them. It refuses a request that the real provider would
/// refuse because of its form: most of the rules that keep a transcript valid exist only
/// for that, and a model that accepts everything would never show that one is broken.
pub struct Scripted {
    answer: Box<Answer>,
    requests: Mutex<Vec<Request>>,
}

/// A panic in one test thread must not hide what the others see.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Scripted {
    /// Answers with `replies` in turn. A request after the last one fails.
    pub fn new(replies: impl IntoIterator<Item = Result<Reply, ProviderError>>) -> Scripted {
        let replies: Mutex<VecDeque<_>> = Mutex::new(replies.into_iter().collect());
        Scripted::answering(move |_| {
            let next = lock(&replies).pop_front();
            next.unwrap_or_else(|| {
                let message = "the script has no answer left";
                Err(ProviderError::new(ErrorKind::Other, message))
            })
        })
    }

    /// Answers each request with what `answer` returns for it.
    pub fn answering(
        answer: impl Fn(&Request) -> Result<Reply, ProviderError> + Send + Sync + 'static,
    ) -> Scripted {
        Scripted {
            answer: Box::new(answer),
            requests: Mutex::default(),
        }
    }

    /// The model used when `MINILOOP_FAKE_LLM` is set: plays through one tool call, as the
    /// Python runtime does.
    pub fn demo() -> Scripted {
        let answered = AtomicU64::new(0);
        Scripted::answering(move |request| {
            let before = answered.fetch_add(1, Ordering::SeqCst);
            let (answer, stop_reason) = play(request);
            // A reasoning model begins every reply with a block like this, and the provider
            // rejects a conversation in which its signature got lost.
            let thinking = object! {
                "type" => "thinking",
                "thinking" => "considering the request",
                "signature" => format!("sig_fake_{before:08}"),
            };
            let thinking = Block::from_json(Json::Object(thinking)).ok();
            let content: Vec<Block> = thinking.into_iter().chain(answer).collect();
            Ok(Reply {
                id: Some(format!("msg_fake_{:06}", before + 1)),
                model: Some(request.model.clone()),
                stop_reason: Some(stop_reason.to_owned()),
                usage: Some(Usage(object! {
                    "input_tokens" => count_tokens(request),
                    "output_tokens" => content.len(),
                    "cache_read_input_tokens" => 0,
                    "cache_creation_input_tokens" => 0,
                    "service_tier" => "standard",
                })),
                content,
            })
        })
    }

    /// The requests so far.
    pub fn requests(&self) -> Vec<Request> {
        lock(&self.requests).clone()
    }
}

impl Provider for Scripted {
    fn send(
        &self,
        _permit: &ModelPermit<'_>,
        request: &Request,
        progress: &mut dyn FnMut(Delta<'_>),
        cancel: &CancelToken,
    ) -> Result<Reply, ProviderError> {
        cancel.check()?;
        lock(&self.requests).push(request.clone());
        if let Err(problem) = check(request) {
            return Err(ProviderError {
                status: Some(400),
                ..ProviderError::new(ErrorKind::Other, problem)
            });
        }
        let reply = (self.answer)(request)?;
        for block in &reply.content {
            let spoken = block.as_text();
            let reasoning = block.as_object().str("thinking");
            let mut rest = spoken.or(reasoning).unwrap_or("");
            let length = (text::len(rest) / 3).max(1);
            while !rest.is_empty() {
                let piece = text::head(rest, length);
                cancel.check()?;
                progress(match spoken {
                    Some(_) => Delta::Text(piece),
                    None => Delta::Thinking(piece),
                });
                rest = &rest[piece.len()..];
            }
        }
        Ok(reply)
    }

    fn describe(&self) -> Object {
        object! {"name" => "fake", "wire" => "anthropic", "endpoint" => "in-process"}
    }
}

/// A demonstration may echo the question, but the question cannot supply shell syntax.
fn demo_command(prompt: &str) -> String {
    if prompt
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b" ._-/".contains(&b))
    {
        format!("echo handled: {prompt}")
    } else {
        let literal = prompt.replace('\0', " ").replace('\'', "'\\''");
        format!("printf 'handled: %s\\n' '{literal}'")
    }
}

#[test]
fn demo_echoes_the_question_as_data() {
    let prompt = "it's $HOME; 2 * 3";
    let result = std::process::Command::new("/bin/sh")
        .args(["-c", &demo_command(prompt)])
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, format!("handled: {prompt}\n").as_bytes());
}

#[test]
fn demo_replays_the_python_tool_round() {
    use ml_contracts::{Expect, fixture};
    use ml_protocol::Message;

    let data = fixture("fake-replies");
    let steps = [
        Message::user("go"),
        Message::user(vec![Block::tool_result("toolu_1", "handled: go")]),
    ];
    for (i, message) in steps.into_iter().enumerate() {
        let expected = &data.list("cases")[i];
        let (blocks, stop) = play(&Request {
            model: "fake-model".into(),
            max_tokens: 128,
            system: None,
            tools: Some(Json::parse(r#"[{"name":"bash"}]"#).unwrap()),
            messages: vec![message.into()],
        });
        assert_eq!(stop, expected.text("stop_reason"));
        assert_eq!(blocks.len(), expected.list("content").len());
        for (block, recorded) in blocks.iter().zip(expected.list("content")) {
            let mut fields = recorded.as_object().unwrap().clone();
            if fields.get("caller") == Some(&Json::Null) {
                fields.remove("caller");
            }
            assert_eq!(block.as_object(), &fields);
        }
    }
}

/// What the demonstration says next: it has no memory, and goes by the last message.
fn play(request: &Request) -> (Vec<Block>, &'static str) {
    let has_tools = request.tools.as_ref().and_then(Json::as_array);
    if has_tools.is_none_or(<[Json]>::is_empty) {
        let summary = format!("[summary of {} message(s)]", request.messages.len());
        return (vec![Block::text(summary)], "end_turn");
    }
    match request.messages.last().map(|message| &message.content) {
        Some(Content::Text(prompt)) => {
            let prompt = prompt.replace('\n', " ");
            let command = demo_command(text::head(&prompt, 60));
            let call = Block::new_tool_use("toolu_1", "bash", object! {"command" => command});
            (vec![Block::text("Working on it."), call], "tool_use")
        }
        Some(Content::Blocks(blocks)) => {
            let result = blocks.iter().find(|block| block.kind() == "tool_result");
            let said = result.and_then(|block| block.as_object().str("content"));
            let said = text::head(said.unwrap_or(""), 200);
            (
                vec![Block::text(format!("Done. Tool said: {said}"))],
                "end_turn",
            )
        }
        None => (Vec::new(), "end_turn"),
    }
}

/// A count that differs from the program's own estimate on purpose. It includes the system
/// prompt and the tools, and text outside of ASCII costs more.
fn count_tokens(request: &Request) -> usize {
    let messages: Json = request.messages.iter().map(|it| it.to_json()).collect();
    let parts = [
        messages,
        request.system.clone().into(),
        request.tools.clone().into(),
    ];
    let parts = Json::from(parts.to_vec()).write(Style::UNICODE);
    let ascii = parts.chars().filter(char::is_ascii).count();
    ascii / 4 + (text::len(&parts) - ascii) + 8
}

/// Says what is wrong with the form of a request, in the words of the provider.
fn check(request: &Request) -> Result<(), String> {
    if request.max_tokens < 1 {
        return Err("Invalid max_tokens value: 0".to_owned());
    }
    if request.messages.is_empty() {
        return Err("messages: at least one message is required".to_owned());
    }
    let messages = &request.messages;
    let ids = |at: usize, kind: &str, field: &str| -> Vec<&str> {
        let blocks = messages.get(at).map_or(&[][..], |message| message.blocks());
        let blocks = blocks.iter().filter(|block| block.kind() == kind);
        blocks
            .map(|block| block.as_object().str(field).unwrap_or(""))
            .collect()
    };
    let mut marks = 0;
    for (at, message) in messages.iter().enumerate() {
        if matches!(&message.content, Content::Blocks(blocks) if blocks.is_empty()) {
            return Err(format!(
                "messages.{at}: all messages must have non-empty content"
            ));
        }
        for block in message.blocks() {
            marks += usize::from(block.as_object().contains_key("cache_control"));
            let signature = block.as_object().str("signature");
            if block.kind() == "thinking" && signature.is_none_or(str::is_empty) {
                return Err(format!(
                    "messages.{at}: a `thinking` block requires its `signature` to be sent \
                     back unmodified"
                ));
            }
        }
        let answered = ids(at + 1, "tool_result", "tool_use_id");
        let mut missing = ids(at, "tool_use", "id");
        missing.retain(|id| !answered.contains(id));
        if !missing.is_empty() {
            return Err(format!(
                "messages.{at}: `tool_use` ids were found without `tool_result` blocks \
                 immediately after: {missing:?}"
            ));
        }
        let offered = match at {
            0 => Vec::new(),
            _ => ids(at - 1, "tool_use", "id"),
        };
        let results = ids(at, "tool_result", "tool_use_id");
        if let Some(id) = results.iter().find(|id| !offered.contains(id)) {
            return Err(format!(
                "messages.{at}: unexpected `tool_result` for {id:?}; no matching `tool_use` \
                 immediately before"
            ));
        }
    }
    if marks > CACHE_MARKS {
        return Err(format!(
            "a maximum of {CACHE_MARKS} cache_control blocks may be supplied; {marks} were"
        ));
    }
    Ok(())
}
