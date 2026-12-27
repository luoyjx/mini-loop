//! How shell commands are confined.
//!
//! Two backends confine for real: `sandbox-exec`, a part of macOS, and `ml-confine`, a
//! program of this repository for Linux. Both let a command read everything except a list of
//! protected paths, write only below a list of roots, and use the network only if that is
//! allowed. Neither limits processor time, memory or the number of processes.

use std::env;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::slice;
use std::sync::Arc;
use std::time::Duration;

use ml_protocol::{CancelToken, Json, Style, object, text};

use crate::path::{self, message, os_error};
use crate::process;

const SHELL: &str = "/bin/sh";
/// Never looked up in `PATH`, and neither is `ml-confine`: a command in a workspace may have
/// changed what is found there.
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";
/// How long `ml-confine --check` may take.
const CHECK_TIME: Duration = Duration::from_secs(10);

/// Something that confines shell commands, or says that it does not.
pub trait Sandbox: fmt::Debug + Send + Sync {
    /// Whether commands are really confined. A new backend has to answer this itself.
    fn confined(&self) -> bool;

    /// The program and its arguments that run `command` with `/bin/sh`.
    fn argv(&self, command: &str) -> Vec<String>;

    /// The same confinement for another workspace. A sandbox that still allows writing to
    /// the previous one denies every write in the new one.
    ///
    /// Where that is impossible the result is [`Unavailable`], which does not confine.
    /// [`Workspace::open`](crate::Workspace::open) refuses such a change.
    fn for_workspace(&self, workspace: &Path) -> Arc<dyn Sandbox>;

    /// What it does, for the posture report and the system prompt.
    fn describe(&self) -> String;

    /// The name of the backend, as the other runtimes report it.
    fn kind(&self) -> &'static str;
}

/// Runs commands on the host. For callers who are trusted.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unconfined;

impl Sandbox for Unconfined {
    fn confined(&self) -> bool {
        false
    }

    fn argv(&self, command: &str) -> Vec<String> {
        shell(command).to_vec()
    }

    fn for_workspace(&self, _workspace: &Path) -> Arc<dyn Sandbox> {
        Arc::new(*self)
    }

    fn describe(&self) -> String {
        "none (host execution)".to_owned()
    }

    fn kind(&self) -> &'static str {
        "NullSandbox"
    }
}

/// Runs commands on the host as well, but knows why it cannot do better here.
#[derive(Clone, Debug)]
pub struct Unavailable {
    /// Why.
    pub reason: String,
}

impl Sandbox for Unavailable {
    fn confined(&self) -> bool {
        false
    }

    fn argv(&self, command: &str) -> Vec<String> {
        shell(command).to_vec()
    }

    fn for_workspace(&self, _workspace: &Path) -> Arc<dyn Sandbox> {
        Arc::new(self.clone())
    }

    fn describe(&self) -> String {
        format!("unavailable: {}", self.reason)
    }

    fn kind(&self) -> &'static str {
        "UnavailableSandbox"
    }
}

/// What a confined command may touch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Directories besides the workspace that it may write to.
    pub also_writable: Vec<PathBuf>,
    /// Files and directories that it may not read.
    pub unreadable: Vec<PathBuf>,
    /// Whether it has access to the network.
    pub allow_network: bool,
}

/// The best confinement that this machine has: Seatbelt on macOS, `ml-confine` on Linux.
/// Returns [`Unavailable`] if there is none.
///
/// The program `ml-confine` is the one that the variable `MINILOOP_CONFINE` names, or the
/// first one that exists beside the running program, in `/usr/local/bin` and in `/usr/bin`.
/// It is asked to try itself out.
pub fn detect(workspace: &Path, limits: Limits) -> Arc<dyn Sandbox> {
    let sandbox = Host::this().sandbox(workspace, &limits);
    sandbox.unwrap_or_else(|reason| Arc::new(Unavailable { reason }))
}

