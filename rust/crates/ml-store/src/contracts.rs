//! Replays what the Python runtime recorded where a test must choose the time or a name, or
//! look at the rows themselves. The other contracts are in `tests/contracts.rs`.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::thread;
use std::time::Duration;

use ml_contracts::{Expect, fixture, repository};
use ml_protocol::{
    ActionId, ApprovalId, Json, Masked, Object, RowOrdinal, Secrets, SessionId, Style, object,
    sha256, text,
};

use crate::journal::{Action, Journal, Status};
use crate::state::{ApprovalRow, SessionRow, Store, StoreError};
use crate::support::Scratch;
use crate::trajectory::{End, Start, Trajectories, TrajectoryId};
use crate::{Spill, state};

fn masked(value: &Json) -> Masked<Json> {
    Secrets::default().mask_json(value)
}

fn masked_text(text: &str) -> Masked<String> {
    Secrets::default().mask(text)
}

fn session(id: &str) -> SessionId {
    SessionId::new(id)
}

fn optional(value: &Json) -> Option<String> {
    value.as_str().map(str::to_owned)
}

/// A session as the contracts write it down.
fn session_row(record: &Json) -> SessionRow<Masked<Json>> {
    SessionRow {
        id: session(record.text("session_id")),
        workspace: record.text("workspace").to_owned(),
        workspace_bound: record.flag("workspace_bound"),
        system: optional(record.at("system")),
        created_at: record.at("created_at").as_f64().unwrap(),
        run_count: record.at("run_count").as_u64().unwrap(),
        status: record.text("status").to_owned(),
        owner: record.text("owner").to_owned(),
        todos: masked(record.at("todos")),
        steering: masked(record.at("pending_steering")),
    }
}

/// All sessions of a store, as the contracts write them down.
fn sessions(store: &Store) -> Json {
    let rows = store.load_sessions().unwrap().into_iter().map(|row| {
        object! {
            "event_cursor" => store.last_event(&row.id).unwrap().0,
            "session_id" => &row.id,
            "workspace" => row.workspace,
            "workspace_bound" => row.workspace_bound,
            "system" => row.system,
            "created_at" => row.created_at,
            "run_count" => row.run_count,
            "status" => row.status,
            "owner" => row.owner,
            "todos" => row.todos,
            "pending_steering" => row.steering,
        }
    });
    rows.collect()
}

fn approvals(store: &Store, session: &SessionId) -> Json {
    let rows = store.read_approvals(session, None).unwrap().into_iter();
    let rows = rows.map(|row| {
        object! {
            "approval_id" => row.id.as_str(),
            "session_id" => &row.session,
            "tool_use_id" => row.tool_use_id,
            "tool_name" => row.tool_name,
            "rule" => row.rule,
            "message" => row.message,
            "input_preview" => row.input_preview,
            "status" => row.status,
            "created_at" => row.created_at,
            "resolved_at" => row.resolved_at,
            "kind" => row.kind,
            "answer" => row.answer,
        }
    });
    rows.collect()
}

/// An action as the contracts write it down, without the workflow, which is not ported.
fn action(action: Option<Action>) -> Json {
    let fields = |action: Action| {
        object! {
            "action_id" => action.id.as_str(),
            "session_id" => &action.session,
            "message_id" => action.message.as_str(),
            "tool_use_id" => action.tool_use_id,
            "tool_name" => action.tool_name,
            "input_hash" => action.input_hash,
            "status" => action.status.as_str(),
            "result" => action.result,
            "workflow_run_id" => Json::Null,
            "created_at" => action.created_at,
            "completed_at" => action.completed_at,
        }
    };
    action.map(fields).into()
}

/// The texts in the first column that a query yields.
fn texts(store: &Store, query: &str) -> Vec<String> {
    let connection = store.connection();
    let mut rows = connection.prepare(query).unwrap();
    let mut texts = Vec::new();
    while let Some(row) = rows.step().unwrap() {
        texts.push(row.text(0).unwrap());
    }
    texts
}

