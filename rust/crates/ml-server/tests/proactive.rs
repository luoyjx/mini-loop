//! Owner-scoped observation over loopback HTTP and SQLite. Only the clock
//! tick is supplied directly, as the command-line scheduler would supply it.
mod site;

use ml_contracts::Expect;
use ml_protocol::{Json, clock};
use site::support::{Lab, eventually, script};
use site::{Ask, Site, alice_and_bob, ask, get, post};

const WATCH: &str = r#"{"topic":"external.demo","instruction":"客户变更交付时间时提醒我"}"#;
const EVENT: &str = r#"{"topic":"external.demo","event_id":"mail:12","text":"客户请确认周四交付"}"#;

fn enabled(name: &str) -> Lab {
    Lab::new(name)
        .stored()
        .set("MINILOOP_ASSISTANT", "on")
        .set("MINILOOP_FAKE_LLM", "1")
}

fn ok(site: &Site, request: Ask) -> Json {
    let response = site.ask(request.token("token-a"));
    assert_eq!(response.status, 200, "{}", response.text());
    response.json()
}

fn private(site: &Site, request: Ask) {
    assert_eq!(site.ask(request.clone()).status, 401);
    assert_eq!(site.ask(request.token("token-b")).status, 404);
}

fn invalid(site: &Site, request: Ask) {
    let response = site.ask(request.token("token-a"));
    assert_eq!(response.status, 400, "{}", response.text());
}

#[test]
fn observation_requires_explicit_assistant_opt_in() {
    for lab in [
        Lab::new("observe-off"),
        Lab::new("observe-all").set("MINILOOP_FEATURES", "all"),
    ] {
        let site = Site::new(lab.runtime(script([])), alice_and_bob());
        let id = site.session("token-a", "{}");
        let path = format!("/sessions/{id}/proactive");
        for request in [
            get(&path),
            post(&format!("{path}/watches"), WATCH),
            post(&format!("{path}/signals"), EVENT),
            post(&format!("{path}/policy"), "{}"),
        ] {
            assert_eq!(site.ask(request.token("token-a")).status, 404);
        }
    }
}

