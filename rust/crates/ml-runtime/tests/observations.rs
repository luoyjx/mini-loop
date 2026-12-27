//! Local producers must respect subscriptions without publishing their raw data.
//! Drive the production tool, workflow and background paths. No direct signal inserts.
mod support;
use ml_contracts::Expect;
use ml_policy::Mode;
use ml_protocol::{Json, Object, Style, object};
use ml_provider::scripted::Scripted;
use ml_runtime::{NewSession, Session};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use support::{Lab, Silent, anonymous, calls, eventually, says, script, turn};

fn lab(name: &str) -> Lab {
    Lab::new(name)
        .stored()
        .set("MINILOOP_ASSISTANT", "1")
        .set("MINILOOP_FEATURES", "all")
        .set("MINILOOP_EXPERIMENTAL_WORKFLOWS", "1")
}
fn route(session: &Arc<Session>, method: &str, path: &[&str], body: &Object) -> Object {
    session
        .extension_route(method, path, body)
        .expect("mounted")
        .unwrap()
}
fn get(session: &Arc<Session>, path: &[&str]) -> Object {
    route(session, "GET", path, &Object::new())
}
fn subscribe(session: &Arc<Session>, topic: &str) {
    route(
        session,
        "POST",
        &["proactive", "watches"],
        &object! {"topic"=>topic,"instruction"=>"关注变化"},
    );
}

fn private_state(session: &Arc<Session>) -> Object {
    session
        .feature("assistant")
        .unwrap()
        .get("_proactive_v1")
        .and_then(Json::as_object)
        .cloned()
        .unwrap_or_default()
}

fn quiet(session: &Arc<Session>) {
    let data = get(session, &["proactive"]);
    assert_eq!(data.number("pending_count"), 0);
    assert!(
        !data
            .list("ledger")
            .iter()
            .any(|row| row.text("action") == "received")
    );
}

fn assert_received(session: &Arc<Session>, topic: &str, count: usize, private_id: &str) {
    // The command/workflow status becomes terminal before its observer runs.
    eventually("received signal", || {
        get(session, &["proactive"]).number("pending_count") >= count
    });
    let data = get(session, &["proactive"]);
    assert_eq!(data.number("pending_count"), count);
    let mut received = 0;
    for entry in data
        .list("ledger")
        .iter()
        .filter(|row| row.text("action") == "received")
    {
        assert_eq!(entry.text("topic"), topic);
        assert!(entry.at("at").as_f64().is_some());
        assert_eq!(
            entry.as_object().unwrap().len(),
            4,
            "receipt fields must be metadata only"
        );
        assert_eq!(entry.number("count"), 1);
        received += 1;
    }
    assert_eq!(received, count);
    let public = data.write(Style::COMPACT);
    assert!(!data.contains_key("signals"));
    assert!(!public.contains(private_id));
    assert!(!public.contains("private-"));
    // These markers are deliberately not configured as secrets. Even the private
    // pending queue must not copy unrelated fields before any masking happens.
    let stored = private_state(session);
    assert!(!stored.write(Style::COMPACT).contains("private-"));
    let signals = stored.list("signals");
    assert_eq!(signals.len(), count);
    let signal = signals
        .iter()
        .find(|record| record.text("text").contains(private_id))
        .expect("source ID in private evidence");
    assert_eq!(signal.text("topic"), topic);
    let evidence = signal.text("text");
    assert!(evidence.chars().count() < 200);
    assert!(!public.contains(evidence));
    match topic {
        "task.ready" => assert!(evidence.contains("ready to claim")),
        "workflow.failed" => assert!(evidence.contains("failed")),
        "background.failed" => assert!(evidence.contains("code 7")),
        _ => panic!("unknown source"),
    }
    assert_eq!(get(session, &["proactive"]).number("pending_count"), count);
}

#[test]
fn task_ready_is_a_transition_not_a_scan_of_the_backlog() {
    let lab = lab("observe-board");
    let replies = Arc::new(Mutex::new(VecDeque::new()));
    let feed = replies.clone();
    let runtime = lab.runtime(Scripted::answering(move |_| {
        Ok(feed.lock().unwrap().pop_front().unwrap())
    }));
    let session = runtime.create(anonymous()).unwrap();
    let play = |calls: Vec<_>| {
        replies
            .lock()
            .unwrap()
            .extend(calls.into_iter().chain([says("done")]));
        assert_eq!(turn(&session, "go").unwrap(), "done");
    };
    let task_id = |index: usize| {
        get(&session, &["tasks"]).list("tasks")[index]
            .text("id")
            .to_owned()
    };
    let before = private_state(&session);
    play(vec![calls(
        "first",
        "create_task",
        object! {"subject"=>"private-existing"},
    )]);
    let initial = task_id(0);
    quiet(&session);
    assert_eq!(private_state(&session), before);
    subscribe(&session, "task.ready");
    quiet(&session);
    let subject = format!("public label {}private-long-tail", "界".repeat(110));
    play(vec![calls(
        "second",
        "create_task",
        object! {
        "subject"=>subject,"description"=>"private-description","blockedBy"=>Json::Array(vec![initial.as_str().into()])},
    )]);
    let second = task_id(1);
    play(vec![calls(
        "third",
        "create_task",
        object! {"subject"=>"another label","blockedBy"=>Json::Array(vec![initial.as_str().into()])},
    )]);
    let third = task_id(2);
    quiet(&session);
    let first = object! {"task_id"=>initial};
    play(vec![
        calls("claim", "claim_task", first.clone()),
        calls("finish", "complete_task", first.clone()),
    ]);
    assert_received(&session, "task.ready", 2, &second);
    assert_received(&session, "task.ready", 2, &third);
    assert!(
        !get(&session, &["proactive"])
            .write(Style::COMPACT)
            .contains("public label")
    );
    play(vec![calls("duplicate", "complete_task", first)]);
    assert_received(&session, "task.ready", 2, &second);
    play(vec![calls(
        "fresh",
        "create_task",
        object! {"subject"=>"immediately available","description"=>"private-description"},
    )]);
    assert_received(&session, "task.ready", 3, &task_id(3));
    runtime.stop();
}

