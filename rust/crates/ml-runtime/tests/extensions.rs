//! Exercise extensions through real sessions, tool admission, leases and restore.
mod support;

use ml_policy::Mode;
use ml_protocol::{Json, Object, Secrets, Style, ToolCall, object};
use ml_provider::Request;
use ml_runtime::{
    NewSession, Session,
    extensions::{Extension, Harness},
};
use std::sync::{Arc, Mutex};
use support::{Lab, anonymous, calls, eventually, received, says, script, turn};

fn enabled(name: &str) -> Lab {
    Lab::new(name)
        .set("MINILOOP_FEATURES", "all")
        .set("MINILOOP_ASSISTANT", "on")
}
fn auto() -> NewSession {
    NewSession {
        mode: Mode::Auto,
        ..anonymous()
    }
}
fn get(s: &Arc<Session>, path: &[&str]) -> Object {
    s.extension_route("GET", path, &Object::new())
        .unwrap()
        .unwrap()
}
fn post(s: &Arc<Session>, path: &[&str], body: Object) -> Result<Object, String> {
    s.extension_route("POST", path, &body).unwrap()
}
fn items(data: Object, name: &str) -> Vec<Object> {
    data.get(name)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_object().unwrap().clone())
        .collect()
}

#[derive(Default)]
struct Hooks(Mutex<Vec<String>>);
impl Hooks {
    fn note(&self, item: &str) {
        self.0.lock().unwrap().push(item.into());
    }
}
impl Extension for Hooks {
    fn opened(&self, _: &Session) {
        self.note("open");
    }
    fn before_turn(&self, _: &Session, q: &str) -> Result<(), String> {
        self.note("before");
        if q == "refuse" {
            Err("secret-for-hooks".into())
        } else {
            Ok(())
        }
    }
    fn system_prompt(&self, _: &Session, prompt: &mut String) {
        prompt.push_str(" injected policy");
    }
    fn cache_enabled(&self, _: &Session) -> bool {
        false
    }
    fn context_limit(&self, _: &Session) -> Option<usize> {
        Some(100_000)
    }
    fn prepare(&self, _: &Session, r: &mut Request) {
        assert!(
            r.system
                .as_ref()
                .and_then(Json::as_str)
                .unwrap()
                .ends_with(" injected policy")
        );
        self.note("prepare");
    }
    fn before_tool(&self, _: &Session, c: &ToolCall) -> Result<(), String> {
        self.note(&c.name);
        Err("refused secret-for-hooks".into())
    }
    fn after_tool(&self, _: &Session, _: &str, output: &str) {
        assert!(output.contains("refused") && !output.contains("secret-for-hooks"));
        self.note("masked");
    }
    fn after_turn(&self, _: &Session, ok: bool) {
        assert!(ok);
        self.note("end");
    }
    fn close(&self, _: &Session) {
        self.note("closed");
    }
    fn stop(&self) {
        self.note("stopped");
    }
}

#[test]
fn hooks_can_veto_and_change_request_policy_without_leaking_secrets() {
    let mut lab = Lab::new("harness");
    lab.secrets = Secrets::new([("HOOK_TOKEN".into(), "secret-for-hooks".into())]);
    let hooks = Arc::new(Hooks::default());
    let model = script([
        calls("w", "write_file", object! {"path"=>"no","content"=>"no"}),
        says("done"),
    ]);
    let runtime = lab.with_harness(
        Arc::new(model),
        lab.settings(),
        Harness::default().with(hooks.clone()),
    );
    let s = runtime.create(auto()).unwrap();
    assert!(
        !turn(&s, "refuse")
            .unwrap_err()
            .to_string()
            .contains("secret-for-hooks")
    );
    assert_eq!(turn(&s, "allowed").unwrap(), "done");
    assert!(!s.directory().join("no").exists());
    runtime.stop();
    assert_eq!(
        *hooks.0.lock().unwrap(),
        [
            "open",
            "before",
            "before",
            "prepare",
            "write_file",
            "masked",
            "prepare",
            "end",
            "closed",
            "stopped"
        ]
    );
}

