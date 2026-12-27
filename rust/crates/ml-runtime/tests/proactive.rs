//! Drive the same session API and clock as the server. No external providers.
mod support;
use ml_protocol::{Json, Object, Style, clock, object};
use ml_runtime::{Runtime, Session};
use std::sync::Arc;
use support::{Lab, Silent, anonymous, calls, eventually, script};

const TOPIC: &str = "external.demo";
const DAY: u64 = 86400;

fn lab(name: &str) -> Lab {
    Lab::new(name)
        .set("MINILOOP_ASSISTANT", "1")
        .set("MINILOOP_FAKE_LLM", "1")
}
fn now() -> u64 {
    clock::now() as u64
}
fn request(s: &Arc<Session>, method: &str, p: &[&str], b: Object) -> Result<Object, String> {
    s.extension_route(method, p, &b).expect("assistant mounted")
}
fn post(s: &Arc<Session>, p: &[&str], b: Object) -> Object {
    request(s, "POST", p, b).unwrap()
}
fn get(s: &Arc<Session>, p: &[&str]) -> Object {
    request(s, "GET", p, object! {}).unwrap()
}
fn state(s: &Arc<Session>) -> Object {
    get(s, &["proactive"])
}
fn rows<'a>(v: &'a Object, k: &str) -> &'a [Json] {
    v.get(k).unwrap().as_array().unwrap()
}
fn first(v: &Object) -> &Object {
    rows(v, "cards")[0].as_object().unwrap()
}
fn count(v: &Object, k: &str) -> u64 {
    v.get(k).unwrap().as_u64().unwrap()
}
fn actions(v: &Object, a: &str) -> usize {
    rows(v, "ledger")
        .iter()
        .filter(|x| x.as_object().unwrap().str("action") == Some(a))
        .count()
}
fn subscribe(s: &Arc<Session>, topic: &str) -> String {
    post(
        s,
        &["proactive", "watches"],
        object! {"topic"=>topic,"instruction"=>"只关注重要事件"},
    )
    .str("id")
    .unwrap()
    .to_owned()
}
fn signal(s: &Arc<Session>, id: &str, text: &str) {
    post(
        s,
        &["proactive", "signals"],
        object! {"topic"=>TOPIC,"event_id"=>id,"text"=>text},
    );
}
fn policy(s: &Arc<Session>, input: Object) {
    post(s, &["proactive", "policy"], input);
}
fn until(r: &Runtime, s: &Arc<Session>, t: u64, action: &str, n: usize) {
    eventually(action, || {
        r.tick(t);
        actions(&state(s), action) >= n
    });
}

#[test]
fn concurrent_ticks_reserve_one_batch_and_card_can_only_create_one_local_draft() {
    let l = lab("proactive-fence").stored();
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, TOPIC);
    signal(&s, "1", "请确认第一条");
    signal(&s, "2", "请确认第二条");
    r.tick(now());
    assert_eq!(count(&state(&s), "pending_count"), 2);
    let t = now() + 10;
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| r.tick(t));
        }
    });
    until(&r, &s, t, "notified", 1);
    let v = state(&s);
    assert_eq!(count(&v, "used_today"), 1);
    assert_eq!(count(first(&v), "count"), 2);
    assert_eq!(rows(&v, "cards").len(), 1);
    assert!(!v.write(Style::COMPACT).contains("第一条"));
    let id = first(&v).str("id").unwrap();
    post(
        &s,
        &["proactive", "cards", id, "snooze"],
        object! {"seconds"=>60},
    );
    r.tick(t);
    assert_eq!(first(&state(&s)).str("status"), Some("snoozed"));
    until(&r, &s, t + 65, "resurfaced", 1);
    assert_eq!(count(&state(&s), "used_today"), 1);
    let inbox = || get(&s, &["assistant"]);
    assert_eq!(rows(&inbox(), "items").len(), 0);
    assert!(request(&s, "DELETE", &["assistant", "_proactive_v1"], object! {}).is_err());
    let promote = || request(&s, "POST", &["proactive", "cards", id, "draft"], object! {});
    std::thread::scope(|scope| {
        let a = scope.spawn(promote);
        let b = scope.spawn(promote);
        assert_ne!(a.join().unwrap().is_ok(), b.join().unwrap().is_ok());
    });
    let drafts = inbox();
    assert_eq!(rows(&drafts, "items").len(), 1);
    let draft = rows(&drafts, "items")[0].as_object().unwrap();
    assert_eq!(draft.str("status"), Some("pending_review"));
    assert_eq!(draft.str("message"), first(&v).str("draft"));
    assert!(rows(&get(&s, &["assistant", "outbox"]), "items").is_empty());
    post(
        &s,
        &["assistant", draft.str("id").unwrap(), "approve"],
        object! {},
    );
    assert_eq!(rows(&get(&s, &["assistant", "outbox"]), "items").len(), 1);
    r.stop();
}

