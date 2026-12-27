//! Replacing a transcript by a summary that the model writes.

use std::sync::Arc;

use ml_protocol::{Json, Masked, Message, Object, Secrets, Style, text};

use crate::retain::{self, Limits, SUMMARY, plain_text};
use crate::{Messages, clip};

/// Output tokens for a summary.
pub const MAX_TOKENS: u64 = 2_000;

/// Characters of the transcript that one request for a summary may carry.
const MAX_INPUT: usize = 80_000;
/// Lengths to which strings outside plain text are cut, in turn, before a message is left
/// out. Tool calls, their results and the reasoning are most of a long transcript, and
/// the least of what a summary needs.
const PAYLOAD_LIMITS: [usize; 3] = [4_000, 1_000, 200];
/// The length to which every string is cut if that was not enough.
const TEXT_LIMIT: usize = 2_000;

const REQUEST: &str = "You are performing a context checkpoint compaction. Write a handoff summary for \
                       another instance of this agent that will resume the task. Include: current progress and \
                       key decisions made; important context, constraints, or user preferences; what remains to \
                       be done, as clear next steps; any critical data, examples, or references needed to \
                       continue. Be concise, structured, and focused on letting the next instance continue \
                       seamlessly.";
/// Presented as the work of another instance, the summary is not mistaken for what the
/// user says.
const INTRODUCTION: &str = "A previous instance of this agent worked on this task and left the handoff summary \
                            below. Build on what is already done; do not repeat completed work.";

/// The request for a summary of `messages`: the only message of its request.
pub fn request(messages: &[Arc<Message>], secrets: &Secrets) -> String {
    format!("{REQUEST}\n{}", history(messages, MAX_INPUT, secrets))
}

/// The JSON text of `messages` in at most `limit` characters. If all of it does not fit,
/// long strings give way first and whole messages only after that. Those go from the
/// middle, where a line says how many there were.
///
/// The newest earlier summary stays wherever it is, cut to a quarter of the limit, which
/// has to be enough for that. Nothing else tells of the work before it, and the new
/// summary will take its place.
fn history(messages: &[Arc<Message>], limit: usize, secrets: &Secrets) -> String {
    let whole = std::iter::once_with(|| rows(messages, Message::to_json));
    let lighter = PAYLOAD_LIMITS
        .iter()
        .map(|payload| rows(messages, |message| lighten(message, *payload, secrets)));
    let mut texts = whole.chain(lighter).map(|rows| list(&rows));
    if let Some(text) = texts.find(|text| text.len() <= limit) {
        return text;
    }
    let [.., least] = PAYLOAD_LIMITS;
    let mut rows = rows(messages, |message| {
        shorten(&lighten(message, least, secrets), TEXT_LIMIT, secrets)
    });
    let summary = messages.iter().enumerate().rev().find_map(|(at, message)| {
        let text = plain_text(message).filter(|text| text.starts_with(SUMMARY))?;
        Some((at, text))
    });
    if let Some((at, text)) = &summary
        && let Some(text) = clip::fit(text, limit / 4, secrets)
    {
        rows[*at] = Message::user(text.into_owned())
            .to_json()
            .write(Style::PYTHON);
    }
    let summary = summary.map(|(at, _)| at);

    // Two characters stand between two rows. The brackets and the line about what is
    // left out take less than a hundred. The summary is paid for in advance and so costs
    // nothing where it is met.
    let cost = |at: usize| rows[at].len() + 2;
    let reserved = 100 + summary.map_or(0, cost);
    let cost = |at: usize| if Some(at) == summary { 0 } else { cost(at) };
    // A quarter for the oldest end, where the task and its rules are.
    let (mut head, mut used) = (0, 0);
    while head < rows.len() && used + cost(head) <= limit / 4 {
        used += cost(head);
        head += 1;
    }
    let mut tail = rows.len();
    while tail > head && used + cost(tail - 1) + reserved <= limit {
        tail -= 1;
        used += cost(tail);
    }
    if tail > head {
        let kept = summary.filter(|at| (head..tail).contains(at));
        let omitted = tail - head - usize::from(kept.is_some());
        let line = format!("[{omitted} messages omitted from this summary input]");
        let mut middle = vec![Json::from(line).write(Style::PYTHON)];
        middle.extend(kept.map(|at| rows[at].clone()));
        rows.splice(head..tail, middle);
    }
    list(&rows)
}

fn rows(messages: &[Arc<Message>], shown: impl Fn(&Message) -> Json) -> Vec<String> {
    let rows = messages.iter();
    rows.map(|message| shown(message).write(Style::PYTHON))
        .collect()
}

/// The JSON text of a list, given that of its elements.
fn list(rows: &[String]) -> String {
    format!("[{}]", rows.join(", "))
}

