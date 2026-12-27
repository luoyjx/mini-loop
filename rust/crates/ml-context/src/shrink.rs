//! Making a transcript shorter without asking the model.
//!
//! The provider refuses a tool call without its result and a result without its call. So
//! a cut never falls between the two, and a result that goes leaves a note in its place.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use ml_protocol::{Json, Message, Role, Secrets, Style, text};

use crate::retain::{self, Limits};
use crate::{Messages, estimated_tokens, set_field};

/// How far [`snip`] cuts, in percent of what sets it off. Cutting back to exactly the
/// limit would set it off again a round later, and each cut loses the provider's cache.
const SNIP_PERCENT: usize = 60;
/// How many tool results that the model has acted on stay as they are.
const RECENT_RESULTS: usize = 3;
/// A tool result of this many characters is not worth clearing.
const SMALL_RESULT: usize = 100;
/// How many characters of a result stay in the transcript when it is moved out.
const PREVIEW: usize = 2_000;
/// How many characters the name of its file takes from the id of its call.
const MAX_NAME: usize = 100;
/// How many of the last messages the emergency shrink keeps.
const LAST_MESSAGES: usize = 6;

/// A shorter transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct Shorter {
    /// The new transcript.
    pub messages: Messages,
    /// How many messages or results were dropped or replaced.
    pub count: usize,
}

/// Cuts the middle out of a transcript of more than `max_messages`, keeping user messages
/// up to `retain_tokens` and the newest summary. `None` if that would gain nothing.
pub fn snip(
    messages: &[Arc<Message>],
    max_messages: usize,
    retain_tokens: usize,
    secrets: &Secrets,
) -> Option<Shorter> {
    if messages.len() <= max_messages || max_messages < 4 {
        return None;
    }
    let target = max_messages * SNIP_PERCENT / 100;
    let mut head = 3;
    if holds(&messages[head - 1], "tool_use") {
        let results = messages[head..].iter();
        head += results
            .take_while(|message| holds(message, "tool_result"))
            .count();
    }
    let recent = target.saturating_sub(head + 1).max(1);
    let tail = whole_batch(messages, head.max(messages.len() - recent));
    let middle = &messages[head..tail];
    let limits = Limits {
        tokens: retain_tokens,
        // Half the room that the cut makes: filling all of it would end at the limit.
        count: Some((max_messages - target) / 2),
        handoff: true,
    };
    let (kept, _) = retain::user_messages(middle, limits, secrets);
    let count = middle.len() - kept.len();
    // The note takes the place of one message, so cutting a single one gains nothing.
    (count > 1).then(|| {
        let note = format!("[snipped {count} messages from conversation middle]");
        Shorter {
            messages: join(&messages[..head], &note, kept, &messages[tail..]),
            count,
        }
    })
}

/// Blanks old tool results that the model has already acted on.
pub fn clear_old_results(messages: &[Arc<Message>]) -> Option<Shorter> {
    let answered = messages
        .iter()
        .rposition(|message| message.role == Role::Assistant)?;
    let mut tools = HashMap::new();
    let mut results = Vec::new();
    for (at, message) in messages.iter().enumerate() {
        for (nth, block) in message.blocks().iter().enumerate() {
            match (message.role, block.tool_use()) {
                (Role::Assistant, Some(call)) => {
                    tools.insert(call.id, call.name);
                }
                (Role::User, _) if at < answered && block.kind() == "tool_result" => {
                    results.push((at, nth, block));
                }
                _ => {}
            }
        }
    }
    results.truncate(results.len().saturating_sub(RECENT_RESULTS));

    let mut messages = messages.to_vec();
    let mut count = 0;
    for (at, nth, block) in results {
        let block = block.as_object();
        let size = match block.get("content") {
            Some(Json::Str(text)) => text::len(text),
            content => Json::from(content.cloned()).write(Style::PYTHON).len(),
        };
        let tool = match tools.get(block.str("tool_use_id").unwrap_or("")) {
            None | Some(&"") => String::new(),
            Some(name) => format!("{name}, "),
        };
        let note = format!("[cleared: {tool}{} chars]", text::commas(size as u64));
        // The note about a tool with a long name is not small either, and would count as
        // cleared again every time.
        if size > SMALL_RESULT && block.str("content") != Some(&note) {
            set_field(&mut messages[at], nth, "content", note);
            count += 1;
        }
    }
    (count > 0).then_some(Shorter { messages, count })
}