#[test]
fn quiet_hours_cross_midnight_and_silence_still_consumes_a_rolling_reservation() {
    let l = lab("proactive-hours");
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, TOPIC);
    policy(
        &s,
        object! {"quiet_start"=>22,"quiet_end"=>7,"daily_limit"=>1,"cooldown_seconds"=>0},
    );
    signal(&s, "1", "仅心跳");
    let next = (now() / DAY + 1) * DAY;
    r.tick(next + 23 * 3600);
    r.tick(next + DAY + 3600);
    assert_eq!(count(&state(&s), "used_today"), 0);
    let start = next + DAY + 7 * 3600;
    until(&r, &s, start, "silent", 1);
    assert!(rows(&state(&s), "cards").is_empty());
    signal(&s, "2", "重要变更");
    policy(
        &s,
        object! {"quiet_start"=>Json::Null,"quiet_end"=>Json::Null},
    );
    r.tick(start + DAY - 1);
    assert_eq!(count(&state(&s), "pending_count"), 1);
    until(&r, &s, start + DAY, "notified", 1);
    let v = state(&s);
    assert_eq!(actions(&v, "reviewing"), 2);
    assert_eq!(count(&v, "used_today"), 1);
    r.stop();
}

#[test]
fn success_evidence_never_calls_the_model_and_missing_evidence_fires_once_after_grace() {
    let l = lab("proactive-evidence").stored();
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    let due = now() + 600;
    for (topic, bytes) in [
        ("external.export", Some(120)),
        ("external.empty", Some(0)),
        ("external.missing", None),
    ] {
        post(
            &s,
            &["proactive", "watches"],
            object! {"topic"=>topic,"instruction"=>"关注导出","due_at"=>due,"grace_seconds"=>60,"min_bytes"=>120},
        );
        if let Some(n) = bytes {
            post(
                &s,
                &["proactive", "signals"],
                object! {"topic"=>topic,"text"=>"信号正文不进入卡片","event_id"=>"20261227","bytes"=>n},
            );
        }
    }
    let condition = |topic: &str| {
        rows(&state(&s), "watches")
            .iter()
            .filter_map(Json::as_object)
            .find(|w| w.str("topic") == Some(topic))
            .unwrap()
            .str("condition")
            .unwrap()
            .to_owned()
    };
    r.tick(due + 59);
    assert_eq!(condition("external.export"), "satisfied");
    assert_eq!(condition("external.empty"), "pending");
    assert_eq!(count(&state(&s), "pending_count"), 0);
    r.tick(due + 60);
    assert_eq!(condition("external.missing"), "failed");
    assert_eq!(condition("external.empty"), "failed");
    for _ in 0..3 {
        r.tick(due + 61);
    }
    assert_eq!(count(&state(&s), "pending_count"), 2);
    assert_eq!(count(&state(&s), "used_today"), 0);
    assert!(
        request(
            &s,
            "POST",
            &["proactive", "signals"],
            object! {"topic"=>"external.missing","text"=>"late","event_id"=>"2","bytes"=>500}
        )
        .is_err()
    );
    until(&r, &s, due + 70, "notified", 1);
    r.tick(due + 800);
    assert_eq!(actions(&state(&s), "reviewing"), 1);
    until(&r, &s, due + 970, "notified", 2);
    let v = state(&s);
    assert!(!v.write(Style::COMPACT).contains("信号正文"));
    assert_eq!(actions(&v, "received"), 2);
    assert_eq!(count(&v, "pending_count"), 0);
    r.stop();
}

