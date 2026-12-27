//! Real shell calls admitted through the tool gate. All writable paths belong to a test.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use ml_exec::sandbox::Unconfined;
use ml_exec::{CommandResult, Workspace, specs};
use ml_policy::{Gate, Mode, Overseer, Rule, Ruling, Situation, Verdict};
use ml_protocol::secrets::MASK;
use ml_protocol::{CancelToken, Cancelled, Object, Secrets, ToolCall, ids, object};

struct Test {
    directory: PathBuf,
    workspace: Workspace,
}

impl Test {
    fn new(timeout: Duration) -> Self {
        let directory = std::env::temp_dir().join(format!("ml-shell-{}", ids::random_hex(8)));
        fs::create_dir(&directory).unwrap();
        let secrets =
            Secrets::new([("ML_EXEC_TEST_PHRASE".into(), "fictional-test-phrase".into())]);
        let workspace = Workspace::open(
            &directory.join("working directory"),
            timeout,
            secrets,
            &Unconfined,
        )
        .unwrap();
        Self {
            directory,
            workspace,
        }
    }

    fn admit(&self, name: &str, input: Object) -> Verdict {
        let tools = specs();
        let situation = Situation {
            mode: Mode::Auto,
            tool: Some(tools.iter().find(|tool| tool.name == name).unwrap()),
            inside_workspace: &|path| self.workspace.contains(path),
        };
        let call = ToolCall {
            id: "t".into(),
            name: name.into(),
            input,
        };
        Gate::default().admit(call, &situation, self).unwrap()
    }

    fn run(&self, command: &str, cancel: &CancelToken) -> Result<CommandResult, Cancelled> {
        let Verdict::Admitted(call) = self.admit("bash", object! {"command" => command}) else {
            panic!("unexpected refusal of a test command");
        };
        self.workspace.bash(&call, cancel)
    }