#[test]
fn failed_background_commands_publish_no_command_or_output() {
    let lab = lab("observe-background");
    let failing = |id| {
        calls(
            id,
            "bash",
            object! {"command"=>"printf private-stdout; printf private-stderr >&2; exit 7","run_in_background"=>true},
        )
    };
    let runtime = lab.runtime(script([
        failing("unwatched"),
        says("done"),
        calls(
            "success",
            "bash",
            object! {"command"=>"printf private-success","run_in_background"=>true},
        ),
        failing("watched"),
        says("done"),
    ]));
    let session = || {
        runtime
            .create(NewSession {
                mode: Mode::Auto,
                ..anonymous()
            })
            .unwrap()
    };
    let other = session();
    let owner = session();
    subscribe(&owner, "background.failed");
    let before = private_state(&other);
    for (current, expected) in [(&other, 1), (&owner, 2)] {
        assert_eq!(turn(current, "go").unwrap(), "done");
        eventually("all jobs ended", || {
            let data = get(current, &["background"]);
            let jobs = data.list("jobs");
            jobs.len() == expected
                && jobs
                    .iter()
                    .all(|j| matches!(j.text("status"), "completed" | "failed"))
        });
        let data = get(current, &["background"]);
        let jobs = data.list("jobs");
        let failures = jobs
            .iter()
            .filter(|j| j.text("status") == "failed")
            .collect::<Vec<_>>();
        assert_eq!(failures.len(), 1);
        let id = failures[0].text("id");
        let record = get(current, &["background", id]);
        assert_eq!(record.number("exit_code"), 7);
        assert!(record.text("output").contains("private-stdout"));
        if Arc::ptr_eq(current, &owner) {
            assert_received(current, "background.failed", 1, id);
        }
    }
    quiet(&other);
    assert_eq!(private_state(&other), before);
    runtime.stop();
}

#[test]
fn failed_workflow_is_private_and_replaying_the_action_does_not_emit_again() {
    let lab = lab("observe-workflow");
    let verdict = || says(r#"{"status":"refuted","reason":"private-detail"}"#);
    let runtime = lab.runtime(script([verdict(), verdict()]));
    let owner = runtime.create(anonymous()).unwrap();
    let other = runtime.create(anonymous()).unwrap();
    let before = private_state(&other);
    subscribe(&owner, "workflow.failed");
    let nodes =
        [object! {"id"=>"private-node","kind"=>"verify","prompt_template"=>"private-instruction"}];
    let body = object! {"definition"=>object!{"name"=>"private-name","return_from"=>"private-node",
    "nodes"=>nodes.into_iter().collect::<Json>()},"action_id"=>"private-action"};
    let launch = |session: &Arc<Session>| {
        let started = route(session, "POST", &["workflows"], &body);
        let id = started.text("run_id");
        eventually("workflow ended", || {
            get(session, &["workflows", id]).text("status") != "RUNNING"
        });
        let record = get(session, &["workflows", id]);
        assert_eq!(record.text("status"), "FAILED");
        assert!(record.text("error").contains("private-node"));
        id.to_owned()
    };
    launch(&other);
    let id = launch(&owner);
    assert_received(&owner, "workflow.failed", 1, &id);
    let replay = route(&owner, "POST", &["workflows"], &body);
    assert!(replay.flag("reused"));
    assert_eq!(replay.text("run_id"), id);
    assert_received(&owner, "workflow.failed", 1, &id);
    quiet(&other);
    assert_eq!(private_state(&other), before);
    runtime.stop();
}

#[test]
fn interrupted_workflow_is_observed_only_when_recovery_marks_it_failed() {
    let lab = lab("observe-interrupted");
    let runtime = lab.runtime(Silent);
    let owner = runtime.create(anonymous()).unwrap();
    subscribe(&owner, "workflow.failed");
    let nodes =
        [object! {"id"=>"private-step","kind"=>"agent","prompt_template"=>"private-instruction"}];
    let body = object! {"definition"=>object! {"name"=>"private-name","return_from"=>"private-step",
    "nodes"=>nodes.into_iter().collect::<Json>()},"action_id"=>"private-action"};
    let started = route(&owner, "POST", &["workflows"], &body);
    let id = started.text("run_id");
    assert_eq!(get(&owner, &["workflows", id]).text("status"), "RUNNING");
    quiet(&owner);

    // The other runtime can read the row but may not interrupt a live owner.
    let secondary = lab.runtime(script([]));
    secondary.restore().unwrap();
    assert_eq!(get(&owner, &["workflows", id]).text("status"), "RUNNING");
    quiet(&owner);
    secondary.stop();
    // Closing the session before cancelling its worker leaves the durable
    // RUNNING row for recovery, as would a crash during the model call.
    runtime.stop();
    for _ in 0..2 {
        let restored = lab.runtime(script([]));
        restored.restore().unwrap();
        let session = restored.get(owner.id().as_str()).unwrap();
        let row = get(&session, &["workflows", id]);
        assert_eq!(row.text("status"), "FAILED");
        assert_eq!(row.text("error"), "interrupted before completion");
        assert_received(&session, "workflow.failed", 1, id);
        restored.stop();
    }
}
