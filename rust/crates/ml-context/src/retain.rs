//! Carrying over what people said when the rest is cut.
//!
//! A summary is written by a model, which may leave a constraint out, and the other ways
//! to shorten a transcript write none. So what a person said does not depend on either:
//! the messages themselves are carried over, as they are if they fit.

use std::borrow::Cow;
use std::sync::Arc;

use ml_protocol::{Content, Message, Role, Secrets, text};

use crate::{Messages, clip};

/// The most tokens of user text that are carried over.
pub(crate) const MAX_TOKENS: usize = 20_000;
/// Opens the summary that stands for everything before it.
pub(crate) const SUMMARY: &str = "[Context compressed.";
/// Opens the prompt of a scheduled job: somebody wrote it, but the harness repeats it.
const SCHEDULED: &str = "[Scheduled cron ";
/// Opens the messages that wake an idle teammate. They are the request that is being
/// served, and nothing else states it. What arrives while a teammate works is written
/// with indentation; those are reports, which may hold the long result of other work.
const TEAM_REQUEST: &str = "<team_inbox>\n[{";
/// What the harness writes in the user role. Everything else there is somebody's words,
/// also `<user_interjection>`. A message of a kind that is missing here is kept, which is
/// the harmless way to be wrong.
const FROM_HARNESS: [&str; 10] = [
    "<runtime-state>",
    "<posture_update>",
    "<task_notification ",
    "<team_inbox>",
    "<workflow-results ",
    "<stuck ",
    "[Goal round ",
    "[snipped ",
    "[Reactive compact:",
    SUMMARY,
];

/// How many tokens of user text a compaction may keep that starts at `threshold` tokens.
/// More than a fraction of the threshold would soon bring on the next one.
pub fn budget(threshold: usize) -> usize {
    MAX_TOKENS.min(threshold / 5)
}

/// What a person wrote in this message, or `None` if nobody did.
pub fn user_text(message: &Message) -> Option<String> {
    let text = plain_text(message)?;
    spoken(&text).map(str::to_owned)
}

/// The text of a message in the user role that holds nothing but text.
pub(crate) fn plain_text(message: &Message) -> Option<Cow<'_, str>> {
    if message.role != Role::User {
        return None;
    }
    let blocks = match &message.content {
        Content::Text(text) => return Some(Cow::Borrowed(text)),
        Content::Blocks(blocks) => blocks,
    };
    if blocks.iter().any(|block| block.kind() != "text") {
        return None;
    }
    let texts = blocks.iter().map(|block| block.as_text().unwrap_or(""));
    Some(Cow::Owned(texts.collect::<Vec<_>>().join("\n")))
}

/// The part of such a text that a person wrote, if there is one.
fn spoken(text: &str) -> Option<&str> {
    let text = without_memory(text);
    let from_harness = FROM_HARNESS.iter().any(|start| text.starts_with(start));
    (!from_harness && !text::strip(text).is_empty()).then_some(text)
}

/// `text` without the recalled memory in front of it, which is no part of what was said
/// and hides how that begins.
fn without_memory(text: &str) -> &str {
    text.strip_prefix("<memory_context>\n")
        .and_then(|rest| rest.rsplit_once("\n</memory_context>\n\n"))
        .map_or(text, |(_, said)| said)
}

/// What to keep of a range that is dropped.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Tokens of user text, as estimated.
    pub tokens: usize,
    /// Messages of user text; `None` for as many as fit.
    pub count: Option<usize>,
    /// Whether the newest summary is kept as well, beyond both limits. Whoever writes no
    /// summary needs this: it is all that is left of the work before it.
    pub handoff: bool,
}

/// The user messages that survive, in order, and how many do not.
///
/// The first one comes first, then the others from the newest on. The first states the
/// task and usually its rules, and starting from the newest alone would drop exactly that
/// one once a long session outgrows the budget. A message that does not fit is masked and
/// loses its middle, or is dropped if too little of it would be left.
pub fn user_messages(
    messages: &[Arc<Message>],
    limits: Limits,
    secrets: &Secrets,
) -> (Messages, usize) {
    let mut found: Vec<(usize, String)> = Vec::new();
    let (mut summary, mut scheduled, mut request) = (None, None, None);
    for (at, message) in messages.iter().enumerate() {
        let Some(text) = plain_text(message) else {
            continue;
        };
        if text.starts_with(SUMMARY) {
            summary = Some(at);
        } else if let Some(text) = spoken(&text) {
            if text.starts_with(SCHEDULED) {
                scheduled = Some(at);
            }
            found.push((at, text.to_owned()));
        } else if without_memory(&text).starts_with(TEAM_REQUEST) {
            request = Some((at, without_memory(&text).to_owned()));
        }
    }
    found.extend(request);
    found.sort_by_key(|(at, _)| *at);
    // Only the newest run of a job can be the request that is being served. A frequent
    // job would otherwise fill the budget with copies of one prompt.
    found.retain(|(at, text)| Some(*at) == scheduled || !text.starts_with(SCHEDULED));

    let mut kept = Vec::new();
    let mut room = limits.tokens.saturating_mul(4);
    let most = limits.count.unwrap_or(found.len());
    if let [(at, text), newer @ ..] = &found[..]
        && most > 0
    {
        // A quarter, but no less than keeps a task of one line.
        let share = match newer {
            [] => room,
            _ => (room / 4).max(room.min(clip::MIN_FRAGMENT)),
        };
        if let Some((message, cost)) = carried(&messages[*at], text, share, secrets) {
            kept.push((*at, message));
            room -= cost;
        }
        for (at, text) in newer.iter().rev() {
            if kept.len() == most {
                break;
            }
            let Some((message, cost)) = carried(&messages[*at], text, room, secrets) else {
                break;
            };
            kept.push((*at, message));
            room -= cost;
        }
    }
    let omitted = found.len() - kept.len();
    if let Some(at) = summary.filter(|_| limits.handoff) {
        kept.push((at, Arc::clone(&messages[at])));
    }
    kept.sort_by_key(|(at, _)| *at);
    let kept = kept.into_iter().map(|(_, message)| message).collect();
    (kept, omitted)
}