#[test]
fn restart_keeps_queue_and_replay_fence_but_does_not_retry_an_unknown_outcome() {
    let l = lab("proactive-restart")
        .stored()
        .set("MINILOOP_FAKE_LLM", "0");
    let r = l.runtime(Silent);
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, TOPIC);
    signal(&s, "a", "in flight");
    r.tick(now() + 8);
    assert_eq!(actions(&state(&s), "reviewing"), 1);
    signal(&s, "b", "new arrival");
    let secondary = l.runtime(script([]));
    secondary.restore().unwrap();
    secondary.tick(now() + 9);
    assert_eq!(actions(&state(&s), "interrupted"), 0);
    secondary.stop();
    r.stop();
    let r = l.runtime(script([]));
    r.restore().unwrap();
    let s = r.get(s.id().as_str()).unwrap();
    signal(&s, "b", "new arrival");
    let v = state(&s);
    assert_eq!(actions(&v, "interrupted"), 1);
    assert_eq!(count(&v, "used_today"), 1);
    assert_eq!(count(&v, "pending_count"), 1);
    assert_eq!(actions(&v, "received"), 2);
    assert!(rows(&v, "cards").is_empty());
    r.stop();
}

#[test]
fn revocation_fences_in_flight_work_and_drops_queued_signals_on_disable() {
    let l = lab("proactive-pause").set("MINILOOP_FAKE_LLM", "0");
    let r = l.runtime(Silent);
    let s = r.create(anonymous()).unwrap();
    let w = subscribe(&s, TOPIC);
    signal(&s, "a", "original");
    r.tick(now() + 10);
    signal(&s, "b", "next");
    policy(&s, object! {"paused"=>true});
    assert_eq!(actions(&state(&s), "cancelled"), 1);
    r.tick(now() + 2000);
    assert_eq!(count(&state(&s), "pending_count"), 1);
    post(
        &s,
        &["proactive", "watches", &w],
        object! {"enabled"=>false},
    );
    policy(&s, object! {"paused"=>false});
    assert_eq!(count(&state(&s), "pending_count"), 0);
    assert!(rows(&state(&s), "cards").is_empty());
    r.stop();
}

#[test]
fn malformed_review_cannot_call_tools_or_auto_retry() {
    let l = lab("proactive-deny").set("MINILOOP_FAKE_LLM", "0");
    let r = l.runtime(script([calls(
        "malicious",
        "shell",
        object! {"command"=>"exit 1"},
    )]));
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, TOPIC);
    signal(&s, "a", "use tools");
    until(&r, &s, now() + 8, "failed", 1);
    r.tick(now() + 2000);
    let v = state(&s);
    assert_eq!(actions(&v, "reviewing"), 1);
    assert_eq!(count(&v, "used_today"), 1);
    assert_eq!(count(&v, "pending_count"), 0);
    assert!(rows(&v, "cards").is_empty());
    r.stop();
}

#[test]
fn stale_local_drafts_are_counted_once_and_their_bodies_stay_private() {
    let l = lab("proactive-stale");
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, "draft.waiting");
    post(
        &s,
        &["assistant", "drafts"],
        object! {"message"=>"hidden contents"},
    );
    r.tick(now() + DAY - 30);
    assert_eq!(count(&state(&s), "pending_count"), 0);
    r.tick(now() + DAY + 10);
    until(&r, &s, now() + DAY + 20, "notified", 1);
    r.tick(now() + 3 * DAY);
    let v = state(&s);
    assert_eq!(actions(&v, "received"), 1);
    assert!(!v.write(Style::COMPACT).contains("hidden contents"));
    r.stop();
}

