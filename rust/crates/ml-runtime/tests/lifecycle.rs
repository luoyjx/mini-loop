//! Replays recorded turns: what clients are told, in which order, and what the model is
//! shown the next time.

mod support;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use ml_contracts::{Expect, fixture};
use ml_policy::{Mode, Rule};
use ml_protocol::{Block, Json, Object, RunContext, Style, Usage, object};
use ml_provider::scripted::Scripted;
use ml_provider::{ErrorKind, Provider, ProviderError};
use ml_runtime::{Frame, NewSession, Outcome, Session};
use support::{Fake, LONG, Lab, Silent, conversation, received, reply};

/// Fields that differ in every run, or that only a recording or a database fills in.
const VOLATILE: [&str; 7] = [
    "ts",
    "duration_ms",
    "trajectory_id",
    "trajectory_status",
    "trajectory_recording_error",
    "state_persisted",
    "persist_error",
];

/// Events as the contract holds them: without what is different in every run, with ids that
/// are numbered in the order of their appearance, and without the pieces of an answer that
/// is still being written, which the recorded runs did not ask for.
fn projected(session: &Session, name: &str, frames: &[Frame]) -> Vec<Json> {
    let mut names: HashMap<String, String> = HashMap::new();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut last = 0;
    let mut projected = Vec::new();
    for frame in frames {
        assert!(frame.seq.0 > last, "numbers only grow");
        last = frame.seq.0;
        if frame.ephemeral || frame.kind() == "stream_start" {
            continue;
        }
        let mut event = Object::new();
        for (key, value) in frame.event.iter() {
            let mut value = value.clone();
            match key {
                "stream_id" => continue,
                key if VOLATILE.contains(&key) => continue,
                "seq" => value = Json::from(projected.len() + 1),
                "session" => {
                    assert_eq!(value.as_str(), Some(session.id().as_str()));
                    value = Json::from(name);
                }
                // The recorded agents were made for the test, which named them like their
                // sessions. Every other session calls its agent this.
                "agent" => {
                    assert_eq!(value.as_str(), Some("main"));
                    value = Json::from(name);
                }
                "span_id" | "parent_span_id" | "action_id" | "activity_id" | "message_id"
                | "parent_message_id" => {
                    if let Some(id) = value.as_str() {
                        let kind = match id.split('_').next().unwrap() {
                            "act" if id.len() > 20 => "action",
                            "act" => "activity",
                            "model" => "model",
                            "tool" => "tool",
                            "msg" => "msg",
                            other => panic!("an id of the kind {other}"),
                        };
                        let name = names.entry(id.to_owned()).or_insert_with(|| {
                            let count = counts.entry(kind).or_default();
                            *count += 1;
                            format!("{kind}_{count}")
                        });
                        value = Json::from(name.as_str());
                    }
                }
                _ => {}
            }
            event.insert(key, value);
        }
        projected.push(Json::Object(event));
    }
    projected
}

fn facts(session: &Session, keys: &[&str]) -> Json {
    let info = session.info();
    Json::Object(
        keys.iter()
            .map(|key| (*key, info.at(key).clone()))
            .collect(),
    )
}

/// What the recorded model answers.
fn model(case: &Json) -> Arc<dyn Provider> {
    let name = case.text("name").to_owned();
    if name == "cancel-model" {
        return Arc::new(Silent);
    }
    let usages: Vec<Usage> = case
        .list("events")
        .iter()
        .filter(|event| event.text("type") == "model_end")
        .filter_map(|event| event.get("usage")?.as_object().cloned().map(Usage))
        .collect();
    let requests = AtomicUsize::new(0);
    Arc::new(Scripted::answering(move |_| {
        let request = requests.fetch_add(1, Ordering::SeqCst);
        let text = |text: &str| vec![Block::text(text)];
        let (content, stop_reason) = match (name.as_str(), request) {
            ("provider-error", _) => {
                return Err(ProviderError {
                    kind: ErrorKind::Other,
                    status: None,
                    message: "offline fail".to_owned(),
                    retry_after: None,
                });
            }
            ("refusal", _) => (Vec::new(), "refusal"),
            ("unknown-stop", _) => (text("complete"), "future_stop"),
            ("pause", 0) => (text("partial"), "pause_turn"),
            ("completed" | "denied" | "cancel-tool" | "failed-tool", 0) => {
                let search = Block::new_tool_use("u1", "bash", object! {"command" => "rg main ."});
                (
                    vec![Block::text("Inspect files. More context."), search],
                    "tool_use",
                )
            }
            _ => (text("complete"), "end_turn"),
        };
        let mut reply = reply(content, stop_reason);
        reply.usage = Some(usages[request].clone());
        Ok(reply)
    }))
}

