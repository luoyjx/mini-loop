//! Replays what the Python runtime recorded. The contracts that need more than the public
//! interface are in `src/contracts.rs`.

use std::fs;

use ml_contracts::{Expect, fixture};
use ml_protocol::{
    ActionId, ApprovalId, Json, Masked, MessageId, Secrets, SessionId, Style, object,
};
use ml_store::journal::Call;
use ml_store::{
    Action, ApprovalRow, Journal, JournalError, Status, Store, Trajectories, TrajectoryError,
    TrajectoryId,
};

use support::Scratch;

mod support;

fn masked(text: &str) -> Masked<String> {
    Secrets::default().mask(text)
}

fn optional(value: &Json) -> Option<&str> {
    value.as_str()
}

fn status(name: &str) -> Status {
    match name {
        "started" => Status::Started,
        "completed" => Status::Completed,
        "failed" => Status::Failed,
        "denied" => Status::Denied,
        "cancelled" => Status::Cancelled,
        "unknown" => Status::Unknown,
        other => panic!("unknown status {other}"),
    }
}

/// The action that a recorded row describes, about to run.
struct Recorded<'a> {
    id: ActionId,
    session: SessionId,
    message: MessageId,
    row: &'a Json,
}

impl Recorded<'_> {
    fn of(row: &Json) -> Recorded<'_> {
        Recorded {
            id: ActionId::new(row.text("action_id")),
            session: SessionId::new(row.text("session_id")),
            message: MessageId::new(row.text("message_id")),
            row,
        }
    }

    fn call(&self) -> Call<'_> {
        Call {
            id: &self.id,
            session: &self.session,
            message: &self.message,
            tool_use_id: self.row.text("tool_use_id"),
            tool_name: self.row.text("tool_name"),
            input_hash: self.row.text("input_hash"),
        }
    }
}

/// Compares an action with a recorded row, in which times are 0 or null.
#[track_caller]
fn assert_same(action: &Action, row: &Json) {
    let shown = object! {
        "action_id" => action.id.as_str(),
        "session_id" => &action.session,
        "message_id" => action.message.as_str(),
        "tool_use_id" => &action.tool_use_id,
        "tool_name" => &action.tool_name,
        "input_hash" => &action.input_hash,
        "status" => action.status.as_str(),
        "result" => action.result.as_ref(),
        // Workflows are not ported.
        "workflow_run_id" => row.at("workflow_run_id"),
        "created_at" => 0,
        "completed_at" => action.completed_at.map(|_| 0),
    };
    assert_eq!(&Json::Object(shown), row);
}

#[test]
fn actions_move_as_in_python_with_and_without_a_database() {
    let contract = fixture("actions");
    let scratch = Scratch::new();
    let runs = contract.list("runs");
    for run in runs {
        let journal = match run.text("backing") {
            "memory" => Journal::in_memory(),
            "sqlite" => Journal::durable(Store::open(&scratch.join("runs.db")).unwrap()),
            other => panic!("unknown backing {other}"),
        };
        let records = run.list("records");
        assert_eq!(records.len(), 6);
        let recorded = Recorded::of(&records[0]);
        let (id, call) = (&recorded.id, recorded.call());
        let [done, overwrite] = ["done", "overwrite"].map(masked);
        assert_eq!(journal.begin(call).unwrap(), None);
        assert_same(&journal.get(id).unwrap().unwrap(), &records[0]);
        let finish = |status, text| journal.finish(id, status, text).unwrap();
        assert_same(&finish(Status::Completed, Some(&done)), &records[1]);
        assert_same(&finish(Status::Failed, Some(&overwrite)), &records[2]);
        assert_same(&journal.begin(call).unwrap().unwrap(), &records[3]);
        // The fifth record and the second error are about workflows, which are not ported.
        assert_same(&journal.get(id).unwrap().unwrap(), &records[5]);

        assert_eq!(run.at("errors").write(Style::PYTHON), "[true, true, true]");
        let other = Call {
            input_hash: "another",
            ..call
        };
        let conflict = journal.begin(other).unwrap_err();
        assert!(matches!(&conflict, JournalError::Conflict(of) if of == id));
        let text = format!("action {id} was replayed with a different payload");
        assert_eq!(conflict.to_string(), text);
        // Python calls the last one an error. Here it changes nothing.
        assert_same(&finish(Status::Started, Some(&overwrite)), &records[5]);
    }
    assert_eq!(runs.len(), 2);
}

