//! Cancellations across the model, an ordered batch and a nested turn.

mod support;

use ml_protocol::{Block, CancelToken, Content, RunContext, object};
use ml_provider::scripted::Scripted;
use ml_runtime::{Outcome, TurnError};
use std::sync::mpsc;
use support::bench::{Bench, objection};
use support::{Fake, LONG, Lab, anonymous, calls, reply, says, script};

fn interrupt(point: u64) -> u64 {
    let lab = Lab::new("interrupt");
    let model = Scripted::answering(|request| {
        let last = &request.messages.last().unwrap().content;
        Ok(match last {
            Content::Text(text) if text == "go" => {
                let input = object! {"prompt" => "look"};
                let task = Block::new_tool_use("task-id", "task", input);
                let file = object! {"path" => "sample"};
                let read = Block::new_tool_use("file-id", "read_file", file);
                reply(vec![task, read], "tool_use")
            }
            Content::Text(text) if text == "look" => {
                calls("nested", "read_file", object! {"path" => "sample"})
            }
            _ => says("done"),
        })
    });
    let bench = Bench::new(&lab, model);
    std::fs::write(bench.session.directory().join("sample"), "ok").unwrap();
    let cancel = CancelToken::cancelling_at(point);
    let turn = bench
        .session
        .submit_cancellable("go", RunContext::untrusted(), &cancel)
        .unwrap();
    let outcome = turn.wait_for(LONG).expect("interrupted turn did not stop");
    let events = bench.events();
    let ids = |kind: &str| {
        events
            .iter()
            .filter(|event| event.kind() == kind)
            .map(|frame| frame.event.str("run_id").unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("subagent_start"), ids("subagent_end"), "point {point}");
    if point == 0 {
        assert_eq!(outcome.as_deref(), Ok("done"));
        assert_eq!(ids("subagent_start").len(), 1);
        assert_eq!(bench.provider.requests().len(), 4);
    } else {
        assert!(
            matches!(outcome, Ok(_) | Err(TurnError::Cancelled)),
            "point {point}: {outcome:?}"
        );
    }
    assert_eq!(objection(&bench.session.messages()), None, "point {point}");
    assert!(!bench.session.is_busy());
    bench.check();
    cancel.points_seen()
}

#[test]
fn every_cancellation_checkpoint_leaves_a_conversation_that_can_continue() {
    let points = interrupt(0);
    assert!(points > 10);
    for point in 1..=points {
        interrupt(point);
    }
}

#[test]
fn withdrawing_a_queued_turn_does_not_cancel_the_active_one() {
    let (started, waiting) = mpsc::channel();
    let (resume, proceed) = mpsc::channel();
    let proceed = std::sync::Mutex::new(proceed);
    let lab = Lab::new("queue").tool(Fake::bash(move |_, _| {
        started.send(()).unwrap();
        proceed.lock().unwrap().recv_timeout(LONG).unwrap();
        Ok(Outcome::Done("read".to_owned()))
    }));
    let runtime = lab.runtime(script([
        calls("tool", "bash", object! {"command" => "pwd"}),
        says("finished"),
    ]));
    let session = runtime.create(anonymous()).unwrap();
    let active = session.submit("active", RunContext::untrusted()).unwrap();
    waiting.recv_timeout(LONG).unwrap();
    let cancel = CancelToken::new();
    let queued = session
        .submit_cancellable("queued", RunContext::untrusted(), &cancel)
        .unwrap();
    cancel.cancel();
    assert_eq!(queued.wait_for(LONG), Some(Err(TurnError::Cancelled)));
    assert!(session.is_busy());
    resume.send(()).unwrap();
    assert_eq!(active.wait_for(LONG), Some(Ok("finished".to_owned())));
    assert_eq!(session.messages().len(), 4);
    runtime.stop();
}
