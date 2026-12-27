//! Replays when a summary is worth a request of its own.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};

use ml_contracts::{Expect, fixture};
use ml_policy::Mode;
use ml_protocol::message::estimated_tokens;
use ml_protocol::{Block, Json, RunContext, Usage, object};
use ml_provider::scripted::Scripted;
use ml_runtime::{NewSession, Outcome};
use support::{Fake, Lab, anonymous, received, reply};

/// The provider counts a fixed part, which stands for the system prompt and the tools and
/// which no summary shrinks, and the messages.
#[test]
fn summaries_come_when_they_help() {
    let contract = fixture("codex-parity");
    let cases = contract.list("summaries");
    for case in cases {
        let (fixed, spoken) = (case.number("fixed"), case.number("spoken"));
        let requests = AtomicUsize::new(0);
        let provider = Scripted::answering(move |request| {
            let number = requests.fetch_add(1, Ordering::SeqCst);
            let is_summary = request
                .tools
                .as_ref()
                .and_then(Json::as_array)
                .is_none_or(<[Json]>::is_empty);
            let mut reply = if is_summary {
                reply(vec![Block::text("so far")], "end_turn")
            } else {
                let step = object! {"command" => format!("echo {number}")};
                let step = Block::new_tool_use(&format!("t{number}"), "bash", step);
                reply(vec![Block::text("y".repeat(spoken)), step], "tool_use")
            };
            let counted =
                fixed + estimated_tokens(request.messages.iter().map(|message| &**message));
            reply.usage = Some(Usage(
                object! {"input_tokens" => counted, "output_tokens" => 1},
            ));
            Ok(reply)
        });
        let lab = Lab::new("summaries")
            .set(
                "MINILOOP_TOKEN_THRESHOLD",
                &case.number("threshold").to_string(),
            )
            .set("MINILOOP_MAX_TURNS", &case.number("rounds").to_string())
            .tool(Fake::bash(|_, _| Ok(Outcome::Done("same".to_owned()))));
        let runtime = lab.runtime(provider);
        let session = runtime
            .create(NewSession {
                mode: Mode::Auto,
                ..anonymous()
            })
            .unwrap();
        let watcher = session.watch(false);
        let _ = session
            .submit("go", RunContext::untrusted())
            .unwrap()
            .wait();
        let purposes: Json = received(&watcher)
            .iter()
            .filter(|frame| frame.kind() == "model_start")
            .map(|frame| frame.event.at("purpose").clone())
            .collect();
        assert_eq!(purposes, *case.at("requests"), "fixed part of {fixed}");
    }
    assert_eq!(cases.len(), 4);
}
