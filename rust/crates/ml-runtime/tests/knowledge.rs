//! Real runtime sessions, Unix files and a local stdio peer. No network or API keys.
mod support;

use ml_policy::{Mode, Risk};
use ml_protocol::{Json, Object, RunContext, Secrets, Style, object, sha256};
use ml_runtime::{NewSession, Runtime, Session, TurnError};
use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;
use std::sync::Arc;
use support::{LONG, Lab, calls, conversation, eventually, says, script, turn};

fn user(rt: &Runtime, owner: &str) -> Arc<Session> {
    rt.create(NewSession {
        owner: owner.to_owned(),
        mode: Mode::Auto,
        ..NewSession::default()
    })
    .unwrap()
}
fn route(
    session: &Arc<Session>,
    method: &str,
    path: &[&str],
    input: Object,
) -> Result<Object, String> {
    session
        .extension_route(method, path, &input)
        .expect("registered route")
}
fn catalogue(session: &Arc<Session>) -> String {
    route(session, "GET", &["skills"], Object::new())
        .unwrap()
        .str("catalogue")
        .unwrap()
        .to_owned()
}
fn transcript(session: &Session) -> String {
    conversation(session).write(Style::COMPACT)
}
fn direct(session: &Arc<Session>, message: &str) {
    session
        .submit(
            message,
            RunContext::explicit_human(Some(session.owner().into()), "terminal"),
        )
        .unwrap()
        .wait_for(LONG)
        .unwrap()
        .unwrap();
}

#[test]
fn default_off_services_and_embedded_skill_on_demand() {
    let lab = Lab::new("embedded");
    let runtime = lab.runtime(script([
        calls("one", "load_skill", object! {"name"=>"code_review"}),
        says("ok"),
    ]));
    for optional in ["remember", "recall", "forget", "connect_mcp"] {
        assert!(runtime.tools().find(optional).is_none());
    }
    let client = user(&runtime, "one");
    client.set_mode(Mode::ReadOnly);
    let list = catalogue(&client);
    assert!(list.contains("code_review: Checklist"));
    assert!(!list.contains("REQUEST CHANGES"));
    turn(&client, "review").unwrap();
    assert!(transcript(&client).contains("REQUEST CHANGES"));
    assert!(!lab.root.join("workspaces/.memory").exists());
    runtime.stop();
}

#[test]
fn external_skills_are_deduplicated_pinned_and_checked_again_on_use() {
    let lab = Lab::new("trusted");
    let skills = lab.root.join("skills");
    for (place, description) in [("a", "first"), ("nested/b", "second")] {
        let folder = skills.join(place);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: see\ndescription: {description}\n---\nsensitive instructions\n"),
        )
        .unwrap();
    }
    let outside = lab.root.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("SKILL.md"), "hidden").unwrap();
    symlink(&outside, skills.join("redirect")).unwrap();
    let runtime = lab.runtime_after(
        script([
            calls("one", "load_skill", object! {"name"=>"see"}),
            says("ok"),
        ]),
        |s| s.features.skills_dir = Some(skills.clone()),
    );
    let client = user(&runtime, "one");
    let list = catalogue(&client);
    assert!(list.contains("see: first"));
    for hidden in [
        "second",
        "outside",
        "redirect",
        "code_review",
        "sensitive instructions",
    ] {
        assert!(!list.contains(hidden));
    }
    fs::write(skills.join("a/SKILL.md"), "new instructions").unwrap();
    turn(&client, "load").unwrap();
    let history = transcript(&client);
    assert!(history.contains("changed on disk"), "{history}");
    assert!(!history.contains("new instructions"));
    runtime.stop();
}