/// Where people keep credentials that a shell in a workspace has no business reading.
pub fn credential_paths(home: &Path) -> Vec<PathBuf> {
    let paths = [
        ".ssh",
        ".aws",
        ".gnupg",
        ".kube",
        ".config/gcloud",
        ".netrc",
        ".docker/config.json",
        ".config/gh",
    ];
    paths.iter().map(|path| home.join(path)).collect()
}

/// What the choice of a backend depends on.
struct Host {
    system: &'static str,
    has_seatbelt: bool,
    /// Where the operator says that `ml-confine` is.
    named: Option<PathBuf>,
    /// Where it is looked for otherwise.
    places: Vec<PathBuf>,
    home: Option<PathBuf>,
}

impl Host {
    fn this() -> Host {
        let beside = || Some(env::current_exe().ok()?.parent()?.join("ml-confine"));
        let installed = ["/usr/local/bin/ml-confine", "/usr/bin/ml-confine"];
        Host {
            system: env::consts::OS,
            has_seatbelt: Path::new(SANDBOX_EXEC).exists(),
            named: env::var_os("MINILOOP_CONFINE")
                .filter(|named| !named.is_empty())
                .map(PathBuf::from),
            places: beside()
                .into_iter()
                .chain(installed.map(PathBuf::from))
                .collect(),
            home: env::home_dir(),
        }
    }

    fn sandbox(&self, workspace: &Path, limits: &Limits) -> Result<Arc<dyn Sandbox>, String> {
        let scope = || Scope::new(&[workspace.to_owned()], limits, self.home.as_deref());
        match self.system {
            "macos" if self.has_seatbelt => Ok(Arc::new(Seatbelt(scope()?))),
            "macos" => Err(format!("{SANDBOX_EXEC} is missing on this macOS host")),
            "linux" => {
                // The order matters: a program that a command could have replaced is
                // refused by `new`, and must not be run.
                let confine = Confine::new(self.find_confine()?, scope()?)?;
                confine.check()?;
                Ok(Arc::new(confine))
            }
            other => Err(format!(
                "there is no backend for {other}: Seatbelt needs macOS and ml-confine needs \
                 Linux, so confinement needs a container"
            )),
        }
    }

    fn find_confine(&self) -> Result<&Path, String> {
        let places = match &self.named {
            Some(named) if !named.is_absolute() => {
                return Err(format!(
                    "MINILOOP_CONFINE must be an absolute path, not {}",
                    named.display()
                ));
            }
            Some(named) => slice::from_ref(named),
            None => &self.places,
        };
        if let Some(place) = places.iter().find(|place| place.is_file()) {
            return Ok(place);
        }
        let places: Vec<_> = places.iter().map(|it| it.display().to_string()).collect();
        Err(format!(
            "ml-confine, which confines commands on Linux, is not at {}; install it, name its \
             absolute path in MINILOOP_CONFINE, or use a container",
            places.join(" or ")
        ))
    }
}

/// What a confined command may touch, with every path resolved: the system compares paths
/// without symbolic links.
#[derive(Clone, Debug)]
struct Scope {
    /// The workspace first.
    writable: Vec<String>,
    /// Those of them that stay writable in another workspace.
    also_writable: Vec<String>,
    unreadable: Vec<String>,
    allow_network: bool,
}

impl Scope {
    fn new(roots: &[PathBuf], limits: &Limits, home: Option<&Path>) -> Result<Scope, String> {
        let resolved = |paths: &[PathBuf]| -> Result<Vec<String>, String> {
            paths.iter().map(|path| resolved(path, home)).collect()
        };
        let mut scope = Scope {
            writable: resolved(roots)?,
            also_writable: resolved(&limits.also_writable)?,
            unreadable: resolved(&limits.unreadable)?,
            allow_network: limits.allow_network,
        };
        for path in &scope.also_writable {
            if !scope.writable.contains(path) {
                scope.writable.push(path.clone());
            }
        }
        for at in 0..scope.writable.len() {
            // One inside a root is writable already. As a root of its own it would be
            // resolved again for the next sandbox, after a command may have put a symbolic
            // link in its place.
            if let Some(registration) = worktree_registration(&scope.writable[at])
                && !scope.can_write(&registration.join("gitdir"))
                && let Some(shared) = registration.ancestors().nth(2).and_then(Path::to_str)
            {
                scope.writable.push(shared.to_owned());
            }
        }
        Ok(scope)
    }

