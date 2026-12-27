//! Replays what the Python runtime did with transcripts, prompts and plans.

use std::collections::BTreeMap;
use std::sync::Arc;

use ml_context::Messages;
use ml_context::cache::annotate;
use ml_context::instructions::{InstructionFile, combine, section};
use ml_context::meter::Meter;
use ml_context::prompt::{Facts, runtime_facts, system, wrap_runtime_facts};
use ml_context::retain::{Limits, user_messages};
use ml_context::shrink::{Shorter, clear_old_results, drop_older_turns, snip};
use ml_context::todo::Todos;
use ml_contracts::{Expect, fixture};
use ml_protocol::{Block, Content, Json, Message, Secrets, Usage, message};

fn messages(list: &[Json]) -> Messages {
    let messages = list.iter().cloned().map(Message::from_json);
    messages.map(|message| Arc::new(message.unwrap())).collect()
}

fn secrets(value: &str) -> Secrets {
    Secrets::new([("A_TOKEN".to_owned(), value.to_owned())])
}

fn strings(list: &[Json]) -> Vec<String> {
    let strings = list.iter().map(|item| item.as_str().unwrap().to_owned());
    strings.collect()
}

fn check(before: &Messages, result: Option<Shorter>, after: &[Json], count: usize) {
    let result = result.unwrap_or(Shorter {
        messages: before.clone(),
        count: 0,
    });
    assert_eq!((result.messages, result.count), (messages(after), count));
}

#[test]
fn transcripts_are_estimated_the_same() {
    let contract = fixture("context");
    let cases = contract.list("wire");
    assert_eq!(cases.len(), 3);
    for case in cases {
        let messages = messages(case.list("messages"));
        let tokens = message::estimated_tokens(messages.iter().map(AsRef::as_ref));
        assert_eq!(tokens, case.number("estimate"));
    }
}

#[test]
fn transcripts_are_cut_and_cleared_the_same() {
    let contract = fixture("context");
    let cases = contract.list("cheap");
    assert_eq!(cases.len(), 8);
    for case in cases {
        let before = messages(case.list("messages"));
        let most = case.number("max_messages");
        let snipped = snip(&before, most, 20_000, &Secrets::default());
        let (after, removed) = (case.list("snipped"), case.number("removed"));
        check(&before, snipped, after, removed);
        let (after, cleared) = (case.list("micro"), case.number("cleared"));
        check(&before, clear_old_results(&before), after, cleared);
    }
}

#[test]
fn a_restored_transcript_is_cleared_the_same() {
    let contract = fixture("transcript");
    for seed in contract.list("seeds") {
        let [before, after] = seed.list("epochs") else {
            panic!("a seed is recorded before and after")
        };
        let before = messages(before.as_array().unwrap());
        // The other seed was put into a store that keeps nothing.
        if seed.text("name") == "sql" {
            let after = after.as_array().unwrap();
            let cleared = clear_old_results(&before);
            check(&before, cleared, after, seed.number("cleared"));
        } else {
            assert!(before.is_empty());
        }
    }
}

#[test]
fn the_same_user_messages_are_retained() {
    let contract = fixture("context");
    let cases = contract.list("retention");
    assert_eq!(cases.len(), 18);
    for (at, case) in cases.iter().enumerate() {
        let limits = Limits {
            tokens: case.number("budget"),
            count: (!case.at("max_count").is_null()).then(|| case.number("max_count")),
            handoff: case.flag("keep_handoff"),
        };
        let before = messages(case.list("messages"));
        let kept = user_messages(&before, limits, &secrets(case.text("secret")));
        let recorded = (messages(case.list("kept")), case.number("omitted"));
        assert_eq!(kept, recorded, "{at}");
    }
}

