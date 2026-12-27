//! What must hold for every transcript, tried on many that are put together at random.

use std::sync::Arc;

use ml_context::cache::annotate;
use ml_context::retain::{Limits, user_messages, user_text};
use ml_context::shrink::{clear_old_results, drop_older_turns, move_out_results, snip};
use ml_context::{Messages, summary};
use ml_protocol::{Block, Content, Json, Message, Role, Secrets, Style, text};

/// The only text here with these letters, so that a piece of it is recognised.
const SECRET: &str = "XYZ-ZYX-XYZXYZ";

fn secrets() -> Secrets {
    Secrets::new([("A_TOKEN".to_owned(), SECRET.to_owned())])
}

/// Numbers that look random and are the same in every run (SplitMix64).
struct Random(u64);

impl Random {
    fn number(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.number() % limit as u64) as usize
    }

    fn one_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }

    fn text(&mut self) -> String {
        let mut text = String::new();
        if self.one_in(6) {
            text += self.pick(&[
                "[Context compressed. Full transcript: t]\n",
                "[Scheduled cron j] ",
                "<team_inbox>\n[{\"content\": \"",
                "<runtime-state>\n",
                "[snipped 3 messages from conversation middle]",
                "<memory_context>\nold\n</memory_context>\n\n",
            ]);
        }
        for _ in 0..self.below(5) {
            let part = self.pick(&[
                "a",
                "word ",
                "界",
                "🌱",
                "\"",
                "\n",
                "\u{1}",
                SECRET,
                "\n[... 1,234 characters omitted by compaction ...]\n",
            ]);
            // Mostly short, and now and then longer than any limit on one text.
            let most = self.pick(&[1, 3, 30, 300, 3_000]);
            let times = 1 + self.below(most) / part.len();
            text += &part.repeat(times);
        }
        text
    }

    /// Messages as an agent has them between two requests: each message with calls is
    /// followed by one with their results.
    fn transcript(&mut self) -> Messages {
        let mut messages = vec![Message::user(self.text())];
        let mut id = 0;
        for _ in 0..self.pick(&[0, 1, 2, 3, 5, 8, 14]) {
            for _ in 0..self.below(3) {
                messages.push(match self.one_in(3) {
                    true => Message::user(vec![Block::text(self.text()), Block::text("b")]),
                    false => Message::user(self.text()),
                });
            }
            for _ in 0..self.below(4) {
                let (mut calls, mut results) = (Vec::new(), Vec::new());
                if self.one_in(3) {
                    calls.push(Block::text(self.text()));
                }
                for _ in 0..self.pick(&[1, 1, 2, 5, 25]) {
                    id += 1;
                    let id = format!("call-{id}");
                    let input = [("command", self.text())].into_iter().collect();
                    let tool = self.pick(&["bash", "read_file"]);
                    calls.push(Block::new_tool_use(&id, tool, input));
                    let result = Block::tool_result(&id, self.text());
                    results.push(match self.one_in(8) {
                        true => result.with("content", vec![Json::from(self.text())]),
                        false => result,
                    });
                }
                if self.one_in(8) {
                    results.push(Block::text("<reminder>Update your todos.</reminder>"));
                }
                messages.push(Message::assistant(calls));
                messages.push(Message::user(results));
            }
            if !self.one_in(4) {
                messages.push(Message::assistant(vec![Block::text(self.text())]));
            }
        }
        messages.into_iter().map(Arc::new).collect()
    }
}

/// Calls `check` with random numbers and so many transcripts.
fn try_on(transcripts: usize, check: impl Fn(&mut Random, &Messages)) {
    let mut random = Random(0);
    for _ in 0..transcripts {
        let messages = random.transcript();
        check_form(&messages);
        check(&mut random, &messages);
    }
}

/// Checks what the provider demands: the user comes first, and right after calls come
/// exactly their results.
fn check_form(messages: &[Arc<Message>]) {
    assert_eq!(messages[0].role, Role::User);
    let mut called: Vec<&str> = Vec::new();
    for message in messages {
        let results = message.blocks().iter();
        let results = results.filter(|block| block.kind() == "tool_result");
        let answered = results.map(|block| block.as_object().str("tool_use_id").unwrap());
        assert_eq!(answered.collect::<Vec<_>>(), called);
        called = message.tool_use_ids().collect();
    }
    assert!(called.is_empty());
}

/// Checks that every message is one of the old ones, in their order, or plain text of the
/// user role. Returns how many are new.
fn check_origin(before: &[Arc<Message>], after: &[Arc<Message>]) -> usize {
    let mut rest = before.iter();
    let mut new = 0;
    for message in after {
        let old = |it: &Arc<Message>| Arc::ptr_eq(it, message);
        if before.iter().any(old) {
            assert!(rest.any(old), "the order has changed");
        } else {
            assert_eq!(message.role, Role::User);
            let Content::Text(text) = &message.content else {
                panic!("a new message is plain text")
            };
            check_secret(text);
            // A text that was cut has been masked before.
            let whole = |it: &Arc<Message>| user_text(it).as_ref() == Some(text);
            assert!(before.iter().any(whole) || !text.contains(SECRET));
            new += 1;
        }
    }
    new
}