    fn for_workspace(&self, workspace: &Path) -> Result<Scope, String> {
        let paths = |paths: &[String]| paths.iter().map(PathBuf::from).collect();
        let limits = Limits {
            also_writable: paths(&self.also_writable),
            unreadable: paths(&self.unreadable),
            allow_network: self.allow_network,
        };
        Scope::new(&[workspace.to_owned()], &limits, None)
    }

    fn can_write(&self, path: &Path) -> bool {
        self.writable.iter().any(|root| path.starts_with(root))
    }

    fn describe(&self, backend: &str) -> String {
        let unreadable = if self.unreadable.is_empty() {
            "none".to_owned()
        } else {
            self.unreadable.join(", ")
        };
        let network = if self.allow_network {
            "allowed"
        } else {
            "denied"
        };
        format!(
            "{backend} (write: {}; no-read: {unreadable}; network {network})",
            self.writable.join(", ")
        )
    }
}

/// `path` as the backends need it. A `~` at the beginning stands for the home directory: a
/// protected path that nobody expands would protect nothing.
fn resolved(path: &Path, home: Option<&Path>) -> Result<String, String> {
    let expanded = match (path.strip_prefix("~"), home) {
        (Ok(rest), Some(home)) => home.join(rest),
        _ => path.to_owned(),
    };
    let absolute = std::path::absolute(&expanded).map_err(|error| os_error(&error, path))?;
    let resolved = path::resolve(&absolute)?.into_os_string().into_string();
    resolved.map_err(|path| format!("the path {} is not UTF-8", path.display()))
}

/// Only a Git registration outside the writable roots can attest to a worktree.
/// Check the reciprocal path literally, without following a substitute marker.
fn worktree_registration(workspace: &str) -> Option<PathBuf> {
    let marker = Path::new(workspace).join(".git");
    let content = read_link_file(&marker)?;
    let place = content.strip_prefix("gitdir: ")?;
    if place.is_empty() {
        return None;
    }
    let own = std::fs::canonicalize(Path::new(workspace).join(place)).ok()?;
    own.to_str()?;
    let worktrees = own.parent()?;
    if worktrees.file_name()? != "worktrees" || worktrees.parent()?.file_name()? != ".git" {
        return None;
    }
    let registered = read_link_file(&own.join("gitdir"))?;
    let registered = if Path::new(&registered).is_absolute() {
        PathBuf::from(registered)
    } else {
        path::normalized(&own.join(registered))
    };
    (registered.as_os_str() == marker.as_os_str()).then_some(own)
}

fn read_link_file(path: &Path) -> Option<String> {
    const LIMIT: u64 = 8192;
    let file = path::open(path).ok()?;
    let mut content = String::new();
    let size = file.take(LIMIT + 1).read_to_string(&mut content).ok()?;
    (size <= LIMIT as usize).then(|| content.trim_end_matches(['\r', '\n']).to_owned())
}

fn shell(command: &str) -> [String; 3] {
    [SHELL, "-c", command].map(str::to_owned)
}

/// Confinement by `sandbox-exec`.
#[derive(Clone, Debug)]
struct Seatbelt(Scope);

/// Everything is forbidden that is not allowed. This is what a shell and common build tools
/// need to work at all.
const BASE_POLICY: &str = r#"(version 1)
(deny default)

; child processes inherit this policy
(allow process-exec)
(allow process-fork)
(allow signal (target same-sandbox))
(allow process-info* (target same-sandbox))

; a process that cannot write /dev/null cannot redirect output
(allow file-write-data
  (require-all
    (path "/dev/null")
    (vnode-type CHARACTER-DEVICE)))

; machine facts: without these, tooling that probes the CPU or hostname fails
(allow sysctl-read)
(allow mach-lookup)
(allow ipc-posix-sem)
(allow user-preference-read)