fn run(store: &Store, statement: &str) {
    store.connection().execute(statement, &[]).unwrap();
}

fn rows_per_table(store: &Store) -> Json {
    let tables = ["sessions", "messages", "events", "actions", "approvals"];
    let count = |table| {
        let count = format!("SELECT COUNT(*) FROM {table}");
        (table, store.connection().number(&count, &[]).unwrap())
    };
    Json::Object(tables.into_iter().map(count).collect())
}

#[test]
fn sessions_messages_events_and_leases_are_those_of_python() {
    let contract = fixture("state-store");
    assert_eq!(contract.number("schema_version"), 7);
    assert_eq!(state::SCHEMA_VERSION, 7);
    let scratch = Scratch::new();
    let path = scratch.join("state.db");
    // Python records with two connections, as two processes would have.
    let (store, second) = (Store::open(&path).unwrap(), Store::open(&path).unwrap());
    let (s, other) = (session("s"), session("other"));

    let initial = &contract.list("sessions")[0];
    assert_eq!(initial.text("name"), "initial");
    for record in initial.list("records") {
        store.upsert_session(&session_row(record)).unwrap();
    }
    assert_eq!(&sessions(&store), initial.at("records"));

    let updated = &contract.list("sessions")[1];
    assert_eq!(updated.text("name"), "updated");
    let mut update = session_row(&updated.list("records")[0]);
    update.created_at = 999.0;
    store.upsert_session(&update).unwrap();
    let events = contract.map("events");
    for (at, event) in events.list("all").iter().enumerate() {
        let event = Secrets::default().mask_object(event.as_object().unwrap());
        let row = store.append_event(&s, &event).unwrap();
        assert_eq!(row, RowOrdinal(at as u64 + 1));
    }
    assert_eq!(&sessions(&second), updated.at("records"));

    let messages = contract.map("messages");
    let original: Vec<_> = messages.list("original").iter().map(masked).collect();
    let current: Vec<_> = messages.list("current").iter().map(masked).collect();
    let counts = [
        (&store, 1, &original[..2]),
        (&second, 1, &original[2..]),
        (&store, 2, &current[..]),
        (&store, 1, &[]),
        (&store, 3, &[]),
    ]
    .map(|(store, epoch, messages)| {
        store.append_messages(&s, epoch, messages).unwrap();
        store.message_count(&s, Some(epoch)).unwrap()
    });
    assert_eq!(Json::from_iter(counts), *messages.at("append_counts"));
    let load = |epoch| Json::from_iter(second.load_messages(&s, epoch).unwrap());
    assert_eq!(&load(Some(1)), messages.at("old"));
    assert_eq!(&load(None), messages.at("current"));
    assert_eq!(&load(Some(3)), messages.at("absent"));
    let epoch = second.transcript_epoch(&s).unwrap();
    assert_eq!(Json::from(epoch), *messages.at("epoch"));
    let ordinals = "SELECT '[' || ordinal || ', ' || epoch || ']' FROM messages ORDER BY ordinal";
    assert_eq!(
        format!("[{}]", texts(&store, ordinals).join(", ")),
        messages.at("ordinals").write(Style::PYTHON)
    );

    let rollback = messages.map("rollback");
    run(
        &store,
        "CREATE TRIGGER reject_row BEFORE INSERT ON messages \
         WHEN instr(NEW.payload, 'reject') > 0 \
         BEGIN SELECT RAISE(ABORT, 'rejected probe row'); END",
    );
    let batch = ["first", "reject"].map(|content| masked(&object! {"content" => content}.into()));
    let failure = store.append_messages(&s, 2, &batch).unwrap_err();
    assert!(rollback.flag("failed") && failure.to_string().contains("rejected probe row"));
    let count = second.message_count(&s, None).unwrap();
    assert_eq!(count, rollback.number("count"));
    assert_eq!(&load(None), rollback.at("current"));
    run(&store, "DROP TRIGGER reject_row");

    let load = |after, limit| {
        let stored = store.load_events(&s, RowOrdinal(after), limit).unwrap();
        assert_eq!(stored.refused, 0);
        Json::from_iter(stored.events)
    };
    assert_eq!(&load(0, None), events.at("all"));
    assert_eq!(&load(1, Some(1)), events.at("tail"));
    assert_eq!(&load(0, Some(0)), events.at("zero_limit"));
    let cursor = |name| Json::from(store.last_event(&session(name)).unwrap().0);
    assert_eq!(&cursor("s"), events.at("cursor"));
    assert_eq!(&cursor("missing"), events.at("missing_cursor"));

    let leases = contract.map("leases");
    let steps = leases.list("steps");
    assert_eq!(steps.len(), 13);
    for step in steps {
        let name = step.text("name");
        if name == "holder-release" {
            // Writing the session neither ends a lease nor moves it to somebody else.
            store.upsert_session(&update).unwrap();
            let holder = second.lease_holder_at(&s, 126.0).unwrap();
            assert_eq!(Json::from(holder), *leases.at("holder_after_upsert"));
        }
        let owner = step.text("owner");
        let target = if owner == "process-b" {
            &second
        } else {
            &store
        };
        let time = Duration::from_secs_f64(step.at("ttl").as_f64().unwrap());
        let now = step.at("now").as_f64().unwrap();
        let result = match step.text("operation") {
            "acquire" => Some(target.acquire_lease_at(&s, owner, time, now).unwrap()),
            "renew" => Some(target.renew_lease_at(&s, owner, time, now).unwrap()),
            "release" => {
                target.release_lease(&s, owner).unwrap();
                None
            }
            other => panic!("unknown operation {other}"),
        };
        assert_eq!(&Json::from(result), step.at("result"), "{name}");
        let holder = store.lease_holder_at(&s, now).unwrap();
        assert_eq!(&Json::from(holder), step.at("holder"), "{name}");
    }
    let time = Duration::from_secs(10);
    let missing = store.acquire_lease(&session("missing"), "process-a", time);
    assert_eq!(missing.unwrap(), leases.flag("missing_claim"));

    let recorded = &contract.list("approvals")[0];
    let question = ApprovalRow {
        id: ApprovalId::new("approval"),
        session: s.clone(),
        tool_use_id: Some("u".to_owned()),
        tool_name: "bash".to_owned(),
        rule: "exec".to_owned(),
        message: masked_text("allow?"),
        input_preview: masked_text("echo safe"),
        status: "pending".to_owned(),
        created_at: 10.0,
        resolved_at: None,
        kind: "approval".to_owned(),
        answer: None,
    };
    store.write_approval(&question).unwrap();
    let answered = ApprovalRow {
        status: "cancelled".to_owned(),
        resolved_at: Some(15.0),
        message: masked_text("identity must stay"),
        kind: "question".to_owned(),
        answer: Some(masked_text("no")),
        ..question
    };
    store.write_approval(&answered).unwrap();
    assert_eq!(approvals(&store, &s), Json::from_iter([recorded]));

    let actions = contract.map("actions");
    for (id, session) in [("a", "s"), ("other-action", "other")] {
        run(
            &store,
            &format!(
                "INSERT INTO actions VALUES \
                 ('{id}', '{session}', 'm', 'u', 'bash', 'hash', 'started', NULL, NULL, 10.0, NULL)"
            ),
        );
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    let journal = Journal::durable(store.clone());
    let read = |id| action(journal.get(&ActionId::new(id)).unwrap());
    let unknown = |session| {
        let ids = journal.mark_unknown(session).unwrap();
        Json::from_iter(ids.iter().map(ActionId::as_str))
    };
    assert_eq!(&read("a"), actions.at("after_open"));
    assert_eq!(&unknown(&s), actions.at("scoped_unknown"));
    let both = Json::from_iter([read("a"), read("other-action")]);
    assert_eq!(&both, actions.at("after_scoped"));
    // Python can also do this for all sessions at once, which nobody asks of this store.
    assert_eq!(&unknown(&other), actions.at("global_unknown"));
    assert_eq!(&unknown(&other), actions.at("repeated_unknown"));
    assert_eq!(&unknown(&s), actions.at("repeated_unknown"));
    let updated = actions.at("updated");
    let done = masked_text(updated.text("result"));
    let settled = journal.reconcile(&ActionId::new("a"), Status::Completed, &done);
    let mut settled = settled.unwrap();
    assert_eq!(journal.get(&settled.id).unwrap().as_ref(), Some(&settled));
    // The contract has written the row with a time of its own.
    settled.completed_at = Some(16.0);
    assert_eq!(&action(Some(settled)), updated);

    let deletion = contract.map("deletion");
    store.delete_session(&s).unwrap();
    assert_eq!(&sessions(&second), deletion.at("sessions"));
    let messages = Json::from_iter(second.load_messages(&s, None).unwrap());
    assert_eq!(&messages, deletion.at("messages"));
    let stored = second.load_events(&s, RowOrdinal(0), None).unwrap();
    assert_eq!(&Json::from_iter(stored.events), deletion.at("events"));
    let cursor = second.last_event(&s).unwrap().0;
    assert_eq!(&Json::from(cursor), deletion.at("event_cursor"));
    let holder = second.lease_holder(&s).unwrap();
    assert_eq!(&Json::from(holder), deletion.at("holder"));
    assert_eq!(&approvals(&second, &s), deletion.at("approvals"));
    let kept = Journal::durable(second).get(&ActionId::new("a")).unwrap();
    assert_eq!(kept.map(|kept| kept.status), Some(Status::Completed));
}

#[test]
fn two_connections_number_their_rows_without_gaps() {
    let contract = fixture("state-store");
    let concurrent = contract.map("concurrent");
    let scratch = Scratch::new();
    let path = scratch.join("concurrent.db");
    let (left, right) = (Store::open(&path).unwrap(), Store::open(&path).unwrap());
    let id = session("concurrent");
    thread::scope(|scope| {
        for (store, label) in [(&left, "left"), (&right, "right")] {
            let id = &id;
            scope.spawn(move || {
                for number in 0..12 {
                    let content = format!("{label}-{number}");
                    let message = object! {"role" => "user", "content" => content};
                    store
                        .append_messages(id, 1, &[masked(&message.into())])
                        .unwrap();
                }
            });
        }
    });
    let ordinals = texts(&left, "SELECT ordinal FROM messages ORDER BY ordinal");
    let recorded = concurrent.list("ordinals").iter();
    let recorded: Vec<String> = recorded
        .map(|ordinal| ordinal.write(Style::PYTHON))
        .collect();
    assert_eq!(ordinals, recorded);
    let messages = left.load_messages(&id, None).unwrap();
    let mut contents: Vec<&str> = messages.iter().map(|m| m.text("content")).collect();
    contents.sort_unstable();
    assert_eq!(&Json::from_iter(contents), concurrent.at("contents"));
}

#[test]
fn session_rows_are_written_and_read_as_python_does() {
    let contract = fixture("sqlite-sessions");
    let scratch = Scratch::new();
    let path = scratch.join("state.db");
    let (left, right) = (Store::open(&path).unwrap(), Store::open(&path).unwrap());
    // The contract lists the keys of `input` in another order than Python has written them.
    let row = SessionRow {
        todos: masked(&Json::parse(contract.text("raw_todos")).unwrap()),
        ..session_row(contract.at("input"))
    };
    assert_eq!(*row.todos, *contract.map("input").at("todos"));
    left.upsert_session(&row).unwrap();
    let raw = |column: &str| texts(&left, &format!("SELECT {column} FROM sessions"));
    assert_eq!(raw("todos"), [contract.text("raw_todos")]);
    assert_eq!(raw("pending_steering"), [contract.text("raw_steering")]);
    assert_eq!(&sessions(&right), contract.at("initial"));

    let updated = SessionRow {
        workspace: "/updated".to_owned(),
        system: None,
        created_at: 999.0,
        run_count: 4,
        status: "running".to_owned(),
        ..row.clone()
    };
    left.upsert_session(&updated).unwrap();
    assert_eq!(&sessions(&right), contract.at("updated"));
    drop((left, right));
    let store = Store::open(&path).unwrap();
    assert_eq!(&sessions(&store), contract.at("reopened"));
    run(
        &store,
        "UPDATE sessions SET todos = '', pending_steering = '', workspace_bound = 'false'",
    );
    assert_eq!(&sessions(&store), contract.at("empty_metadata"));

    // `absent_optional` drops columns of an open database. Python then reads the row without
    // them; this store fails, and refuses to open such a file.
    assert_eq!(contract.list("absent_optional").len(), 1);
    for column in ["owner", "pending_steering", "workspace_bound"] {
        run(
            &store,
            &format!("ALTER TABLE sessions DROP COLUMN {column}"),
        );
        assert!(matches!(store.load_sessions(), Err(StoreError::Sqlite(_))));
    }
    assert!(matches!(Store::open(&path), Err(StoreError::Unusable(_))));

    let store = Store::open(&scratch.join("delete.db")).unwrap();
    store.upsert_session(&row).unwrap();
    let message = object! {"role" => "user", "content" => "keep until deletion"};
    let messages = [masked(&message.into())];
    store.append_messages(&row.id, 1, &messages).unwrap();
    let event = object! {"type" => "status", "seq" => 1, "status" => "idle"};
    let event = Secrets::default().mask_object(&event);
    store.append_event(&row.id, &event).unwrap();
    run(
        &store,
        "INSERT INTO actions VALUES \
         ('action', 'saved', 'm', 'u', 'bash', 'hash', 'started', NULL, NULL, 1.0, NULL)",
    );
    run(
        &store,
        "INSERT INTO approvals VALUES ('approval', 'saved', 'u', 'bash', 'exec', 'allow?', \
         'echo safe', 'pending', 1.0, NULL, 'approval', NULL)",
    );
    assert_eq!(&rows_per_table(&store), contract.at("before_delete"));
    run(
        &store,
        "CREATE TRIGGER reject_delete BEFORE DELETE ON sessions \
         BEGIN SELECT RAISE(ABORT, 'reject deletion'); END",
    );
    let failure = store.delete_session(&row.id).unwrap_err().to_string();
    assert!(failure.contains(contract.text("delete_error")));
    assert_eq!(&rows_per_table(&store), contract.at("failed_delete"));
    run(&store, "DROP TRIGGER reject_delete");
    store.delete_session(&row.id).unwrap();
    assert_eq!(&rows_per_table(&store), contract.at("deleted"));

    let large = contract.map("large_metadata");
    let count = large.number("count");
    let todo = |at| object! {"content" => format!("todo-{at}"), "status" => "pending", "activeForm" => "working"};
    let row = SessionRow {
        todos: masked(&(0..count).map(todo).collect()),
        steering: masked(&(0..count).map(|at| format!("queued-{at}")).collect()),
        ..row
    };
    store.upsert_session(&row).unwrap();
    let loaded = store.load_sessions().unwrap().remove(0);
    let (todos, steering) = (loaded.todos.as_array(), loaded.steering.as_array());
    let (todos, steering) = (todos.unwrap(), steering.unwrap());
    assert_eq!(todos.len(), large.number("todos"));
    assert_eq!(steering.len(), large.number("steering"));
    assert_eq!(todos.last(), Some(large.at("last_todo")));
    assert_eq!(steering.last(), Some(large.at("last_steering")));
}

/// Creates a database with these statements, none of which has a semicolon inside.
fn seeded(path: &Path, statements: &str) {
    use crate::sqlite::{Connection, READ_WRITE};
    let name = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    let connection = Connection::open(&name, READ_WRITE, Duration::ZERO).unwrap();
    for statement in statements.split(';').filter(|s| !s.trim().is_empty()) {
        connection.execute(statement, &[]).unwrap();
    }
}

#[test]
fn the_tables_are_created_in_the_words_of_the_reference() {
    let reference = fs::read_to_string(repository().join("go/testdata/python-sqlite-schema.sql"));
    let reference = reference.unwrap();
    let scratch = Scratch::new();
    seeded(&scratch.join("reference.db"), &reference);
    let store = Store::open(&scratch.join("ours.db")).unwrap();
    let objects = "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY type DESC, name";
    let ours = texts(&store, objects);
    let reference = Store::open(&scratch.join("reference.db")).unwrap();
    assert_eq!(ours, texts(&reference, objects));
    assert_eq!(ours.len(), 8, "six tables and two indexes");
    assert_eq!(texts(&store, "SELECT version FROM schema_version"), ["7"]);
    let settings = ["journal_mode", "synchronous", "foreign_keys"]
        .map(|name| texts(&store, &format!("PRAGMA {name}")).remove(0));
    assert_eq!(settings, ["wal", "1", "1"]);
}

#[test]
fn only_a_database_of_the_current_schema_is_opened() {
    let rows = fixture("sqlite-migrations");
    let rows = rows.list("rows");
    let scratch = Scratch::new();
    let (mut opened, mut refused) = (Vec::new(), Vec::new());
    for row in rows {
        let name = row.text("name");
        let path = scratch.join(format!("{name}.db"));
        seeded(&path, row.text("seed_sql"));
        let before = fs::read(&path).unwrap_or_default();
        match Store::open(&path) {
            Ok(store) => {
                assert_eq!(row.text("error"), "", "{name}");
                let versions = texts(&store, "SELECT quote(version) FROM schema_version");
                assert_eq!(&Json::from_iter(versions), row.at("versions"), "{name}");
                let indexes = "SELECT name FROM sqlite_master \
                               WHERE type = 'index' AND sql IS NOT NULL ORDER BY name";
                let indexes = Json::from_iter(texts(&store, indexes));
                assert_eq!(&indexes, row.at("indexes"), "{name}");
                for (table, columns) in row.map("columns").iter() {
                    let query = format!("SELECT name FROM pragma_table_info('{table}')");
                    assert_eq!(&Json::from_iter(texts(&store, &query)), columns, "{name}");
                }
                let columns = row.map("columns").list("sessions").iter();
                let saved = columns
                    .map(|column| format!("quote({})", column.as_str().unwrap()))
                    .flat_map(|column| texts(&store, &format!("SELECT {column} FROM sessions")));
                assert_eq!(&saved.collect::<Json>(), row.at("saved"), "{name}");
                opened.push(name);
            }
            Err(StoreError::Unusable(reason)) => {
                assert!(reason.contains("choose another file") || reason.contains("Choose"));
                assert_eq!(fs::read(&path).unwrap(), before, "{name} was changed");
                refused.push((name, reason));
            }
            Err(other) => panic!("{name}: {other}"),
        }
    }
    assert_eq!(opened, ["empty", "v7", "blob-version"]);
    assert_eq!(rows.len(), 22);

    // Python converts these when it opens them. One of them it cannot convert.
    let older = [
        "v0",
        "v1",
        "v2",
        "v3",
        "v4",
        "v5",
        "v6",
        "v6-missing-lease",
        "v3-missing-todos",
        "v2-missing-epoch",
        "multiple-version-rows",
    ];
    // Python refuses this one too.
    let newer = ["future"];
    // Python adds the columns that are missing.
    let incomplete = ["v7-missing-binding"];
    // CPython reads all of these as a number, and refuses the last two for being newer.
    let no_versions = [
        "fractional-current",
        "fractional-old",
        "negative-huge-real",
        "unicode-version",
        "underscore-future",
        "huge-text-future",
    ];
    for (names, reason) in [
        (&older[..], "Python or the Go runtime, which convert it"),
        (&newer, "A newer runtime has written it"),
        (&incomplete, "no such column: pending_steering"),
        (&no_versions, "which no runtime writes"),
    ] {
        for name in names {
            let (_, text) = refused.iter().find(|(refused, _)| refused == name).unwrap();
            assert!(text.contains(reason), "{name}: {text}");
        }
    }
    let expected = older.len() + newer.len() + incomplete.len() + no_versions.len();
    assert_eq!(refused.len(), expected);
}

#[test]
fn what_python_refuses_to_open_is_refused() {
    let contract = fixture("state-store");
    let scratch = Scratch::new();
    let refused = |path: &Path| matches!(Store::open(path), Err(StoreError::Unusable(_)));
    let newer = scratch.join("newer.db");
    run(
        &Store::open(&newer).unwrap(),
        "UPDATE schema_version SET version = 8",
    );
    assert_eq!(refused(&newer), contract.flag("refused_future"));
    let corrupt = scratch.join("corrupt.db");
    fs::write(&corrupt, "not a database").unwrap();
    assert_eq!(refused(&corrupt), contract.flag("refused_corrupt"));
    // `legacy` is a database of version 1, which Python converts. This program refuses it like
    // those in the test above.
    assert_eq!(contract.map("legacy").number("version"), 7);
}

#[test]
fn trajectories_have_the_bytes_and_the_shape_of_pythons() {
    let contract = fixture("trajectory");
    let cases = contract.list("stores");
    let scratch = Scratch::new();
    for case in cases {
        let name = case.text("name");
        let root = scratch.join(name);
        let store = Trajectories::open(&root, case.flag("capture_content")).unwrap();
        // The recorded file says what was put into it, except where content was left out.
        let plain = cases.iter().find(|case| case.text("name") == "completed");
        let lines: Vec<Json> = plain
            .unwrap()
            .text("raw")
            .lines()
            .map(|line| Json::parse(line).unwrap())
            .collect();
        let (start, events) = (&lines[0], &lines[1..lines.len() - 1]);
        let id = TrajectoryId::parse(start.text("trajectory_id")).unwrap();
        let mask = |object: &Object| Secrets::default().mask_object(object);
        let started = Start {
            session: &session(start.text("session")),
            owner: start.text("owner"),
            run_index: start.at("run_index").as_u64().unwrap(),
            input: &masked_text(start.text("input")),
            metadata: &mask(start.map("metadata")),
        };
        store.start_at(id.clone(), started, 1000.25).unwrap();
        for event in events {
            let mut event = event.as_object().unwrap().clone();
            event.remove("record_type");
            store.append(&id, &mask(&event)).unwrap();
        }
        let (output, error) = (masked_text("private final"), masked_text("private error"));
        if !matches!(name, "open" | "restarted") {
            let end = End {
                status: match name {
                    "cancelled" | "error" => name,
                    _ => "completed",
                },
                output: Some(&output),
                error: (name == "error").then_some(&error),
                duration_ms: 25.12355,
            };
            store.finish_at(&id, end, 1001.125).unwrap();
        }
        if name == "last-end-wins" {
            let end = End {
                status: "cancelled",
                output: None,
                error: None,
                duration_ms: 30.25,
            };
            store.finish_at(&id, end, 1002.5).unwrap();
        }
        let file = root.join(format!("{}.jsonl", id.as_str()));
        if name == "malformed-tail" {
            let raw = fs::read_to_string(&file).unwrap();
            fs::write(&file, raw + "{\"truncated\":\n").unwrap();
        }
        let store = if name == "restarted" {
            Trajectories::open(&root, true).unwrap()
        } else {
            store
        };
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            case.text("raw"),
            "{name}"
        );
        assert_eq!(&store.get(&id).unwrap(), case.map("document"), "{name}");
        assert_eq!(&store.summary(&id).unwrap(), case.map("summary"), "{name}");
        let count = store.count(&session("session-a"));
        assert_eq!(count, case.number("count"));
        for (path, mode) in [(&root, "root_mode"), (&file, "file_mode")] {
            let permissions = fs::metadata(path).unwrap().permissions();
            assert_eq!(permissions.mode() as usize & 0o777, case.number(mode));
        }
        assert!(store.problems().is_empty());
    }
    assert_eq!(cases.len(), 8);
    let rounding = contract.list("rounding");
    for case in rounding {
        let [input, output] = ["input", "output"].map(|key| case.at(key).as_f64().unwrap());
        assert_eq!(text::round3(input), output);
    }
    assert_eq!(rounding.len(), 10);
    // `managed` is about sessions and `http` about the server.
    assert_eq!(
        (contract.list("managed").len(), contract.map("http").len()),
        (7, 2)
    );
}