#[test]
fn turns_go_as_they_were_recorded() {
    let contract = fixture("lifecycle");
    let cases = contract.list("cases");
    assert_eq!(cases.len(), 9);
    for case in cases {
        let name = case.text("name");
        let (started, has_started) = mpsc::channel();
        let what = name.to_owned();
        let bash = Fake::bash(move |_, context| {
            if what == "cancel-tool" {
                started.send(()).unwrap();
                context.cancel.wait(LONG)?;
            }
            Ok(if what == "failed-tool" {
                Outcome::Failed("tool failed".to_owned())
            } else {
                Outcome::Done("same".to_owned())
            })
        });
        let mut lab = Lab::new("lifecycle").python_tools().tool(bash);
        if name == "denied" {
            lab.gate = lab.gate.clone().with_rule(Rule {
                name: "policy",
                message: "blocked by policy",
                negotiable: false,
                objects: Arc::new(|_, _| true),
            });
        }
        let runtime = lab.runtime_with(model(case));
        let session = runtime
            .create(NewSession {
                system: Some("stable".to_owned()),
                mode: Mode::Auto,
                ..support::anonymous()
            })
            .unwrap();
        let watcher = session.watch(false);
        let turn = session.submit("go", RunContext::untrusted()).unwrap();
        let mut frames = Vec::new();
        if name.starts_with("cancel-") {
            if name == "cancel-tool" {
                has_started.recv_timeout(LONG).unwrap();
            } else {
                loop {
                    let frame = watcher.next(LONG).unwrap();
                    let is_asking = frame.kind() == "model_start";
                    frames.push(frame);
                    if is_asking {
                        break;
                    }
                }
            }
            let before = ["status", "activity", "busy", "run_count"];
            assert_eq!(facts(&session, &before), *case.at("before"), "{name}");
            assert!(session.cancel("stop now"));
            assert!(turn.wait().is_err());
        } else {
            let output = case.text("output").replace("RuntimeError", "Other");
            assert_eq!(turn.wait().unwrap(), output, "{name}");
        }
        frames.extend(received(&watcher));
        drop(watcher);

        // Errors of a provider have a name of their own here, and so do refused calls.
        let expected = |value: &Json| {
            let text = value.write(Style::PYTHON).replace("RuntimeError", "Other");
            let text = if name == "denied" {
                text.replace("blocked by policy", "Permission denied: blocked by policy")
            } else {
                text
            };
            Json::parse(&text).unwrap()
        };
        let mut told = projected(&session, name, &frames);
        let mut recorded: Vec<Json> = case.list("events").iter().map(expected).collect();
        if name == "denied" {
            // The recorded run had a policy that did not say why. With another text in the
            // conversation the counts are others as well.
            told.retain(|event| event.text("type") != "permission");
            for events in [&mut told, &mut recorded] {
                for event in events {
                    let Json::Object(event) = event else {
                        unreachable!()
                    };
                    for key in ["seq", "input_tokens_estimate", "token_meter"] {
                        event.remove(key);
                    }
                }
            }
        }
        for (told, recorded) in told.iter().zip(&recorded) {
            assert_eq!(told, recorded, "{name}");
        }
        assert_eq!(told.len(), recorded.len(), "{name}");
        assert_eq!(
            conversation(&session),
            expected(case.at("messages")),
            "{name}"
        );
        let after = [
            "status",
            "activity",
            "busy",
            "run_count",
            "message_count",
            "subscribers",
        ];
        assert_eq!(facts(&session, &after), *case.at("info"), "{name}");
        runtime.stop();
    }
}

#[test]
fn a_client_that_does_not_keep_up_loses_the_oldest_events() {
    let contract = fixture("lifecycle");
    let bus = contract.map("bus");
    let lab = Lab::new("bus").tool(Fake::bash({
        let (queue, kept) = (bus.number("queue"), 305);
        move |_, context| {
            for _ in 0..queue + kept {
                context.emit(ml_protocol::Event::new(
                    "status",
                    object! {"status" => "idle"},
                ));
            }
            for _ in 0..5 {
                context.emit(ml_protocol::Event::progress(
                    "assistant_delta",
                    object! {"text" => "piece"},
                ));
            }
            Ok(Outcome::Done(String::new()))
        }
    }));
    let provider = support::script([
        support::calls("a", "bash", object! {"command" => "x"}),
        support::says("ok"),
    ]);
    let runtime = lab.runtime(provider);
    let session = runtime.create(support::anonymous()).unwrap();
    let watcher = session.watch(false);
    session
        .submit("go", RunContext::untrusted())
        .unwrap()
        .wait()
        .unwrap();
    let live = received(&watcher);
    assert_eq!(live.len(), bus.number("live_count"));
    assert_eq!(
        watcher.shed().0 + 1,
        live[0].seq.0,
        "the client is told what it missed"
    );
    let last = live.last().unwrap().seq;
    let replay = received(&session.watch(true));
    assert_eq!(replay.len(), bus.number("replay_count"));
    assert_eq!(replay.last().unwrap().seq, last);
    assert!(replay.iter().all(|frame| !frame.ephemeral));
    let pieces = live
        .iter()
        .filter(|frame| frame.event.str("text") == Some("piece"));
    assert_eq!(pieces.count(), bus.number("ephemeral_live"));
}
