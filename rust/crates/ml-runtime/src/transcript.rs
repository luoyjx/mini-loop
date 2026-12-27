//! What was said, as the model sees it.
//!
//! A message never changes once it is in a transcript. A transcript grows at its end, or
//! is replaced as a whole; whoever keeps a copy of it can tell which.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ml_protocol::{Block, Message};

/// The answer to a call that was started and of which nobody knows how it ended.
pub const UNKNOWN_RESULT: &str = "[unknown] This tool was dispatched but the process terminated before its result \
     was recorded. Whether it completed is not known. Do not retry it; check whether it already took effect first.";

/// The answer to a call that waited for an approval when its process ended.
pub const NOT_RUN_RESULT: &str = "[not run] This tool was awaiting approval when the process terminated. It was \
     never executed and had no side effect. Ask again if it is still needed.";

/// The answer to a call whose turn was stopped before it began.
pub const NOT_STARTED_RESULT: &str = "[not run] The turn was stopped before this tool was started. It had no side \
     effect. Ask again if it is still needed.";

/// The conversation of one agent. Clones share it. One thread writes at a time: the turn.
#[derive(Clone, Debug, Default)]
pub struct Transcript(Arc<Mutex<Lines>>);

#[derive(Debug, Default)]
struct Lines {
    version: u64,
    messages: Vec<Arc<Message>>,
}

impl Transcript {
    fn lines(&self) -> MutexGuard<'_, Lines> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The messages as they are now.
    pub fn messages(&self) -> Vec<Arc<Message>> {
        self.lines().messages.clone()
    }

    /// How many messages there are.
    pub fn len(&self) -> usize {
        self.lines().messages.len()
    }

    /// Whether nothing was said yet.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds a message.
    pub fn push(&self, message: Message) {
        self.lines().messages.push(Arc::new(message));
    }

    /// Replaces the conversation, for example by a summary.
    pub fn replace(&self, messages: Vec<Arc<Message>>) {
        let mut lines = self.lines();
        let same = lines.messages.len() == messages.len()
            && lines
                .messages
                .iter()
                .zip(&messages)
                .all(|(old, new)| Arc::ptr_eq(old, new));
        if !same {
            lines.version += 1;
            lines.messages = messages;
        }
    }

    /// Passes on which version this is and what it says. The version changes whenever the
    /// conversation is replaced, and not when it grows.
    pub fn read<T>(&self, look: impl FnOnce(u64, &[Arc<Message>]) -> T) -> T {
        let lines = self.lines();
        look(lines.version, &lines.messages)
    }

    /// Answers the calls at the end that nobody answered, and returns their ids. A provider
    /// refuses a conversation in which one is left open.
    pub fn close_open_calls(&self, answer: impl Fn(&str) -> &'static str) -> Vec<String> {
        let open: Vec<String> = self.read(|_, messages| {
            let last = messages.last();
            last.into_iter()
                .flat_map(|message| message.tool_use_ids())
                .map(str::to_owned)
                .collect()
        });
        if !open.is_empty() {
            let answers: Vec<Block> = open
                .iter()
                .map(|id| Block::tool_result(id, answer(id)))
                .collect();
            self.push(Message::user(answers));
        }
        open
    }
}

/// The calls of one reply, each of which the next message has to answer.
///
/// It writes that message when it is closed, and also when it is dropped, so that no way
/// out of a turn leaves a call open.
#[derive(Debug)]
pub struct OpenBatch {
    transcript: Transcript,
    calls: Vec<(String, Answer)>,
    notes: Vec<Block>,
    closed: bool,
}

#[derive(Clone, Debug)]
enum Answer {
    Unknown,
    NotStarted,
    Given(String),
}

impl OpenBatch {
    /// Adds the reply of the model with its calls to `transcript`.
    pub fn open(transcript: &Transcript, reply: Message) -> OpenBatch {
        let calls = reply
            .tool_use_ids()
            .map(|id| (id.to_owned(), Answer::Unknown))
            .collect();
        transcript.push(reply);
        OpenBatch {
            transcript: transcript.clone(),
            calls,
            notes: Vec::new(),
            closed: false,
        }
    }

