//! Plays the requests that were sent to the Python server, and compares the answers.

mod site;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use ml_contracts::{Expect, fixture};
use ml_exec::sandbox::Unavailable;
use ml_policy::{Gate, stuck};
use ml_protocol::{Json, Object, Secrets, Slots, Style, object, sha256};
use ml_provider::Caller;
use ml_provider::scripted::Scripted;
use ml_runtime::{Parts, Runtime, builtins};
use ml_server::auth::Auth;
use ml_store::Store;

use site::support::{LONG, Lab, calls, conversation, eventually, says, script};
use site::{Ask, Event, Names, Reply, Site, alice_and_bob, ask, get, post};

/// A model that always gives the answer of the recorded runs.
fn done() -> Scripted {
    Scripted::answering(|_| Ok(says("done")))
}

#[test]
fn resuming_a_stream_over_http_announces_gaps_and_releases_the_subscription() {
    use site::support::{Fake, received};
    let contract = fixture("event-catchup");
    let case = |name: &str| {
        contract
            .list("cases")
            .iter()
            .find(|row| row.text("name") == name)
            .unwrap()
    };
    let count = case("null").number("count");
    let (paused, waiting) = mpsc::channel();
    let (resume, proceed) = mpsc::channel::<usize>();
    let proceed = Mutex::new(proceed);
    let lab = Lab::new("resume").tool(Fake::bash(move |_, context| {
        paused.send(()).unwrap();
        let before = proceed.lock().unwrap().recv_timeout(LONG).unwrap();
        // Count the events of the turn itself too, so the last seq is exactly
        // the one in the fixture. Keep the model paused while clients reconnect.
        for _ in before..count {
            context.emit(ml_protocol::Event::new(
                "status",
                object! {"status" => "idle"},
            ));
        }
        paused.send(()).unwrap();
        proceed.lock().unwrap().recv_timeout(LONG).unwrap();
        Ok(ml_runtime::Outcome::Done("finished".to_owned()))
    }));
    let site = Site::open(lab.runtime(script([
        calls("sample", "bash", object! {"command" => "pwd"}),
        says("done"),
    ])));
    let id = site.session("", "{}");
    let session = site.runtime.get(&id).unwrap();
    let initial = session.watch(false);
    let turn = session
        .submit("go", ml_protocol::RunContext::untrusted())
        .unwrap();
    waiting.recv_timeout(LONG).unwrap();
    let before = received(&initial).last().unwrap().seq.0;
    drop(initial);
    resume.send(before as usize).unwrap();
    waiting.recv_timeout(LONG).unwrap();

    let target = format!("/sessions/{id}/events?envelope=true");
    for name in ["null", "header-7", "header-8"] {
        let case = case(name);
        let mut stream = site.stream(get(&target).header("Last-Event-ID", case.text("header")));
        assert_eq!(stream.head.status, 200, "{name}");
        let envelope = &case.list("envelope_names")[0];
        for expected in case.list("resets") {
            let reset = stream.event();
            assert_eq!(reset.id, None);
            assert_eq!(Some(reset.event.as_str()), envelope.as_str());
            assert_eq!(reset.kind(), expected.text("type"), "{name}");
            assert_eq!(reset.data.at("reason"), expected.at("reason"), "{name}");
        }
        for expected in case.list("ids") {
            let frame = stream.event();
            assert_eq!(Some(frame.event.as_str()), envelope.as_str());
            assert_eq!(frame.id, expected.as_u64(), "{name}");
        }
        stream.leave();
        eventually("the disconnected client unsubscribes", || {
            session.info().number("subscribers") == case.number("subscribers_after")
        });
    }
    resume.send(0).unwrap();
    assert_eq!(turn.wait_for(LONG), Some(Ok("done".to_owned())));
}

/// The recorded posture of a server that keeps secrets. This one always does.
fn with_secrets(recorded: &Json) -> Json {
    match recorded {
        Json::Str(name) if name == "NullSecretRegistry" => "SecretRegistry".into(),
        Json::Object(fields) => {
            let fields = fields.iter().map(|(key, value)| (key, with_secrets(value)));
            Json::Object(fields.collect())
        }
        other => other.clone(),
    }
}