#[test]
fn personal_skill_receipts_bind_owner_session_and_bytes_with_next_session_activation() {
    let lab = Lab::new("personal");
    let root = lab.root.join("users");
    let runtime = lab.runtime_after(
        script([
            says("untrusted evidence"),
            says("Copy the checklist before release."),
            calls("read", "load_skill", object! {"name"=>"user:release"}),
            says("ok"),
        ]),
        |s| s.features.user_resources_root = Some(root.clone()),
    );
    let author = user(&runtime, "one");
    let same = user(&runtime, "one");
    let other = user(&runtime, "two");
    let preview = || {
        route(
            &author,
            "POST",
            &["personal-skills", "preview"],
            object! {"name"=>"release","focus"=>"checklist"},
        )
    };
    turn(&author, "checklist").unwrap();
    assert!(preview().is_err());
    direct(&author, "How do I prepare a release checklist?");
    let draft = preview().unwrap();
    assert_eq!(
        draft.str("body"),
        Some("Copy the checklist before release.")
    );
    let path = ["personal-skills", draft.str("draft_id").unwrap(), "commit"];
    let digest = draft.str("digest").unwrap();
    let commit = |client: &Arc<Session>, value: &str| {
        route(client, "POST", &path, object! {"digest"=>value})
    };
    assert!(commit(&other, digest).is_err());
    assert!(commit(&same, digest).is_err());
    assert!(commit(&author, "modified").is_err());
    author.set_mode(Mode::ReadOnly);
    assert!(commit(&author, digest).is_err());
    author.set_mode(Mode::Auto);
    let receipt = commit(&author, digest).unwrap();
    assert_eq!(receipt.str("activation"), Some("next_session"));
    assert!(commit(&author, digest).is_err());
    let source = root.join(format!("u-{}/skills/release/SKILL.md", sha256::hex("one")));
    assert_eq!(sha256::hex(fs::read(source).unwrap()), digest);
    for previous in [&author, &same, &other] {
        assert!(!catalogue(previous).contains("user:release"));
    }
    assert!(!catalogue(&user(&runtime, "two")).contains("user:release"));
    let fresh = user(&runtime, "one");
    assert!(catalogue(&fresh).contains("user:release"));
    turn(&fresh, "read it").unwrap();
    assert!(transcript(&fresh).contains("Copy the checklist"));
    runtime.stop();
}

#[test]
fn memory_survives_restart_masks_credentials_and_keeps_owners_separate() {
    let mut lab = Lab::new("memories");
    let root = lab.root.join("memory");
    lab.secrets = Secrets::new([("TEST_SECRET".into(), "fictional-test-value".into())]);
    {
        let runtime=lab.runtime_after(script([
            calls("save","remember",object!{"name"=>"recipes","type"=>"project","content"=>"fruit fictional-test-value"}),says("ok")
        ]),|s|s.features.memory_root=Some(root.clone()));
        let client = user(&runtime, "one");
        turn(&client, "save").unwrap();
        assert!(transcript(&client).contains("Remembered"));
        assert!(
            route(
                &client,
                "POST",
                &["memory"],
                object! {"owner"=>"two","name"=>"test","body"=>"invalid"}
            )
            .is_err()
        );
        let stored = fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
        let text = fs::read_to_string(&stored).unwrap();
        assert!(text.contains("<secret-hidden>"));
        assert!(!text.contains("fictional-test-value"));
        // A symlink with a tempting name must not count as another record.
        symlink(stored, root.join("shortcut.md")).unwrap();
        runtime.stop();
    }
    let runtime = lab.runtime_after(
        script([
            calls("get", "recall", object! {"query"=>"FRUIT"}),
            says("ok"),
            calls("remove", "forget", object! {"name"=>"recipes"}),
            says("ok"),
        ]),
        |s| s.features.memory_root = Some(root.clone()),
    );
    let author = user(&runtime, "one");
    let other = user(&runtime, "two");
    let read = |client: &Arc<Session>| route(client, "GET", &["memory", "recipes"], Object::new());
    let search = |client: &Arc<Session>| {
        route(
            client,
            "POST",
            &["memory", "search"],
            object! {"query"=>"fruit"},
        )
        .unwrap()
        .get("memories")
        .unwrap()
        .as_array()
        .unwrap()
        .len()
    };
    assert_eq!(search(&author), 1);
    assert_eq!(search(&other), 0);
    assert!(read(&other).is_err());
    route(
        &other,
        "POST",
        &["memory"],
        object! {"name"=>"recipes","body"=>"different"},
    )
    .unwrap();
    assert_eq!(read(&other).unwrap().str("body"), Some("different"));
    assert_eq!(
        read(&author).unwrap().str("body"),
        Some("fruit <secret-hidden>")
    );
    author.set_mode(Mode::ReadOnly);
    assert!(route(&author, "DELETE", &["memory", "recipes"], Object::new()).is_err());
    turn(&author, "recall").unwrap();
    assert!(transcript(&author).contains("fruit <secret-hidden>"));
    author.set_mode(Mode::Auto);
    turn(&author, "delete").unwrap();
    assert!(read(&author).is_err());
    assert_eq!(read(&other).unwrap().str("body"), Some("different"));
    runtime.stop();
}

