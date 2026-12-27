//! Owner-scoped coordination routes, over real sockets and per-test SQLite files.
mod site;

use ml_contracts::{Expect, fixture};
use ml_protocol::{Json, Style, object};
use site::support::{Lab, script};
use site::{Names, Site, alice_and_bob, ask, get, post};

fn lab(name: &str) -> Lab {
    Lab::new(name).stored().set("MINILOOP_FEATURES", "1")
}

#[test]
fn cron_surfaces_include_operator_arm_and_private_job_ids() {
    let lab = lab("http-cron");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let mut names = Names::default();
    names.call(&site.session("token-a", "{}"), "session-fixture");
    names.call(&site.session("token-b", "{}"), "other-session");
    let fixture = fixture("cron-surfaces");
    let cases = fixture.list("http");
    assert_eq!(cases.len(), 29);
    let mut job = 0;
    for case in cases {
        let name = case.text("name");
        let method = case.text("method");
        let target = names.resolve(case.text("path"));
        let request = if case.at("input") == &Json::Null {
            ask(method, &target)
        } else {
            ask(method, &target).body("application/json", case.at("input").write(Style::COMPACT))
        };
        let reply = site.ask(request.token(case.text("token")));
        assert_eq!(
            usize::from(reply.status),
            case.number("status"),
            "{name}: {}",
            reply.text()
        );
        let body = reply.json();
        if reply.status == 200 && method == "POST" && target.ends_with("/cron") {
            job += 1;
            let id = body
                .text("result")
                .strip_prefix("Scheduled cron ")
                .unwrap()
                .split_once(':')
                .unwrap()
                .0;
            names.call(id, &format!("<job{job}>"));
        }
        assert_eq!(&names.in_json(&body), case.at("body"), "{name}");
    }
    assert_eq!(job, 3);
}

#[test]
fn empty_arm_needs_authenticated_owner_and_origin_checks_still_apply() {
    let lab = lab("http-cron-origin");
    for authenticated in [false, true] {
        let runtime = lab.runtime(script([]));
        let site = if authenticated {
            Site::new(runtime, alice_and_bob())
        } else {
            Site::open(runtime)
        };
        let token = if authenticated { "token-a" } else { "" };
        let session = site.session(token, "{}");
        let jobs = format!("/sessions/{session}/cron");
        let reply = site.ask(post(&jobs, r#"{"cron":"0 0 31 2 *","prompt":"later"}"#).token(token));
        assert_eq!(reply.status, 200, "{}", reply.text());
        let list = site.ask(get(&jobs).token(token)).json();
        let id = list.list("jobs")[0].text("id");
        let arm = format!("{jobs}/{id}/arm");
        let cross = ask("POST", &arm)
            .token(token)
            .header("Origin", "https://other.invalid");
        assert_eq!(site.ask(cross).status, 403);
        let empty = site.ask(ask("POST", &arm).token(token));
        assert_eq!(empty.status, if authenticated { 200 } else { 422 });
        assert_eq!(site.ask(post(&arm, "{}").token(token)).status, 200);
    }
}

#[test]
fn task_summaries_hide_descriptions_and_foreign_boards() {
    let lab = lab("http-tasks");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let id = site.session("token-a", "{}");
    let mut names = Names::default();
    names.call(&id, "session-fixture");
    let contract = fixture("tasks");
    let cases = contract.at("http");
    assert_eq!(cases.list("cases").len(), 5);
    for case in cases.list("cases") {
        let name = case.text("name");
        if name == "owned" {
            site.runtime
                .get(&id)
                .unwrap()
                .update_feature("tasks", |board| {
                    for row in cases.list("seed") {
                        let mut task = row.as_object().unwrap().clone();
                        task.insert("description", "private task details");
                        board.insert(row.text("id"), task);
                    }
                    Ok(())
                })
                .unwrap();
        }
        let target = names.resolve(&format!("/sessions/{}/tasks", case.text("session")));
        let reply = site.ask(get(&target).token(case.text("token")));
        assert_eq!(usize::from(reply.status), case.number("status"), "{name}");
        assert_eq!(&names.in_json(&reply.json()), case.at("body"), "{name}");
    }
}

#[test]
fn team_pane_only_peeks_at_the_last_fifty_messages() {
    let lab = lab("http-team");
    let site = Site::new(lab.runtime(script([])), alice_and_bob());
    let mut names = Names::default();
    let alice = site.session("token-a", "{}");
    names.call(&alice, "<alice>");
    names.call(&site.session("token-b", "{}"), "<bob>");
    let fixture = fixture("team-http");
    let cases = fixture.list("cases");
    let mut checked = 0;
    for case in cases {
        let recipe = case.map("recipe");
        let name = recipe.text("name");
        // Invalid encodings of external JSONL mailboxes don't apply to the SQLite
        // namespace. The separate disabled-team test covers the teamless pane.
        if matches!(
            name,
            "nonfinite" | "surrogate" | "bad-encoding" | "teamless"
        ) {
            continue;
        }
        if name == "peek-50" {
            let count = recipe.number("rows");
            let rows = (0..count)
                .map(|i| {
                    object! {"content"=>format!("m{i:03}"),"metadata"=>ml_protocol::Object::new(),
                    "extra"=>Json::Array(vec![1.into(),true.into()])}
                })
                .collect::<Json>();
            site.runtime
                .get(&alice)
                .unwrap()
                .update_feature("team", |team| {
                    team.insert("inbox:lead", rows);
                    Ok(())
                })
                .unwrap();
        }
        let token = recipe.str("token").unwrap_or("token-a");
        let target = match recipe.str("target") {
            Some("bob") => names.resolve("<bob>"),
            Some(other) => other.into(),
            None => alice.clone(),
        };
        let method = if name == "wrong-method" {
            "POST"
        } else {
            "GET"
        };
        let reply = site.ask(ask(method, &format!("/sessions/{target}/team")).token(token));
        assert_eq!(usize::from(reply.status), case.number("status"), "{name}");
        assert_eq!(&names.in_json(&reply.json()), case.at("response"), "{name}");
        checked += 1;
    }
    assert_eq!(checked, 8);
}