/// Moves the largest results of the newest batch out of the transcript until it fits into
/// `max_bytes`. `save` stores one, given a name and its whole text, and returns the path
/// to it. The name is the id of the call, made safe as a part of a file name. The text may
/// hold secrets, which the transcript keeps and a file must not.
pub fn move_out_results<E>(
    messages: &[Arc<Message>],
    max_bytes: usize,
    save: impl FnMut(&str, &str) -> Result<String, E>,
) -> Result<Option<Shorter>, E> {
    move_out(messages, max_bytes, PREVIEW, save)
}

fn move_out<E>(
    messages: &[Arc<Message>],
    max_bytes: usize,
    preview: usize,
    mut save: impl FnMut(&str, &str) -> Result<String, E>,
) -> Result<Option<Shorter>, E> {
    let Some(newest) = messages
        .iter()
        .rposition(|message| message.has_tool_results())
    else {
        return Ok(None);
    };
    let mut results = Vec::new();
    let mut total = 0;
    for (nth, block) in messages[newest].blocks().iter().enumerate() {
        let id = block.as_object().str("tool_use_id").unwrap_or("");
        if let ("tool_result", Some(text)) = (block.kind(), block.as_object().str("content")) {
            results.push((nth, id, text));
            total += text.len();
        }
    }
    results.sort_by_key(|(_, _, text)| Reverse(text::len(text)));

    let mut messages = messages.to_vec();
    let mut count = 0;
    for (nth, id, text) in results {
        if total <= max_bytes {
            break;
        }
        let note = format!(
            "<persisted-output path=\"{}\" bytes=\"{}\">\n{}\n</persisted-output>",
            save(&file_name(id), text)?,
            text.len(),
            text::head(text, preview)
        );
        total = total - text.len() + note.len();
        set_field(&mut messages[newest], nth, "content", note);
        count += 1;
    }
    Ok((count > 0).then_some(Shorter { messages, count }))
}

/// A model may send any text as the id of a call, a path or nothing at all included.
fn file_name(id: &str) -> String {
    let id = if id.is_empty() { "tool-result" } else { id };
    let safe = |it: char| it.is_ascii_alphanumeric() || "._-".contains(it);
    let name = id.chars().map(|it| if safe(it) { it } else { '_' });
    name.take(MAX_NAME).collect()
}

/// The emergency shrink after the provider refused a request as too long: keeps the last
/// messages, and with `retain` also user messages and the last summary. Returns the
/// messages as they are if there are too few to drop any.
///
/// The result can be larger than what went in, if what is kept outweighs what is dropped.
pub fn drop_older_turns(messages: &[Arc<Message>], retain: bool, secrets: &Secrets) -> Messages {
    if messages.len() <= LAST_MESSAGES {
        return messages.to_vec();
    }
    let start = whole_batch(messages, messages.len() - LAST_MESSAGES);
    let (older, last) = messages.split_at(start);
    let mut kept = Vec::new();
    if retain {
        let limits = Limits {
            // Less than a planned compaction may keep: this was refused once already.
            tokens: retain::MAX_TOKENS.min(estimated_tokens(messages) / 10),
            count: None,
            handoff: true,
        };
        kept = retain::user_messages(older, limits, secrets).0;
    }
    let note = "[Reactive compact: older turns dropped to fit context.]";
    join(&[], note, kept, last)
}

/// Whether the message has a block of this type.
fn holds(message: &Message, kind: &str) -> bool {
    message.blocks().iter().any(|block| block.kind() == kind)
}