/// These events as a server sends them that asks its model for whole answers: without those
/// that show progress, and numbered without them.
fn without_progress(events: &[Event]) -> Vec<Json> {
    let numbers: Vec<u64> = events.iter().filter_map(|event| event.id).collect();
    assert_eq!(numbers.len(), events.len());
    assert!(numbers.is_sorted_by(|a, b| a + 1 == *b), "{numbers:?}");
    let lasting = events.iter().filter(|event| !event.is_progress());
    let numbered = lasting.zip(1_u64..).map(|(event, number)| {
        assert_eq!(event.data.get("seq").and_then(Json::as_u64), event.id);
        let mut data = event.data.as_object().unwrap().clone();
        data.insert("seq", number);
        object! {
            "id" => number.to_string(), "event" => event.event.as_str(), "seq" => number,
            "type" => data.str("type"), "session" => data.str("session"),
        }
    });
    numbered.map(Json::from).collect()
}

fn recorded_request(case: &Json) -> Ask {
    let mut request = ask(case.text("method"), case.text("path"));
    if let Some(body) = case.at("body").as_object() {
        request = request.body("application/json", body.write(Style::PYTHON));
    }
    let headers = case.get("headers").and_then(Json::as_object);
    headers
        .into_iter()
        .flat_map(Object::iter)
        .fold(request, |request, (name, value)| {
            request.header(name, value.as_str().unwrap())
        })
}

/// Checks that an answer is protected like the page itself.
fn is_protected(reply: &Reply) -> bool {
    ml_server::page::SECURITY_HEADERS
        .iter()
        .all(|(name, value)| reply.header(name) == Some(value))
}