#[test]
fn transactions_mask_rollback_serialize_and_delete() {
    for durable in [false, true] {
        let mut lab = Lab::new("transactions");
        if durable {
            lab = lab.stored();
        }
        lab.secrets = Secrets::new([("KEY".into(), "private-feature-token".into())]);
        let r = lab.runtime(script([]));
        let s = r.create(anonymous()).unwrap();
        let other = r.create(anonymous()).unwrap();
        s.update_feature("test", |row| {
            row.insert("key", "private-feature-token");
            Ok(())
        })
        .unwrap();
        assert!(
            !s.feature("test")
                .unwrap()
                .write(Style::COMPACT)
                .contains("private-feature-token")
        );
        let bad: Result<(), _> = s.update_feature("test", |row| {
            row.insert("count", 1000);
            Err("rollback".into())
        });
        assert_eq!(bad.unwrap_err(), "rollback");
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        s.update_feature("test", |row| {
                            let count = row.get("count").and_then(Json::as_u64).unwrap_or(0);
                            row.insert("count", count + 1);
                            Ok(())
                        })
                        .unwrap();
                    }
                });
            }
        });
        assert_eq!(
            s.feature("test")
                .unwrap()
                .get("count")
                .and_then(Json::as_u64),
            Some(40)
        );
        assert!(other.feature("test").unwrap().is_empty());
        assert!(r.delete(s.id().as_str(), false).unwrap());
        assert!(s.update_feature("test", |_| Ok(())).is_err());
        if let Some(store) = r.store() {
            assert!(store.feature(s.id(), "test").unwrap().is_empty());
        }
        r.stop();
    }
}

#[test]
fn one_live_lease_protects_durable_reminders_and_plans() {
    let lab = enabled("leases").stored();
    let first = lab.runtime(script([]));
    let s = first.create(auto()).unwrap();
    post(&s, &["plan"], object! {"enabled"=>true}).unwrap();
    let row = post(
        &s,
        &["assistant"],
        object! {"message"=>"Check in","due_at"=>5},
    )
    .unwrap();
    let id = row.str("id").unwrap();
    s.update_feature("assistant", |rows| {
        let Some(Json::Object(row)) = rows.get_mut(id) else {
            panic!()
        };
        row.insert("status", "running");
        Ok(())
    })
    .unwrap();
    let second = lab.runtime(script([]));
    second.restore().unwrap();
    let other = second.get(s.id().as_str()).unwrap();
    assert!(
        post(&other, &["plan"], object! {"enabled"=>false})
            .unwrap_err()
            .contains("LeaseLost")
    );
    assert!(other.update_feature("assistant", |_| Ok(())).is_err());
    assert_eq!(
        items(get(&s, &["assistant"]), "items")[0].str("status"),
        Some("running")
    );
    second.stop();
    first.stop();
    let restored = lab.runtime(script([]));
    restored.restore().unwrap();
    let s = restored.get(s.id().as_str()).unwrap();
    assert_eq!(
        items(get(&s, &["assistant"]), "items")[0].str("status"),
        Some("interrupted")
    );
    assert_eq!(s.info().str("permission_mode"), Some("readonly"));
    restored.stop();
}

#[test]
fn plan_exit_requires_owner_and_preserves_the_underlying_mode() {
    let lab = enabled("plan");
    let r = lab.runtime(script([
        calls("enter", "enter_plan_mode", object! {}),
        calls(
            "write",
            "write_file",
            object! {"path"=>"blocked","content"=>"never"},
        ),
        calls("exit", "exit_plan_mode", object! {"plan"=>"please review"}),
        says("planned"),
        calls(
            "write2",
            "write_file",
            object! {"path"=>"ok","content"=>"now"},
        ),
        says("done"),
    ]));
    let s = r.create(auto()).unwrap();
    let watch = s.watch(false);
    assert_eq!(turn(&s, "plan").unwrap(), "planned");
    let frames = received(&watch);
    assert!(frames.iter().any(|f| {
        f.event
            .str("output")
            .is_some_and(|m| m.contains("read-only"))
    }));
    assert!(!s.directory().join("blocked").exists());
    assert_eq!(get(&s, &["plan"]).str("proposal"), Some("please review"));
    assert_eq!(s.info().str("permission_mode"), Some("readonly"));
    assert!(post(&s, &["goal"], object! {"objective"=>"go","max_steps"=>1}).is_err());
    post(&s, &["plan"], object! {"enabled"=>false}).unwrap();
    assert_eq!(s.info().str("permission_mode"), Some("auto"));
    assert_eq!(turn(&s, "do it").unwrap(), "done");
    assert!(s.directory().join("ok").exists());
    r.stop();
}