    fn set(&mut self, position: usize, answer: Answer) {
        if let Some((_, open)) = self.calls.get_mut(position) {
            *open = answer;
        }
    }

    /// Answers the call at this position in the reply.
    pub fn answer(&mut self, position: usize, output: String) {
        self.set(position, Answer::Given(output));
    }

    /// Takes note that the call at this position will not run, because its turn was stopped.
    pub fn skip(&mut self, position: usize) {
        self.set(position, Answer::NotStarted);
    }

    /// Tells the model something after the answers.
    pub fn note(&mut self, text: impl Into<String>) {
        self.notes.push(Block::text(text));
    }

    /// Writes the answers and returns the ids of the calls that did not give one.
    pub fn close(mut self) -> Vec<String> {
        self.write()
    }

    fn write(&mut self) -> Vec<String> {
        if std::mem::replace(&mut self.closed, true) {
            return Vec::new();
        }
        let mut open = Vec::new();
        let mut blocks = Vec::new();
        for (id, answer) in self.calls.drain(..) {
            let text = match answer {
                Answer::Given(text) => {
                    blocks.push(Block::tool_result(&id, text));
                    continue;
                }
                Answer::Unknown => UNKNOWN_RESULT,
                Answer::NotStarted => NOT_STARTED_RESULT,
            };
            blocks.push(Block::tool_result(&id, text));
            open.push(id);
        }
        blocks.append(&mut self.notes);
        self.transcript.push(Message::user(blocks));
        open
    }
}

impl Drop for OpenBatch {
    fn drop(&mut self) {
        self.write();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_protocol::Object;

    fn reply(ids: &[&str]) -> Message {
        let calls: Vec<Block> = ids
            .iter()
            .map(|id| Block::new_tool_use(id, "bash", Object::new()))
            .collect();
        Message::assistant(calls)
    }

    #[test]
    fn a_batch_is_answered_however_it_ends() {
        let transcript = Transcript::default();
        let mut batch = OpenBatch::open(&transcript, reply(&["a", "b", "c"]));
        batch.answer(1, "done".into());
        batch.skip(2);
        batch.note("and now");
        assert_eq!(batch.close(), ["a", "c"]);
        drop(OpenBatch::open(&transcript, reply(&["d"])));
        let messages = transcript.messages();
        assert_eq!(messages.len(), 4);
        assert!(transcript.close_open_calls(|_| UNKNOWN_RESULT).is_empty());
        let answers = messages[1].blocks();
        let texts: Vec<_> = answers
            .iter()
            .filter_map(|answer| answer.as_object().str("content"))
            .collect();
        assert_eq!(texts, [UNKNOWN_RESULT, "done", NOT_STARTED_RESULT]);
        assert_eq!(answers[3].as_text(), Some("and now"));
    }

    #[test]
    fn open_calls_are_closed_once() {
        let transcript = Transcript::default();
        transcript.push(reply(&["a", "b"]));
        assert_eq!(transcript.close_open_calls(|_| UNKNOWN_RESULT), ["a", "b"]);
        assert!(transcript.close_open_calls(|_| UNKNOWN_RESULT).is_empty());
        assert_eq!(transcript.len(), 2);
    }

    #[test]
    fn replacing_is_told_apart_from_growing() {
        let transcript = Transcript::default();
        let version = |transcript: &Transcript| transcript.read(|version, _| version);
        transcript.push(Message::user("a"));
        assert_eq!(version(&transcript), 0);
        transcript.replace(transcript.messages());
        assert_eq!(version(&transcript), 0, "nothing was replaced");
        transcript.replace(vec![Arc::new(Message::user("a"))]);
        assert_eq!(version(&transcript), 1);
    }
}
