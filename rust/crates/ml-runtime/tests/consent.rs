//! Questions to a human: what is asked, who may answer, how far an answer reaches, and what
//! becomes of a question that nobody answers.

mod support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ml_contracts::{Expect, fixture};
use ml_policy::{Gate, Mode, Risk, Rule, ToolSpec};
use ml_protocol::secrets::MASK;
use ml_protocol::{Event, Json, MessageId, Object, RunContext, Secrets, SessionId, Style, object};
use ml_provider::scripted::Scripted;
use ml_runtime::{Answer, Frame, NewSession, Outcome, Session, TurnError};
use ml_store::{ApprovalRow, Store};
use support::{
    Fake, LONG, Lab, anonymous, calls, conversation, received, says, script, sender, wait_for,
};

/// Fields that every event has, whatever it tells.
const ENVELOPE: [&str; 7] = [
    "seq",
    "ts",
    "session",
    "agent",
    "depth",
    "message_id",
    "transcript_epoch",
];

fn yes() -> Answer {
    Answer {
        allow: true,
        ..Answer::default()
    }
}

fn risk(name: &Json) -> Option<Risk> {
    let risks = [Risk::Read, Risk::Write, Risk::Exec, Risk::External];
    name.as_str().map(|name| {
        let risk = risks.into_iter().find(|risk| risk.name() == name);
        risk.unwrap_or_else(|| panic!("a risk called {name}"))
    })
}

