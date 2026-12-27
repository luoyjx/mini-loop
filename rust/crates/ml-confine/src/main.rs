//! Runs one shell command confined on Linux. Usable without the other crates.
//!
//! ```text
//! ml-confine --policy '{"version":1,"writable_roots":["/w"],"unreadable_roots":[],"allow_network":false}' -- /bin/sh -c '<command>'
//! ml-confine --check
//! ```
//!
//! A command gets a private process tree, /dev and /proc. Host file writes are
//! restricted to the writable roots. Reads are broad except for existing paths
//! listed as unreadable, including aliases in the mount table. Use a trusted
//! workspace and stable roots. A different hard link or a copy is a separate
//! path. Protect the parent directory to cover files created during execution.
//!
//! Standard streams must be pipes, terminals or /dev/null. A file supplied as
//! input is reopened within the restricted view. The caller must provide a safe
//! environment. CPU, memory and process limits are the caller's responsibility.
//!
//! Exit codes: 64 if the arguments or the policy are wrong, 69 if this machine cannot
//! confine the command, 126 and 127 if the command cannot be started or found, otherwise
//! its status, which is 128 plus the number of the signal that ended it. A command that
//! cannot be confined is never run.

#[cfg(target_os = "linux")]
mod linux;
mod mounts;
mod policy;

use std::ffi::OsString;
use std::io::{self, Write};
use std::process::{Command, ExitCode};
use std::{env, fmt};

use policy::Policy;

#[cfg(target_os = "linux")]
use linux::run;

const USAGE: &str = "usage: ml-confine --policy '<json>' -- <program> [<argument>...], or \
                     ml-confine --check";

/// Why the command was not run, and the exit code that stands for it.
#[derive(Debug, PartialEq)]
struct Refusal {
    code: u8,
    reason: String,
}

impl Refusal {
    /// The caller asked for something that makes no sense.
    fn wrong(reason: impl Into<String>) -> Refusal {
        let reason = reason.into();
        Refusal { code: 64, reason }
    }

    /// This machine cannot do what the caller asked for.
    fn unavailable(reason: impl fmt::Display) -> Refusal {
        let reason = format!("cannot confine a command here: {reason}");
        Refusal { code: 69, reason }
    }

    /// Tells the caller, and returns the exit code.
    fn report(&self) -> u8 {
        // There is nobody left to tell if this fails, and the exit code still stands.
        let _ = writeln!(io::stderr(), "ml-confine: {}", self.reason);
        self.code
    }
}

/// What the program was asked to do.
#[derive(Debug)]
enum Request {
    Check,
    Run(Policy, Box<Command>),
}

impl Request {
    fn parse(arguments: &[OsString]) -> Result<Request, Refusal> {
        match arguments {
            [check] if check == "--check" => Ok(Request::Check),
            [option, policy, end, program, arguments @ ..]
                if option == "--policy" && end == "--" =>
            {
                let policy = policy.to_str().ok_or("it is not UTF-8".to_owned());
                let policy = policy
                    .and_then(Policy::parse)
                    .map_err(|reason| Refusal::wrong(format!("wrong policy: {reason}")))?;
                let mut command = Command::new(program);
                command.args(arguments);
                Ok(Request::Run(policy, Box::new(command)))
            }
            _ => Err(Refusal::wrong(USAGE)),
        }
    }

    fn serve(self) -> Result<u8, Refusal> {
        match self {
            Request::Run(policy, command) => run(&policy.plan()?, *command),
            Request::Check => check().map_err(|error| Refusal { code: 69, ..error }),
        }
    }
}

/// Runs a command that only shows that commands can be run.
fn check() -> Result<u8, Refusal> {
    // Where the caller happens to be does not matter.
    env::set_current_dir("/").map_err(Refusal::unavailable)?;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "echo > /dev/null"]);
    match run(&Policy::default().plan()?, command)? {
        0 => Ok(0),
        code => Err(Refusal::unavailable(format!(
            "the test command ended with {code}"
        ))),
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_: &policy::Plan, _: Command) -> Result<u8, Refusal> {
    Err(Refusal::unavailable("this is not Linux"))
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    let served = Request::parse(&arguments).and_then(Request::serve);
    ExitCode::from(served.unwrap_or_else(|refusal| refusal.report()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    const POLICY: &str =
        r#"{"version":1,"writable_roots":[],"unreadable_roots":[],"allow_network":false}"#;

    fn parse(arguments: &[&str]) -> Result<Request, Refusal> {
        let arguments: Vec<OsString> = arguments.iter().map(OsString::from).collect();
        Request::parse(&arguments)
    }

    #[test]
    fn the_command_is_taken_as_it_is() {
        // The arguments of the command are not UTF-8 and look like options.
        let bytes = OsString::from_vec(vec![0xff, b'\n']);
        let mut arguments: Vec<OsString> = ["--policy", POLICY, "--", "/bin/sh", "--", "--check"]
            .map(OsString::from)
            .into();
        arguments.push(bytes.clone());
        let Ok(Request::Run(policy, command)) = Request::parse(&arguments) else {
            panic!("refused");
        };
        assert_eq!(policy, Policy::default());
        assert_eq!(command.get_program(), "/bin/sh");
        let expected = ["--".into(), "--check".into(), bytes];
        assert!(
            command
                .get_args()
                .eq(expected.iter().map(OsString::as_os_str))
        );
        assert!(matches!(parse(&["--check"]), Ok(Request::Check)));
    }

    #[test]
    fn other_arguments_are_refused() {
        for arguments in [
            &[][..],
            &["--help"],
            &["--check", "--check"],
            &["--policy"],
            &["--policy", POLICY],
            &["--policy", POLICY, "--"],
            &["--policy", POLICY, "/bin/sh"],
            &["--policy", POLICY, "/bin/sh", "--"],
            &["--policy", "--", "/bin/sh"],
            &["--", "/bin/sh"],
            &["/bin/sh"],
            &["--check", "--", "/bin/sh"],
            &["--policy", POLICY, "--check", "--", "/bin/sh"],
        ] {
            assert_eq!(
                parse(arguments).unwrap_err(),
                Refusal::wrong(USAGE),
                "{arguments:?}"
            );
        }
        let refusal = parse(&["--policy", "{}", "--", "/bin/sh"]).unwrap_err();
        assert_eq!(refusal, Refusal::wrong("wrong policy: version is missing"));
        let bytes = [
            b"--policy".to_vec(),
            vec![b'{', 0xff],
            b"--".to_vec(),
            b"sh".to_vec(),
        ];
        let refusal = Request::parse(&bytes.map(OsString::from_vec)).unwrap_err();
        assert_eq!(refusal, Refusal::wrong("wrong policy: it is not UTF-8"));
    }
}