/// Checks that the secret is there as a whole or not at all.
fn check_secret(text: &str) {
    let rest = text.replace(SECRET, "");
    assert!(!rest.contains(['X', 'Y', 'Z']), "{text}");
}

/// The text of a message, or of its first block.
fn opening(message: &Message) -> &str {
    match &message.content {
        Content::Text(text) => text,
        Content::Blocks(blocks) => blocks.first().and_then(Block::as_text).unwrap_or(""),
    }
}

fn bytes(message: &Message) -> usize {
    let results = message.blocks().iter();
    let texts = results.filter_map(|block| block.as_object().str("content"));
    texts.map(str::len).sum()
}

#[test]
fn a_cut_keeps_the_form_and_makes_room() {
    try_on(500, |random, before| {
        let most = random.below(60);
        let tokens = random.pick(&[0, 100, 1_000, 20_000]);
        let Some(after) = snip(before, most, tokens, &secrets()) else {
            return;
        };
        check_form(&after.messages);
        check_origin(before, &after.messages);
        assert!(after.count > 1);
        assert_eq!(after.messages.len(), before.len() + 1 - after.count);
        // A limit of a few messages is less than what is always kept. Under any other, a
        // fifth of the room is free again, but for the summary and for the calls that go
        // with the first results of the end.
        if most >= 10 {
            assert!(after.messages.len() <= most * 4 / 5 + 2);
        }
    });
}

#[test]
fn clearing_changes_old_results_only_and_only_once() {
    try_on(500, |_, before| {
        let Some(after) = clear_old_results(before) else {
            return;
        };
        check_form(&after.messages);
        assert_eq!(after.messages.len(), before.len());
        let mut cleared = 0;
        for (old, new) in before.iter().zip(&after.messages) {
            assert_eq!(Arc::ptr_eq(old, new), old == new);
            for (old, new) in old.blocks().iter().zip(new.blocks()) {
                if old != new {
                    cleared += 1;
                    let note = new.as_object().str("content").unwrap();
                    assert!(note.starts_with("[cleared: ") && note.len() < 100);
                    assert_eq!(old.clone().with("content", note), *new);
                }
            }
        }
        assert_eq!(cleared, after.count);
        assert_eq!(clear_old_results(&after.messages), None);
    });
}

#[test]
fn a_batch_fits_once_its_largest_results_are_moved_out() {
    try_on(500, |random, before| {
        let newest = before
            .iter()
            .rposition(|message| message.has_tool_results());
        let size = newest.map_or(0, |newest| bytes(&before[newest]));
        let most = random.below(size + size / 8 + 1);
        let mut saved = Vec::new();
        let after = move_out_results(before, most, |id, text| {
            saved.push((id.to_owned(), text.to_owned()));
            Ok::<_, ()>(format!("/{id}"))
        });
        let Some(after) = after.unwrap() else {
            assert!(size <= most);
            return;
        };
        let newest = newest.unwrap();
        check_form(&after.messages);
        assert_eq!(after.messages.len(), before.len());
        for (at, (old, new)) in before.iter().zip(&after.messages).enumerate() {
            assert_eq!(Arc::ptr_eq(old, new), at != newest);
        }
        assert_eq!(saved.len(), after.count);
        let smallest = saved.iter().map(|(_, text)| text::len(text)).min();
        let mut stay = 0;
        let blocks = before[newest].blocks().iter();
        for (old, new) in blocks.zip(after.messages[newest].blocks()) {
            let content = |block: &Block| block.as_object().str("content").map(str::to_owned);
            let id = old.as_object().str("tool_use_id");
            if let Some((id, whole)) = saved.iter().find(|(saved, _)| Some(saved.as_str()) == id) {
                assert_eq!(content(old).as_ref(), Some(whole));
                let note = content(new).unwrap();
                assert!(note.contains(&format!("path=\"/{id}\" bytes=\"{}\"", whole.len())));
                assert!(note.contains(text::head(whole, 2_000)));
            } else {
                assert_eq!(old, new);
                if let Some(text) = content(old) {
                    assert!(Some(text::len(&text)) <= smallest);
                    stay += 1;
                }
            }
        }
        assert!(stay == 0 || bytes(&after.messages[newest]) <= most);
    });
}

#[test]
fn the_last_messages_survive_a_refused_request() {
    try_on(500, |random, before| {
        let retain = random.one_in(2);
        let after = drop_older_turns(before, retain, &secrets());
        check_form(&after);
        let new = check_origin(before, &after);
        let last = before.len().saturating_sub(6);
        let kept = after.len() - (before.len() - last);
        let same = after[kept..].iter().zip(&before[last..]);
        assert!(same.into_iter().all(|(a, b)| Arc::ptr_eq(a, b)));
        assert_eq!(new == 0, before.len() <= 6);
        if !retain && new > 0 {
            assert!(kept <= 2, "the note, and the calls of the first results");
        }
    });
}

