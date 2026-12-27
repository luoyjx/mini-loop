//! What comes back after the end of a process, however it ended.

mod support;

use std::collections::BTreeMap;
use std::sync::Arc;

use ml_contracts::{Expect, fixture};
use ml_protocol::{ApprovalId, EventSeq, Json, Secrets, SessionId, object};
use ml_runtime::{NewSession, Refusal, Session, TurnError};
use ml_store::{ApprovalRow, SessionRow, Store};
use support::{LONG, Lab, conversation, says, script, turn};

const UNKNOWN: &str = "[unknown]";
const NOT_RUN: &str = "[not run]";

fn masked(value: &Json) -> ml_protocol::Masked<Json> {
    Secrets::default().mask_json(value)
}

/// The number of the newest event that a session knows of: one more is a number that nobody
/// has given out.
fn newest_number(session: &Session) -> u64 {
    let is_given_out = |seq: u64| {
        let caught_up = session.catch_up(EventSeq(seq)).unwrap();
        caught_up.gap != Some("cursor_ahead")
    };
    (1..100)
        .find(|seq| !is_given_out(*seq))
        .expect("unexpected event count")
        - 1
}

/// The answers that the harness gave to calls in the place of a tool, by the ids of the calls.
fn repaired(messages: &[Json]) -> BTreeMap<String, String> {
    let blocks = messages
        .iter()
        .filter_map(|message| message.at("content").as_array())
        .flatten();
    blocks
        .filter(|block| block.text("type") == "tool_result")
        .filter(|block| {
            [UNKNOWN, NOT_RUN]
                .iter()
                .any(|text| block.text("content").starts_with(text))
        })
        .map(|block| {
            let (id, text) = (block.text("tool_use_id"), block.text("content"));
            (id.to_owned(), text.to_owned())
        })
        .collect()
}