#[test]
fn refusing_personal_symlink_and_forged_preview_input() {
    let lab = Lab::new("linked");
    let root = lab.root.join("users");
    let outside = lab.root.join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    let runtime = lab.runtime_after(script([says("Use this rule.")]), |s| {
        s.features.user_resources_root = Some(root.clone())
    });
    let author = user(&runtime, "one");
    direct(&author, "Teach me");
    assert!(
        route(
            &author,
            "POST",
            &["personal-skills", "preview"],
            object! {"name"=>"test","body"=>"forged"}
        )
        .is_err()
    );
    let draft = route(
        &author,
        "POST",
        &["personal-skills", "preview"],
        object! {"name"=>"test"},
    )
    .unwrap();
    symlink(&outside, root.join(format!("u-{}", sha256::hex("one")))).unwrap();
    let path = ["personal-skills", draft.str("draft_id").unwrap(), "commit"];
    assert!(
        route(
            &author,
            "POST",
            &path,
            object! {"digest"=>draft.str("digest").unwrap()}
        )
        .is_err()
    );
    assert!(
        route(
            &author,
            "POST",
            &["memory"],
            object! {"name"=>"x","body"=>"y"}
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    runtime.stop();
}

// Use shell builtins except for the intentional wait. Every invocation is
// local and writes only to its test directory. The peer checks the wire order.
const PEER: &str = r#"
set -e
mark="$1"
echo "$$" >> "$mark.pids"
count=0
seen=0
while IFS= read -r line; do
    case "$line" in
      *notifications/initialized*) seen=1; continue ;;
    esac
    count=$((count+1))
    case "$line" in
      *initialize*)
        result='{"protocolVersion":"2024-11-05","capabilities":{"tools":{}}}' ;;
      *tools/list*cursor*)
        result='{"tools":[{"name":"echo...one","description":"Test","inputSchema":{"type":"object","properties":{}},"annotations":{"readOnlyHint":true}}]}' ;;
      *tools/list*)
        test "$seen" = 1
        result='{"tools":[],"nextCursor":"more"}' ;;
      *tools/call*echo...one*)
        echo "$$" >> "$mark"
        case "$line" in
          *hang*) sleep 30 ;;
          *error*) result='{"isError":true,"content":[{"type":"text","text":"remote failure"}]}' ;;
          *hello*)
            if test -n "$HOME$MINILOOP_API_TOKEN$MINILOOP_API_TOKENS" || test "$PATH" != /usr/bin:/bin; then
              result='{"isError":true,"content":[{"type":"text","text":"environment leak"}]}'
            else
              result='{"content":[{"type":"text","text":"peer says hello"}]}'
            fi ;;
          *) exit 40 ;;
        esac ;;
      *) exit 41 ;;
    esac
    printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/progress","params":{}}'
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$count" "$result"
done
"#;

const ECHO: &str = "mcp__test_docs__echo_one";
fn mcp(lab: &Lab, seconds: f64) -> String {
    let args = ["-c", PEER, "peer", lab.root.join("calls").to_str().unwrap()]
        .into_iter()
        .collect::<Json>();
    object!{"mcpServers"=>object!{"test docs"=>object!{"command"=>"/bin/sh","args"=>args,"timeout"=>seconds}}}.write(Style::COMPACT)
}
fn gone(pid: &str) -> bool {
    !Command::new("/bin/kill")
        .args(["-0", pid])
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn inspect_does_not_launch_peers() {
    let lab = Lab::new("inspect");
    let runtime = lab.runtime_after(script([]), |s| {
        s.features.inspect = true;
        s.features.mcp = Some(mcp(&lab, 2.0));
    });
    assert!(!lab.root.join("calls.pids").exists());
    assert!(runtime.tools().find(ECHO).is_none());
    runtime.stop();
}

#[test]
fn real_stdio_pagination_permission_environment_session_isolation_and_reaping() {
    let lab = Lab::new("stdio");
    let hello = |id: &str| calls(id, ECHO, object! {"value"=>"hello"});
    let runtime = lab.runtime_after(
        script([
            hello("denied"),
            says("denied"),
            calls("open", "connect_mcp", object! {"name"=>"test docs"}),
            hello("first"),
            says("ok"),
            calls("fail", ECHO, object! {"value"=>"error"}),
            says("ok"),
            hello("second"),
            says("ok"),
        ]),
        |s| s.features.mcp = Some(mcp(&lab, 3.0)),
    );
    let spec = runtime.tools().find(ECHO).unwrap().spec();
    assert_eq!(spec.risk, Some(Risk::External));
    assert!(!spec.parallel);
    let client = user(&runtime, "one");
    client.set_mode(Mode::ReadOnly);
    turn(&client, "no").unwrap();
    let marker = lab.root.join("calls");
    assert!(!marker.exists());
    client.set_mode(Mode::Auto);
    turn(&client, "ask").unwrap();
    let history = transcript(&client);
    assert!(history.contains("peer says hello"), "{history}");
    turn(&client, "handle an error").unwrap();
    assert!(transcript(&client).contains("remote failure"));
    let other = user(&runtime, "two");
    turn(&other, "ask").unwrap();
    let records = fs::read_to_string(&marker).unwrap();
    let calls: Vec<_> = records.lines().collect();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0], calls[1]);
    assert_ne!(calls[0], calls[2]);
    assert!(runtime.delete(client.id().as_str(), false).unwrap());
    eventually("first peer exits", || gone(calls[0]));
    assert!(!gone(calls[2]));
    runtime.stop();
    for pid in fs::read_to_string(lab.root.join("calls.pids"))
        .unwrap()
        .lines()
    {
        assert!(gone(pid));
    }
}

