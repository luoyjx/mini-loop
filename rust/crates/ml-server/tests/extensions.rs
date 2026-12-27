//! HTTP boundaries for configured services.
mod site;
use ml_protocol::Json;
use site::{
    Site, alice_and_bob, ask, get, post,
    support::{Lab, script},
};
#[test]
fn private_drafts_with_a_static_public_frontend() {
    let lab = Lab::new("assistant-site")
        .set("MINILOOP_ASSISTANT", "on")
        .stored();
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let id = site.session("token-a", "{}");
    let page = site.ask(get("/assistant"));
    assert_eq!(page.status, 200);
    assert!(page.header("content-security-policy").is_some());
    assert!(page.text().contains("<html"));
    let path = format!("/sessions/{id}/assistant");
    let draft = format!("{path}/drafts");
    assert_eq!(site.ask(get(&path)).status, 401);
    assert_eq!(site.ask(get(&path).token("token-b")).status, 404);
    assert_eq!(site.ask(post(&draft, "{}").token("token-b")).status, 404);
    assert_eq!(
        site.ask(
            ask("POST", &draft)
                .body("text/plain", "{}")
                .token("token-a")
        )
        .status,
        422
    );
    let record = site.ask(post(&draft, r#"{"message":"review my draft"}"#).token("token-a"));
    assert_eq!(record.status, 200, "{}", record.text());
    let row = record.json();
    let id = row.get("id").and_then(Json::as_str).unwrap();
    let approve = format!("{path}/{id}/approve");
    assert_eq!(site.ask(post(&approve, "{}").token("token-b")).status, 404);
    assert_eq!(site.ask(ask("POST", &approve).token("token-a")).status, 422);
    assert_eq!(site.ask(post(&approve, "{}").token("token-a")).status, 200);
    assert_eq!(site.ask(post(&approve, "{}").token("token-a")).status, 400);
    let outbox = site.ask(get(&format!("{path}/outbox")).token("token-a"));
    assert_eq!(outbox.status, 200);
    assert!(outbox.text().contains("review my draft"));
}

#[test]
fn assistant_requires_explicit_opt_in_even_with_the_full_toolset() {
    let lab = Lab::new("no-assistant").set("MINILOOP_FEATURES", "all");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let id = site.session("token-a", "{}");
    assert_eq!(site.ask(get("/assistant")).status, 404);
    assert_eq!(
        site.ask(get(&format!("/sessions/{id}/assistant")).token("token-a"))
            .status,
        404
    );
}

#[test]
fn benchmark_is_authenticated_and_has_no_user_session_side_effects() {
    let lab = Lab::new("benchmark");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let before = site.ask(get("/sessions").token("token-a")).json();
    assert_eq!(site.ask(post("/benchmark", "{}")).status, 401);
    let data = site.ask(post("/benchmark", "{}").token("token-a"));
    assert_eq!(data.status, 200, "{}", data.text());
    assert_eq!(site.ask(get("/sessions").token("token-a")).json(), before);
}
