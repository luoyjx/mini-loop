//! Exercise the registered tools through the normal model, policy and journal path.
mod support;
use ml_protocol::{Json, Object, Style, object};
use ml_provider::Reply;
use ml_provider::scripted::Scripted;
use ml_runtime::{Runtime, Session};
use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use support::{Lab, anonymous, calls, eventually, received, says, script, turn};

fn lab(name: &str) -> Lab {
    Lab::new(name).stored().set("MINILOOP_FEATURES", "1")
}

#[derive(Default, Clone)]
struct Model {
    replies: Arc<Mutex<VecDeque<Reply>>>,
    latest: Arc<Mutex<String>>,
}

impl Model {
    fn runtime(&self, lab: &Lab) -> Runtime {
        let replies = self.replies.clone();
        let latest = self.latest.clone();
        lab.runtime(Scripted::answering(move |request| {
            *latest.lock().unwrap() = request
                .messages
                .iter()
                .map(|m| m.to_json())
                .collect::<Json>()
                .write(Style::COMPACT);
            Ok(replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected model call"))
        }))
    }
    fn play(&self, session: &Arc<Session>, calls: impl IntoIterator<Item = Reply>) -> String {
        let watcher = session.watch(false);
        self.replies
            .lock()
            .unwrap()
            .extend(calls.into_iter().chain([says("done")]));
        assert_eq!(turn(session, "go").unwrap(), "done");
        let frames = received(&watcher);
        let starts = frames
            .iter()
            .filter(|f| f.kind() == "subagent_start")
            .count();
        let ends = frames.iter().filter(|f| f.kind() == "subagent_end").count();
        assert_eq!(starts, ends);
        frames
            .iter()
            .filter(|f| f.kind() == "tool_result")
            .map(|f| f.event.str("output").unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn get(session: &Arc<Session>, key: &str) -> Object {
    session
        .extension_route("GET", &[key], &Object::new())
        .unwrap()
        .unwrap()
}
fn row(session: &Arc<Session>, key: &str, index: usize) -> Object {
    get(session, key).get(key).unwrap().as_array().unwrap()[index]
        .as_object()
        .unwrap()
        .clone()
}

#[test]
fn dependencies_and_task_ownership_survive_restore() {
    let lab = lab("tasks");
    let model = Model::default();
    let runtime = model.runtime(&lab);
    let session = runtime.create(anonymous()).unwrap();
    let result = model.play(
        &session,
        [calls("t1", "create_task", object! {"subject"=>"first"})],
    );
    assert!(result.contains("Created task_"), "{result}");
    let first = row(&session, "tasks", 0).str("id").unwrap().to_owned();
    model.play(&session,[calls("t2","create_task",object!{"subject"=>"second","blockedBy"=>Json::Array(vec![Json::from(first.as_str())])})]);
    let second = row(&session, "tasks", 1).str("id").unwrap().to_owned();
    let a = object! {"task_id"=>&first};
    let b = object! {"task_id"=>&second};
    let result = model.play(
        &session,
        [
            calls("b", "claim_task", b.clone()),
            calls("a", "claim_task", a.clone()),
            calls("again", "claim_task", a.clone()),
        ],
    );
    assert!(
        result.contains("blocked by incomplete deps") && result.contains("not claimable"),
        "{result}"
    );
    let id = session.id().as_str().to_owned();
    runtime.stop();
    let next = model.runtime(&lab);
    next.restore().unwrap();
    let restored = next.get(&id).unwrap();
    let result = model.play(
        &restored,
        [calls("c", "complete_task", a), calls("d", "claim_task", b)],
    );
    assert!(
        result.contains(&format!("Now runnable: {second}")),
        "{result}"
    );
    assert_eq!(row(&restored, "tasks", 1).str("owner"), Some("lead"));
    let isolated = next.create(anonymous()).unwrap();
    assert_eq!(
        get(&isolated, "tasks")
            .get("tasks")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        0
    );
    next.stop();
}

#[test]
fn restored_jobs_need_explicit_arm_and_occurrences_are_consumed_once() {
    let lab = lab("schedules");
    let model = Arc::new(script([says("first tick")]));
    let runtime = lab.runtime_with(model.clone());
    let session = runtime.create(anonymous()).unwrap();
    let make = |recurring, durable| object! {"cron"=>"* * * * *","prompt"=>"run","recurring"=>recurring,"durable"=>durable};
    session
        .extension_route("POST", &["cron"], &make(true, true))
        .unwrap()
        .unwrap();
    let sid = session.id().as_str().to_owned();
    let jobs = |session: &Arc<Session>| {
        get(session, "cron")
            .get("jobs")
            .unwrap()
            .as_array()
            .unwrap()
            .to_vec()
    };
    let id = jobs(&session)[0]
        .get("id")
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned();
    runtime.tick(60);
    runtime.tick(119);
    eventually("one turn", || model.requests().len() == 1);
    session
        .extension_route("POST", &["cron"], &make(false, false))
        .unwrap()
        .unwrap();
    assert_eq!(jobs(&session).len(), 2);
    runtime.stop();
    let after = Arc::new(script([says("again"), says("one shot")]));
    let restarted = lab.runtime_with(after.clone());
    restarted.restore().unwrap();
    let restored = restarted.get(&sid).unwrap();
    let records = jobs(&restored);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].get("armed").unwrap().as_bool(), Some(false));
    restarted.tick(120);
    assert!(after.requests().is_empty());
    restored
        .extension_route("POST", &["cron", &id, "arm"], &Object::new())
        .unwrap()
        .unwrap();
    restarted.tick(119);
    restarted.tick(120);
    restarted.tick(121);
    eventually("re-armed job", || after.requests().len() == 1);
    restored
        .extension_route("DELETE", &["cron", &id], &Object::new())
        .unwrap()
        .unwrap();
    restored
        .extension_route("POST", &["cron"], &make(false, true))
        .unwrap()
        .unwrap();
    restarted.tick(180);
    restarted.tick(240);
    eventually("one shot", || after.requests().len() == 2);
    assert!(jobs(&restored).is_empty());
    restarted.stop();
}

#[test]
fn mail_and_plan_review_use_real_worker_identity() {
    let lab = lab("team");
    let model = Model::default();
    let runtime = model.runtime(&lab);
    let session = runtime.create(anonymous()).unwrap();
    let invalid = model.play(
        &session,
        [calls(
            "unknown",
            "send_message",
            object! {"to"=>"missing","content"=>"hi"},
        )],
    );
    assert!(invalid.contains("no teammate named missing"), "{invalid}");
    let answer = model.play(
        &session,
        [
            calls(
                "spawn",
                "spawn_teammate",
                object! {"name"=>"ann","role"=>"tester","prompt"=>"send a plan"},
            ),
            calls("plan", "submit_plan", object! {"plan"=>"green checks"}),
            calls(
                "message",
                "send_message",
                object! {"from"=>"impersonator","to"=>"lead","content"=>"ready"},
            ),
            says("submitted"),
        ],
    );
    assert!(answer.contains("ann: submitted"), "{answer}");
    let team = session.feature("team").unwrap();
    let request = team
        .iter()
        .find_map(|(k, v)| k.starts_with("request:").then_some(v))
        .unwrap()
        .as_object()
        .unwrap();
    let id = request.str("request_id").unwrap();
    assert!(request.str("sender").unwrap().ends_with("/ann"));
    let history = model.latest.lock().unwrap().clone();
    assert!(
        history.contains("/ann")
            && history.contains("ready")
            && history.contains("<team_inbox>")
            && !history.contains("impersonator"),
        "{history}"
    );
    assert!(
        get(&session, "team")
            .get("inbox")
            .unwrap()
            .as_array()
            .unwrap()
            .is_empty()
    );
    let review = object! {"request_id"=>id,"approve"=>true,"feedback"=>"do it"};
    let result = model.play(
        &session,
        [
            calls("review", "review_plan", review.clone()),
            calls("duplicate", "review_plan", review),
        ],
    );
    assert!(
        result.contains("approved") && result.contains("not a pending plan"),
        "{result}"
    );
    assert!(session.feature("team").unwrap().contains_key("inbox:ann"));
    let result = model.play(
        &session,
        [
            calls(
                "resume",
                "run_teammate",
                object! {"name"=>"ann","prompt"=>"read it"},
            ),
            says("read"),
        ],
    );
    assert!(result.contains("ann: read"), "{result}");
    assert!(!session.feature("team").unwrap().contains_key("inbox:ann"));
    let isolated = runtime.create(anonymous()).unwrap();
    assert!(!isolated.feature("team").unwrap().contains_key("member:ann"));
    runtime.stop();
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("/usr/bin/git")
        .env_clear()
        .current_dir(root)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn assigned_worker_uses_its_checkout_and_removal_preserves_local_work() {
    let lab = lab("worktrees");
    let repo = lab.root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join(".gitignore"), "secret.txt\n").unwrap();
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    let lab = lab.set("MINILOOP_REPO_ROOT", repo.to_str().unwrap());
    let model = Model::default();
    let runtime = model.runtime(&lab);
    let session = runtime.create(anonymous()).unwrap();
    let parent = repo.join(".worktrees").join(session.id().as_str());
    let tree = parent.join("test");
    let answer = model.play(
        &session,
        [
            calls(
                "start",
                "spawn_teammate",
                object! {"name"=>"ann","role"=>"worker","prompt"=>"ready?"},
            ),
            says("ready"),
            calls("task", "create_task", object! {"subject"=>"edit checkout"}),
        ],
    );
    assert!(answer.contains("Created task_"), "{answer}");
    let task = row(&session, "tasks", 0).str("id").unwrap().to_owned();
    let answer = model.play(
        &session,
        [calls(
            "tree",
            "create_worktree",
            object! {"name"=>"test","task_id"=>&task},
        )],
    );
    assert!(answer.contains("created at"), "{answer}");
    let answer = model.play(
        &session,
        [
            calls(
                "assign",
                "assign_task",
                object! {"teammate"=>"ann","task_id"=>&task},
            ),
            calls(
                "write",
                "write_file",
                object! {"path"=>"test.txt","content"=>"worker"},
            ),
            calls("finish", "complete_task", object! {"task_id"=>&task}),
            says("done editing"),
            calls(
                "local",
                "write_file",
                object! {"path"=>"lead.txt","content"=>"lead"},
            ),
        ],
    );
    assert!(answer.contains("ann: done editing"), "{answer}");
    assert_eq!(fs::read_to_string(tree.join("test.txt")).unwrap(), "worker");
    assert!(session.directory().join("lead.txt").is_file());
    assert!(!session.directory().join("test.txt").exists());
    let row = row(&session, "tasks", 0);
    assert_eq!(row.str("owner"), Some("ann"));
    assert_eq!(row.str("status"), Some("completed"));
    let remove = |id| calls(id, "remove_worktree", object! {"name"=>"test"});
    assert!(model.play(&session, [remove("dirty")]).contains("Refusing"));
    git(&tree, &["add", "test.txt"]);
    git(&tree, &["commit", "-q", "-m", "unmerged"]);
    assert!(model.play(&session, [remove("ahead")]).contains("Refusing"));
    git(
        &repo,
        &[
            "merge",
            "--ff-only",
            &format!("wt/{}/test", session.id().as_str()),
        ],
    );
    fs::write(tree.join("secret.txt"), "ignored").unwrap();
    assert!(
        model
            .play(&session, [remove("ignored")])
            .contains("Refusing")
    );
    fs::remove_file(tree.join("secret.txt")).unwrap();
    git(&tree, &["update-index", "--assume-unchanged", "test.txt"]);
    fs::write(tree.join("test.txt"), "hidden").unwrap();
    assert!(
        model
            .play(&session, [remove("hidden")])
            .contains("Refusing")
    );
    assert_eq!(fs::read_to_string(tree.join("test.txt")).unwrap(), "hidden");
    git(
        &tree,
        &["update-index", "--no-assume-unchanged", "test.txt"],
    );
    fs::write(tree.join("test.txt"), "worker").unwrap();
    let answer = model.play(
        &session,
        [
            calls("enter", "enter_worktree", object! {"name"=>"test"}),
            remove("active"),
            calls("leave", "leave_worktree", Object::new()),
            remove("clean"),
        ],
    );
    assert!(
        answer.contains("leave the active worktree") && answer.contains("Removed worktree"),
        "{answer}"
    );
    assert!(!tree.exists());
    assert!(repo.join("test.txt").is_file());
    runtime.stop();
}

#[test]
fn worktree_rejects_redirected_admin_files_and_replaced_directories() {
    use std::os::unix::fs::symlink;
    let lab = lab("worktree-identity");
    let repo = lab.root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["commit", "--allow-empty", "-qm", "first"]);
    let lab = lab.set("MINILOOP_REPO_ROOT", repo.to_str().unwrap());
    let model = Model::default();
    let runtime = model.runtime(&lab);
    let session = runtime.create(anonymous()).unwrap();
    let create = |id| calls(id, "create_worktree", object! {"name"=>"test"});
    let parent = repo.join(".worktrees");
    let outer = lab.root.join("outer");
    fs::create_dir(&outer).unwrap();
    symlink(&outer, &parent).unwrap();
    assert!(
        model
            .play(&session, [create("link")])
            .contains("redirected")
    );
    assert!(fs::read_dir(&outer).unwrap().next().is_none());
    fs::remove_file(&parent).unwrap();
    git(&repo, &["config", "filter.untrusted.smudge", "cat"]);
    assert!(
        model
            .play(&session, [create("filter")])
            .contains("external helpers")
    );
    git(&repo, &["config", "--unset", "filter.untrusted.smudge"]);
    let response = model.play(
        &session,
        [
            create("real"),
            calls("enter", "enter_worktree", object! {"name"=>"test"}),
        ],
    );
    assert!(response.contains("Entered worktree"), "{response}");
    let path = parent.join(session.id().as_str()).join("test");
    let original = path.with_file_name("moved");
    fs::rename(&path, &original).unwrap();
    fs::create_dir(&path).unwrap();
    fs::copy(original.join(".git"), path.join(".git")).unwrap();
    let response = model.play(
        &session,
        [
            calls(
                "no-write",
                "write_file",
                object! {"path"=>"unsafe","content"=>"stop"},
            ),
            calls("leave", "leave_worktree", Object::new()),
            calls("no-remove", "remove_worktree", object! {"name"=>"test"}),
        ],
    );
    assert!(response.contains("no managed worktree"), "{response}");
    assert!(path.is_dir() && !path.join("unsafe").exists());
    assert!(!session.directory().join("unsafe").exists());
    runtime.stop();
}

#[test]
fn cron_does_not_fire_if_recording_the_occurrence_fails() {
    let lab = lab("cron-persist-failure");
    let model = Arc::new(script([says("should never run")]));
    let runtime = lab.runtime_with(model.clone());
    let session = runtime.create(anonymous()).unwrap();
    let request = object! {"cron"=>"* * * * *","prompt"=>"do not dispatch"};
    session
        .extension_route("POST", &["cron"], &request)
        .unwrap()
        .unwrap();
    // Only this test's SQLite namespace fails. Reads, leases and turn
    // submission remain available to detect an unrecorded dispatch.
    let script = "import sqlite3,sys; sqlite3.connect(sys.argv[1]).execute(\"CREATE TRIGGER refuse BEFORE UPDATE ON ml_features WHEN OLD.name='cron' BEGIN SELECT RAISE(FAIL,'unavailable'); END\")";
    let status = Command::new("python3")
        .args(["-I", "-c", script])
        .arg(lab.database())
        .status()
        .unwrap();
    assert!(status.success());
    runtime.tick(60);
    assert!(
        runtime
            .problems()
            .iter()
            .any(|p| p.contains("not dispatched"))
    );
    assert_eq!(
        get(&session, "cron")
            .get("jobs")
            .unwrap()
            .as_array()
            .unwrap()[0]
            .get("last_fired")
            .unwrap()
            .as_str(),
        Some("")
    );
    runtime.stop();
    assert!(model.requests().is_empty());
}