/// `start`, or the message before it if that made the calls whose results are at `start`.
fn whole_batch(messages: &[Arc<Message>], start: usize) -> usize {
    let results = |message| holds(message, "tool_result");
    let cuts = messages.get(start).is_some_and(|it| results(it))
        && holds(&messages[start - 1], "tool_use");
    start - usize::from(cuts)
}

fn join(head: &[Arc<Message>], note: &str, kept: Messages, tail: &[Arc<Message>]) -> Messages {
    let mut messages = head.to_vec();
    messages.push(Arc::new(Message::user(note)));
    messages.extend(kept);
    messages.extend_from_slice(tail);
    messages
}

#[cfg(test)]
mod tests {
    use ml_contracts::{Expect, fixture};
    use ml_protocol::{Block, Object};

    use super::*;

    fn user(text: &str) -> Arc<Message> {
        Arc::new(Message::user(text))
    }

    fn calls(ids: &[&str], tool: &str) -> Arc<Message> {
        let calls = ids
            .iter()
            .map(|id| Block::new_tool_use(id, tool, Object::new()));
        Arc::new(Message::assistant(calls.collect::<Vec<_>>()))
    }

    fn results(results: &[(&str, &str)]) -> Arc<Message> {
        let results = results
            .iter()
            .map(|(id, text)| Block::tool_result(id, *text));
        Arc::new(Message::user(results.collect::<Vec<_>>()))
    }

    /// The task, and then so many messages of calls and their results.
    fn working(messages: usize) -> Messages {
        let mut transcript = vec![user("task")];
        for at in 0..messages {
            let id = (at / 2).to_string();
            transcript.push(match at % 2 {
                0 => calls(&[&id], "bash"),
                _ => results(&[(&id, "done")]),
            });
        }
        transcript
    }

    fn contents(message: &Message) -> Vec<&str> {
        let blocks = message.blocks().iter();
        blocks
            .map(|block| block.as_object().str("content").unwrap())
            .collect()
    }

    fn snipped(messages: &[Arc<Message>], most: usize) -> Option<Shorter> {
        snip(messages, most, 20_000, &Secrets::default())
    }

    #[test]
    fn only_a_transcript_over_its_limit_is_cut() {
        assert_eq!(snipped(&working(9), 10), None);
        assert!(snipped(&working(10), 10).is_some());
        assert_eq!(snipped(&working(100), 3), None);
        assert_eq!(snipped(&[], 4), None);
    }

    #[test]
    fn a_cut_leaves_room_and_both_ends() {
        let before = working(50);
        let after = snipped(&before, 50).unwrap();
        assert_eq!((after.messages.len(), after.count), (30, 22));
        let (start, end) = (&after.messages[..3], &after.messages[4..]);
        assert!(start.iter().zip(&before).all(|(a, b)| Arc::ptr_eq(a, b)));
        assert!(
            end.iter()
                .zip(&before[25..])
                .all(|(a, b)| Arc::ptr_eq(a, b))
        );
        let note = "[snipped 22 messages from conversation middle]";
        assert_eq!(after.messages[3], user(note));
        assert_eq!(snipped(&after.messages, 50), None);
        assert_eq!(snipped(&working(200), 200).unwrap().messages.len(), 120);
    }

    #[test]
    fn a_cut_does_not_fall_between_calls_and_their_results() {
        // The third message makes calls. So does the one before the last, which is the
        // first of those that would stay.
        let mut before = working(12);
        before.insert(0, user("first"));
        let after = snipped(&before, 5).unwrap().messages;
        assert_eq!(after.len(), 4 + 1 + 2);
        assert!(Arc::ptr_eq(&after[3], &before[3]) && Arc::ptr_eq(&after[5], &before[12]));
    }

    #[test]
    fn a_cut_that_drops_a_single_message_is_not_made() {
        let said = |text: &str| Arc::new(Message::assistant(text));
        let mut before: Messages = ["a", "b", "c", "d", "e"].map(said).to_vec();
        assert_eq!(snipped(&before, 4), None);
        before.push(said("f"));
        assert_eq!(snipped(&before, 4).unwrap().count, 2);
        // One of two is somebody's words and stays.
        before[3] = user("rule");
        assert_eq!(snipped(&before, 4), None);
    }