#[test]
fn older_turns_are_dropped_the_same() {
    let contract = fixture("context");
    let cases = contract.list("reactive");
    assert_eq!(cases.len(), 8);
    for case in cases {
        let before = messages(case.list("messages"));
        let tokens = message::estimated_tokens(before.iter().map(AsRef::as_ref));
        assert_eq!(tokens, case.number("estimate"));
        let after = drop_older_turns(&before, case.flag("retain"), &Secrets::default());
        assert_eq!(after, messages(case.list("result")));
    }
}

#[test]
fn a_refused_request_is_shrunk_the_same() {
    let contract = fixture("recovery");
    let case = |name: &str| {
        let mut cases = contract.list("cases").iter();
        cases.find(|case| case.text("name") == name).unwrap()
    };
    let shrunk = messages(contract.list("pair_compaction"));
    for case in [case("reactive-paired"), case("reactive-once")] {
        let [refused, repeated] = case.list("calls") else {
            panic!("the request is sent twice")
        };
        let refused = messages(refused.list("messages"));
        let after = drop_older_turns(&refused, true, &Secrets::default());
        assert_eq!(after, shrunk);
        assert_eq!(after, messages(repeated.list("messages")));
        assert_eq!(after, messages(case.list("live")));
    }
}

#[test]
fn requests_are_marked_for_the_cache_the_same() {
    let contract = fixture("loops");
    let mut replayed = 0;
    for case in contract.list("caches") {
        // Here the number of marks, their distance and their lifetime are fixed.
        if ["ttl-and-stride", "prefix-budget-only", "null-policy"].contains(&case.text("name")) {
            continue;
        }
        replayed += 1;
        let before = messages(case.list("messages"));
        // Without a system prompt the caller has an empty one, and does not send it.
        let (prompt, marked) = annotate(case.at("system").as_str().unwrap_or(""), &before);
        let recorded = match case.at("cached_system") {
            Json::Null => Json::from(""),
            recorded => recorded.clone(),
        };
        assert_eq!(prompt, recorded);
        assert_eq!(marked, messages(case.list("cached_messages")));
    }
    assert_eq!(replayed, 9);
}

#[test]
fn recorded_requests_are_marked_the_same() {
    let fork = fixture("forks");
    let reconstruction = fixture("request-reconstruction");
    let runtime = reconstruction.map("runtime");
    let request = |name: &str| {
        let request = runtime.map(name);
        (request.at("system"), request.list("messages"))
    };
    let child = (
        fork.at("child_request_system"),
        fork.list("child_request_messages"),
    );
    for (system, recorded) in [child, request("before"), request("after")] {
        let recorded = messages(recorded);
        let plain = recorded.iter().map(|message| {
            let mut message = Message::clone(message);
            if let Content::Blocks(blocks) = &mut message.content {
                for block in blocks {
                    let mut fields = block.as_object().clone();
                    fields.remove("cache_control");
                    *block = Block::from_json(Json::from(fields)).unwrap();
                }
            }
            Arc::new(message)
        });
        let plain: Messages = plain.collect();
        let [block] = system.as_array().unwrap() else {
            panic!("a system prompt is one block")
        };
        let (prompt, marked) = annotate(block.text("text"), &plain);
        assert_eq!((&prompt, marked), (system, recorded));
    }
}

#[test]
fn the_context_is_metered_the_same() {
    let contract = fixture("context");
    let cases = contract.list("meter");
    assert_eq!(cases.len(), 6);
    let mut meter = Meter::default();
    for case in cases {
        let usage = Usage(case.map("usage").clone());
        let envelope = case.text("envelope");
        meter.observe(&usage, &messages(case.list("messages")), envelope);
        let probe = messages(case.list("probe"));
        let used = meter.used(&probe, case.text("probe_envelope"));
        assert_eq!(used, case.number("used"));
        assert_eq!(meter.snapshot(), *case.map("snapshot"));
    }
}