; interactive tools expect a tty
(allow pseudo-tty)
(allow file-read* file-write* file-ioctl (literal "/dev/ptmx"))
"#;

const NETWORK_POLICY: &str = "
(allow network-outbound)
(allow network-inbound)
(allow system-socket)
";

impl Sandbox for Seatbelt {
    fn confined(&self) -> bool {
        true
    }

    fn argv(&self, command: &str) -> Vec<String> {
        let scope = &self.0;
        // Paths are handed over as parameters. Inside the text of the policy, one that
        // contains policy syntax could change it.
        let parameters = |prefix: &str, paths: &[String]| -> Vec<(String, String)> {
            let named = paths.iter().enumerate();
            named
                .map(|(at, path)| (format!("{prefix}_{at}"), path.clone()))
                .collect()
        };
        let unreadable = parameters("NOREAD", &scope.unreadable);
        let writable = parameters("WRITE", &scope.writable);
        let reads = if unreadable.is_empty() {
            "; reads allowed\n(allow file-read*)".to_owned()
        } else {
            // `subpath` alone would not cover the path itself.
            let clauses: Vec<String> = unreadable
                .iter()
                .map(|(key, _)| {
                    format!(
                        "(require-not (literal (param \"{key}\"))) \
                         (require-not (subpath (param \"{key}\")))"
                    )
                })
                .collect();
            format!(
                "; reads allowed except the protected roots\n\
                 (allow file-read* (require-all {} ))",
                clauses.join(" ")
            )
        };
        let clauses: Vec<String> = writable
            .iter()
            .map(|(key, _)| format!("(subpath (param \"{key}\"))"))
            .collect();
        let writes = format!(
            "; writes confined to the declared roots\n(allow file-write* {})",
            clauses.join(" ")
        );
        let mut policy = vec![BASE_POLICY, &reads, &writes];
        if scope.allow_network {
            policy.push(NETWORK_POLICY);
        }

        let mut argv = vec![SANDBOX_EXEC.to_owned(), "-p".to_owned(), policy.join("\n")];
        for (key, path) in unreadable.iter().chain(&writable) {
            argv.extend(["-D".to_owned(), format!("{key}={path}")]);
        }
        argv.extend(shell(command));
        argv
    }

    fn for_workspace(&self, workspace: &Path) -> Arc<dyn Sandbox> {
        match self.0.for_workspace(workspace) {
            Ok(scope) => Arc::new(Seatbelt(scope)),
            Err(reason) => Arc::new(Unavailable { reason }),
        }
    }

    fn describe(&self) -> String {
        self.0.describe("seatbelt")
    }

    fn kind(&self) -> &'static str {
        "SeatbeltSandbox"
    }
}

/// Confinement by `ml-confine`.
#[derive(Clone, Debug)]
struct Confine {
    program: PathBuf,
    scope: Scope,
}

impl Confine {
    /// Refuses a program that a command could replace: the next one would not be confined.
    fn new(program: &Path, scope: Scope) -> Result<Confine, String> {
        let parent = program.parent().ok_or("missing program directory")?;
        let named = path::resolve(parent)?.join(program.file_name().ok_or("missing program name")?);
        let resolved = path::resolve(&named)?;
        if scope.can_write(&named) || scope.can_write(&resolved) {
            return Err(format!(
                "{} is inside a writable root, where the commands it confines could replace it",
                program.display()
            ));
        }
        Ok(Confine {
            program: resolved,
            scope,
        })
    }

