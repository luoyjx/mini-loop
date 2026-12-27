//! Running one shell command to its end, or to the end of its time.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ml_policy::gate::is_denied;
use ml_protocol::{CancelToken, Cancelled, Masked, Object, Secrets, object, text};

use crate::path::os_error;
use crate::sandbox::Sandbox;
use crate::{OUTPUT_CAP, capped, process};

/// The most characters that are kept of the output of one command, both streams together. A
/// command that writes more is ended: its time limit alone would let it fill the memory.
pub(crate) const CAPTURE_LIMIT: usize = 5_000_000;

/// What became of a command. Every text in it is masked.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandResult {
    /// What it wrote to standard output.
    pub stdout: Masked<String>,
    /// What it wrote to standard error.
    pub stderr: Masked<String>,
    /// Its exit status; negative for a signal. `None` if it never ran.
    pub exit_code: Option<i32>,
    /// Whether it ran out of time.
    pub timed_out: bool,
    /// Whether it wrote more than is kept, and was ended for that.
    pub overflowed: bool,
    /// How long it ran.
    pub duration_ms: u64,
    /// What went wrong apart from the command itself, as the model is told.
    pub error: Option<String>,
    /// Standard output followed by standard error, masked as one text: a secret may be
    /// split between the two. `None` if it never ran.
    pub projection: Option<Masked<String>>,
}

impl CommandResult {
    /// The result of a command that never ran. `error` is what the model is told.
    pub(crate) fn failed(error: String, started: Instant) -> CommandResult {
        CommandResult {
            stdout: Masked::literal(""),
            stderr: Masked::literal(""),
            exit_code: None,
            timed_out: false,
            overflowed: false,
            duration_ms: milliseconds_since(started),
            error: Some(error),
            projection: None,
        }
    }

    /// The text that the model gets, at most about [`OUTPUT_CAP`](crate::OUTPUT_CAP)
    /// characters. Its end is kept, because that is where a command says how it went.
    pub fn render(&self) -> String {
        self.render_with(CAPTURE_LIMIT)
    }

    fn render_with(&self, capture_limit: usize) -> String {
        let output = capped(&self.output(), true);
        let mut parts = Vec::new();
        if !output.is_empty() {
            parts.push(output);
            if self.overflowed {
                parts.push(format!(
                    "[output exceeded {} bytes; capture stopped and the command was ended]",
                    text::commas(capture_limit as u64)
                ));
            }
        }
        match (&self.error, self.exit_code) {
            (Some(error), _) => parts.push(error.clone()),
            (None, Some(code)) if code != 0 && !self.overflowed => {
                parts.push(format!("(exit {code})"));
            }
            (None, _) if parts.is_empty() => parts.push("(no output)".to_owned()),
            (None, _) => {}
        }
        parts.join("\n")
    }

    /// The whole output if [`render`](Self::render) had to shorten it.
    pub fn shortened(&self) -> Option<Masked<String>> {
        if self.error.is_some() && self.projection.is_none() {
            // It never ran.
            return None;
        }
        let output = self.output();
        // The parts of a masked text need no masking, but there is no other way to say so.
        (text::len(&output) > OUTPUT_CAP).then(|| Secrets::default().mask(&output))
    }

    /// Everything that the command wrote, without the white space around it.
    fn output(&self) -> Cow<'_, str> {
        match &self.projection {
            Some(projection) => Cow::Borrowed(text::strip(projection)),
            None => {
                let both = [self.stdout.as_str(), self.stderr.as_str()].concat();
                Cow::Owned(text::strip(&both).to_owned())
            }
        }
    }

    /// The result as clients and the log get it.
    pub fn to_json(&self) -> Object {
        object! {
            "exit_code" => self.exit_code.map(i64::from),
            "timed_out" => self.timed_out,
            "overflowed" => self.overflowed,
            "duration_ms" => self.duration_ms,
        }
    }
}

/// Where and how commands run.
#[derive(Clone, Debug)]
pub(crate) struct Shell {
    pub(crate) directory: PathBuf,
    pub(crate) sandbox: Arc<dyn Sandbox>,
    pub(crate) secrets: Secrets,
    pub(crate) timeout: Duration,
    /// How many characters of output are kept.
    pub(crate) capture_limit: usize,
}

impl Shell {
    pub(crate) fn run(
        &self,
        command: &str,
        cancel: &CancelToken,
    ) -> Result<CommandResult, Cancelled> {
        let started = Instant::now();
        let failed = |error: &str| Ok(CommandResult::failed(error.to_owned(), started));
        if is_denied(command) {
            return failed("Error: Dangerous command blocked");
        }
        if command.contains('\0') {
            return failed("Error: embedded null byte");
        }
        let argv = self.sandbox.argv(command);
        let [program, arguments @ ..] = argv.as_slice() else {
            return failed("Error: the sandbox names no program");
        };
        let mut child = Command::new(program);
        child.args(arguments).current_dir(&self.directory);
        // A command gets the credentials that it names, and no others.
        for name in self.secrets.names() {
            child.env_remove(name);
        }
        child.envs(self.secrets.for_command(command));
        // Never give server access to a tool, even when an embedder supplied
        // a custom secret registry or the environment contains non-UTF-8 data.
        child.env_remove("MINILOOP_API_TOKEN");
        child.env_remove("MINILOOP_API_TOKENS");
        // The decision provider key and stdio server launch arguments belong to
        // the host. A model-supplied variable reference cannot opt into them.
        child.env_remove("TYPESAFE_API_KEY");
        child.env_remove("MINILOOP_MCP_SERVERS");

        let finished = match process::run(child, self.timeout, self.capture_limit, cancel) {
            Ok(Some(finished)) => finished,
            Ok(None) => return Err(Cancelled),
            Err(error) => {
                let culprit: &Path = if self.directory.is_dir() {
                    Path::new(program)
                } else {
                    &self.directory
                };
                let said = format!("Error: {}", os_error(&error, culprit));
                return failed(&self.secrets.mask(&said));
            }
        };
        let projection = self
            .secrets
            .mask(&[finished.stdout.as_str(), &finished.stderr].concat());
        let mut stdout = self.secrets.mask(&finished.stdout);
        let mut stderr = self.secrets.mask(&finished.stderr);
        if *projection != [stdout.as_str(), stderr.as_str()].concat() {
            // A secret was split between the two, and either part alone would show it.
            (stdout, stderr) = (projection.clone(), Masked::literal(""));
        }
        let timeout = || format!("Error: Timeout ({}s)", self.timeout.as_secs_f64());
        Ok(CommandResult {
            stdout,
            stderr,
            exit_code: finished.exit_code,
            timed_out: finished.timed_out,
            overflowed: finished.overflowed,
            duration_ms: milliseconds_since(started),
            error: finished.timed_out.then(timeout),
            projection: Some(projection),
        })
    }
}

fn milliseconds_since(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}