#[test]
fn the_meter_of_a_session_reads_the_same() {
    let contract = fixture("lifecycle");
    let mut replayed = 0;
    for case in contract.list("cases") {
        let transcript = messages(case.list("messages"));
        let mut meter = Meter::default();
        let mut sent = 0;
        for event in case.list("events") {
            if event.text("type") == "model_start" {
                sent = event.number("message_count");
            }
            // A request that failed or was cancelled leaves no reading.
            if let Some(Json::Object(recorded)) = event.get("token_meter") {
                let usage = Usage(event.map("usage").clone());
                let envelope = recorded.text("anchor_envelope");
                meter.observe(&usage, &transcript[..sent], envelope);
                assert_eq!(meter.snapshot(), *recorded, "{}", case.text("name"));
                replayed += 1;
            }
        }
    }
    assert_eq!(replayed, 11);
}

#[test]
fn whatever_the_provider_reports_is_metered_the_same() {
    let hello = [Arc::new(Message::user("hello"))];
    for (name, cases) in [
        ("provider-usage-consumer", 23),
        ("provider-usage-metadata", 191),
        ("provider-usage-text", 73),
        ("provider-whole-usage", 48),
    ] {
        let mut replayed = 0;
        for case in fixture(name).list("cases") {
            // The other streams broke off before the usage was known.
            let Some(recorded) = case.get("consumer") else {
                continue;
            };
            let usage = case.at("event_usage").as_object().cloned();
            let usage = Usage(usage.unwrap_or_default());
            // Python takes a fraction, a negative number and a truth value for a count.
            // Here a count is a whole number, and what is none does not count.
            let odd = |field: &str| match usage.0.get(field) {
                Some(Json::Int(count)) => count.as_u64().is_none(),
                count => matches!(count, Some(Json::Bool(_) | Json::Float(_))),
            };
            let cached = ["cache_read_input_tokens", "cache_creation_input_tokens"];
            if odd("input_tokens") || cached.into_iter().any(odd) {
                continue;
            }
            replayed += 1;
            let mut meter = Meter::default();
            meter.observe(&usage, &hello, "fixture");
            let snapshot = meter.snapshot();
            let case = case.text("name");
            assert_eq!(
                snapshot.at("anchor_tokens"),
                recorded.at("anchor"),
                "{name}: {case}"
            );
            assert_eq!(snapshot.at("observations"), recorded.at("observations"));
            if recorded.get("used").is_some() {
                assert_eq!(
                    meter.used(&hello, "fixture"),
                    recorded.number("used"),
                    "{name}: {case}"
                );
            }
        }
        assert_eq!(replayed, cases, "{name}");
    }
}

#[test]
fn the_system_prompt_is_the_same_but_for_skills() {
    let contract = fixture("context");
    let cases = contract.list("catalogs");
    assert_eq!(cases.len(), 6);
    for case in cases {
        let mut recorded = case.text("system").to_owned();
        // There are no skills here, so the model must not be told of them.
        for part in [
            "Pull in specialized knowledge with `load_skill` only when you need it.\n",
            "\nSkills available:\npaint: 绘图",
        ] {
            assert_eq!(recorded.matches(part).count(), 1);
            recorded = recorded.replace(part, "");
        }
        let text = system(&Facts {
            workspace: "/contract",
            tools: &strings(case.list("sent")),
            omitted: &strings(case.list("omitted")),
            sandbox: None,
            instructions: "",
        });
        assert_eq!(text, recorded);
    }
}

#[test]
fn runtime_facts_are_the_same_but_for_memory() {
    let contract = fixture("prompt-composition");
    let cases = contract.list("runtime_facts");
    assert_eq!(cases.len(), 13);
    let mut with_memory = 0;
    for case in cases {
        let recipe = case.map("recipe");
        let todos = Todos::restore(recipe.at("todos"));
        let plan = match todos.is_empty() {
            true => String::new(),
            false => todos.render(),
        };
        let facts = runtime_facts(
            &plan,
            case.number("used_tokens"),
            recipe.number("threshold"),
        );
        let recorded = case.text("output");
        // There is no memory here. It is the last part.
        let memory = recorded.find("Known user memories");
        with_memory += usize::from(memory.is_some());
        let recorded = &recorded[..memory.unwrap_or(recorded.len())];
        assert_eq!(facts, recorded.trim_end_matches('\n'));
    }
    assert_eq!(with_memory, 3);
}