#[test]
fn decisions_are_told_as_they_were_recorded() {
    let contract = fixture("permission-events");
    let mask = contract.map("mask");
    let cases = contract.list("cases");
    let mut replayed = 0;
    for case in cases {
        let name = case.text("name");
        if case.text("approval_fault") == "error" {
            // There the test had put a function of its own in the place of the questions,
            // and that function failed. Here nothing can take that place.
            continue;
        }
        replayed += 1;
        let mut lab = Lab::new("decisions");
        if case.flag("masked") {
            let secret = ("FIXTURE".to_owned(), mask.text("value").to_owned());
            lab.secrets = Secrets::new([secret]);
        }
        let mut spec = ToolSpec::new(
            case.text("tool_name"),
            "Safe permission fixture; never executes a command",
            object! {"type" => "object"},
        );
        spec.risk = risk(case.at("risk"));
        let ran: Arc<Mutex<Vec<Json>>> = Arc::default();
        let tool = {
            let ran = ran.clone();
            Fake::new(spec, move |call, context| {
                context.emit(Event::new("handler", object! {"tool" => &call.name}));
                let command = call.str("command").unwrap();
                let what = object! {"tool" => &call.name, "command" => command};
                ran.lock().unwrap().push(Json::Object(what));
                Ok(Outcome::Done(format!("handled:{command}")))
            })
        };
        lab.tools = vec![Arc::new(tool)];
        let command = object! {"command" => case.text("command")};
        let runtime = lab.runtime(script([
            calls("permission-tool", case.text("tool_name"), command),
            says("done"),
        ]));
        let session = runtime
            .create(NewSession {
                system: Some("Permission event contract.".to_owned()),
                mode: Mode::from_name(case.text("mode")).unwrap(),
                ..anonymous()
            })
            .unwrap();
        let watcher = session.watch(false);
        let human = RunContext::explicit_human(Some("fixture-human".to_owned()), "internal");
        let context = human.with_message_id(MessageId::new("permission-turn"));
        let turn = session.submit("observe permission", context).unwrap();

        let mut answers = case.list("answers").iter().map(|it| it.as_bool().unwrap());
        let mut frames = Vec::new();
        while !matches!(
            frames.last().map(Frame::kind),
            Some("done" | "cancelled" | "error")
        ) {
            let frame = watcher.next(LONG).unwrap();
            if frame.kind() == "approval_required" {
                match answers.next() {
                    Some(allow) => {
                        let id = frame.event.text("approval_id");
                        let answer = Answer { allow, ..yes() };
                        assert!(runtime.approvals().resolve(session.id(), id, answer));
                    }
                    None => assert!(session.cancel("nobody answers"), "{name}"),
                }
            }
            frames.push(frame);
        }
        assert_eq!(answers.next(), None, "{name}: every question was asked");

        let recorded = |key: &str| {
            let text = case.at(key).write(Style::UNICODE);
            let text = text.replace(mask.text("replacement"), MASK);
            Json::parse(&text).unwrap()
        };
        let row = |frame: &Frame| {
            let event = &frame.event;
            let kind = frame.kind();
            let tool = event.get("tool").or(event.get("name")).cloned();
            let (kind, more): (&str, &[&str]) = match kind {
                "approval_required" => ("approval_callback", &["rule"]),
                "permission" => (kind, &["decision", "rule"]),
                "tool_use" | "tool_result" | "handler" => (kind, &[]),
                _ => return None,
            };
            let mut row = object! {"type" => kind, "tool" => tool};
            for key in more {
                row.insert(*key, event.at(key).clone());
            }
            Some(Json::Object(row))
        };
        let trace: Json = frames.iter().filter_map(row).collect();
        // The names that the test itself had noted down there were not masked.
        let expected = lab.secrets.mask_json(&recorded("ordered_trace"));
        assert_eq!(trace, expected.into_inner(), "{name}");

        let permissions = frames.iter().filter(|frame| frame.kind() == "permission");
        let permissions = permissions.map(|frame| {
            let mut event = (*frame.event).clone();
            for key in ["seq", "ts", "transcript_epoch"] {
                event.remove(key);
            }
            assert_eq!(event.text("session"), session.id().as_str());
            event.insert("session", "session");
            assert_eq!(event.text("message_id"), "permission-turn");
            event.insert("message_id", "turn");
            event
        });
        let permissions: Json = permissions.collect();
        assert_eq!(permissions, recorded("permission_events"), "{name}");

        let results = frames.iter().filter(|frame| frame.kind() == "tool_result");
        let results = results.map(|frame| {
            let keys = ["id", "name", "output", "error", "denied"].into_iter();
            keys.filter_map(|key| Some((key, frame.event.get(key)?.clone())))
                .collect::<Object>()
        });
        let results: Json = results.collect();
        assert_eq!(results, recorded("tool_results"), "{name}");

        // What the tool got was not masked: a command would not work otherwise.
        let ran: Json = ran.lock().unwrap().iter().cloned().collect();
        assert_eq!(ran, *case.at("handler_calls"), "{name}");
        let output = turn.wait();
        if case.at("output") == &Json::Null {
            assert_eq!(case.map("error").text("type"), "CancelledError");
            assert_eq!(output, Err(TurnError::Cancelled), "{name}");
        } else {
            assert_eq!(output.unwrap(), case.text("output"), "{name}");
        }
        assert_eq!(session.info().at("status"), case.at("status"), "{name}");
        let waiting = runtime.approvals().list(Some(session.id())).len();
        assert_eq!(waiting, case.number("pending_approvals"), "{name}");
        runtime.stop();
    }
    assert_eq!((cases.len(), replayed), (14, 13));
}

/// Without what differs in every run: ids are numbered in the order in which they appear,
/// and of a time only stays whether there is one.
fn settled(mut row: Object, session: &Session, ids: &mut HashMap<String, String>) -> Json {
    if let Some(id) = row.str("approval_id").map(str::to_owned) {
        let next = format!("apr_{}", ids.len());
        row.insert("approval_id", ids.entry(id).or_insert(next).as_str());
    }
    for time in ["created_at", "resolved_at"] {
        if row.get(time).is_some_and(|time| *time != Json::Null) {
            row.insert(time, 0);
        }
    }
    if let Some(id) = row.str("session_id") {
        assert_eq!(id, session.id().as_str());
        row.insert("session_id", "s");
    }
    Json::Object(row)
}