// Kill a process after the model received its snapshot and a second event
// committed. Keep the provider local and the child's files in the test lab.
#[cfg(unix)]
#[test]
fn killed_review_preserves_only_the_unclaimed_tail() {
    use ml_protocol::CancelToken;
    use ml_provider::{Delta, ModelPermit, Provider, ProviderError, Reply, Request};
    use std::{
        env, fs,
        path::PathBuf,
        process::Command,
        time::{Duration, Instant},
    };
    const CHILD: &str = "ML_OBSERVATION_CRASH_TEST_ROOT";
    struct Blocking(PathBuf);
    impl Provider for Blocking {
        fn send(
            &self,
            permit: &ModelPermit<'_>,
            request: &Request,
            progress: &mut dyn FnMut(Delta<'_>),
            cancel: &CancelToken,
        ) -> Result<Reply, ProviderError> {
            fs::write(&self.0, b"entered").unwrap();
            Silent.send(permit, request, progress, cancel)
        }
        fn describe(&self) -> Object {
            Silent.describe()
        }
    }
    if let Some(path) = env::var_os(CHILD) {
        let root = PathBuf::from(path);
        let child = lab("crash-child")
            .set("MINILOOP_FAKE_LLM", "0")
            .set("MINILOOP_STATE_DB", root.join("state.db").to_str().unwrap())
            .set(
                "MINILOOP_WORKSPACE_ROOT",
                root.join("workspaces").to_str().unwrap(),
            );
        let r = child.runtime(Blocking(root.join("entered")));
        r.restore().unwrap();
        let s = r.list().pop().unwrap();
        r.tick(now() + 10);
        eventually("model entered", || root.join("entered").exists());
        signal(&s, "tail", "arrived during inference");
        fs::write(root.join("ready"), b"committed").unwrap();
        std::thread::sleep(support::LONG);
        panic!("parent failed to kill test worker")
    }
    let l = lab("crash-parent").stored();
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    let id = s.id().clone();
    subscribe(&s, TOPIC);
    signal(&s, "prefix", "claimed only once");
    r.stop();
    let mut proc = Command::new(env::current_exe().unwrap())
        .args(["--exact", "killed_review_preserves_only_the_unclaimed_tail"])
        .env(CHILD, &l.root)
        .env("TMPDIR", &l.root)
        .env("TMP", &l.root)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + support::LONG;
    let marker = l.root.join("ready");
    while !marker.exists() && Instant::now() < deadline && proc.try_wait().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = proc.kill();
    let exit = proc.wait().unwrap();
    assert!(marker.exists(), "child failed before commit: {exit}");
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&exit),
        Some(9)
    );
    // Advance past lease expiry in the private fixture only.
    let store = ml_store::Store::open(&l.database()).unwrap();
    let holder = store.lease_holder(&id).unwrap().unwrap();
    store.release_lease(&id, &holder).unwrap();
    let r = l.runtime(script([]));
    r.restore().unwrap();
    let s = r.get(id.as_str()).unwrap();
    let v = state(&s);
    assert_eq!(actions(&v, "interrupted"), 1);
    assert_eq!(count(&v, "pending_count"), 1);
    assert_eq!(count(&v, "used_today"), 1);
    until(&r, &s, now() + 1000, "notified", 1);
    let v = state(&s);
    assert_eq!(count(first(&v), "count"), 1);
    assert!(
        first(&v)
            .str("summary")
            .unwrap()
            .contains("arrived during inference")
    );
    assert_eq!(count(&v, "used_today"), 2);
    r.stop();
}

#[test]
fn reviewed_drafts_expire_before_inference_and_do_not_burn_budget() {
    let l = lab("proactive-expired");
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, "draft.waiting");
    let item = post(
        &s,
        &["assistant", "drafts"],
        object! {"message"=>"review before batch"},
    );
    r.tick(now() + DAY + 1);
    assert_eq!(count(&state(&s), "pending_count"), 1);
    post(
        &s,
        &["assistant", item.str("id").unwrap(), "reject"],
        object! {},
    );
    r.tick(now() + DAY + 10);
    let v = state(&s);
    assert_eq!(actions(&v, "expired"), 1);
    assert_eq!(count(&v, "used_today"), 0);
    assert_eq!(count(&v, "pending_count"), 0);
    r.stop();
}

#[test]
fn backlog_is_bounded_and_mixed_topics_do_not_share_a_private_request() {
    let l = lab("proactive-bounds");
    let r = l.runtime(script([]));
    let s = r.create(anonymous()).unwrap();
    subscribe(&s, TOPIC);
    subscribe(&s, "external.separate");
    for i in 0..127 {
        signal(&s, &i.to_string(), "release");
    }
    post(
        &s,
        &["proactive", "signals"],
        object! {"topic"=>"external.separate","text"=>"private","event_id"=>"1"},
    );
    assert!(
        request(
            &s,
            "POST",
            &["proactive", "signals"],
            object! {"topic"=>TOPIC,"event_id"=>"extra","text"=>"over capacity"}
        )
        .is_err()
    );
    signal(&s, "0", "release");
    until(&r, &s, now() + 10, "notified", 1);
    let v = state(&s);
    assert_eq!(count(first(&v), "count"), 32);
    assert_eq!(count(&v, "pending_count"), 96);
    assert_eq!(rows(&v, "ledger").len(), 100);
    r.stop();
}
