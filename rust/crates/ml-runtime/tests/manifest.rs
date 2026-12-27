//! Replays the short list of facts that every runtime has to share.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ml_contracts::{Expect, fixture};
use ml_protocol::{Block, Json, RunContext};
use ml_provider::scripted::Scripted;
use ml_runtime::transcript::UNKNOWN_RESULT;
use ml_runtime::{Outcome, Runtime};
use support::{Fake, Lab, anonymous, received, reply};

/// Runs one turn and returns its answer and the kinds of its events.
fn turn(runtime: &Runtime) -> (String, Vec<String>) {
    let session = runtime.create(anonymous()).unwrap();
    let watcher = session.watch(false);
    let answer = session
        .submit("go", RunContext::untrusted())
        .unwrap()
        .wait()
        .unwrap();
    let kinds = received(&watcher)
        .iter()
        .map(|frame| frame.kind().to_owned())
        .collect();
    (answer, kinds)
}

fn is_unhandled(kinds: &[String]) -> bool {
    kinds.iter().any(|kind| kind == "provider_stop_unhandled")
}

#[test]
fn the_facts_are_the_same() {
    let manifest = fixture("contract-manifest");
    let tools = Lab::new("manifest").python_tools().tools.clone();
    let names: Json = tools.iter().map(|tool| tool.spec().name.as_str()).collect();
    assert_eq!(names, *manifest.at("default_tool_names"));
    assert_eq!(manifest.text("unknown_tool_result"), UNKNOWN_RESULT);
    assert_eq!(
        manifest.number("sqlite_schema_version") as i64,
        ml_store::state::SCHEMA_VERSION
    );
}

#[test]
fn every_known_reason_to_stop_is_known() {
    let manifest = fixture("contract-manifest");
    let known = manifest
        .list("known_stop_reasons")
        .iter()
        .map(|it| it.as_str().unwrap());
    let run = |reason: &str| {
        let reason = reason.to_owned();
        let requests = AtomicUsize::new(0);
        let provider = Scripted::answering(move |_| {
            let first = requests.fetch_add(1, Ordering::SeqCst) == 0;
            Ok(match reason.as_str() {
                "refusal" => reply(Vec::new(), &reason),
                "pause_turn" | "max_tokens" if !first => {
                    reply(vec![Block::text("done")], "end_turn")
                }
                _ => reply(vec![Block::text("done")], &reason),
            })
        });
        turn(&Lab::new("reason").runtime(provider))
    };
    let mut checked = 0;
    for reason in known {
        let (answer, kinds) = run(reason);
        assert!(!is_unhandled(&kinds), "{reason}: {kinds:?}");
        let expected = if reason == "refusal" {
            manifest.text("refusal_notice")
        } else {
            "done"
        };
        assert_eq!(answer, expected, "{reason}");
        checked += 1;
    }
    assert_eq!(checked, 6);
    assert!(is_unhandled(&run("something_new").1));
}

#[test]
fn a_pause_is_resumed_only_so_often() {
    let manifest = fixture("contract-manifest");
    let requests = Arc::new(AtomicUsize::new(0));
    let provider = Scripted::answering({
        let requests = Arc::clone(&requests);
        move |_| {
            requests.fetch_add(1, Ordering::SeqCst);
            Ok(reply(vec![Block::text("not yet")], "pause_turn"))
        }
    });
    let lab = Lab::new("pause").tool(Fake::bash(|_, _| Ok(Outcome::Done(String::new()))));
    let (answer, kinds) = turn(&lab.runtime(provider));
    let resumptions = manifest.number("max_resumptions");
    assert_eq!(requests.load(Ordering::SeqCst), resumptions + 1);
    assert_eq!(
        kinds.iter().filter(|kind| *kind == "turn_paused").count(),
        resumptions
    );
    assert!(is_unhandled(&kinds));
    assert_eq!(answer, "not yet");
}