#[test]
fn a_replayed_action_answers_as_in_python() {
    let contract = fixture("actions");
    let scratch = Scratch::new();
    let replays = contract.list("replays");
    for (at, replay) in replays.iter().enumerate() {
        let store = Store::open(&scratch.join(format!("{at}.db"))).unwrap();
        for journal in [Journal::durable(store), Journal::in_memory()] {
            let row = replay.at("record");
            let recorded = Recorded::of(row);
            let id = &recorded.id;
            assert_eq!(journal.begin(recorded.call()).unwrap(), None);
            let status = status(replay.text("status"));
            let result = (status != Status::Unknown).then(|| masked("recorded"));
            journal.finish(id, status, result.as_ref()).unwrap();
            // What the agent does with the record of an earlier process.
            let found = journal.begin(recorded.call()).unwrap().unwrap();
            assert_eq!(found.status, status);
            match optional(replay.at("verdict")) {
                None => assert_eq!(found.result.as_deref(), Some(replay.text("output"))),
                Some("already_applied") => {
                    let output = masked(replay.text("output"));
                    journal.reconcile(id, Status::Completed, &output).unwrap();
                }
                Some("not_applied") => {
                    // It runs again. The record stays, because only a started action ends.
                    let output = masked(replay.text("output"));
                    journal
                        .finish(id, Status::Completed, Some(&output))
                        .unwrap();
                }
                Some("undetermined") => {}
                Some(other) => panic!("unknown verdict {other}"),
            }
            assert_same(&journal.get(id).unwrap().unwrap(), row);
        }
    }
    assert_eq!(replays.len(), 10);
}

#[test]
fn long_results_are_cut_as_in_python() {
    let contract = fixture("actions");
    let bounds = contract.list("bounds");
    let mut replayed = 0;
    for bound in bounds {
        // The decision tool, which may record more, is not ported.
        if bound.text("tool") == "decision" {
            continue;
        }
        let journal = Journal::in_memory();
        let row = contract.list("runs")[0].list("records")[0].clone();
        let recorded = Recorded::of(&row);
        assert_eq!(journal.begin(recorded.call()).unwrap(), None);
        let long = masked(&"😀".repeat(4_100));
        let ended = journal
            .finish(&recorded.id, Status::Completed, Some(&long))
            .unwrap();
        assert_eq!(ended.result.as_deref(), Some(bound.text("result")));
        replayed += 1;
    }
    assert_eq!((bounds.len(), replayed), (2, 1));
}

#[test]
fn the_text_in_the_place_of_a_released_result_is_pythons() {
    let contract = fixture("actions");
    let journal = Journal::in_memory();
    let (session, message) = (SessionId::new("s"), MessageId::new("m"));
    let id = |at: usize| ActionId::new(format!("a{at}"));
    for at in 0..513 {
        let call = Call {
            id: &id(at),
            session: &session,
            message: &message,
            tool_use_id: "u",
            tool_name: "bash",
            input_hash: "hash",
        };
        assert_eq!(journal.begin(call).unwrap(), None);
        let result = masked(&format!("result {at}"));
        journal
            .finish(&id(at), Status::Completed, Some(&result))
            .unwrap();
    }
    let oldest = journal.get(&id(0)).unwrap().unwrap();
    assert_eq!(oldest.result.as_deref(), Some(contract.text("shed_result")));
    assert_eq!(oldest.status, Status::Completed);
}

#[test]
fn approvals_are_stored_as_in_python() {
    let contract = fixture("approvals");
    let scratch = Scratch::new();
    let cases = contract.list("cases");
    let mut written = 0;
    // The rest of each case, and `candidates`, are about who decides, which is not stored.
    for case in cases {
        let name = case.text("name");
        let store = Store::open(&scratch.join(format!("{name}.db"))).unwrap();
        let mut last: Vec<&Json> = Vec::new();
        for row in case.list("writes") {
            store
                .write_approval(&ApprovalRow {
                    id: ApprovalId::new(row.text("approval_id")),
                    session: SessionId::new(row.text("session_id")),
                    tool_use_id: optional(row.at("tool_use_id")).map(str::to_owned),
                    tool_name: row.text("tool_name").to_owned(),
                    rule: row.text("rule").to_owned(),
                    message: masked(row.text("message")),
                    input_preview: masked(row.text("input_preview")),
                    status: row.text("status").to_owned(),
                    created_at: row.at("created_at").as_f64().unwrap(),
                    resolved_at: row.at("resolved_at").as_f64(),
                    kind: row.text("kind").to_owned(),
                    answer: optional(row.at("answer")).map(masked),
                })
                .unwrap();
            written += 1;
            last.retain(|known| known.at("approval_id") != row.at("approval_id"));
            last.push(row);
        }
        let stored = store.read_approvals(&SessionId::new("s"), None).unwrap();
        let shown = stored.iter().map(|row| {
            object! {
                "approval_id" => row.id.as_str(),
                "session_id" => &row.session,
                "tool_use_id" => row.tool_use_id.as_ref(),
                "tool_name" => &row.tool_name,
                "rule" => &row.rule,
                "message" => &row.message,
                "input_preview" => &row.input_preview,
                "status" => &row.status,
                // The contract has whole numbers in the place of times.
                "created_at" => row.created_at as i64,
                "resolved_at" => row.resolved_at.map(|at| at as i64),
                "kind" => &row.kind,
                "answer" => row.answer.as_ref(),
            }
        });
        let last: Json = last.into_iter().collect();
        assert_eq!(shown.collect::<Json>(), last, "{name}");
    }
    assert_eq!((cases.len(), written), (21, 41));
}