#[test]
fn reminder_deduplicates_and_cannot_use_auto_write_permissions() {
    let lab = enabled("reminder");
    let r = lab.runtime(script([
        calls(
            "write",
            "write_file",
            object! {"path"=>"blocked","content"=>"never"},
        ),
        says("reminded"),
        says("again"),
    ]));
    let s = r.create(auto()).unwrap();
    let input = object! {"message"=>"go","key"=>"calendar","due_at"=>10,"interval_seconds"=>60};
    let row = post(&s, &["assistant"], input.clone()).unwrap();
    assert_eq!(post(&s, &["assistant"], input).unwrap(), row);
    assert!(
        post(
            &s,
            &["assistant"],
            object! {"message"=>"different","key"=>"calendar"}
        )
        .is_err()
    );
    r.tick(9);
    assert_eq!(
        items(get(&s, &["assistant"]), "items")[0].str("status"),
        Some("queued")
    );
    eventually("reminded", || {
        r.tick(10);
        let item = &items(get(&s, &["assistant"]), "items")[0];
        item.str("answer") == Some("reminded")
            && item.get("due_at").and_then(Json::as_u64) == Some(70)
    });
    assert!(!s.directory().join("blocked").exists());
    r.tick(69);
    assert_eq!(s.info().get("run_count").and_then(Json::as_u64), Some(1));
    eventually("again", || {
        r.tick(70);
        items(get(&s, &["assistant"]), "items")[0].str("answer") == Some("again")
    });
    r.stop();
}

#[test]
fn drafts_are_private_and_only_owner_review_can_publish_locally() {
    let lab = enabled("drafts").stored();
    let r = lab.runtime(script([
        calls("draft", "assistant_propose", object! {"message"=>"draft"}),
        says("done"),
    ]));
    let s = r.create(auto()).unwrap();
    let other = r.create(auto()).unwrap();
    turn(&s, "draft a note").unwrap();
    let item = &items(get(&s, &["assistant"]), "items")[0];
    let id = item.str("id").unwrap();
    assert!(items(get(&s, &["assistant", "outbox"]), "items").is_empty());
    assert!(post(&other, &["assistant", id, "approve"], object! {}).is_err());
    post(&s, &["assistant", id, "approve"], object! {}).unwrap();
    assert!(post(&s, &["assistant", id, "reject"], object! {}).is_err());
    r.stop();
    let second = lab.runtime(script([]));
    second.restore().unwrap();
    let s = second.get(s.id().as_str()).unwrap();
    assert_eq!(
        items(get(&s, &["assistant", "outbox"]), "items")[0].str("message"),
        Some("draft")
    );
    second.stop();
}

#[test]
fn bounded_goal_needs_fresh_operator_authorization_after_restore() {
    let lab = enabled("goals").stored();
    let r = lab.runtime(script([says("one")]));
    let s = r.create(auto()).unwrap();
    assert!(
        post(
            &s,
            &["goal"],
            object! {"objective"=>"inspect","max_steps"=>21}
        )
        .is_err()
    );
    post(
        &s,
        &["goal"],
        object! {"objective"=>"inspect","max_steps"=>2},
    )
    .unwrap();
    r.tick(1);
    eventually("first turn", || {
        s.info().get("run_count").and_then(Json::as_u64) == Some(1) && !s.is_busy()
    });
    r.tick(2);
    assert_eq!(
        get(&s, &["goal"]).get("remaining").and_then(Json::as_u64),
        Some(1)
    );
    r.stop();
    let second = lab.runtime(script([]));
    second.restore().unwrap();
    let s = second.get(s.id().as_str()).unwrap();
    let view = get(&s, &["goal"]);
    assert_eq!(
        view.get("goal")
            .and_then(Json::as_object)
            .and_then(|g| g.str("objective")),
        Some("inspect")
    );
    assert_eq!(view.get("goal_armed").and_then(Json::as_bool), Some(false));
    second.stop();
}

#[test]
fn background_jobs_keep_the_gate_cancel_and_never_resume() {
    let lab = enabled("jobs")
        .stored()
        .set("MINILOOP_MAX_CONCURRENT_TOOLS", "1");
    let r = lab.runtime(script([
        calls(
            "run",
            "bash",
            object! {"command"=>"printf hello","run_in_background"=>true},
        ),
        calls(
            "sleep",
            "bash",
            object! {"command"=>"sleep 30","run_in_background"=>true},
        ),
        says("done"),
    ]));
    let s = r.create(auto()).unwrap();
    turn(&s, "start").unwrap();
    let jobs = items(get(&s, &["background"]), "jobs");
    assert_eq!(jobs.len(), 2);
    let id = jobs[0].str("id").unwrap();
    let second = jobs[1].str("id").unwrap();
    eventually("completed", || {
        get(&s, &["background", id]).str("status") == Some("completed")
    });
    assert!(
        get(&s, &["background", id])
            .str("output")
            .unwrap()
            .contains("hello")
    );
    post(&s, &["background", second, "cancel"], object! {}).unwrap();
    eventually("cancelled", || {
        get(&s, &["background", second]).str("status") == Some("cancelled")
    });
    r.stop();
    let restored = lab.runtime(script([]));
    restored.restore().unwrap();
    let s = restored.get(s.id().as_str()).unwrap();
    assert!(items(get(&s, &["background"]), "jobs").is_empty());
    restored.stop();
}