#[test]
fn output_is_kept_where_and_as_python_keeps_it() {
    let contract = fixture("spill");
    assert_eq!(contract.number("max_bytes"), crate::spill::MAX_BYTES);
    let token = contract.text("token");
    let scratch = Scratch::new();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() as usize & 0o777;
    let cases = contract.list("stores");
    let mut failed = 0;
    for case in cases {
        let name = case.text("name");
        let root = scratch.join(name);
        let output = masked_text(&case.text("pattern").repeat(case.number("repeat")));
        let spill = Spill::new(root.clone());
        let kept = spill.save_as(
            case.text("namespace"),
            token,
            case.text("suggestion"),
            &output,
        );
        let kept = match kept {
            Ok(kept) => kept,
            Err(error) => {
                assert_eq!(case.text("error"), "ValueError", "{name}");
                assert!(error.to_string().starts_with("spill artifact is 8,000,"));
                assert!(!root.exists(), "{name}");
                failed += 1;
                continue;
            }
        };
        assert!(case.at("error").is_null(), "{name}");
        let result = case.map("result");
        let reference = result.map("ref");
        let normal = |text: &str| text.replace(root.to_str().unwrap(), "<store>");
        assert_eq!(
            normal(kept.path.to_str().unwrap()),
            reference.text("locator")
        );
        assert_eq!(kept.bytes, reference.number("bytes"));
        let hint = reference.text("retrieval_hint");
        assert!(
            normal(&kept.note()).ends_with(&format!(" bytes); {hint}]")),
            "{name}"
        );
        let content = fs::read(&kept.path).unwrap();
        assert_eq!(sha256::hex(&content), result.text("sha256"), "{name}");
        assert_eq!(mode(&kept.path), result.number("file_mode"));
        assert_eq!(
            mode(kept.path.parent().unwrap()),
            result.number("namespace_mode")
        );
        assert_eq!(mode(&root), result.number("root_mode"));
    }
    assert_eq!((cases.len(), failed), (14, 2));

    let spill = Spill::new(scratch.join("taken"));
    let [first, second] = ["first", "second"].map(masked_text);
    let kept = spill.save_as("s1", token, "bash.txt", &first).unwrap();
    let collision = contract.map("collision");
    let again = spill.save_as("s1", token, "bash.txt", &second);
    assert_eq!(again.is_err(), collision.flag("refused"));
    let content = fs::read_to_string(&kept.path).unwrap();
    assert_eq!(content, collision.text("original"));

    let planted = contract.map("leaf_symlink");
    let victim = scratch.join("victim");
    fs::write(&victim, planted.text("victim")).unwrap();
    fs::remove_file(&kept.path).unwrap();
    symlink(&victim, &kept.path).unwrap();
    let redirected = spill.save_as("s1", token, "bash.txt", &second);
    assert_eq!(redirected.is_err(), planted.flag("refused"));
    let content = fs::read_to_string(&victim).unwrap();
    assert_eq!(content, planted.text("victim"));

    // Python finds this out when it starts, and then keeps nothing.
    let managers = contract.list("managers");
    let blocked = managers.iter().find(|m| m.text("name") == "root-is-file");
    assert!(!blocked.unwrap().flag("available"));
    let spill = Spill::new(victim);
    assert!(spill.save("s1", "bash.txt", &first).is_err());
    // `bash`, `projections` and `default_adapter` are about the tools that call this.
}