/// The message with the long strings of all blocks but text cut. What anybody said stays
/// whole.
fn lighten(message: &Message, limit: usize, secrets: &Secrets) -> Json {
    let mut message = message.to_json();
    if let Json::Object(fields) = &mut message
        && let Some(Json::Array(blocks)) = fields.get_mut("content")
    {
        for block in blocks {
            if block.get("type").and_then(Json::as_str) != Some("text") {
                *block = shorten(block, limit, secrets);
            }
        }
    }
    message
}

/// `value` with every string cut that is longer than `limit`.
fn shorten(value: &Json, limit: usize, secrets: &Secrets) -> Json {
    match value {
        Json::Str(text) if text::len(text) > limit => {
            // Masked before it is cut, which can halve a secret.
            let masked = secrets.mask(text).into_inner();
            let fits = text::len(&masked) <= limit;
            Json::from(if fits {
                masked
            } else {
                clip::middle(&masked, limit)
            })
        }
        Json::Array(items) => {
            let items = items.iter().map(|item| shorten(item, limit, secrets));
            items.collect()
        }
        Json::Object(object) => {
            let fields = object.iter();
            let fields = fields.map(|(key, item)| (key, shorten(item, limit, secrets)));
            Json::from(fields.collect::<Object>())
        }
        _ => value.clone(),
    }
}

/// What people said, and after it a summary of everything.
#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    /// The new transcript.
    pub messages: Messages,
    /// User messages that were carried over.
    pub kept: usize,
    /// User messages that were not.
    pub omitted: usize,
}

/// Replaces `messages` by `summary`, which names the file `transcript` with the whole of
/// them. `threshold` is the number of tokens at which a summary is made.
pub fn replace(
    messages: &[Arc<Message>],
    summary: &Masked<String>,
    transcript: &str,
    threshold: usize,
    secrets: &Secrets,
) -> Handoff {
    let limits = Limits {
        tokens: retain::budget(threshold),
        count: None,
        handoff: false,
    };
    let (mut messages, omitted) = retain::user_messages(messages, limits, secrets);
    let kept = messages.len();
    let note = match kept + omitted {
        0 => String::new(),
        _ => format!("[User messages kept verbatim above: {kept}; omitted: {omitted}]\n"),
    };
    // The summary comes last, so that the model continues from it and does not answer the
    // oldest question again.
    messages.push(Arc::new(Message::user(format!(
        "{SUMMARY} Full transcript: {transcript}]\n{note}{INTRODUCTION}\n{}",
        summary.as_str()
    ))));
    Handoff {
        messages,
        kept,
        omitted,
    }
}

#[cfg(test)]
mod tests {
    use ml_contracts::{Expect, fixture};
    use ml_protocol::{Block, Content};

    use super::*;

    fn secrets(value: &str) -> Secrets {
        Secrets::new([("A_TOKEN".to_owned(), value.to_owned())])
    }

    fn user(text: &str) -> Arc<Message> {
        Arc::new(Message::user(text))
    }

    /// Recorded messages with the fields of their blocks in the order in which they were
    /// written. The contract has them sorted, but not inside the recorded text.
    fn as_written(messages: &[Json]) -> Messages {
        let order = [
            "type",
            "id",
            "name",
            "input",
            "caller",
            "tool_use_id",
            "content",
            "is_error",
            "text",
            "thinking",
            "signature",
        ];
        let written = |message: &Json| {
            let mut message = Message::from_json(message.clone()).unwrap();
            if let Content::Blocks(blocks) = &mut message.content {
                for block in blocks {
                    let field = |key: &str| Some((key.to_owned(), block.as_object().get(key)?));
                    let fields: Object = order.iter().copied().filter_map(field).collect();
                    let ordered = Block::from_json(Json::from(fields)).unwrap();
                    assert_eq!(ordered, *block, "no field is lost");
                    *block = ordered;
                }
            }
            Arc::new(message)
        };
        messages.iter().map(written).collect()
    }

    #[test]
    fn a_long_history_is_shortened_as_recorded() {
        let contract = fixture("context");
        let cases = contract.list("summary_inputs");
        assert_eq!(cases.len(), 11);
        for (at, case) in cases.iter().enumerate() {
            let messages = as_written(case.list("messages"));
            let text = history(
                &messages,
                case.number("limit"),
                &secrets(case.text("secret")),
            );
            assert_eq!(text, case.text("text"), "{at}");
        }
    }

    #[test]
    fn a_summary_is_requested_and_put_in_place_as_recorded() {
        let contract = fixture("context");
        let case = contract.map("summary");
        let messages = as_written(case.list("messages"));
        let none = Secrets::default();
        let [recorded] = case.list("requests") else {
            panic!("one request is recorded")
        };
        assert_eq!(recorded.at("max_tokens").as_u64(), Some(MAX_TOKENS));
        assert_eq!(
            as_written(recorded.list("messages")),
            [user(&request(&messages, &none))]
        );
        let summary = none.mask("handoff: 已完成");
        let [event] = case.list("events") else {
            panic!("one event is recorded")
        };
        let done = replace(
            &messages,
            &summary,
            event.text("transcript"),
            100_000,
            &none,
        );
        assert_eq!(done.messages, as_written(case.list("result")));
        assert_eq!(done.kept, event.number("retained_user_messages"));
        assert_eq!(done.omitted, event.number("omitted_user_messages"));
    }