#[test]
fn stored_sessions_come_back_as_they_were_recorded() {
    let contract = fixture("state-restore");
    let cases = contract.list("cases");
    let id = SessionId::new("saved");
    for case in cases {
        let name = case.text("name");
        let lab = Lab::new(&format!("restore-{name}")).stored();
        let store = Store::open(&lab.database()).unwrap();
        let workspace = lab.root.join("missing-workspace");
        let todos = case.at("saved_todos");
        store
            .upsert_session(&SessionRow {
                id: id.clone(),
                workspace: workspace.display().to_string(),
                workspace_bound: true,
                system: Some("recorded system".to_owned()),
                created_at: 10.0,
                run_count: 4,
                status: "running".to_owned(),
                owner: "tenant".to_owned(),
                todos: masked(todos),
                steering: masked(case.at("saved_steering")),
            })
            .unwrap();
        let initial: Vec<_> = case.list("initial").iter().map(masked).collect();
        store.append_messages(&id, 2, &initial).unwrap();
        // Its number is ahead of its row, as it is after progress that was not stored.
        let event = object! {
            "type" => "status", "status" => "running", "seq" => 9, "session" => "saved",
            "transcript_epoch" => 2, "ts" => 10.0,
        };
        let event = Secrets::default().mask_object(&event);
        store.append_event(&id, &event).unwrap();
        if name == "tools" {
            let text = |text| Secrets::default().mask(text);
            store
                .write_approval(&ApprovalRow {
                    id: ApprovalId::new("pending"),
                    session: id.clone(),
                    tool_use_id: Some("parked".to_owned()),
                    tool_name: "bash".to_owned(),
                    rule: "risk".to_owned(),
                    message: text("pending"),
                    input_preview: text("{}"),
                    status: "pending".to_owned(),
                    created_at: 11.0,
                    resolved_at: None,
                    kind: "permission".to_owned(),
                    answer: None,
                })
                .unwrap();
        }
        if name == "foreign" {
            assert!(store.acquire_lease(&id, "foreign", LONG).unwrap());
        }

        let first = lab.runtime(script([]));
        first.restore().unwrap();
        let session = first.get("saved").unwrap();
        first.restore().unwrap();
        assert!(Arc::ptr_eq(&session, &first.get("saved").unwrap()));
        assert_eq!(first.list().len(), 1, "a session comes back once");
        let info = session.info();
        let row = store.load_session(&id).unwrap().unwrap();
        let restored = store.load_messages(&id, None).unwrap();
        assert_eq!(conversation(&session), Json::from_iter(restored.clone()));
        let holder = store.lease_holder(&id).unwrap().unwrap();
        let approvals = store.read_approvals(&id, None).unwrap().into_iter();
        let approvals = approvals.map(|row| {
            object! {
                "id" => row.id.as_str(), "status" => row.status, "resolved" => row.resolved_at.is_some(),
            }
        });
        let mut shown = object! {
            "name" => name,
            "initial" => case.at("initial").clone(),
            "restored" => restored.clone(),
            "message_count" => info.at("message_count").clone(),
            "epoch" => store.transcript_epoch(&id).unwrap(),
            "seq_after_restore" => newest_number(&session),
            "physical_cursor" => store.last_event(&id).unwrap().0,
            "status" => info.at("status").clone(),
            "busy" => info.at("busy").clone(),
            "mode" => info.at("permission_mode").clone(),
            "owner" => session.owner(),
            "created_at" => session.created_at(),
            "run_count" => info.at("run_count").clone(),
            "bound" => info.at("workspace_bound").clone(),
            "workspace_recreated" => workspace.is_dir(),
            "live_todos" => info.at("todos").clone(),
            "saved_todos" => row.todos,
            "saved_steering" => row.steering,
            "repaired" => repaired(&restored).into_keys().rev().collect::<Json>(),
            "confirmed" => holder != "foreign",
            "approvals" => approvals.collect::<Json>(),
            "duplicate_restore_count" => 0,
        };

        store.release_lease(&id, &holder).unwrap();
        if name == "foreign" {
            assert!(store.acquire_lease(&id, "foreign", LONG).unwrap());
        }
        let provider = Arc::new(script([says("I go on.")]));
        let second = lab.runtime_with(provider.clone());
        second.restore().unwrap();
        let again = second.get("saved").unwrap();
        let info = again.info();
        shown.insert("second_messages", info.at("message_count").clone());
        shown.insert("second_todos", info.at("todos").clone());
        let mut expected = case.as_object().unwrap().clone();
        for absent in ["omitted", "goal_armed"] {
            // About personal skills and goals, which are not ported.
            expected.remove(absent).unwrap();
        }
        // What waits is told by its number and shown by the turn below.
        for (steering, info) in [("live_steering", session.info()), ("second_steering", info)] {
            let steering = expected.remove(steering).unwrap();
            let steering = steering.as_array().unwrap();
            assert_eq!(info.number("pending_steering"), steering.len(), "{name}");
        }
        assert_eq!(shown, expected, "{name}");

        let answer = turn(&again, "go on");
        if name == "foreign" {
            let refusal = "LeaseLost: session saved is held by 'foreign'; this process ('";
            assert!(
                matches!(&answer, Err(TurnError::Lost(text)) if text.starts_with(refusal)),
                "{answer:?}"
            );
            assert_eq!(store.message_count(&id, None).unwrap(), initial.len());
        } else {
            assert_eq!(answer.as_deref(), Ok("I go on."), "{name}");
            let asked = provider.requests()[0].messages.clone();
            let told = |text: &str| {
                let texts = asked.iter().filter_map(|message| match &message.content {
                    ml_protocol::Content::Text(value) => Some(value),
                    _ => None,
                });
                texts.filter(|said| said.contains(text)).count()
            };
            assert_eq!(told("queued request"), 1, "{name}");
        }
        first.stop();
        second.stop();
    }
    assert_eq!(cases.len(), 7);
}

#[test]
fn a_foreign_lease_prevents_deletion_as_well_as_a_turn() {
    let lab = Lab::new("foreign-delete").stored();
    let first = lab.runtime(script([says("still working")]));
    let session = first.create(support::anonymous()).unwrap();
    let id = session.id().as_str();
    let other = lab.runtime(script([]));
    other.restore().unwrap();
    assert!(matches!(
        other.delete(id, false),
        Err(ml_runtime::Refusal::Conflict(_))
    ));
    assert!(other.get(id).is_some());
    assert_eq!(turn(&session, "go").unwrap(), "still working");
    first.stop();
    assert!(other.delete(id, false).unwrap());
    other.stop();
    assert!(
        other
            .store()
            .unwrap()
            .load_session(session.id())
            .unwrap()
            .is_none()
    );
    assert!(!session.directory().exists());
}