#[test]
fn a_plan_is_told_to_the_model_the_same() {
    let fork = fixture("forks");
    let [_, call, result, told, _] = fork.list("history") else {
        panic!("a plan is made and told in one turn")
    };
    let mut todos = Todos::default();
    let items = call.list("content")[0].at("input").at("items");
    todos.update(items).unwrap();
    assert_eq!(todos.render(), result.list("content")[0].text("content"));
    let facts = runtime_facts(&todos.render(), 0, 100_000);
    assert_eq!(wrap_runtime_facts(&facts), told.text("content"));
}

/// The files that apply to the workspace of a case, as whoever calls [`combine`] finds
/// them: from the directory with `.git` down to the workspace, and none above the root
/// that the operator has opened.
fn discover(case: &Json) -> Vec<InstructionFile> {
    let files = case.list("files").iter();
    let files: BTreeMap<&str, &str> = files
        .map(|file| (file.text("path"), file.text("hex")))
        .collect();
    let within = |directory: &str, name: &str| match directory {
        "" => name.to_owned(),
        _ => format!("{directory}/{name}"),
    };
    let workspace = case.text("workspace");
    let roots = strings(case.list("roots")).into_iter();
    let roots = roots.filter(|root| format!("{workspace}/").starts_with(&within(root, "")));
    let Some(root) = roots.max_by_key(String::len) else {
        return Vec::new();
    };
    let mut directories = vec![workspace];
    while let Some(directory) = directories.last().filter(|it| **it != root) {
        directories.push(directory.rsplit_once('/').map_or("", |(parent, _)| parent));
    }
    let project = directories.iter().position(|directory| {
        let git = within(directory, ".git");
        let inside = format!("{git}/");
        files
            .keys()
            .any(|path| *path == git || path.starts_with(&inside))
    });
    directories.truncate(project.unwrap_or(0) + 1);
    directories.reverse();
    let candidates = |directory: &&str| {
        let names = ["AGENTS.override.md", "AGENTS.md"].map(|name| within(directory, name));
        let path = names
            .into_iter()
            .find(|path| files.contains_key(path.as_str()))?;
        let hex = files[path.as_str()];
        let bytes = (0..hex.len()).step_by(2);
        let bytes = bytes.map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap());
        let name = path.strip_prefix(&within(directories[0], "")).unwrap();
        Some(InstructionFile {
            name: name.to_owned(),
            bytes: Some(bytes.collect()),
        })
    };
    directories.iter().filter_map(candidates).collect()
}

#[test]
fn instructions_are_combined_the_same() {
    let contract = fixture("codex-parity");
    let cases = contract.list("instructions");
    assert_eq!(cases.len(), 14);
    for (at, case) in cases.iter().enumerate() {
        let secrets = secrets(case.text("secret"));
        let text = combine(&discover(case), case.number("limit"), &secrets);
        assert_eq!(text, case.text("text"), "{at}");
        assert_eq!(section(&text), case.text("section"), "{at}");
    }
}

#[test]
fn plans_are_checked_and_shown_the_same() {
    let contract = fixture("runtime-tools");
    let cases = contract.list("todos");
    assert_eq!(cases.len(), 10);
    let mut todos = Todos::default();
    for case in cases {
        let updated = todos.update(case.at("items"));
        assert_eq!(updated.is_err(), case.flag("failed"));
        let output = match updated {
            Ok(()) => todos.render(),
            Err(problem) => format!("Error: {problem}"),
        };
        assert_eq!(output, case.text("output"));
        assert_eq!(todos.to_json(), *case.at("snapshot"));
        assert_eq!(todos.has_open_items(), case.flag("has_open"));
    }
}