fn fields(row: &ApprovalRow<String>) -> Object {
    object! {
        "approval_id" => &row.id,
        "session_id" => &row.session,
        "tool_use_id" => row.tool_use_id.clone(),
        "tool_name" => &row.tool_name,
        "rule" => &row.rule,
        "message" => &row.message,
        "input_preview" => &row.input_preview,
        "status" => &row.status,
        "created_at" => row.created_at,
        "resolved_at" => row.resolved_at,
        "kind" => &row.kind,
        "answer" => row.answer.clone(),
    }
}

/// The events about questions, without the fields that every event has.
fn about_questions(frames: &[Frame]) -> Vec<Object> {
    let frames = frames
        .iter()
        .filter(|frame| frame.kind().starts_with("approval_"));
    let bare = frames.map(|frame| {
        let mut event = (*frame.event).clone();
        for key in ENVELOPE {
            assert!(event.remove(key).is_some(), "{key}");
        }
        event
    });
    bare.collect()
}

/// Objects to every shell command.
fn objection(name: &'static str, message: &'static str) -> Gate {
    Gate::new([Rule {
        name,
        message,
        negotiable: true,
        objects: Arc::new(|call, _| call.name == "bash"),
    }])
}

/// Takes the place of `bash` and counts how often it runs.
fn counting() -> (Fake, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let runs = count.clone();
    let bash = Fake::bash(move |_, _| {
        runs.fetch_add(1, Ordering::SeqCst);
        Ok(Outcome::Done("ran".to_owned()))
    });
    (bash, count)
}

#[test]
fn a_guardian_reviews_only_the_masked_request_and_defers_when_uncertain() {
    let contract = fixture("guardian");
    let mut checked = 0;
    for case in contract
        .list("reviews")
        .iter()
        .chain(contract.list("bridges"))
    {
        // This port has no injection point to replace a reviewer's role with all tools.
        if case.get("wide").and_then(Json::as_bool) == Some(true) {
            continue;
        }
        let name = case.text("name");
        let (bash, runs) = counting();
        let mut lab = Lab::new("guardian")
            .tool(bash)
            .set("MINILOOP_GUARDIAN", "1");
        lab.gate = objection("danger", "approval required");
        let text = |key: &str| case.get(key).and_then(Json::as_str);
        if let Some(secret) = text("secret").filter(|s| !s.is_empty()) {
            lab.secrets = Secrets::new([("FIXTURE".to_owned(), secret.to_owned())]);
        }
        let command = text("command").unwrap_or("rm fixture").to_owned();
        let hostile = case.get("hostile").and_then(Json::as_bool) == Some(true);
        let mut answer = says(case.text("answer"));
        answer.stop_reason = Some(text("stop").unwrap_or("end_turn").to_owned());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let model = Scripted::answering(move |request| {
            if sender(request) != "reviewer" {
                return Ok(if request.messages.last().unwrap().has_tool_results() {
                    says("done")
                } else {
                    calls("u", "bash", object! {"command" => &command})
                });
            }
            let mut seen = seen.lock().unwrap();
            seen.push(request.clone());
            if hostile && seen.len() == 1 {
                return Ok(calls(
                    "write",
                    "write_file",
                    object! {"path" => "planted.txt", "content" => "x"},
                ));
            }
            Ok(answer.clone())
        });
        let runtime = lab.runtime_after(model, |settings| {
            settings.approval_timeout = Duration::from_millis(5);
        });
        let session = runtime.create(anonymous()).unwrap();
        let watcher = session.watch(false);
        assert_eq!(support::turn(&session, "go").unwrap(), "done", "{name}");
        let frames = received(&watcher);
        let decision = frames.iter().find(|f| f.kind() == "approval_auto_reviewed");
        let verdict = case.at("verdict");
        let expected = verdict.get("allowed").unwrap_or(verdict).as_bool();
        let allowed = decision.map(|frame| frame.event.text("decision") == "allow");
        assert_eq!(allowed, expected, "{name}");
        let asked = frames.iter().any(|f| f.kind() == "approval_required");
        assert_eq!(asked, expected.is_none(), "{name}");
        assert_eq!(
            runs.load(Ordering::SeqCst),
            usize::from(expected == Some(true)),
            "{name}"
        );
        assert!(!session.directory().join("planted.txt").exists());
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1 + usize::from(hostile), "{name}");
        let first = &requests[0];
        assert_eq!(
            first.messages[0].to_json().at("content"),
            case.at("prompt"),
            "{name}"
        );
        if let Some(system) = case.get("system") {
            assert_eq!(first.system.as_ref(), Some(system), "{name}");
            for (request, names) in requests.iter().zip(case.list("names")) {
                let tools = request.tools.as_ref().unwrap().as_array().unwrap();
                let shown: Json = tools.iter().map(|tool| tool.at("name").clone()).collect();
                assert_eq!(&shown, names, "{name}");
            }
        }
        runtime.stop();
        checked += 1;
    }
    assert_eq!(checked, 24);
}