#[test]
fn binding_and_restore_keep_service_data_outside_file_tools() {
    let lab = Lab::new("reserved-roots").stored();
    let root = lab.root.clone();
    let lab = lab
        .set("MINILOOP_BINDABLE_ROOTS", root.to_str().unwrap())
        .set("MINILOOP_TRAJECTORIES", "1")
        .set(
            "MINILOOP_TRAJECTORY_ROOT",
            root.join("records").to_str().unwrap(),
        );
    let runtime = lab.runtime(script([]));
    let bind = |name: &str| {
        runtime.create(NewSession {
            workspace: Some(root.join(name)),
            ..support::anonymous()
        })
    };
    for name in [".", "workspaces", "spill", "records"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        assert!(matches!(bind(name), Err(Refusal::Forbidden(_))), "{name}");
    }
    let checkout = root.join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    let session = bind("checkout").unwrap();
    drop(session);
    runtime.stop();
    drop(runtime);
    std::fs::remove_dir_all(&checkout).unwrap();
    std::os::unix::fs::symlink(root.join("spill"), checkout).unwrap();
    let reopened = lab.runtime(script([]));
    assert!(reopened.restore().is_err());
    reopened.stop();
}

#[test]
fn a_saved_workspace_path_does_not_authorize_removing_an_unrelated_directory() {
    let lab = Lab::new("restored-directory").stored();
    let directory = lab.root.join("user-files");
    std::fs::create_dir(&directory).unwrap();
    let file = directory.join("precious");
    std::fs::write(&file, "kept").unwrap();
    let runtime = lab.runtime(script([]));
    runtime
        .store()
        .unwrap()
        .upsert_session(&SessionRow {
            id: SessionId::new("saved"),
            workspace: directory.display().to_string(),
            workspace_bound: false,
            system: None,
            created_at: 10.0,
            run_count: 0,
            status: "idle".to_owned(),
            owner: "tenant".to_owned(),
            todos: masked(&Json::Array(Vec::new())),
            steering: masked(&Json::Array(Vec::new())),
        })
        .unwrap();
    runtime.restore().unwrap();
    assert!(runtime.delete("saved", false).unwrap());
    runtime.stop();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "kept");
}

#[test]
fn a_started_write_cannot_be_reissued_until_recovery_proves_it_did_not_happen() {
    use ml_policy::fingerprint::{action_id, input_hash};
    use ml_protocol::{MessageId, RunContext, ToolCall};
    use ml_store::{Journal, Status, journal};
    let lab = Lab::new("started-write").stored();
    let call = ToolCall {
        id: "one".into(),
        name: "write_file".into(),
        input: object! {"path" => "sample", "content" => "confirmed"},
    };
    let message = MessageId::new("turn");
    let replay = || {
        script([
            support::calls(&call.id, &call.name, call.input.clone()),
            says("done"),
        ])
    };
    let first = lab.runtime(replay());
    let session = first.create(support::anonymous()).unwrap();
    let id = session.id();
    let file = session.directory().join("sample");
    let action = action_id(id, &message, &call);
    let journal = Journal::durable(first.store().unwrap().clone());
    assert!(
        journal
            .begin(journal::Call {
                id: &action,
                session: id,
                message: &message,
                tool_use_id: &call.id,
                tool_name: &call.name,
                input_hash: &input_hash(&call.input),
            })
            .unwrap()
            .is_none()
    );

    let ask = |session: &Arc<Session>| {
        let context = RunContext::untrusted().with_message_id(message.clone());
        let turn = session.submit("write", context).unwrap();
        assert_eq!(turn.wait_for(LONG).unwrap().unwrap(), "done");
    };
    ask(&session);
    let status = || journal.get(&action).unwrap().unwrap().status;
    assert_eq!(status(), Status::Started);
    assert!(!file.exists());
    first.stop();

    let second = lab.runtime(replay());
    second.restore().unwrap();
    assert_eq!(status(), Status::Unknown);
    ask(&second.get(id.as_str()).unwrap());
    assert_eq!(status(), Status::Completed);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "confirmed");
    second.stop();
}

#[test]
fn a_slow_response_cannot_recreate_a_deleted_session_or_issue_a_tool() {
    let lab = Lab::new("deleted-during-model").stored();
    let store = Store::open(&lab.database()).unwrap();
    let outside = store.clone();
    let model = ml_provider::scripted::Scripted::answering(move |_| {
        let id = outside.session_ids().unwrap().pop().unwrap();
        outside.delete_session(&id).unwrap();
        Ok(support::calls(
            "tool",
            "write_file",
            object! {"path" => "forbidden", "content" => "no"},
        ))
    });
    let runtime = lab.runtime(model);
    let session = runtime.create(support::anonymous()).unwrap();
    let answer = turn(&session, "go");
    assert!(matches!(answer, Err(TurnError::Lost(_))), "{answer:?}");
    assert!(!session.directory().join("forbidden").exists());
    assert!(store.session_ids().unwrap().is_empty());
    assert_eq!(store.last_event(session.id()).unwrap().0, 0);
    runtime.stop();
}