#[test]
fn a_client_gets_the_recorded_answers() {
    let contract = fixture("http");
    let mut count = 0;
    for (mode, auth) in [
        ("authenticated", alice_and_bob()),
        ("anonymous", Auth::default()),
    ] {
        let lab = Lab::new("http").set("MINILOOP_FAKE_LLM", "1");
        let site = Site::new(lab.runtime(done()), auth);
        let mut names = Names::default();
        for case in contract.at(mode).list("cases") {
            let name = format!("{mode}/{}", case.text("name"));
            let mut request = recorded_request(case);
            // Before the names of the sessions: the token of one caller is one of them.
            request.target = names.resolve(&request.target);
            let reply = site.ask(request);
            if name.contains("/create") {
                let id = reply.json().text("id").to_owned();
                let called = case.at("response").text("id");
                let workspace = lab.root.join("workspaces").join(&id);
                names.call(
                    &workspace.display().to_string(),
                    &format!("workspace/{called}"),
                );
                names.call(&id, called);
            }
            assert_eq!(reply.status as usize, case.number("status"), "{name}");
            assert_eq!(
                reply.header("www-authenticate"),
                case.at("challenge").as_str(),
                "{name}"
            );
            assert_eq!(reply.header("content-type"), Some("application/json"));
            assert!(is_protected(&reply), "{name}");
            let expected = with_secrets(case.at("response"));
            assert_eq!(names.in_json(&reply.json()), expected, "{name}");
            count += 1;
        }
        // The last step: a turn as a stream.
        let stream = contract.at(mode).at("stream");
        let (second, token) = match mode {
            "authenticated" => ("token-b", "token-a"),
            _ => ("anon-b", ""),
        };
        let target = names.resolve(&format!("/sessions/{second}/messages/stream"));
        let mut events = site.stream(post(&target, r#"{"message": "go"}"#).token(token));
        assert_eq!(events.head.status as usize, stream.number("status"));
        for (header, key) in [
            ("content-type", "content_type"),
            ("cache-control", "cache_control"),
        ] {
            assert_eq!(events.head.header(header), Some(stream.text(key)));
        }
        let frames: Json = without_progress(&events.rest()).into_iter().collect();
        assert_eq!(&names.in_json(&frames), stream.at("frames"), "{mode}");
    }
    assert_eq!(count, 40);
}

#[test]
fn a_running_turn_is_steered_and_its_mode_changed() {
    let contract = fixture("controls");
    let contract = contract.map("http");
    let (began, has_begun) = mpsc::channel();
    let (go, may_go) = mpsc::channel::<()>();
    let (began, may_go) = (Mutex::new(began), Mutex::new(may_go));
    let asked = AtomicUsize::new(0);
    let model = Scripted::answering(move |_| {
        if asked.fetch_add(1, Ordering::SeqCst) > 0 {
            return Ok(says("done"));
        }
        began.lock().unwrap().send(()).unwrap();
        may_go.lock().unwrap().recv_timeout(LONG).unwrap();
        let nothing = object! {"items" => Json::Array(Vec::new())};
        Ok(calls("todo", "TodoWrite", nothing))
    });
    let lab = Lab::new("controls");
    let site = Site::new(lab.runtime(model), alice_and_bob());
    let id = site.session("token-a", "{}");
    let session = site.runtime.get(&id).unwrap();
    let mut names = Names::default();
    names.call(&id, "session");
    let mut turn = None;
    for case in contract.list("cases") {
        let name = case.text("name");
        if name == "busy-steer" {
            let context = ml_protocol::RunContext::from_client("alice", "http");
            turn = Some(session.submit("go", context).unwrap());
            has_begun.recv_timeout(LONG).unwrap();
        }
        if name == "idle-steer" {
            let waiting = session.info().get("pending_steering").cloned();
            assert_eq!(waiting.as_ref(), Some(contract.at("busy_pending")));
            go.send(()).unwrap();
            let turn = turn.take().unwrap();
            assert_eq!(turn.wait_for(LONG), Some(Ok("done".to_owned())));
        }
        let path = format!("/sessions/{id}/{}", case.text("path"));
        let body = case.at("body").write(Style::PYTHON);
        let reply = site.ask(post(&path, &body).token(case.text("token")));
        assert_eq!(reply.status as usize, case.number("status"), "{name}");
        assert_eq!(&names.in_json(&reply.json()), case.at("response"), "{name}");
    }
    let is_done = || {
        let info = session.info();
        info.get("run_count") == Some(contract.at("run_count")) && !session.is_busy()
    };
    eventually("the second turn has ended", is_done);
    assert_eq!(
        session.info().get("pending_steering"),
        Some(contract.at("pending_after"))
    );
    let said = |tag: &str| -> Json {
        let messages = conversation(&session);
        let texts = messages.as_array().unwrap().iter();
        let texts = texts.filter_map(|message| message.get("content")?.as_str());
        texts.filter(|text| text.starts_with(tag)).collect()
    };
    assert_eq!(&said("<user_interjection>"), contract.at("interjections"));
    assert_eq!(&said("<posture_update>"), contract.at("postures"));
}

#[test]
fn a_session_is_forked_unless_it_is_busy() {
    let contract = fixture("forks");
    let (began, has_begun) = mpsc::channel();
    let (go, may_go) = mpsc::channel::<()>();
    let (began, may_go) = (Mutex::new(began), Mutex::new(may_go));
    let model = Scripted::answering(move |_| {
        began.lock().unwrap().send(()).unwrap();
        may_go.lock().unwrap().recv_timeout(LONG).unwrap();
        Ok(says("noted"))
    });
    let lab = Lab::new("forks").set("MODEL_ID", "default-model");
    let site = Site::new(lab.runtime(model), alice_and_bob());
    let id = site.session("token-a", "{}");
    let session = site.runtime.get(&id).unwrap();
    let mut turn = None;
    for case in contract.list("http") {
        let name = case.text("name");
        if name == "busy" {
            let context = ml_protocol::RunContext::from_client("alice", "http");
            turn = Some(session.submit("remember", context).unwrap());
            has_begun.recv_timeout(LONG).unwrap();
        }
        if name == "completed" {
            go.send(()).unwrap();
            turn.take().unwrap().wait_for(LONG).unwrap().unwrap();
        }
        let source = if name == "missing" { "missing" } else { &id };
        let path = format!("/sessions/{source}/fork");
        let reply = site.ask(ask("POST", &path).token(case.text("token")));
        assert_eq!(reply.status as usize, case.number("status"), "{name}");
        let mut names = Names::default();
        if reply.status == 200 {
            let child = reply.json().text("id").to_owned();
            let workspace = lab.root.join("workspaces").join(&child);
            names.call(&workspace.display().to_string(), "child-workspace");
            names.call(&child, "child");
        }
        names.call(&id, "source");
        assert_eq!(&names.in_json(&reply.json()), case.at("response"), "{name}");
    }
    assert_eq!(contract.list("http").len(), 5);
}

#[test]
fn everybody_gets_the_page_and_nobody_else_the_data() {
    let contract = fixture("webui");
    let lab = Lab::new("webui");
    let site = Site::new(lab.runtime(done()), alice_and_bob());
    let mut count = 0;
    for case in contract.list("cases") {
        let (method, path, token) = (case.text("method"), case.text("path"), case.text("token"));
        let name = format!("{method} {path} with {token:?}");
        let reply = site.ask(ask(method, path).token(token));
        assert_eq!(reply.status as usize, case.number("status"), "{name}");
        assert_eq!(
            reply.header("content-type"),
            Some(case.text("content_type"))
        );
        assert_eq!(
            reply.header("allow").unwrap_or(""),
            case.text("allow"),
            "{name}"
        );
        assert!(is_protected(&reply), "{name}");
        let expected = if path == "/" && reply.status == 200 {
            // There is one page here, and the root shows it as well.
            contract.text("ui_sha256")
        } else {
            case.text("body_sha256")
        };
        assert_eq!(sha256::hex(&reply.body), expected, "{name}");
        count += 1;
    }
    assert_eq!(count, 16);
}

/// Whether this server has the path, or one without the slashes at its end.
fn is_ported(path: &str) -> bool {
    let elsewhere = [
        "/personal-skills/",
        "/workflows/",
        "/cron/fixture-id",
        "/memory/fixture-id",
        "/benchmark",
        "/propose-improvement",
    ];
    let path = path.split('?').next().unwrap();
    let path = path.trim_end_matches('/');
    !elsewhere
        .iter()
        .any(|part| format!("{path}/").contains(part) || path.ends_with(part))
        || path.ends_with("/workflows")
}

/// All methods of a path. Python names those of one route, although others may have the
/// same path.
fn all_methods(contract: &Object, case: &Json) -> Vec<String> {
    let path = case.text("path").replace("%2E", ".");
    let routes = contract.list("routes").iter();
    let is_it = |route: &&Json| {
        let parts = route.text("path").split('/');
        parts.clone().count() == path.split('/').count()
            && parts
                .zip(path.split('/'))
                .all(|(pattern, part)| pattern.starts_with('{') || pattern == part)
    };
    let methods = routes
        .filter(is_it)
        .flat_map(|route| route.list("ordered_methods"));
    let mut methods: Vec<String> = methods
        .flat_map(|methods| methods.as_array().unwrap())
        .map(|method| method.as_str().unwrap().to_owned())
        .collect();
    methods.sort();
    // The feature behind this path is missing here, so there is nothing to add to it.
    if path.ends_with("/workflows") || path.ends_with("/cron") {
        methods.retain(|method| method == "GET");
    }
    methods
}

#[test]
fn a_path_leads_where_it_led() {
    let contract = fixture("http-routing");
    let lab = Lab::new("routing");
    let auth = Auth::from_settings(Some("owner:fixture-token"), None).unwrap();
    let site = Site::new(lab.runtime(done()), auth);
    let (mut count, mut elsewhere) = (0, 0);
    for case in contract.list("cases") {
        let (path, status) = (case.text("path"), case.number("status"));
        let name = format!("{} {path}", case.text("name"));
        let mut request = ask(case.text("method"), path);
        if !case.text("authorization").is_empty() {
            request = request.header("Authorization", case.text("authorization"));
        }
        if case.flag("oversized_body") {
            request = request.body("text/plain", "x".repeat(site::LIMITS.body + 1));
        }
        let reply = site.ask(request);
        count += 1;
        // A path of a part that is not there is a path that is not there.
        if !is_ported(path) && matches!(status, 307 | 405) {
            assert_eq!(
                (reply.status, reply.detail().as_str()),
                (404, "Not Found"),
                "{name}"
            );
            elsewhere += 1;
            continue;
        }
        assert_eq!(reply.status as usize, status, "{name}");
        // It leads to the same server, whatever that is called.
        let location = case.at("location").as_str();
        let location = location.map(|it| it.strip_prefix("http://fixture").unwrap());
        assert_eq!(reply.header("location"), location, "{name}");
        let allowed = reply.header("allow").unwrap_or("");
        let allowed: Vec<&str> = allowed.split(", ").filter(|it| !it.is_empty()).collect();
        if status == 405 {
            assert_eq!(allowed, all_methods(&contract, case), "{name}");
        } else {
            assert!(allowed.is_empty(), "{name}");
        }
        match case.at("body_json") {
            Json::Null => assert!(reply.body.is_empty(), "{name}"),
            body => assert_eq!(&reply.json(), body, "{name}"),
        }
        let headers = case.map("security_headers");
        assert_eq!(is_protected(&reply), !headers.is_empty(), "{name}");
    }
    assert_eq!((count, elsewhere), (168, 18));
}

#[test]
fn a_session_without_a_team_says_so() {
    let contract = fixture("teamless-http");
    let lab = Lab::new("teamless");
    let site = Site::new(lab.runtime(done()), alice_and_bob());
    let id = site.session("token-a", "{}");
    let mut names = Names::default();
    names.call(&id, "session-alice");
    let (mut count, mut with_team) = (0, 0);
    for case in contract.list("cases") {
        let name = case.text("name");
        // There are no teams here, so no session has one, and no mailbox can be broken.
        if ["default-lead", "restored-corrupt-mailbox", "restored-lead"].contains(&name) {
            with_team += 1;
            continue;
        }
        let path = names.resolve(case.text("path"));
        let reply = site.ask(ask(case.text("method"), &path).token(case.text("token")));
        assert_eq!(reply.status as usize, case.number("status"), "{name}");
        assert_eq!(&names.in_json(&reply.json()), case.at("response"), "{name}");
        for (header, value) in case.map("headers").iter() {
            assert_eq!(reply.header(header), value.as_str(), "{name}: {header}");
        }
        count += 1;
    }
    assert_eq!((count, with_team), (9, 3));
}

#[test]
fn problems_are_told_to_whoever_asked_for_them() {
    let contract = fixture("self-audit-http");
    let (mut count, mut whole) = (0, 0);
    for scenario in contract.list("scenarios") {
        let mode = scenario.text("mode");
        let auth = if mode == "open" {
            Auth::default()
        } else {
            alice_and_bob()
        };
        let lab = Lab::new("self-audit");
        let site = Site::new(lab.runtime(done()), auth);
        for case in scenario.list("cases") {
            let name = format!("{mode}: {}", case.text("name"));
            let mut request = ask(case.text("method"), case.text("path"));
            request = request.token(case.text("token"));
            if !case.text("body").is_empty() {
                request = request.body("application/json", case.text("body"));
            }
            let reply = site.ask(request);
            assert_eq!(reply.status as usize, case.number("status"), "{name}");
            for (header, key) in [
                ("content-type", "content_type"),
                ("www-authenticate", "challenge"),
                ("allow", "allow"),
            ] {
                assert_eq!(
                    reply.header(header),
                    case.at(key).as_str(),
                    "{name}: {header}"
                );
            }
            count += 1;
            // What is reported there are problems of skills and of the memory, which are
            // not here, and the report itself is another one.
            let response = case.at("response");
            let is_empty = |key: &str| {
                let list = response.get(key).and_then(Json::as_array);
                list.is_some_and(<[Json]>::is_empty)
            };
            if response.get("detail").is_some() || is_empty("suggestions") || is_empty("drafts") {
                assert_eq!(&reply.json(), response, "{name}");
                whole += 1;
            } else if reply.header("content-type") == Some("application/json") {
                let key = if name.contains("suggestions") {
                    "suggestions"
                } else {
                    "drafts"
                };
                let nothing = object! {key => Json::Array(Vec::new())};
                assert_eq!(reply.json(), nothing.into(), "{name}");
            } else {
                assert_eq!(reply.text(), "No problems recorded.\n", "{name}");
            }
        }
    }
    assert_eq!((count, whole), (72, 35));
}

#[test]
fn health_tells_which_protections_are_at_work() {
    let contract = fixture("posture");
    let volatile = contract.list("volatile_health_fields");
    let (mut count, mut elsewhere) = (0, 0);
    for case in contract.list("cases") {
        let name = case.text("name");
        let mut lab = Lab::new("posture").set("MINILOOP_FAKE_LLM", "1");
        match name {
            // A server without a registry, or with one that was filled by hand and lacks
            // something. This one registers whatever looks like a credential.
            "null-registry" | "unregistered" | "registered-case-sensitive"
            // Protections cannot be exchanged for one session.
            | "live-overrides"
            // Not ported.
            | "workflows" | "full-settings-custom-manager" | "owner-resources" => {
                elsewhere += 1;
                continue;
            }
            "registered" => {
                let short = ("fixture_token".to_owned(), "short".to_owned());
                lab.secrets = Secrets::from_environment([short]);
            }
            "sqlite-auth" | "broken-store" => lab = lab.stored(),
            "trajectories" => lab = lab.set("MINILOOP_TRAJECTORIES", "1"),
            _ => {}
        }
        let auth = if case.flag("authenticated") {
            Auth::from_settings(None, Some("fixture-auth-token")).unwrap()
        } else {
            Auth::default()
        };
        let runtime = match name {
            "unavailable-sandbox" => unconfined(&lab, "fixture platform unavailable"),
            "broken-store" => {
                let database = lab.database();
                lab.runtime(Scripted::answering(move |_| {
                    site::support::reject_inserts(&database, "messages");
                    Ok(says("done"))
                }))
            }
            _ => lab.runtime(done()),
        };
        let site = Site::new(runtime, auth);
        if case.number("sessions_after") == 1 {
            let id = site.session("", "{}");
            if name == "broken-store" {
                let path = format!("/sessions/{id}/messages");
                let reply = site.ask(post(&path, r#"{"message": "hello"}"#));
                assert_eq!(reply.status, 200, "{}", reply.text());
            }
        }
        let reply = site.ask(get("/healthz"));
        assert_eq!(reply.status as usize, case.number("status"), "{name}");
        let mut health = reply.json().as_object().unwrap().clone();
        for field in volatile {
            assert!(health.remove(field.as_str().unwrap()).is_some(), "{name}");
        }
        let expected = with_secrets(case.at("health"));
        if name == "broken-store" {
            // The store and its error have other names here. That there is one is the point.
            let posture = health.get_mut("posture").unwrap();
            let Json::Object(posture) = posture else {
                panic!("{posture:?}")
            };
            let error = posture.insert(
                "state_store_error",
                "RuntimeError: fixture disk unavailable",
            );
            let error = error.unwrap();
            assert!(
                error.as_str().unwrap().starts_with("StoreError: "),
                "{error:?}"
            );
            assert_eq!(
                posture.insert("state_store", "BrokenStore"),
                Some("SQLiteStateStore".into())
            );
            let journal = posture.insert("action_journal", "InMemoryActionJournal");
            assert_eq!(journal, Some("DurableActionJournal".into()));
        }
        assert_eq!(Json::Object(health), expected, "{name}");
        count += 1;
    }
    assert_eq!((count, elsewhere), (7, 7));
}

/// A runtime on a machine where commands cannot be confined.
fn unconfined(lab: &Lab, reason: &str) -> Runtime {
    let settings = lab.settings();
    Runtime::new(Parts {
        caller: Caller {
            provider: Arc::new(script([])),
            slots: Slots::new(settings.max_concurrent_llm),
            fallback_model: None,
            show_progress: true,
            secrets: Secrets::default(),
        },
        tools: builtins::tools(),
        gate: Gate::default(),
        limits: stuck::Limits::default(),
        secrets: Secrets::default(),
        sandbox: Arc::new(Unavailable {
            reason: reason.to_owned(),
        }),
        store: settings
            .state_db
            .as_deref()
            .map(|path| Store::open(path).unwrap()),
        build: "test".to_owned(),
        settings,
    })
    .unwrap()
}
