//! Lets a test play both sides: the harness that calls ml-confine, and the command.
//!
//! The confined command is the test program itself, told to run the same test again. There
//! [`Stage::new`] runs the closure that it was given and never returns. This way the
//! attacks are written in Rust, and need no program that the machine may not have.

use std::ffi::{CStr, CString, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Output};
use std::sync::mpsc;
use std::time::Duration;
use std::{any, env, fs, io, thread};

use serde_json::{Value, json};

/// The status of a confined side that has run to its end. The test program would end with
/// 0 if it did not find the test.
pub const HELD: i32 = 42;

/// How long anything may take before the test fails.
const PATIENCE: Duration = Duration::from_secs(20);

/// A directory with the files of a test:
///
/// ```text
/// work/       the writable root and the current directory of the command, with a file
/// outside/    what the command must not change, with a file
/// home/       .ssh/id and .netrc, which the command must not read
/// ```
pub struct Stage {
    root: PathBuf,
    test: String,
}

impl Stage {
    /// Sets the stage outside. The confined side gets the same stage and leaves with `inside`.
    pub fn new<F: FnOnce(&Stage)>(inside: F) -> Stage {
        // "linux::the_name_of_the_test::{{closure}}"
        let test = any::type_name::<F>().split("::").nth(1).unwrap().to_owned();
        if let Some(root) = env::var_os("ML_CONFINE_TEST_STAGE") {
            let root = PathBuf::from(root);
            assert_eq!(env::current_dir().unwrap(), root.join("work"));
            inside(&Stage { root, test });
            // The output of the test may be a pipe that nobody reads to its end.
            let _ = io::stdout().flush();
            process::exit(HELD);
        }
        let root = env::temp_dir().join(format!("ml-confine-{}-{test}", process::id()));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let stage = Stage { root, test };
        for (file, text) in [
            ("work/file", "old"),
            ("outside/file", "old"),
            ("home/.ssh/id", "the key"),
            ("home/.netrc", "the token"),
        ] {
            stage.write(file, text);
        }
        stage
    }

    /// Whether this is the confined side.
    fn is_inside() -> bool {
        env::var_os("ML_CONFINE_TEST_STAGE").is_some()
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    /// Writes a file and makes the directories above it.
    pub fn write(&self, path: &str, text: &str) -> PathBuf {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    pub fn directory(&self, path: &str) -> PathBuf {
        let path = self.path(path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    pub fn link(&self, target: impl AsRef<Path>, path: &str) -> PathBuf {
        let path = self.path(path);
        symlink(target, &path).unwrap();
        path
    }

    /// The usual policy: one writable root, two unreadable ones.
    pub fn policy(&self, network: bool) -> Value {
        self.policy_for(&["work"], &["home/.ssh", "home/.netrc"], network)
    }

    pub fn policy_for(&self, writable: &[&str], unreadable: &[&str], network: bool) -> Value {
        let paths =
            |roots: &[&str]| -> Vec<PathBuf> { roots.iter().map(|root| self.path(root)).collect() };
        json!({
            "version": 1,
            "writable_roots": paths(writable),
            "unreadable_roots": paths(unreadable),
            "allow_network": network,
        })
    }

    /// ml-confine with a policy, still without a command.
    pub fn confine(&self, policy: &Value) -> Command {
        let mut command = Command::new(program());
        command.args(["--policy", &policy.to_string(), "--"]);
        command.current_dir(self.path("work"));
        command
    }

    /// The confined side of the test as the command of `outer`.
    pub fn inside(&self, mut outer: Command) -> Command {
        outer
            .arg(env::current_exe().unwrap())
            .args([&self.test, "--exact", "--nocapture", "--test-threads=1"])
            .env("ML_CONFINE_TEST_STAGE", &self.root);
        outer
    }

    /// Runs the same test again as a descendant inside the namespace.
    pub fn spawn_descendant(&self) -> Child {
        Command::new(env::current_exe().unwrap())
            .args([&self.test, "--exact", "--nocapture", "--test-threads=1"])
            .env("ML_TEST_DETACHED", "1")
            .spawn()
            .unwrap()
    }

    /// Runs the confined side and fails if it does.
    pub fn holds(&self, policy: &Value) -> String {
        self.holds_with(self.inside(self.confine(policy)))
    }

    pub fn holds_with(&self, command: Command) -> String {
        let output = output(command);
        let (stdout, stderr) = texts(&output);
        assert_eq!(output.status.code(), Some(HELD), "{stdout}\n{stderr}");
        stdout
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !Stage::is_inside() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

/// The program under test: ML_CONFINE says where it is if it was built elsewhere.
pub fn program() -> OsString {
    env::var_os("ML_CONFINE").unwrap_or_else(|| env!("CARGO_BIN_EXE_ml-confine").into())
}

/// Runs a command until it and everything that holds its output has ended.
pub fn output(mut command: Command) -> Output {
    use std::process::Stdio;
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    ended(command.spawn().unwrap())
}

/// Waits for a child and for everything else that holds its output.
pub fn ended(child: Child) -> Output {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(child.wait_with_output()));
    let output = receiver.recv_timeout(PATIENCE);
    output.expect("something is still running").unwrap()
}

pub fn texts(output: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (text(&output.stdout), text(&output.stderr))
}

/// Checks that ml-confine refused to run the command, and returns the reason.
pub fn refused(output: &Output, code: i32) -> String {
    let (stdout, stderr) = texts(output);
    assert_eq!(output.status.code(), Some(code), "{stdout}\n{stderr}");
    assert_eq!(stdout, "", "the command ran");
    let reason = stderr.strip_prefix("ml-confine: ").expect(&stderr);
    assert_eq!(reason.lines().count(), 1, "{reason}");
    reason.to_owned()
}

/// Makes a system call. Returns its value or the number of the error.
#[allow(unsafe_code)]
pub fn call<const N: usize>(number: libc::c_long, arguments: [usize; N]) -> Result<usize, i32> {
    let mut all = [0; 6];
    all[..N].copy_from_slice(&arguments);
    let [a, b, c, d, e, f] = all;
    // SAFETY: the tests pass numbers, and pointers to values that they keep until the call
    // has returned.
    let result = unsafe { libc::syscall(number, a, b, c, d, e, f) };
    usize::try_from(result).map_err(|_| io::Error::last_os_error().raw_os_error().unwrap())
}

/// The error number of an operation that must fail.
#[track_caller]
pub fn errno<T>(result: io::Result<T>) -> i32 {
    match result {
        Ok(_) => panic!("this must fail"),
        Err(error) => error.raw_os_error().unwrap_or_else(|| panic!("{error}")),
    }
}

/// A path as system calls take it.
pub fn c_path(path: impl AsRef<Path>) -> CString {
    CString::new(path.as_ref().as_os_str().as_bytes()).unwrap()
}

pub fn address(text: &CStr) -> usize {
    text.as_ptr().addr()
}

/// Hold the pipe past the test deadline. Even a failed test leaves no permanent sleeper.
pub fn sleep_past_deadline() -> ! {
    thread::sleep(PATIENCE * 2);
    process::exit(1)
}