#[test]
fn what_people_said_is_kept_within_its_limits() {
    try_on(500, |random, before| {
        let limits = Limits {
            tokens: random.pick(&[0, 20, 300, 2_600, 20_000]),
            count: random.one_in(2).then(|| random.below(8)),
            handoff: random.one_in(2),
        };
        let (kept, omitted) = user_messages(before, limits, &secrets());
        check_origin(before, &kept);
        let summaries = kept
            .iter()
            .filter(|message| opening(message).starts_with("[Context compressed."));
        let said = kept.len() - summaries.count();
        assert!(kept.len() - said <= usize::from(limits.handoff));
        assert!(limits.count.is_none_or(|most| said <= most));
        let spent: usize = kept
            .iter()
            .filter(|message| user_text(message).is_some())
            .map(|message| {
                let text = Json::from(user_text(message).unwrap()).write(Style::PYTHON);
                r#"{"role": "user", "content": ""}"#.len() + text.len()
            })
            .sum();
        assert!(spent <= limits.tokens * 4, "{spent}");
        let found = before.iter().filter(|it| user_text(it).is_some()).count();
        // Repeated runs of a job are not counted, and one message can wake a teammate.
        assert!(said + omitted <= found + 1);
        // With this much, the first message always finds room, and nothing changes when
        // the kept messages go through a second time.
        if limits.tokens >= 2_600 {
            let again = user_messages(&kept, limits, &secrets());
            assert_eq!(again, (kept.clone(), 0));
            assert!(again.0.iter().zip(&kept).all(|(a, b)| Arc::ptr_eq(a, b)));
        }
    });
}

#[test]
fn a_summary_takes_the_place_of_everything_else() {
    try_on(500, |random, before| {
        let threshold = random.pick(&[0, 1_000, 100_000]);
        let written = secrets().mask("what was done");
        let done = summary::replace(before, &written, "/t", threshold, &secrets());
        check_form(&done.messages);
        check_origin(before, &done.messages);
        assert_eq!(done.messages.len(), done.kept + 1);
        let last = done.messages.last().unwrap();
        let Content::Text(text) = &last.content else {
            panic!("a summary is plain text")
        };
        assert!(text.starts_with("[Context compressed. Full transcript: /t]\n"));
        assert!(text.ends_with("\nwhat was done"));
        assert_eq!(user_text(last), None);
    });
}

#[test]
fn a_request_for_a_summary_is_bounded_and_whole_json() {
    try_on(50, |_, before| {
        let request = summary::request(before, &secrets());
        let (_, history) = request.split_once('\n').unwrap();
        assert!(history.len() <= 80_000, "{}", history.len());
        check_secret(history);
        let rows = Json::parse(history).unwrap();
        assert!(rows.as_array().unwrap().len() <= before.len());
        let whole: Json = before.iter().map(|message| message.to_json()).collect();
        let whole = whole.write(Style::PYTHON);
        assert_eq!(whole == history, whole.len() <= 80_000);
    });
}

#[test]
fn marks_change_nothing_else_and_stay_where_they_are() {
    try_on(500, |random, before| {
        let system = random.pick(&["", "be brief"]);
        let (prompt, marked) = annotate(system, before);
        check_form(&marked);
        let mut distance = None;
        let mut marks = 0;
        for (old, new) in before.iter().zip(&marked).rev() {
            assert_eq!(Arc::ptr_eq(old, new), old == new);
            if new.blocks().is_empty() {
                distance = distance.map(|blocks| blocks + 1);
            }
            for (old, new) in old.blocks().iter().zip(new.blocks()).rev() {
                let mut fields = new.as_object().clone();
                if fields.remove("cache_control").is_some() {
                    assert!(distance.is_none_or(|blocks| blocks >= 15));
                    distance = Some(0);
                    marks += 1;
                } else {
                    distance = distance.map(|blocks| blocks + 1);
                }
                assert_eq!(fields, *old.as_object());
            }
        }
        assert!(marks <= if system.is_empty() { 4 } else { 3 });
        assert_eq!(annotate(system, &marked), (prompt, marked));
    });
}

#[test]
fn the_steps_of_a_long_session_keep_the_form() {
    try_on(500, |random, before| {
        let mut messages = before.clone();
        for _ in 0..6 {
            let secrets = secrets();
            let shorter = match random.below(5) {
                0 => snip(&messages, 10 + random.below(30), 5_000, &secrets),
                1 => clear_old_results(&messages),
                2 => move_out_results(&messages, 5_000, |_, _| Ok::<_, ()>("/p".into())).unwrap(),
                3 => {
                    messages = drop_older_turns(&messages, true, &secrets);
                    None
                }
                _ => {
                    let written = secrets.mask("done");
                    messages =
                        summary::replace(&messages, &written, "/t", 9_000, &secrets).messages;
                    None
                }
            };
            messages = shorter.map_or(messages, |shorter| shorter.messages);
            check_form(&messages);
            // The next turn begins.
            let next = random.transcript();
            messages.extend(next.iter().take(1).cloned());
        }
    });
}