    #[test]
    fn large_results_that_the_model_has_acted_on_are_cleared() {
        let long = "界".repeat(1_234);
        let mut before = vec![
            user("task"),
            calls(&["a", "b", "c"], "bash"),
            results(&[("a", &long[..300]), ("b", &long[..303]), ("other", &long)]),
        ];
        for id in ["x", "y", "z"] {
            before.extend([calls(&[id], "bash"), results(&[(id, &long)])]);
        }
        // The model has not answered to the newest result yet.
        let after = clear_old_results(&before).unwrap();
        assert_eq!(after.count, 1);
        assert_eq!(
            contents(&after.messages[2]),
            [&long[..300], "[cleared: bash, 101 chars]", &long]
        );
        before.push(Arc::new(Message::assistant("done")));
        let after = clear_old_results(&before).unwrap();
        assert_eq!(after.count, 2);
        assert_eq!(contents(&after.messages[2])[2], "[cleared: 1,234 chars]");
        for (at, (old, new)) in before.iter().zip(&after.messages).enumerate() {
            assert_eq!(Arc::ptr_eq(old, new), at != 2, "{at}");
        }
        assert_eq!(
            contents(&before[2])[2],
            long,
            "others still see the old text"
        );
        assert_eq!(clear_old_results(&after.messages), None);
    }

    #[test]
    fn a_result_without_text_is_measured_by_its_json() {
        let result = |content: Option<Json>| {
            let block = Block::tool_result("a", "");
            let mut block = block.as_object().clone();
            block.remove("content");
            if let Some(content) = content {
                block.insert("content", content);
            }
            Block::from_json(Json::from(block)).unwrap()
        };
        let list = |text: &str| Json::from(vec![Json::from(text)]);
        let old = vec![
            result(None),
            result(Some(list(&"a".repeat(96)))),
            result(Some(list(&"a".repeat(97)))),
            result(Some(list(&"é".repeat(17)))),
        ];
        let before = [
            calls(&["a"], "read"),
            Arc::new(Message::user(old.clone())),
            results(&[("x", ""), ("y", ""), ("z", "")]),
            Arc::new(Message::assistant("done")),
        ];
        let after = clear_old_results(&before).unwrap();
        assert_eq!(after.count, 2);
        let blocks = after.messages[1].blocks();
        assert_eq!(blocks[..2], old[..2]);
        for (block, size) in blocks[2..].iter().zip([101, 106]) {
            let note = format!("[cleared: read, {size} chars]");
            assert_eq!(block.as_object().str("content"), Some(note.as_str()));
        }
    }

    #[test]
    fn a_long_tool_name_does_not_keep_the_transcript_changing() {
        let before = [
            calls(&["a"], &"n".repeat(80)),
            results(&[("a", &"r".repeat(5_000)), ("x", ""), ("y", ""), ("z", "")]),
            Arc::new(Message::assistant("done")),
        ];
        let mut messages = before.to_vec();
        let mut rounds = 0;
        while let Some(after) = clear_old_results(&messages) {
            messages = after.messages;
            rounds += 1;
        }
        assert_eq!(rounds, 3);
    }

    /// Stores results as the recorded runtime does.
    struct Folder {
        files: Vec<(String, String)>,
        time: u64,
        secrets: Secrets,
        /// The number of the file that cannot be written.
        fault: Option<usize>,
    }

    impl Folder {
        fn save(&mut self, name: &str, text: &str) -> Result<String, &'static str> {
            if self.fault == Some(self.files.len() + 1) {
                return Err("fault");
            }
            let name = format!("{name}-{}.txt", self.time);
            let path = format!("<workspace>/.task_outputs/tool-results/{name}");
            self.files
                .push((name, self.secrets.mask(text).into_inner()));
            Ok(path)
        }