/// The message with this text as it can be kept for `allowance`, and what it costs.
fn carried(
    original: &Arc<Message>,
    text: &str,
    allowance: usize,
    secrets: &Secrets,
) -> Option<(Arc<Message>, usize)> {
    let text = clip::fit(text, allowance, secrets)?;
    let cost = clip::cost(&text);
    let message = if plain_text(original).as_ref() == Some(&text) {
        Arc::clone(original)
    } else {
        Arc::new(Message::user(text.into_owned()))
    };
    Some((message, cost))
}

#[cfg(test)]
mod tests {
    use ml_protocol::{Block, Json, object};

    use super::*;

    const RECALLED: &str = "<memory_context>\nold\n</memory_context>\n\n";

    fn user(text: &str) -> Arc<Message> {
        Arc::new(Message::user(text))
    }

    fn kept(messages: &[Arc<Message>], limits: Limits) -> (Vec<String>, usize) {
        let (kept, omitted) = user_messages(messages, limits, &Secrets::default());
        let texts = kept.iter().map(|it| plain_text(it).unwrap().into_owned());
        (texts.collect(), omitted)
    }

    fn tokens(tokens: usize) -> Limits {
        Limits {
            tokens,
            count: None,
            handoff: false,
        }
    }

    #[test]
    fn a_small_threshold_leaves_less_to_carry_over() {
        assert_eq!([0, 4, 5, 99_999].map(budget), [0, 0, 1, 19_999]);
        assert_eq!([100_000, 1_000_000].map(budget), [20_000, 20_000]);
    }

    #[test]
    fn what_a_person_said_is_told_from_what_the_harness_wrote() {
        let said = |text: &str| user_text(&Message::user(text));
        for start in FROM_HARNESS {
            assert_eq!(said(&format!("{start}x")), None);
            assert_eq!(said(&format!("{RECALLED}{start}x")), None);
            let quoted = format!("look: {start}x");
            assert_eq!(said(&quoted), Some(quoted));
        }
        for text in ["", " \u{1f}\n\u{3000}", RECALLED] {
            assert_eq!(said(text), None, "{text:?}");
        }
        assert_eq!(said(&format!("{RECALLED}界 go ")).unwrap(), "界 go ");
        // The recalled text may hold what looks like its own end.
        assert_eq!(
            said(&format!("{RECALLED}more{}go", &RECALLED[20..])).unwrap(),
            "go"
        );
        for text in [
            "<user_interjection>stop</user_interjection>",
            "<memory_context>\nwithout an end",
            "<memory_context>\n</memory_context>\n\nwithout anything recalled",
        ] {
            assert_eq!(said(text).as_deref(), Some(text));
        }
    }

    #[test]
    fn only_plain_text_of_the_user_role_is_somebodys_words() {
        let blocks = vec![Block::text("a"), Block::text("b")];
        assert_eq!(user_text(&Message::user(blocks.clone())).unwrap(), "a\nb");
        assert_eq!(user_text(&Message::assistant(blocks.clone())), None);
        assert_eq!(user_text(&Message::assistant("a")), None);
        assert_eq!(user_text(&Message::user(Vec::new())), None);
        let empty = |kind: &str| Block::from_json(Json::from(object! {"type" => kind})).unwrap();
        let without_text = vec![Block::text("a"), empty("text")];
        assert_eq!(user_text(&Message::user(without_text)).unwrap(), "a\n");
        for other in [empty("image"), Block::tool_result("t", "x")] {
            let blocks = [blocks.clone(), vec![other]].concat();
            assert_eq!(user_text(&Message::user(blocks)), None);
        }
    }