    /// Lets the program confine a command of its own, to see whether this host allows it.
    fn check(&self) -> Result<(), String> {
        let program = self.program.display();
        let mut command = Command::new(&self.program);
        // It has no use for the credentials in this environment.
        command.arg("--check").env_clear();
        command.env("PATH", env::var_os("PATH").unwrap_or_default());
        let finished = process::run(command, CHECK_TIME, 10_000, &CancelToken::new())
            .map_err(|error| format!("{program} cannot be started: {}", message(&error)))?;
        let (status, said) = match finished {
            Some(finished) if finished.overflowed => {
                return Err(format!("{program} --check exceeded the diagnostic limit"));
            }
            Some(finished) if !finished.timed_out => (finished.exit_code, finished.stderr),
            _ => {
                return Err(format!(
                    "{program} --check did not finish within {} seconds",
                    CHECK_TIME.as_secs()
                ));
            }
        };
        if status == Some(0) {
            return Ok(());
        }
        let said = text::words(&said).collect::<Vec<_>>().join(" ");
        let said = match said.strip_prefix("ml-confine: ").unwrap_or(&said) {
            "" => format!(
                "it ended with status {} and no message",
                status.unwrap_or(-1)
            ),
            said => said.to_owned(),
        };
        Err(format!(
            "{program} cannot confine commands on this host: {said}"
        ))
    }
}

impl Sandbox for Confine {
    fn confined(&self) -> bool {
        true
    }

    fn argv(&self, command: &str) -> Vec<String> {
        let policy = object! {
            "version" => 1_i64,
            "writable_roots" => self.scope.writable.iter().collect::<Json>(),
            "unreadable_roots" => self.scope.unreadable.iter().collect::<Json>(),
            "allow_network" => self.scope.allow_network,
        };
        let mut argv = vec![
            self.program.display().to_string(),
            "--policy".to_owned(),
            policy.write(Style::COMPACT),
            "--".to_owned(),
        ];
        argv.extend(shell(command));
        argv
    }

    fn for_workspace(&self, workspace: &Path) -> Arc<dyn Sandbox> {
        let scope = self.scope.for_workspace(workspace);
        match scope.and_then(|scope| Confine::new(&self.program, scope)) {
            Ok(confine) => Arc::new(confine),
            Err(reason) => Arc::new(Unavailable { reason }),
        }
    }

    fn describe(&self) -> String {
        self.scope.describe("confine")
    }

    fn kind(&self) -> &'static str {
        "ConfineSandbox"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};
    use std::fs;
    use std::os::unix::fs::symlink;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir = env::temp_dir().join(format!("ml-scope-{}", ml_protocol::ids::random_hex(8)));
            fs::create_dir(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_reciprocal_git_markers_grant_the_shared_directory() {
        let contract = fixture("sandbox");
        let cases = contract.list("markers");
        assert!(cases.len() >= 21);
        for case in cases {
            let dir = Scratch::new();
            let here = dir.0.to_str().unwrap();
            let expand = |s: &str| s.replace("<ROOT>", here);
            let root = dir.0.join("workspace");
            fs::create_dir(&root).unwrap();
            for entry in ["files", "links"] {
                for (name, value) in case.map(entry).iter() {
                    let path = PathBuf::from(expand(name));
                    assert!(path.starts_with(&dir.0));
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    let data = expand(value.as_str().unwrap());
                    if entry == "files" {
                        fs::write(path, data).unwrap();
                    } else {
                        symlink(data, path).unwrap();
                    }
                }
            }
            let scope = Scope::new(&[root], &Limits::default(), None).unwrap();
            let expected: Vec<_> = case
                .list("writable")
                .iter()
                .map(|p| expand(p.as_str().unwrap()))
                .collect();
            assert_eq!(scope.writable, expected, "{}", case.text("name"));
        }
    }

    #[test]
    fn helper_must_remain_out_of_reach_after_rebinding() {
        let dir = Scratch::new();
        let root = dir.0.join("work");
        fs::create_dir(&root).unwrap();
        let installed = dir.0.join("ml-confine");
        fs::write(&installed, "").unwrap();
        symlink(&installed, root.join("link")).unwrap();
        symlink(&root, dir.0.join("alias")).unwrap();
        let scope = Scope::new(std::slice::from_ref(&root), &Limits::default(), None).unwrap();
        assert!(Confine::new(&dir.0.join("alias/link"), scope.clone()).is_err());
        let helper = Confine::new(&installed, scope).unwrap();
        assert!(!helper.for_workspace(&dir.0).confined());
    }
}