    /// The task, an earlier summary among many rounds with long results, and a last word.
    fn long(summary: &str) -> Messages {
        let mut messages = vec![user(&"task ".repeat(300))];
        for round in 0..60 {
            let id = round.to_string();
            let input = [("command", "echo ".repeat(round * 7))].into_iter();
            let call = Block::new_tool_use(&id, "bash", input.collect());
            let result = Block::tool_result(&id, "界🌱\"".repeat(round * 9));
            messages.push(Arc::new(Message::assistant(vec![call])));
            messages.push(Arc::new(Message::user(vec![result])));
            if round == 20 {
                messages.push(user(summary));
            }
        }
        messages.push(user("last"));
        messages
    }

    #[test]
    fn the_history_is_never_longer_than_allowed() {
        let short = format!("{SUMMARY} short");
        let whole = format!("{SUMMARY} {}LAST-FACT", "事实".repeat(20_000));
        for (summary, least) in [(&short, 1_000), (&whole, 7_000)] {
            let messages = long(summary);
            for limit in [least, 12_000, 12_001, 40_000, 80_000, 200_000, 600_000] {
                let text = history(&messages, limit, &Secrets::default());
                assert!(text.len() <= limit, "{limit}: {}", text.len());
                let rows = Json::parse(&text).unwrap();
                let rows = rows.as_array().unwrap();
                assert_eq!(rows[rows.len() - 1].at("content").as_str(), Some("last"));
                let said = |row: &&Json| row.get("content").and_then(Json::as_str).is_some();
                let said = rows.iter().filter(said).map(|row| row.text("content"));
                let summaries: Vec<&str> = said.filter(|it| it.starts_with(SUMMARY)).collect();
                assert_eq!(summaries.len(), 1, "{limit}");
                assert_eq!(
                    &summaries[0][summaries[0].len() - 5..],
                    &summary[summary.len() - 5..]
                );
                let left_out = rows.iter().filter_map(Json::as_str).next();
                let left_out = left_out.map_or(0, |line| {
                    let number = line[1..].split(' ').next().unwrap();
                    number.parse::<usize>().unwrap()
                });
                let shown = rows.iter().filter(|row| row.as_object().is_some());
                assert_eq!(shown.count() + left_out, messages.len(), "{limit}");
            }
        }
    }

    #[test]
    fn a_secret_reaches_the_summary_whole_or_masked() {
        let secret = "XYZXYZXYZXYZ";
        for before in (0..4_200).step_by(5) {
            let text = "a".repeat(before) + secret + &"b".repeat(4_200 - before);
            let result = Block::tool_result("t", text.as_str());
            let messages = [
                user(&text),
                Arc::new(Message::user(vec![result])),
                user(&text),
            ];
            for limit in [900, 1_500, 13_000] {
                let shown = history(&messages, limit, &secrets(secret));
                let rest = shown.replace(secret, "");
                assert!(!rest.contains(['X', 'Y', 'Z']), "{before} {limit}: {shown}");
            }
        }
    }

    #[test]
    fn keys_and_numbers_stay_when_strings_are_cut() {
        let long = "k".repeat(300);
        let input = Json::parse(&format!(
            r#"{{"{long}": ["{long}", 1.5, null, {{"a": "{long}"}}]}}"#
        ));
        let shown = shorten(&input.unwrap(), 200, &Secrets::default());
        let cut = clip::middle(&long, 200);
        let list = shown.get(&long).and_then(Json::as_array).unwrap();
        assert_eq!(list[0].as_str(), Some(cut.as_str()));
        assert_eq!(list[1].as_f64(), Some(1.5));
        assert!(list[2].is_null());
        assert_eq!(list[3].text("a"), cut);
        let exact = Json::from("é".repeat(200));
        assert_eq!(shorten(&exact, 200, &Secrets::default()), exact);
    }

    #[test]
    fn a_summary_of_nothing_said_does_not_speak_of_messages() {
        let none = Secrets::default();
        let done = replace(&[], &none.mask("s"), "/t", 100_000, &none);
        let text = format!("[Context compressed. Full transcript: /t]\n{INTRODUCTION}\ns");
        assert_eq!(done.messages, [user(&text)]);
        assert_eq!((done.kept, done.omitted), (0, 0));
        // Nothing may be kept here, and that is said.
        let done = replace(&[user("task")], &none.mask("s"), "/t", 4, &none);
        let text = plain_text(&done.messages[0]).unwrap().into_owned();
        assert!(text.contains("[User messages kept verbatim above: 0; omitted: 1]\n"));
    }
}