        fn check(mut self, recorded: &Object) {
            self.files.sort();
            let recorded = recorded.iter();
            let recorded =
                recorded.map(|(name, text)| (name.to_owned(), text.as_str().unwrap().to_owned()));
            assert_eq!(self.files, recorded.collect::<Vec<_>>());
        }
    }

    fn messages(list: &[Json]) -> Messages {
        let messages = list.iter().cloned().map(Message::from_json);
        messages.map(|message| Arc::new(message.unwrap())).collect()
    }

    #[test]
    fn results_are_moved_out_as_recorded() {
        let contract = fixture("context");
        let case = contract.map("spill");
        let mut folder = Folder {
            files: Vec::new(),
            time: 1234,
            secrets: Secrets::default(),
            fault: None,
        };
        let before = messages(case.list("messages"));
        let (most, preview) = (case.number("max_bytes"), case.number("preview_chars"));
        let after = move_out(&before, most, preview, |id, text| folder.save(id, text));
        let after = after.unwrap().unwrap();
        assert_eq!(after.messages, messages(case.list("result")));
        assert_eq!(after.count, case.number("persisted"));
        let [file] = case.list("files") else {
            panic!("one file is recorded")
        };
        assert!(file.text("path").ends_with(&folder.files[0].0));
        assert_eq!(folder.files[0].1, file.text("content"));
    }

    #[test]
    fn results_are_moved_out_within_every_recorded_limit() {
        let contract = fixture("public-helpers");
        let mut replayed = 0;
        for case in contract.list("budget") {
            // Python slices and compares with negative numbers too, which no caller has.
            let limit = |key: &str| case.at(key).as_i64();
            let limits = [limit("max_bytes"), limit("preview_chars")];
            if limits.iter().flatten().any(|limit| *limit < 0) {
                continue;
            }
            replayed += 1;
            let secret = ("A_TOKEN".to_owned(), "secret-value".to_owned());
            let mut folder = Folder {
                files: Vec::new(),
                time: 123_456,
                secrets: Secrets::new([secret]),
                fault: case.at("error").as_str().map(|_| 2),
            };
            let before = messages(case.list("before"));
            let most = limit("max_bytes").unwrap_or(200_000) as usize;
            let preview = limit("preview_chars").map_or(PREVIEW, |preview| preview as usize);
            let after = move_out(&before, most, preview, |id, text| folder.save(id, text));
            assert_eq!(after.is_err(), case.at("error").as_str().is_some());
            let after = after.unwrap_or_default().unwrap_or(Shorter {
                messages: before,
                count: 0,
            });
            assert_eq!(after.messages, messages(case.list("after")));
            assert_eq!(after.count, case.number("count"));
            folder.check(case.map("files"));
        }
        assert_eq!(replayed, 11);
    }

    #[test]
    fn ids_and_texts_of_any_kind_are_moved_out_as_recorded() {
        let contract = fixture("public-budget-text");
        let mut replayed = 0;
        for case in contract.list("cases") {
            let joined = |key: &str| {
                let texts = case.list(key).iter();
                texts
                    .map(|parts| {
                        let parts = parts.as_array().unwrap().iter();
                        let parts = parts.map(|part| Json::parse(part.as_str().unwrap()).ok());
                        let text: Option<Vec<Json>> = parts.collect();
                        let text = text?;
                        Some(text.iter().filter_map(Json::as_str).collect::<String>())
                    })
                    .collect::<Option<Vec<String>>>()
            };
            // Text here cannot hold half of a surrogate pair, and no caller has negative
            // limits.
            let (Some(ids), Some(texts), Some(preview)) =
                (joined("ids"), joined("texts"), case.at("preview").as_u64())
            else {
                continue;
            };
            replayed += 1;
            let blocks = ids.iter().zip(&texts);
            let blocks = blocks.map(|(id, text)| Block::tool_result(id, text.as_str()));
            let mut before = vec![Arc::new(Message::user(blocks.collect::<Vec<_>>()))];
            if case.flag("older") {
                before.insert(0, results(&[("older", &"x".repeat(300_000))]));
            }
            let mask = case.text("mask");
            let mut folder = Folder {
                files: Vec::new(),
                time: 123_456,
                secrets: Secrets::default(),
                fault: match case.at("error").is_null() {
                    true => None,
                    false => Some(1 + usize::from(mask.ends_with("second"))),
                },
            };
            let most = case.number("maximum");
            let after = move_out(&before, most, preview as usize, |id, text| {
                folder.save(id, text)
            });
            assert_eq!(after.is_err(), folder.fault.is_some());
            let after = after.unwrap_or_default();
            assert_eq!(after.is_some(), case.flag("message_replaced"));
            let after = after.unwrap_or(Shorter {
                messages: before,
                count: 0,
            });
            assert_eq!(after.count, case.number("count"));
            assert_eq!(
                contents(after.messages.last().unwrap()),
                joined("after_content_json").unwrap()
            );
            folder.check(case.map("files"));
        }
        assert_eq!(replayed, 12);
    }

    #[test]
    fn a_file_is_named_after_its_call_whatever_the_id_holds() {
        for (id, name) in [
            ("toolu_01.A-z", "toolu_01.A-z"),
            ("", "tool-result"),
            ("../../etc/passwd", ".._.._etc_passwd"),
            ("a\\b:c\0d\n界", "a_b_c_d__"),
            (&"/x".repeat(100), &"_x".repeat(50)),
        ] {
            assert_eq!(file_name(id), name);
        }
    }

    #[test]
    fn the_newest_results_move_out_until_the_rest_fits() {
        let (small, large) = ("s".repeat(2_000), "l".repeat(6_000));
        let list = Json::from(vec![Json::from("x".repeat(9_000))]);
        let batch = vec![
            Block::tool_result("a", small.as_str()),
            Block::tool_result("b", large.as_str()),
            Block::tool_result("c", "").with("content", list),
        ];
        let before = [
            results(&[("old", &large)]),
            Arc::new(Message::user(batch)),
            user("and now?"),
        ];
        let saved = |most: usize| {
            let mut saved = Vec::new();
            let after = move_out_results(&before, most, |id, text| {
                saved.push((id.to_owned(), text.len()));
                Ok::<_, ()>("p".to_owned())
            });
            (after.unwrap(), saved)
        };
        assert_eq!(saved(8_000), (None, vec![]));
        let (after, files) = saved(7_999);
        let after = after.unwrap();
        assert_eq!((after.count, files), (1, vec![("b".to_owned(), 6_000)]));
        let note = after.messages[1].blocks()[1].as_object().str("content");
        let preview = &large[..2_000];
        let expected =
            format!("<persisted-output path=\"p\" bytes=\"6000\">\n{preview}\n</persisted-output>");
        assert_eq!(note, Some(expected.as_str()));
        assert_eq!(after.messages[1].blocks()[2], before[1].blocks()[2]);
        assert!(Arc::ptr_eq(&after.messages[0], &before[0]));
        assert!(Arc::ptr_eq(&after.messages[2], &before[2]));
        // With what stays of the largest one, the batch has this many bytes.
        let left = 2_000 + expected.len();
        assert_eq!(saved(left).1.len(), 1);
        assert_eq!(saved(left - 1).1.len(), 2);
    }

    #[test]
    fn a_refused_request_keeps_its_last_messages() {
        let before = working(5);
        let after = drop_older_turns(&before, true, &Secrets::default());
        assert!(after.iter().zip(&before).all(|(a, b)| Arc::ptr_eq(a, b)));
        assert_eq!(after.len(), 6);

        let note = user("[Reactive compact: older turns dropped to fit context.]");
        let before = working(12);
        let after = drop_older_turns(&before, true, &Secrets::default());
        // The sixth message from the end makes calls, so nothing more is needed.
        assert_eq!(after.len(), 2 + 6);
        assert_eq!(after[0], note);
        assert!(Arc::ptr_eq(&after[1], &before[0]) && Arc::ptr_eq(&after[2], &before[7]));
        let after = drop_older_turns(&before[..12], false, &Secrets::default());
        // Here it holds results, and the calls come with them.
        assert_eq!(after.len(), 1 + 7);
        assert!(after[0] == note && Arc::ptr_eq(&after[1], &before[5]));
    }
}