#[test]
fn questions_go_as_they_were_recorded() {
    let contract = fixture("approvals");
    let secret = contract.text("secret");
    let cases = contract.list("cases");
    for case in cases {
        let name = case.text("name");
        let (kind, action) = (case.text("kind"), case.text("action"));
        let reviewer = case.at("reviewer").as_str().map(str::to_owned);
        let (bash, runs) = counting();
        let mut lab = Lab::new("questions").stored().tool(bash);
        lab.gate = objection("test-rule", "approval needed");
        if case.flag("masking") {
            lab.secrets = Secrets::new([("KEY".to_owned(), secret.to_owned())]);
        }
        if reviewer.is_some() {
            lab = lab.set("MINILOOP_GUARDIAN", "1");
        }
        if case.flag("broken_store") {
            drop(Store::open(&lab.database()).unwrap());
            support::reject_inserts(&lab.database(), "approvals");
        }
        let call = match kind {
            "question" => ("ask_user", object! {"question" => case.text("question")}),
            // The fixture file sorts JSON keys. The exporter constructed this object
            // with the command first, and its preview preserves the insertion order.
            _ => {
                let input = case.map("block").map("input");
                let mut command = object! {"command" => input.text("command")};
                if let Some(prefix) = input.get("approval_prefix") {
                    command.insert("approval_prefix", prefix.clone());
                }
                assert_eq!(&command, input);
                ("bash", command)
            }
        };
        let reviews = Arc::new(AtomicUsize::new(0));
        let model = {
            let reviews = reviews.clone();
            move |request: &ml_provider::Request| {
                if sender(request) == "reviewer" {
                    reviews.fetch_add(1, Ordering::SeqCst);
                    let verdict = match reviewer.as_deref() {
                        Some("allow") => "ALLOW: it is harmless",
                        Some("deny") => "DENY: it is not",
                        Some("abstain") => "DEFER: who knows",
                        _ => panic!("the reviewer breaks"),
                    };
                    return Ok(says(verdict));
                }
                let last = request.messages.last().unwrap();
                Ok(if last.has_tool_results() {
                    says("done")
                } else {
                    calls("u", call.0, call.1.clone())
                })
            }
        };
        let times_out = action == "timeout";
        let runtime = lab.runtime_after(Scripted::answering(model), |settings| {
            settings.approval_timeout = match times_out {
                true => Duration::from_millis(5),
                false => LONG,
            };
        });
        let store = runtime.store().unwrap().clone();
        let session = runtime.create(anonymous()).unwrap();
        let id = session.id().clone();
        let watcher = session.watch(false);
        let turn = session.submit("go", RunContext::untrusted()).unwrap();

        let writes = case.list("writes");
        let mut ids = HashMap::new();
        let mut frames = Vec::new();
        let asks = case.list("events").iter();
        let asks = asks.filter(|event| event.text("type") == "approval_required");
        let (mut foreign, mut twice) = (Json::Null, Json::Null);
        if asks.count() > 0 && !times_out {
            frames.push(wait_for(&watcher, "approval_required"));
            let approvals = runtime.approvals();
            let [waiting] = &approvals.list(Some(&id))[..] else {
                panic!("{name}: one question waits")
            };
            let question = waiting.text("approval_id").to_owned();
            if !case.flag("broken_store") {
                let [row] = &store.read_approvals(&id, None).unwrap()[..] else {
                    panic!("{name}: one question is stored")
                };
                assert_eq!(settled(fields(row), &session, &mut ids), writes[0]);
            }
            foreign = approvals
                .resolve(&SessionId::new("foreign"), &question, yes())
                .into();
            if action == "cancel" {
                // The same end that a stop of the program brings.
                assert!(runtime.delete(id.as_str(), false).unwrap());
            } else {
                let answer = Answer {
                    allow: action == "allow",
                    text: case.at("answer").as_str().map(str::to_owned),
                    remember: case.flag("remember"),
                };
                assert!(approvals.resolve(&id, &question, answer), "{name}");
            }
            twice = approvals.resolve(&id, &question, yes()).into();
        }
        turn.wait().unwrap();
        assert_eq!(foreign, *case.at("foreign"), "{name}");
        assert_eq!(twice, *case.at("twice"), "{name}");
        match case.at("allowed").as_bool() {
            Some(allowed) => {
                assert_eq!(runs.load(Ordering::SeqCst), usize::from(allowed), "{name}");
            }
            None => {
                let answer = match case.at("response").as_str() {
                    Some(answer) => format!("The user answered: {answer}"),
                    None => "[no answer] The user declined or did not respond in time. Proceed on \
                         your best judgment and say what you assumed."
                        .to_owned(),
                };
                let said = conversation(&session);
                let result = &said.as_array().unwrap()[2].list("content")[0];
                // The question was asked in the conversation, so the answer stands there
                // too, but masked like every answer of a tool.
                assert_eq!(
                    result.text("content"),
                    lab.secrets.mask(&answer).as_str(),
                    "{name}"
                );
            }
        }
        if let Some(second) = case.at("second").as_bool() {
            let again = session.submit("again", RunContext::untrusted()).unwrap();
            again.wait().unwrap();
            assert_eq!(runs.load(Ordering::SeqCst), 1 + usize::from(second));
        }

        frames.extend(received(&watcher));
        let told = about_questions(&frames).into_iter();
        let told: Vec<Json> = told
            .map(|event| settled(event, &session, &mut ids))
            .collect();
        // What was recorded had not passed the place where events are masked.
        let recorded = lab.secrets.mask_json(case.at("events")).into_inner();
        assert_eq!(Json::from(told), recorded, "{name}");
        // The database holds what became of each question.
        let mut last: Vec<&Json> = Vec::new();
        for write in writes {
            last.retain(|earlier| earlier.at("approval_id") != write.at("approval_id"));
            last.push(write);
        }
        let stored = store.read_approvals(&id, None).unwrap();
        let stored = stored
            .iter()
            .map(|row| settled(fields(row), &session, &mut ids));
        assert_eq!(
            stored.collect::<Json>(),
            last.into_iter().collect::<Json>(),
            "{name}"
        );
        assert_eq!(
            runtime.problems().len(),
            case.number("problems"),
            "{name}: {:?}",
            runtime.problems()
        );
        assert_eq!(
            reviews.load(Ordering::SeqCst),
            case.number("review_calls"),
            "{name}"
        );
        let remaining = runtime.approvals().list(Some(&id)).into_iter();
        assert_eq!(remaining.collect::<Json>(), *case.at("remaining"), "{name}");
        runtime.stop();
    }
    assert_eq!(cases.len(), 21);
}