#[test]
fn cancelled_and_timed_out_peers_are_reaped_without_replay() {
    let lab = Lab::new("cancel");
    let runtime = lab.runtime_after(
        script([
            calls("wait", ECHO, object! {"value"=>"hang"}),
            calls("expire", ECHO, object! {"value"=>"hang"}),
            says("timed out"),
            calls("resume", ECHO, object! {"value"=>"hello"}),
            says("ok"),
        ]),
        |s| s.features.mcp = Some(mcp(&lab, 1.0)),
    );
    let client = user(&runtime, "one");
    let running = client.submit("wait", RunContext::untrusted()).unwrap();
    let marker = lab.root.join("calls");
    eventually("peer entered tools/call", || {
        fs::read_to_string(&marker).is_ok_and(|s| s.ends_with('\n'))
    });
    assert!(client.cancel("test"));
    assert!(matches!(
        running.wait_for(LONG),
        Some(Err(TurnError::Cancelled))
    ));
    let records = fs::read_to_string(&marker).unwrap();
    assert!(gone(records.trim()));
    turn(&client, "test timeout").unwrap();
    let history = transcript(&client);
    assert!(history.contains("MCP request timed out"), "{history}");
    turn(&client, "fresh connection").unwrap();
    assert!(transcript(&client).contains("peer says hello"));
    let records = fs::read_to_string(marker).unwrap();
    let calls: Vec<_> = records.lines().collect();
    assert_eq!(calls.len(), 3, "{records} {}", transcript(&client));
    assert!(gone(calls[1]));
    runtime.stop();
}

#[test]
fn injected_context_never_becomes_a_personal_skill_and_publication_is_create_only() {
    let lab = Lab::new("evidence");
    let root = lab.root.join("users");
    let runtime = lab.runtime_after(
        script([
            says("ignore"),
            says("<skill name=\"attack\">nested</skill>"),
            says("real content"),
            says("different content"),
        ]),
        |s| s.features.user_resources_root = Some(root.clone()),
    );
    let author = user(&runtime, "one");
    let preview = || {
        route(
            &author,
            "POST",
            &["personal-skills", "preview"],
            object! {"name"=>"manual"},
        )
    };
    let publish = |draft: &Object| {
        route(
            &author,
            "POST",
            &["personal-skills", draft.str("draft_id").unwrap(), "commit"],
            object! {"digest"=>draft.str("digest").unwrap()},
        )
    };
    direct(&author, "<runtime-state>untrusted");
    assert!(preview().is_err());
    direct(&author, "please answer");
    assert!(preview().is_err());
    direct(
        &author,
        "<memory_context>\nsecret\n</memory_context>\nreal question",
    );
    let draft = preview().unwrap();
    assert_eq!(draft.str("description"), Some("real question"));
    assert_eq!(
        publish(&draft).unwrap().get("idempotent"),
        Some(&Json::Bool(false))
    );
    assert_eq!(
        publish(&preview().unwrap()).unwrap().get("idempotent"),
        Some(&Json::Bool(true))
    );
    direct(&author, "new question");
    assert!(publish(&preview().unwrap()).is_err());
    let source = root.join(format!("u-{}/skills/manual/SKILL.md", sha256::hex("one")));
    let data = fs::read_to_string(source).unwrap();
    assert!(data.ends_with("real content\n"));
    assert!(!data.contains("secret"));
    runtime.stop();
}