#[test]
fn only_the_owner_can_subscribe_and_ingest_external_signals_once() {
    let lab = enabled("observe-auth");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let id = site.session("token-a", "{}");
    let path = format!("/sessions/{id}/proactive");
    let watches = format!("{path}/watches");
    let signals = format!("{path}/signals");
    private(&site, get(&path));
    private(&site, post(&watches, WATCH));
    assert_eq!(
        site.ask(get(&format!("{path}?access_token=token-a")))
            .status,
        401
    );
    invalid(&site, post(&signals, EVENT));
    let watch = ok(&site, post(&watches, WATCH));
    let edit = format!("{watches}/{}", watch.text("id"));
    invalid(&site, post(&watches, WATCH));
    private(&site, post(&signals, EVENT));
    private(&site, ask("DELETE", &edit));
    private(&site, post(&edit, r#"{"enabled":false}"#));
    let cross = post(&signals, EVENT)
        .token("token-a")
        .header("Origin", "https://other.invalid");
    assert_eq!(site.ask(cross).status, 403);
    let plain = ask("POST", &signals)
        .body("text/plain", EVENT)
        .token("token-a");
    assert_eq!(site.ask(plain).status, 422);

    // A real internal subscription must still reject external impersonation.
    ok(
        &site,
        post(
            &watches,
            r#"{"topic":"task.ready","instruction":"Review tasks"}"#,
        ),
    );
    invalid(
        &site,
        post(&signals, &EVENT.replace("external.demo", "task.ready")),
    );
    invalid(&site, post(&signals, &EVENT.replace("{", r#"{"at":1,"#)));
    assert!(!ok(&site, post(&signals, EVENT)).flag("duplicate"));
    assert!(ok(&site, post(&signals, EVENT)).flag("duplicate"));
    invalid(&site, post(&signals, &EVENT.replace("周四", "周五")));
    let state = ok(&site, get(&path));
    assert_eq!(state.number("pending_count"), 1);
    assert_eq!(
        state
            .list("ledger")
            .iter()
            .filter(|r| r.text("action") == "received")
            .count(),
        1
    );
    assert!(
        !site
            .ask(get(&path).token("token-a"))
            .text()
            .contains("周四")
    );
    let other = site.session("token-b", "{}");
    let other_path = format!("/sessions/{other}/proactive");
    let empty = site.ask(get(&other_path).token("token-b")).json();
    assert!(empty.list("watches").is_empty());
    assert_eq!(empty.number("pending_count"), 0);
    assert!(!ok(&site, post(&edit, r#"{"enabled":false}"#)).flag("enabled"));
    assert_eq!(ok(&site, get(&path)).number("pending_count"), 0);
    invalid(&site, post(&signals, EVENT));
    ok(&site, ask("DELETE", &edit));
    assert_eq!(ok(&site, get(&path)).list("watches").len(), 1);
}

#[test]
fn policy_gates_review_and_only_an_explicit_owner_decision_publishes_locally() {
    let lab = enabled("observe-draft");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let id = site.session("token-a", "{}");
    let path = format!("/sessions/{id}/proactive");
    let policy = format!("{path}/policy");
    let signals = format!("{path}/signals");
    let assistant = format!("/sessions/{id}/assistant");
    let outbox = format!("{assistant}/outbox");
    ok(&site, post(&format!("{path}/watches"), WATCH));
    private(&site, post(&policy, r#"{"paused":true}"#));
    ok(
        &site,
        post(
            &policy,
            r#"{"paused":true,"daily_limit":1,"cooldown_seconds":0}"#,
        ),
    );
    for body in [
        r#"{"paused":false,"daily_limit":0}"#,
        r#"{"quiet_start":2,"quiet_end":2}"#,
        r#"{"quiet_start":24}"#,
        r#"{"cooldown_seconds":-1}"#,
        r#"{"auto_approve":true}"#,
    ] {
        invalid(&site, post(&policy, body));
    }
    ok(&site, post(&signals, EVENT));
    ok(&site, post(&signals, &EVENT.replace("mail:12", "mail:13")));
    let tick = clock::now() as u64 + 60;
    site.runtime.tick(tick);
    let paused = ok(&site, get(&path));
    assert!(paused.at("policy").flag("paused"));
    assert_eq!(paused.number("pending_count"), 2);
    let hour = tick / 3600 % 24;
    let quiet = format!(
        r#"{{"paused":false,"quiet_start":{hour},"quiet_end":{}}}"#,
        (hour + 1) % 24
    );
    ok(&site, post(&policy, &quiet));
    site.runtime.tick(tick);
    assert_eq!(ok(&site, get(&path)).number("used_today"), 0);
    ok(
        &site,
        post(&policy, r#"{"quiet_start":null,"quiet_end":null}"#),
    );
    site.runtime.tick(tick);
    eventually("one notification", || {
        !ok(&site, get(&path)).list("cards").is_empty()
    });
    let state = ok(&site, get(&path));
    assert_eq!(state.number("used_today"), 1);
    assert_eq!(state.number("pending_count"), 0);
    assert_eq!(state.list("cards").len(), 1);
    let card = &state.list("cards")[0];
    assert_eq!(card.number("count"), 2);
    assert_eq!(card.text("status"), "open");
    assert!(card.text("summary").contains("周四"));
    assert!(!card.text("reason").is_empty());
    assert!(ok(&site, get(&assistant)).list("items").is_empty());
    let action = format!("{path}/cards/{}", card.text("id"));
    let draft = format!("{action}/draft");
    private(&site, post(&draft, "{}"));
    invalid(&site, post(&draft, r#"{"message":"substituted text"}"#));
    let created = ok(&site, post(&draft, "{}"));
    assert_eq!(created.text("status"), "drafted");
    invalid(&site, post(&draft, "{}"));
    let inbox = ok(&site, get(&assistant));
    assert_eq!(inbox.list("items").len(), 1);
    let row = &inbox.list("items")[0];
    assert_eq!(row.text("id"), created.text("draft_id"));
    assert_eq!(row.text("status"), "pending_review");
    assert_eq!(row.text("message"), card.text("draft"));
    let approve = format!("{assistant}/{}/approve", row.text("id"));
    private(&site, post(&approve, "{}"));
    assert!(ok(&site, get(&outbox)).list("items").is_empty());
    ok(&site, post(&approve, "{}"));
    let approved = ok(&site, get(&outbox));
    assert_eq!(approved.text("delivery"), "local");
    assert_eq!(
        approved.list("items")[0].text("message"),
        card.text("draft")
    );
    ok(&site, post(&signals, &EVENT.replace("mail:12", "mail:14")));
    site.runtime.tick(tick + 120);
    let limited = ok(&site, get(&path));
    assert_eq!(limited.number("pending_count"), 1);
    assert_eq!(limited.number("used_today"), 1);
}

#[test]
fn only_missing_evidence_after_the_grace_period_opens_a_card() {
    let lab = enabled("observe-deadline");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let id = site.session("token-a", "{}");
    let path = format!("/sessions/{id}/proactive");
    let watches = format!("{path}/watches");
    let signals = format!("{path}/signals");
    let due = clock::now() as u64 + 300;
    for (topic, bytes) in [("external.complete", 128), ("external.short", 127)] {
        let body = format!(
            r#"{{"topic":"{topic}","instruction":"检查备份大小","due_at":{due},"grace_seconds":60,"min_bytes":128}}"#
        );
        ok(&site, post(&watches, &body));
        let evidence = format!(
            r#"{{"topic":"{topic}","event_id":"backup","text":"备份完成","bytes":{bytes}}}"#
        );
        assert!(!ok(&site, post(&signals, &evidence)).flag("duplicate"));
        assert!(ok(&site, post(&signals, &evidence)).flag("duplicate"));
    }
    site.runtime.tick(due + 59);
    let before = ok(&site, get(&path));
    assert_eq!(before.number("pending_count"), 0);
    for watch in before.list("watches") {
        let expected = if watch.text("topic") == "external.complete" {
            "satisfied"
        } else {
            "pending"
        };
        assert_eq!(watch.text("condition"), expected);
    }
    site.runtime.tick(due + 60);
    site.runtime.tick(due + 61);
    assert_eq!(ok(&site, get(&path)).number("pending_count"), 1);
    site.runtime.tick(due + 75);
    eventually("missing evidence", || {
        !ok(&site, get(&path)).list("cards").is_empty()
    });
    let after = ok(&site, get(&path));
    assert_eq!(after.list("cards").len(), 1);
    let card = &after.list("cards")[0];
    assert_eq!(card.text("topic"), "external.short");
    assert_eq!(card.number("count"), 1);
    let action = format!("{path}/cards/{}", card.text("id"));
    let dismiss = format!("{action}/dismiss");
    private(&site, post(&dismiss, "{}"));
    assert_eq!(ok(&site, post(&dismiss, "{}")).text("status"), "dismissed");
    invalid(&site, post(&format!("{action}/draft"), "{}"));
}