/// What Python wrote about a trajectory: numbers that are not finite and halves of
/// surrogate pairs included, which are not read here.
fn is_readable(line: &str) -> bool {
    Json::parse(line).is_ok()
}

#[test]
fn old_trajectories_are_shown_as_in_python() {
    let scratch = Scratch::new();
    let mut counts = [0; 4];
    for contract in ["trajectory-summary", "trajectory-metadata"] {
        let contract_rows = fixture(contract);
        let rows = contract_rows.list("rows");
        for row in rows {
            let name = format!("{contract} {}", row.text("name"));
            let root = scratch.join(name.replace('/', "-"));
            let store = Trajectories::open(&root, true).unwrap();
            let lines: Vec<&str> = row.text("raw").lines().collect();
            let header = lines.iter().find_map(|line| Json::parse(line).ok());
            let file_name = if contract == "trajectory-summary" {
                "e"
            } else {
                "d"
            };
            let id = TrajectoryId::parse(&format!("traj_{}", file_name.repeat(24))).unwrap();
            fs::write(root.join(format!("{}.jsonl", id.as_str())), row.text("raw")).unwrap();
            let (whole, summary) = (store.get(&id), store.summary(&id));
            let listed = store.list(None, 100);
            if !is_readable(lines[0]) {
                // The beginning is one of the lines that this program refuses to read.
                assert!(header.is_some(), "the other lines can be read");
                assert!(matches!(whole, Err(TrajectoryError::Io(_))), "{name}");
                assert!(matches!(summary, Err(TrajectoryError::Io(_))), "{name}");
                assert!(listed.is_empty() && store.problems().len() == 1, "{name}");
                counts[0] += 1;
                continue;
            }
            if lines.iter().any(|line| !is_readable(line)) {
                // The end is one of those lines, so it looks as if there were none.
                let whole = whole.unwrap();
                assert!(whole.flag("partial"), "{name}");
                assert_eq!(whole.text("status"), "interrupted", "{name}");
                assert_eq!(whole.map("metadata"), header.unwrap().map("metadata"));
                counts[1] += 1;
                continue;
            }
            let whole = whole.unwrap().write(Style::PYTHON);
            assert_eq!(whole, row.text("document_wire"), "{name}");
            if let Some(error) = row.get("summary_error").and_then(Json::as_str) {
                // Metadata that are no object. In Python they make the whole list fail; here
                // the list goes without this one.
                assert_eq!(error, "AttributeError", "{name}");
                assert_eq!(row.text("listing_error"), "AttributeError", "{name}");
                assert!(matches!(summary, Err(TrajectoryError::Io(_))), "{name}");
                assert!(listed.is_empty() && store.problems().len() == 1, "{name}");
                counts[2] += 1;
                continue;
            }
            let summary = summary.unwrap().write(Style::PYTHON);
            assert_eq!(summary, row.text("summary_wire"), "{name}");
            if let Some(listing) = row.get("listing_wire") {
                let listed = Json::from_iter(listed).write(Style::PYTHON);
                assert_eq!(Some(listed.as_str()), listing.as_str(), "{name}");
            }
            counts[3] += 1;
        }
        // `direct_wire`, `http` and `page_sha256` are about what the server makes of them.
        let expected = if contract == "trajectory-summary" {
            40
        } else {
            11
        };
        assert_eq!(rows.len(), expected);
    }
    // Without a beginning, without an end, without a summary, and exactly like Python.
    assert_eq!(counts, [9, 3, 4, 35]);
}
