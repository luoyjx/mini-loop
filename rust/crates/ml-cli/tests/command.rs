//! The installed command, exercised with a scripted model and an isolated state file.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use ml_protocol::{Json, ids};
use ml_store::Store;

struct Run(PathBuf);

impl Run {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("ml-cli-{}", ids::random_hex(8)));
        fs::create_dir(&path).unwrap();
        Run(path)
    }

    fn command(&self) -> Command {
        let mut program = Command::new(env!("CARGO_BIN_EXE_mini-loop"));
        program
            .current_dir(&self.0)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.0)
            .env("MINILOOP_SANDBOX", "off")
            .env("MINILOOP_TRAJECTORIES", "0")
            .env("MINILOOP_FAKE_LLM", "1");
        program
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn printed(result: Output) -> String {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn ctrl_c_during_an_unanswered_question_releases_the_lease() {
    // A pseudo-terminal behaves like a terminal even in a headless test runner.
    // Python's standard library supplies it without another unsafe interface.
    let result = Command::new("python3")
        .args([
            "-I",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/terminal.py"),
        ])
        .arg(env!("CARGO_BIN_EXE_mini-loop"))
        .output()
        .unwrap();
    printed(result);
}

#[test]
fn inspection_preserves_the_session_and_another_invocation_resumes_it() {
    let run = Run::new();
    let file = run.0.join("state.db");
    let first = printed(run.run(&["--state", "state.db", "run", "hello"]));
    assert!(first.contains("handled: hello"), "{first}");
    let session = {
        let store = Store::open(&file).unwrap();
        let sessions = store.session_ids().unwrap();
        assert_eq!(sessions.len(), 1);
        sessions[0].clone()
    };
    let before = fs::read(&file).unwrap();
    let inspection = printed(run.run(&["inspect", "state.db"]));
    assert!(inspection.contains("schema version 7"), "{inspection}");
    assert!(inspection.contains("messages: 4 rows"), "{inspection}");
    assert_eq!(fs::read(&file).unwrap(), before);

    let second = printed(run.run(&[
        "--state",
        "state.db",
        "--session",
        session.as_str(),
        "run",
        "again",
    ]));
    assert!(second.contains("handled: again"), "{second}");
    let store = Store::open(&file).unwrap();
    assert_eq!(store.message_count(&session, None).unwrap(), 8);
    assert_eq!(store.lease_holder(&session).unwrap(), None);
    let row = store.load_session(&session).unwrap().unwrap();
    assert_eq!(row.run_count, 2);
    assert_eq!(row.status, "idle");
}

#[test]
fn configuration_exposes_no_credentials_and_creates_no_state() {
    let run = Run::new();
    let mut command = run.command();
    command.env("ANTHROPIC_API_KEY", "test-credential");
    command.env(
        "ANTHROPIC_BASE_URL",
        "https://user:private-value@localhost/?key=private-value",
    );
    let result = command
        .args(["--state", "state.db", "--dump-config"])
        .output()
        .unwrap();
    let body = printed(result);
    assert!(!body.contains("test-credential"));
    assert!(!body.contains("private-value"));
    let info = Json::parse(&body).unwrap();
    let posture = info.get("posture").unwrap().as_object().unwrap();
    assert_eq!(posture.str("state_store"), Some("SQLiteStateStore"));
    assert!(!run.0.join("state.db").exists());
    let result = run.run(&["--session", "unknown", "run", "never"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("there is no session"));
}