    #[test]
    fn the_task_comes_first_and_then_the_newest() {
        // Each of these costs 37 characters, and a token stands for four of them.
        let messages = ["task", "rule", "rest"].map(user);
        for (budget, texts) in [
            (0, vec![]),
            (9, vec![]),
            (10, vec!["task"]),
            (18, vec!["task"]),
            (19, vec!["task", "rest"]),
            (27, vec!["task", "rest"]),
            (28, vec!["task", "rule", "rest"]),
        ] {
            let omitted = messages.len() - texts.len();
            let texts: Vec<String> = texts.into_iter().map(str::to_owned).collect();
            assert_eq!(
                kept(&messages, tokens(budget)),
                (texts, omitted),
                "{budget}"
            );
        }
    }

    #[test]
    fn a_long_task_leaves_three_quarters_to_the_rest() {
        let messages = [&"t".repeat(9_000), "rule", &"n".repeat(9_000)].map(user);
        let (texts, omitted) = kept(&messages, tokens(1_000));
        assert_eq!((texts.len(), omitted), (2, 1));
        let costs: Vec<usize> = texts.iter().map(|text| clip::cost(text)).collect();
        assert!((900..=1_000).contains(&costs[0]), "{costs:?}");
        assert!((2_800..=3_000).contains(&costs[1]), "{costs:?}");
        // Alone it has all of it.
        let (texts, _) = kept(&messages[..1], tokens(1_000));
        assert!((3_800..=4_000).contains(&clip::cost(&texts[0])));
    }

    #[test]
    fn nothing_from_before_a_message_that_does_not_fit_stays() {
        let messages = ["task", "rule", &"n".repeat(9_000), "rest"].map(user);
        // This is enough for the short messages, but not for a part of the long one.
        let texts = vec!["task".to_owned(), "rest".to_owned()];
        assert_eq!(kept(&messages, tokens(80)), (texts, 2));
    }

    #[test]
    fn no_more_messages_stay_than_allowed() {
        let messages = ["a", "b", "c", "d"].map(user);
        for (count, texts) in [
            (0, ""),
            (1, "a"),
            (2, "ad"),
            (3, "acd"),
            (4, "abcd"),
            (5, "abcd"),
        ] {
            let limits = Limits {
                count: Some(count),
                ..tokens(1_000)
            };
            let (kept, omitted) = kept(&messages, limits);
            assert_eq!((kept.concat().as_str(), omitted), (texts, 4 - texts.len()));
        }
    }

    #[test]
    fn the_newest_summary_does_not_count() {
        let old = format!("{SUMMARY} old");
        let new = format!("{SUMMARY} {}", "new ".repeat(1_000));
        let messages = [&old, "task", &new, "<runtime-state>"].map(user);
        let nothing = Limits {
            count: Some(0),
            handoff: true,
            ..tokens(0)
        };
        assert_eq!(kept(&messages, nothing), (vec![new.clone()], 1));
        let limits = Limits {
            handoff: true,
            ..tokens(10)
        };
        assert_eq!(kept(&messages, limits), (vec!["task".to_owned(), new], 0));
        assert_eq!(kept(&messages, tokens(10)), (vec!["task".to_owned()], 0));
        assert_eq!(kept(&messages[..1], limits), (vec![old], 0));
    }

    #[test]
    fn of_a_repeated_job_only_the_newest_run_counts() {
        let job = format!("{SCHEDULED}j] check");
        let recalled = format!("{RECALLED}{job}");
        let messages = ["task", &job, "rule", &recalled].map(user);
        let texts = ["task", "rule", &job].map(str::to_owned).to_vec();
        assert_eq!(kept(&messages, tokens(1_000)), (texts, 0));
    }

    #[test]
    fn of_the_messages_that_woke_a_teammate_the_last_one_counts() {
        let request = |text: &str| format!("{TEAM_REQUEST}\"content\": \"{text}\"}}]");
        let report = "<team_inbox>\n[\n  {\"content\": \"done\"}\n]";
        let messages = ["you are a teammate", &request("a"), &request("b"), report].map(user);
        let texts = vec!["you are a teammate".to_owned(), request("b")];
        assert_eq!(kept(&messages, tokens(1_000)), (texts, 0));
        // Like any other message, it comes before the rest if it is the first one.
        let messages = [&request("a"), "rule", "rest"].map(user);
        let one = Limits {
            count: Some(1),
            ..tokens(1_000)
        };
        assert_eq!(kept(&messages, one), (vec![request("a")], 2));
    }

    #[test]
    fn a_message_that_stays_whole_is_the_same_one() {
        let blocks = vec![Block::text("a"), Block::text("b")];
        let messages = [
            Arc::new(Message::user(blocks)),
            user(&format!("{RECALLED}said")),
            user("plain"),
        ];
        let (kept, omitted) = user_messages(&messages, tokens(1_000), &Secrets::default());
        assert_eq!((kept.len(), omitted), (3, 0));
        assert!(Arc::ptr_eq(&kept[0], &messages[0]) && Arc::ptr_eq(&kept[2], &messages[2]));
        assert_eq!(kept[1], user("said"));
    }
}