    // A separate pipe reports whether the child is alive, independent of the runner's
    // own stdout and stderr pipes. Closing those alone cannot make this test pass.
    fn witness(&self, name: &str) -> File {
        let path = self.workspace.root().join(name);
        assert!(
            Command::new("/usr/bin/mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .unwrap()
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

impl Overseer for Test {
    fn ask(&self, _: &ToolCall, _: &Rule) -> Result<Option<bool>, Cancelled> {
        panic!("no test command needs human approval")
    }
    fn record(&self, _: Ruling<'_>) {}
}

#[test]
fn working_directory_and_file_gate_use_the_same_root() {
    let test = Test::new(Duration::from_secs(5));
    let result = test
        .run(
            "printf here > relative; pwd -P; printf warning >&2; exit 7",
            &CancelToken::new(),
        )
        .unwrap();
    let root = test.workspace.root();
    assert_eq!(result.stdout.trim_end(), root.to_str().unwrap());
    assert_eq!(result.stderr.as_str(), "warning");
    assert_eq!(result.exit_code, Some(7));
    assert!(result.render().ends_with("(exit 7)"));
    assert_eq!(fs::read(root.join("relative")).unwrap(), b"here");

    // Unconfined sets cwd only. It is the file tool gate that rejects these paths.
    symlink(&test.directory, root.join("parent")).unwrap();
    for path in ["../outside", "parent/outside"] {
        let write = test.admit("write_file", object! {"path" => path, "content" => "x"});
        assert!(matches!(write, Verdict::Refused(_)));
    }
    assert!(matches!(
        test.admit(
            "write_file",
            object! {"path" => "relative", "content" => "x"}
        ),
        Verdict::Admitted(_)
    ));
}

#[test]
fn commands_never_inherit_service_tokens() {
    // Exercise a minimal embedder that did not register the credentials.
    // Isolate the parent environment without mutating this multithreaded process.
    if std::env::var_os("ML_EXEC_ISOLATED_TOKENS").is_none() {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "commands_never_inherit_service_tokens"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("ML_EXEC_ISOLATED_TOKENS", "1")
            .env("MINILOOP_MCP_SERVERS", "private-configuration")
            .env("TYPESAFE_API_KEY", "decision-key")
            .env("MINILOOP_API_TOKEN", "example-only")
            .env("MINILOOP_API_TOKENS", "a:example-a,b:example-b")
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&result.stdout);
        assert!(result.status.success() && log.contains("1 passed"), "{log}");
        return;
    }
    let test = Test::new(Duration::from_secs(5));
    let result = test
        .run(
            "printf '%s' \"before${MINILOOP_API_TOKEN+found}${MINILOOP_API_TOKENS+found}${TYPESAFE_API_KEY+found}${MINILOOP_MCP_SERVERS+found}after\"",
            &CancelToken::new(),
        )
        .unwrap();
    assert_eq!(result.stdout.as_str(), "beforeafter");
}

#[test]
fn both_streams_and_their_join_are_masked_before_display() {
    let test = Test::new(Duration::from_secs(5));
    let cancel = CancelToken::new();
    let named = test
        .run(r#"printf '%s' "$ML_EXEC_TEST_PHRASE""#, &cancel)
        .unwrap();
    assert_eq!(named.stdout.as_str(), MASK);
    let split = test
        .run("printf fictional-; printf test-phrase >&2", &cancel)
        .unwrap();
    assert_eq!(split.exit_code, Some(0));
    assert_eq!(split.render(), MASK);
    assert_eq!(
        format!("{}{}", split.stdout.as_str(), split.stderr.as_str()),
        MASK
    );
}

#[test]
fn capture_limit_is_shared_and_stops_the_command() {
    let test = Test::new(Duration::from_secs(10));
    let result = test.run(
        "/usr/bin/head -c 2500000 /dev/zero; /usr/bin/head -c 2500001 /dev/zero >&2; exec /bin/sleep 12",
        &CancelToken::new(),
    ).unwrap();
    assert!(result.overflowed && !result.timed_out);
    assert_eq!(result.stdout.len() + result.stderr.len(), 5_000_000);
    assert!(result.render().contains("capture stopped"));
}

#[test]
fn cancellation_before_launch_has_no_effect_on_disk() {
    let test = Test::new(Duration::from_secs(5));
    let cancel = CancelToken::new();
    cancel.cancel();
    assert_eq!(test.run("printf x > started", &cancel), Err(Cancelled));
    assert!(!test.workspace.root().join("started").exists());
}

// Wait for a byte the child writes when it starts, or for EOF when every writer is gone.
// The sleep is bounded as well, so even a regression cannot leave a long-running process.
fn expect(pipe: &mut File, byte: Option<u8>) {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut buffer = [0];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) if byte.is_none() => return,
            Ok(0) => {}
            Ok(_) => {
                assert_eq!(byte, Some(buffer[0]));
                return;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("{error}"),
        }
        assert!(
            Instant::now() < deadline,
            "expected {byte:?} on the child pipe"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn timeout_ends_the_group_and_preserves_earlier_output() {
    let test = Test::new(Duration::from_secs(1));
    let mut pipe = test.witness("alive");
    let start = Instant::now();
    let result = test
        .run(
            "printf before; (printf x >&9; exec /bin/sleep 8) 9>alive & wait",
            &CancelToken::new(),
        )
        .unwrap();
    assert!(result.timed_out && !result.overflowed);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(result.stdout.as_str(), "before");
    expect(&mut pipe, Some(b'x'));
    expect(&mut pipe, None);
}

#[test]
fn cancellation_ends_a_child_even_when_the_group_leader_has_exited() {
    let test = Test::new(Duration::from_secs(10));
    let mut pipe = test.witness("alive");
    let mut leader = test.witness("leader");
    let cancel = CancelToken::new();
    thread::scope(|scope| {
        let command = scope.spawn(|| {
            test.run(
                "exec 8>leader; printf y >&8; (printf x >&9; exec /bin/sleep 8) 8>&- 9>alive & exit 0",
                &cancel,
            )
        });
        expect(&mut leader, Some(b'y'));
        expect(&mut leader, None);
        expect(&mut pipe, Some(b'x'));
        // There is still a writer, even though the original shell has gone.
        assert_eq!(
            pipe.read(&mut [0]).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        let start = Instant::now();
        cancel.cancel();
        assert_eq!(command.join().unwrap(), Err(Cancelled));
        assert!(start.elapsed() < Duration::from_secs(4));
        expect(&mut pipe, None);
    });
}
