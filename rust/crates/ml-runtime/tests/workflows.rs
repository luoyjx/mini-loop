//! End-to-end service, provider, storage and execution boundaries.
mod support;
use ml_contracts::Expect;
use ml_policy::Mode;
use ml_protocol::{Json, Object, RunContext, Slots, Style, object};
use ml_provider::Caller;
use ml_runtime::{NewSession, Parts, Runtime, Session};
use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use support::{LONG, Lab, Silent, anonymous, calls, says, script};

fn route(s: &Arc<Session>, method: &str, path: &[&str], input: &Object) -> Object {
    s.extension_route(method, path, input)
        .expect("mounted")
        .unwrap()
}

fn wait(session: &Arc<Session>, kind: &str, id: &str) -> Object {
    let deadline = Instant::now() + LONG;
    loop {
        let row = route(session, "GET", &[kind, id], &object! {});
        if row.str("status") != Some("RUNNING") {
            return row;
        }
        assert!(Instant::now() < deadline, "{row:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn workflow() -> Object {
    let nodes = [
        object! {"id"=>"final","kind"=>"reduce","needs"=>["first"].into_iter().collect::<Json>()},
        object! {"id"=>"first","kind"=>"agent","prompt_template"=>"Read answer.txt"},
    ];
    object! {"definition"=>object!{"name"=>"demo","return_from"=>"final","nodes"=>nodes.into_iter().collect::<Json>()},
    "action_id"=>"same","args"=>object!{}}
}

fn auto() -> NewSession {
    NewSession {
        mode: Mode::Auto,
        ..anonymous()
    }
}

#[test]
fn dependency_order_gated_read_artifact_delivery_replay_owner_and_restart() {
    let lab = Lab::new("wf-state")
        .stored()
        .set("MINILOOP_EXPERIMENTAL_WORKFLOWS", "1");
    let provider = Arc::new(script([
        calls("r", "read_file", object! {"path"=>"answer.txt"}),
        calls(
            "a",
            "return_artifact",
            object! {"value"=>object!{"answer"=>42}},
        ),
        says(r#"{"done":true}"#),
    ]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(anonymous()).unwrap();
    fs::write(session.directory().join("answer.txt"), "answer is 42").unwrap();
    let other = runtime.create(anonymous()).unwrap();
    let body = workflow();
    let start = route(&session, "POST", &["workflows"], &body);
    let id = start.text("run_id");
    let row = wait(&session, "workflows", id);
    assert_eq!(row.text("status"), "COMPLETED", "{row:?}");
    assert!(row.map("output").flag("done"));
    assert_eq!(row.number("attempts_used"), 2);
    assert!(
        other
            .extension_route("GET", &["workflows", id], &object! {})
            .unwrap()
            .is_err()
    );
    let mut different = body.clone();
    different.insert("args", object! {"changed"=>true});
    assert!(
        session
            .extension_route("POST", &["workflows"], &different)
            .unwrap()
            .is_err()
    );
    let log = provider.requests();
    assert_eq!(log.len(), 3);
    assert!(
        log[1]
            .messages
            .last()
            .unwrap()
            .to_json()
            .write(Style::COMPACT)
            .contains("answer is 42")
    );
    assert_eq!(log[2].messages.len(), 1);
    assert!(
        log[2].messages[0]
            .to_json()
            .write(Style::COMPACT)
            .contains("42")
    );
    assert!(log.iter().all(|r| {
        !r.tools
            .as_ref()
            .unwrap()
            .write(Style::COMPACT)
            .contains("write_file")
    }));
    runtime.stop();
    let restored = lab.runtime(script([]));
    restored.restore().unwrap();
    let after = restored.get(session.id().as_str()).unwrap();
    let replay = route(&after, "POST", &["workflows"], &body);
    assert_eq!(replay.text("run_id"), id);
    assert!(replay.flag("reused"));
    assert!(replay.map("output").flag("done"));
    restored.stop();
}

#[test]
fn malicious_worker_tool_does_not_write_and_cancellation_is_terminal() {
    let lab = Lab::new("wf-stop").set("MINILOOP_EXPERIMENTAL_WORKFLOWS", "1");
    let runtime = lab.runtime(script([calls(
        "x",
        "write_file",
        object! {"path"=>"outside","content"=>"bad"},
    )]));
    let session = runtime.create(auto()).unwrap();
    let launched = route(&session, "POST", &["workflows"], &workflow());
    let done = wait(&session, "workflows", launched.text("run_id"));
    assert_eq!(done.text("status"), "FAILED");
    assert!(!session.directory().join("outside").exists());
    runtime.stop();
    let runtime = lab.runtime(Silent);
    let session = runtime.create(auto()).unwrap();
    let launched = route(&session, "POST", &["workflows"], &workflow());
    let id = launched.text("run_id");
    let cancelled = route(&session, "POST", &["workflows", id, "cancel"], &object! {});
    assert_eq!(cancelled.text("status"), "CANCELLED");
    assert_eq!(wait(&session, "workflows", id).text("status"), "CANCELLED");
    runtime.stop();
}

#[test]
fn typed_decision_uses_only_explicit_evidence_and_cannot_invoke_tools() {
    let mut lab = Lab::new("wf-choice").set("MINILOOP_DECISIONS", "llm");
    lab.secrets =
        ml_protocol::Secrets::new([("SECRET_API_KEY".into(), "sensitive-material".into())]);
    let provider = Arc::new(script([
        calls(
            "decision1",
            "decision",
            object! {"state"=>"sensitive-material",
            "questions"=>object!{"go"=>object!{"type"=>"noul","instructions"=>"Enough?"}}},
        ),
        says(r#"{"distributions":{"go":{"true":0.9,"false":0.1}}}"#),
        says("finished"),
    ]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(auto()).unwrap();
    let answer = session
        .submit(
            "private conversation",
            RunContext::explicit_human(None, "test"),
        )
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
    assert_eq!(answer, "finished");
    let requests = provider.requests();
    assert_eq!(requests.len(), 3);
    let decision = &requests[1];
    assert!(decision.tools.is_none());
    assert_eq!(decision.messages.len(), 1);
    let sent = decision.messages[0].to_json().write(Style::COMPACT);
    assert!(!sent.contains("private conversation") && !sent.contains("sensitive-material"));
    let result = requests[2]
        .messages
        .last()
        .unwrap()
        .to_json()
        .write(Style::COMPACT);
    assert!(
        result.contains("llm_estimate") && result.contains("0.9"),
        "{result}"
    );
    runtime.stop();
}

#[test]
fn shadow_and_enforce_preserve_original_tool_results() {
    for mode in ["shadow", "enforce"] {
        let lab = Lab::new("wf-efficient").set("MINILOOP_TOKEN_EFFICIENCY_MODE", mode);
        let provider = Arc::new(script([
            calls("read", "read_file", object! {"path"=>"log"}),
            says("done"),
        ]));
        let runtime = lab.runtime_with(provider.clone());
        let session = runtime.create(auto()).unwrap();
        let line = "repeated diagnostic noise\n";
        fs::write(session.directory().join("log"), line.repeat(50)).unwrap();
        session
            .submit("inspect", RunContext::untrusted())
            .unwrap()
            .wait_for(LONG)
            .unwrap()
            .unwrap();
        let sent = provider.requests()[1]
            .messages
            .last()
            .unwrap()
            .to_json()
            .write(Style::COMPACT);
        let original = session
            .messages()
            .into_iter()
            .find(|m| m.has_tool_results())
            .unwrap()
            .to_json()
            .write(Style::COMPACT);
        assert_eq!(original.matches("diagnostic noise").count(), 50);
        let stats = route(&session, "GET", &["efficiency"], &object! {});
        assert!(stats.number("potential_savings") > 0, "{stats:?}");
        assert_eq!(sent.contains("additional times"), mode == "enforce");
        assert_eq!(stats.number("saved_tokens_estimate") > 0, mode == "enforce");
        runtime.stop();
    }
}

#[test]
fn verification_refuses_unconfined_execution_before_contacting_a_model() {
    let lab = Lab::new("wf-unconfined").set("MINILOOP_VERIFY", "1");
    let provider = Arc::new(script([]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(auto()).unwrap();
    assert!(
        session
            .extension_route(
                "POST",
                &["verify"],
                &object! {"objective"=>"repair","acceptance_command"=>"true"}
            )
            .unwrap()
            .is_err()
    );
    assert!(provider.requests().is_empty());
    runtime.stop();
}

fn confined(lab: &Lab, provider: Arc<dyn ml_provider::Provider>) -> Runtime {
    let settings = lab.settings();
    fs::create_dir_all(&settings.workspace_root).unwrap();
    let sandbox = ml_exec::sandbox::detect(&settings.workspace_root, Default::default());
    assert!(sandbox.confined(), "{}", sandbox.describe());
    Runtime::new(Parts {
        caller: Caller {
            provider,
            slots: Slots::new(2),
            fallback_model: None,
            show_progress: false,
            secrets: lab.secrets.clone(),
        },
        settings,
        tools: lab.tools.clone(),
        gate: lab.gate.clone(),
        limits: lab.limits,
        secrets: lab.secrets.clone(),
        sandbox,
        store: None,
        build: "test".into(),
    })
    .unwrap()
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "requires installed ml-confine or macOS sandbox-exec"
)]
fn confined_repair_needs_a_real_passing_command_and_feedback() {
    let lab = Lab::new("wf-verify").set("MINILOOP_VERIFY", "1");
    let provider = Arc::new(script([
        says("All checks passed!"),
        calls(
            "write",
            "write_file",
            object! {"path"=>"answer","content"=>"yes"},
        ),
        says("repaired"),
    ]));
    let runtime = confined(&lab, provider.clone());
    let session = runtime.create(auto()).unwrap();
    let run = route(
        &session,
        "POST",
        &["verify"],
        &object! {"objective"=>"produce answer","acceptance_command"=>"grep -q yes answer","max_rounds"=>2},
    );
    let row = wait(&session, "verify", run.text("run_id"));
    assert_eq!(row.str("status"), Some("COMPLETED"), "{row:?}");
    assert!(row.flag("verified"), "{row:?}");
    assert_eq!(row.number("rounds"), 2);
    assert_eq!(row.list("receipts")[0].text("verdict"), "incomplete");
    assert_eq!(row.map("checkpoint").number("state_revision"), 1);
    assert!(
        provider.requests()[1].messages[0]
            .to_json()
            .write(Style::COMPACT)
            .contains("Previous round")
    );
    runtime.stop();
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "requires installed ml-confine or macOS sandbox-exec"
)]
fn improvement_creates_review_commit_in_a_separate_clone() {
    let lab = Lab::new("wf-propose").set("MINILOOP_IMPROVE", "1");
    let runtime = confined(
        &lab,
        Arc::new(script([
            calls(
                "repair",
                "write_file",
                object! {"path"=>"answer.txt","content"=>"new value"},
            ),
            says("ready for review"),
        ])),
    );
    let session = runtime.create(auto()).unwrap();
    let root = session.directory();
    fs::write(root.join("answer.txt"), "old").unwrap();
    for args in [
        &["init", "-q"][..],
        &["add", "answer.txt"],
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-qm",
            "fixture",
        ],
    ] {
        let status = std::process::Command::new("git")
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    }
    let run = route(
        &session,
        "POST",
        &["improvements", "propose"],
        &object! {"objective"=>"change answer","acceptance_command"=>"grep -q new answer.txt"},
    );
    let row = wait(&session, "improvements", run.text("run_id"));
    assert_eq!(row.str("status"), Some("COMPLETED"), "{row:?}");
    assert!(row.flag("verified") && !row.flag("published") && row.flag("review_required"));
    assert_ne!(row.text("commit"), row.text("baseline"));
    assert_eq!(fs::read_to_string(root.join("answer.txt")).unwrap(), "old");
    assert_eq!(
        fs::read_to_string(Path::new(row.text("workspace")).join("answer.txt")).unwrap(),
        "new value"
    );
    runtime.stop();
}

#[test]
#[ignore = "set MINILOOP_AST_OUTLINE_BINARY to an installed, trusted absolute path"]
fn installed_ast_outline_maps_reads_and_searches_private_snapshots() {
    let binary = std::env::var("MINILOOP_AST_OUTLINE_BINARY").unwrap();
    let lab = Lab::new("wf-ast-native")
        .set("MINILOOP_AST_OUTLINE_ENABLED", "1")
        .set("MINILOOP_AST_OUTLINE_BINARY", &binary);
    let paths = || ["src"].into_iter().collect::<Json>();
    let provider = Arc::new(script([
        calls("map", "repo_map", object! {"paths"=>paths()}),
        calls("outline", "file_outline", object! {"paths"=>paths()}),
        calls(
            "show",
            "show_symbol",
            object! {"path_or_glob"=>"src/*.rs","symbols"=>["sample"].into_iter().collect::<Json>()},
        ),
        calls(
            "grep",
            "symbol_references",
            object! {"paths"=>paths(),"patterns"=>["sample"].into_iter().collect::<Json>()},
        ),
        says("done"),
    ]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(anonymous()).unwrap();
    let src = session.directory().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("file.rs"), "pub fn sample() -> i32 { 42 }\n").unwrap();
    fs::write(src.join("private.rs"), "pub fn sample_secret() {}\n").unwrap();
    fs::write(session.directory().join(".gitignore"), "src/private.rs\n").unwrap();
    session
        .submit("inspect", RunContext::explicit_human(None, "test"))
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
    let requests = provider.requests();
    assert_eq!(requests.len(), 5);
    for r in &requests[1..] {
        let output = r.messages.last().unwrap().to_json().write(Style::COMPACT);
        assert!(
            output.contains("applied")
                && output.contains("sample")
                && !output.contains("sample_secret"),
            "{output}"
        );
    }
    runtime.stop();
}

#[test]
fn ast_snapshot_rejects_links_traversal_and_post_start_binary_substitution() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let first = Lab::new("wf-ast");
    let binary = first.root.join("ast-outline");
    let script_text = "#!/bin/sh\ncase \"$1\" in\n--version) echo 'ast-outline 1.9.0'; echo 'homepage: https://github.com/ast-outline/ast-outline';;\n*) echo '{\"tool\":\"ast-outline\",\"schema_version\":1,\"command\":\"outline\",\"files\":[{}]}' ;;\nesac\n";
    fs::write(&binary, script_text).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let lab = first
        .set("MINILOOP_AST_OUTLINE_ENABLED", "1")
        .set("MINILOOP_AST_OUTLINE_BINARY", binary.to_str().unwrap());
    let inspect = |id: &str, path: &str| {
        calls(
            id,
            "file_outline",
            object! {"paths"=>[path].into_iter().collect::<Json>()},
        )
    };
    let provider = Arc::new(script([
        inspect("1", "../outside.rs"),
        inspect("2", "link.rs"),
        inspect("3", "ok.rs"),
        says("ok"),
        inspect("4", "ok.rs"),
        says("done"),
    ]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(anonymous()).unwrap();
    fs::write(session.directory().join("ok.rs"), "pub fn sample(){}").unwrap();
    let outside = lab.root.join("outside.rs");
    fs::write(&outside, "private").unwrap();
    symlink(&outside, session.directory().join("link.rs")).unwrap();
    session
        .submit("inspect", RunContext::untrusted())
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
    let requests = provider.requests();
    let response = |i: usize| {
        requests[i]
            .messages
            .last()
            .unwrap()
            .to_json()
            .write(Style::COMPACT)
    };
    assert!(response(1).contains("workspace-relative"));
    assert!(response(2).contains("regular workspace file"));
    assert!(response(3).contains("applied"), "{}", response(3));
    fs::write(&binary, "#!/bin/sh\nexit 1\n").unwrap();
    session
        .submit("inspect", RunContext::untrusted())
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
    let response = provider.requests()[5]
        .messages
        .last()
        .unwrap()
        .to_json()
        .write(Style::COMPACT);
    assert!(response.contains("changed AST binary"), "{response}");
    runtime.stop();
}

#[test]
fn foreign_lease_and_session_cannot_rewrite_running_jobs() {
    let lab = Lab::new("wf-lease")
        .set("MINILOOP_EXPERIMENTAL_WORKFLOWS", "1")
        .stored();
    let first = lab.runtime(Silent);
    let session = first
        .create(NewSession {
            owner: "alice".to_owned(),
            ..anonymous()
        })
        .unwrap();
    let other = first
        .create(NewSession {
            owner: "bob".to_owned(),
            ..anonymous()
        })
        .unwrap();
    let job = route(&session, "POST", &["workflows"], &workflow());
    let id = job.text("run_id");
    let second = lab.runtime(script([]));
    second.restore().unwrap();
    let stale = second.get(session.id().as_str()).unwrap();
    for denied in [&other, &stale] {
        assert!(
            denied
                .extension_route("POST", &["workflows", id, "cancel"], &object! {})
                .unwrap()
                .is_err()
        );
    }
    assert!(
        stale
            .extension_route("POST", &["workflows"], &workflow())
            .unwrap()
            .is_err()
    );
    assert_eq!(
        route(&session, "GET", &["workflows", id], &object! {}).text("status"),
        "RUNNING"
    );
    let result = route(&session, "POST", &["workflows", id, "cancel"], &object! {});
    assert_eq!(result.text("status"), "CANCELLED");
    second.stop();
    first.stop();
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "requires installed ml-confine or macOS sandbox-exec"
)]
fn verification_owns_the_turn_slot_until_cancelled() {
    let lab = Lab::new("wf-exclusive").set("MINILOOP_VERIFY", "1");
    let runtime = confined(&lab, Arc::new(Silent));
    let session = runtime.create(auto()).unwrap();
    let job = object! {"objective"=>"inspect","acceptance_command"=>"true","action_id"=>"check"};
    let run = route(&session, "POST", &["verify"], &job);
    let replay = route(&session, "POST", &["verify"], &job);
    assert!(replay.flag("reused"));
    assert_eq!(run.text("run_id"), replay.text("run_id"));
    let second = object! {"objective"=>"second","acceptance_command"=>"true"};
    assert!(
        session
            .extension_route("POST", &["verify"], &second)
            .unwrap()
            .is_err()
    );
    let queued = session.submit("waiting", RunContext::untrusted()).unwrap();
    assert!(queued.wait_for(Duration::from_millis(60)).is_none());
    assert!(!session.is_busy());
    route(
        &session,
        "POST",
        &["verify", run.text("run_id"), "cancel"],
        &object! {},
    );
    let deadline = Instant::now() + LONG;
    while !session.is_busy() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    session.cancel("test complete");
    assert!(queued.wait_for(LONG).unwrap().is_err());
    runtime.stop();
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "requires installed ml-confine or macOS sandbox-exec"
)]
fn changed_verifier_never_receives_a_clean_receipt_even_on_zero_exit() {
    let lab = Lab::new("wf-integrity").set("MINILOOP_VERIFY", "1");
    let runtime = confined(&lab, Arc::new(script([says("all passed")])));
    let session = runtime.create(auto()).unwrap();
    let run = route(
        &session,
        "POST",
        &["verify"],
        &object! {"objective"=>"test","acceptance_command"=>"echo changed > conftest.py","max_rounds"=>1},
    );
    let row = wait(&session, "verify", run.text("run_id"));
    assert_eq!(row.text("status"), "COMPLETED");
    assert!(!row.flag("verified"));
    assert_eq!(row.text("integrity"), "suspect");
    assert_eq!(row.map("checkpoint").number("state_revision"), 0);
    runtime.stop();
}

#[test]
fn bounded_retention_does_not_relaunch_an_evicted_action() {
    let lab = Lab::new("wf-retention").set("MINILOOP_EXPERIMENTAL_WORKFLOWS", "1");
    let provider = Arc::new(script((0..34).map(|_| says("{}"))));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(anonymous()).unwrap();
    let mut request = workflow();
    for n in 0..17 {
        request.insert("action_id", format!("item-{n}"));
        let start = route(&session, "POST", &["workflows"], &request);
        assert_eq!(
            wait(&session, "workflows", start.text("run_id")).text("status"),
            "COMPLETED"
        );
    }
    let listed = route(&session, "GET", &["workflows"], &object! {});
    assert_eq!(listed.list("runs").len(), 16);
    request.insert("action_id", "item-0");
    let retired = session
        .extension_route("POST", &["workflows"], &request)
        .unwrap()
        .unwrap_err();
    assert!(retired.contains("expired"));
    assert_eq!(provider.requests().len(), 34);
    runtime.stop();
}

#[test]
fn model_cannot_escalate_an_untrusted_turn_into_a_workflow() {
    let lab = Lab::new("wf-authority").set("MINILOOP_EXPERIMENTAL_WORKFLOWS", "1");
    let mut input = workflow();
    input.remove("action_id");
    let provider = Arc::new(script([calls("run", "Workflow", input), says("done")]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(auto()).unwrap();
    session
        .submit("launch", RunContext::untrusted())
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
    assert_eq!(provider.requests().len(), 2);
    assert!(
        route(&session, "GET", &["workflows"], &object! {})
            .list("runs")
            .is_empty()
    );
    runtime.stop();
}

#[test]
fn incomplete_typed_decision_is_charged_but_never_continued() {
    let lab = Lab::new("wf-partial").set("MINILOOP_DECISIONS", "llm");
    let mut partial = says(r#"{"distributions":{"q":{"true":0.2,"false":0.8}}}"#);
    partial.stop_reason = Some("max_tokens".into());
    let provider = Arc::new(script([
        calls(
            "decision",
            "decision",
            object! {"state"=>"sample","questions"=>object!{"q"=>object!{"type"=>"noul","instructions"=>"Ready?"}}},
        ),
        partial,
        says("no decision"),
    ]));
    let runtime = lab.runtime_with(provider.clone());
    let session = runtime.create(auto()).unwrap();
    let answer = session
        .submit("inspect", RunContext::explicit_human(None, "test"))
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
    assert_eq!(answer, "no decision");
    let requests = provider.requests();
    assert_eq!(requests.len(), 3);
    let blocked = requests[2]
        .messages
        .last()
        .unwrap()
        .to_json()
        .write(Style::COMPACT);
    assert!(blocked.contains("incomplete"), "{blocked}");
    runtime.stop();
}
