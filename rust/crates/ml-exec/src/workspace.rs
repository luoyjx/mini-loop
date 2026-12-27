//! One directory, and what tool calls do in it.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ml_policy::Admitted;
use ml_protocol::text::{self, commas};
use ml_protocol::{CancelToken, Cancelled, Masked, Secrets};

use crate::decode::{self, Decoder};
use crate::glob::Matches;
use crate::path::{self, os_error, reason};
use crate::sandbox::Sandbox;
use crate::shell::{CAPTURE_LIMIT, CommandResult, Shell};
use crate::{OUTPUT_CAP, arguments, capped};

/// The most characters of a file that are read in one call, and the size in bytes up to which
/// a file can be edited. Otherwise one large file could use up the memory.
const READ_LIMIT: usize = 2_000_000;

/// The last line of a list of matches that is not complete.
const MORE_MATCHES: &str = "... (matches truncated)";

/// A directory that tool calls work in. Clones work in the same one.
#[derive(Clone, Debug)]
pub struct Workspace {
    shell: Shell,
}

/// The answer to a call of a file tool. The error is what the model is told, without the
/// `Error: ` before it.
pub type Answer = Result<String, String>;

/// An immutable, admitted shell invocation, bound to its original sandbox.
pub struct PreparedCommand {
    workspace: Workspace,
    command: String,
}
impl PreparedCommand {
    /// Consume the invocation exactly once, using the same limits as foreground bash.
    pub fn run(self, cancel: &CancelToken) -> Result<CommandResult, Cancelled> {
        self.workspace.shell.run(&self.command, cancel)
    }
}

impl Workspace {
    /// Capture a shell invocation for a worker, without exposing a raw shell API.
    pub fn prepare_bash(&self, call: &Admitted) -> Result<PreparedCommand, String> {
        let [command] = arguments::texts(
            call,
            "bash",
            ["command"],
            &["run_in_background", "approval_prefix"],
        )?;
        Ok(PreparedCommand {
            workspace: self.clone(),
            command: command.into(),
        })
    }

    /// Uses `root`, which is created if it does not exist. The sandbox is bound to it.
    ///
    /// It is an error if `sandbox` confines commands but cannot do so here.
    pub fn open(
        root: &Path,
        bash_timeout: Duration,
        secrets: Secrets,
        sandbox: &dyn Sandbox,
    ) -> io::Result<Workspace> {
        let root = path::resolve(&std::path::absolute(root)?).map_err(io::Error::other)?;
        if root.to_str().is_none() {
            let why = "the path of a workspace has to be UTF-8";
            return Err(io::Error::new(ErrorKind::InvalidInput, why));
        }
        fs::create_dir_all(&root)?;
        let bound = sandbox.for_workspace(&root);
        if sandbox.confined() && !bound.confined() {
            return Err(io::Error::other(bound.describe()));
        }
        Ok(Workspace {
            shell: Shell {
                directory: root,
                sandbox: bound,
                secrets,
                timeout: bash_timeout,
                capture_limit: CAPTURE_LIMIT,
            },
        })
    }

    /// The directory, without symbolic links.
    pub fn root(&self) -> &Path {
        &self.shell.directory
    }

    /// How its commands are confined.
    pub fn sandbox(&self) -> &Arc<dyn Sandbox> {
        &self.shell.sandbox
    }

    /// Whether `path`, as a tool call gives it, lies inside.
    pub fn contains(&self, path: &str) -> bool {
        self.inside(path).is_ok()
    }

    /// Checks a recorded write during recovery. An unreadable or untrusted path
    /// gives no evidence. Do not follow a replacement symlink or block on a FIFO.
    pub fn matches_file(&self, path: &str, mut content: &[u8]) -> Option<bool> {
        let path = self.inside(path).ok()?;
        let mut file = match path::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(false),
            Err(_) => return None,
        };
        let mut chunk = [0; 8192];
        loop {
            let size = match file.read(&mut chunk) {
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                result => result.ok()?,
            };
            if size == 0 {
                return Some(content.is_empty());
            }
            let Some(rest) = content.strip_prefix(&chunk[..size]) else {
                return Some(false);
            };
            content = rest;
        }
    }

    /// Where `path` leads, if that is inside.
    fn inside(&self, path: &str) -> Result<PathBuf, String> {
        let resolved = path::resolve(&self.root().join(path))?;
        if resolved.starts_with(self.root()) {
            return Ok(resolved);
        }
        Err(format!(
            "Path escapes workspace: {path}. Paths are relative to the workspace root; an \
             absolute path only works when it points inside the workspace."
        ))
    }

    /// Keeps a file of the harness, as opposed to one of the project, and returns where it is.
    pub fn keep(&self, name: &str, text: &Masked<String>) -> io::Result<PathBuf> {
        let target = self.inside(name).map_err(io::Error::other)?;
        path::replace(&target, text.as_bytes()).map_err(io::Error::other)?;
        Ok(target)
    }

    /// Runs a `bash` call. A cancelled command is ended together with everything in its
    /// process group; whether it had an effect is then unknown, so there is no result.
    pub fn bash(&self, call: &Admitted, cancel: &CancelToken) -> Result<CommandResult, Cancelled> {
        let optional = ["run_in_background", "approval_prefix"];
        match arguments::texts(call, "bash", ["command"], &optional) {
            Ok([command]) => self.shell.run(command, cancel),
            Err(refusal) => {
                let error = format!("Error: {refusal}");
                Ok(CommandResult::failed(error, Instant::now()))
            }
        }
    }

    /// Runs a `read_file` call.
    pub fn read_file(&self, call: &Admitted) -> Answer {
        let [path] = arguments::texts(call, "read_file", ["path"], &["limit", "offset"])?;
        let limit = arguments::count(call, "limit")?;
        let offset = match call.input.str("offset") {
            Some("") => 0,
            _ => arguments::count(call, "offset")?.unwrap_or(0),
        };
        let path = self.inside(path)?;
        let file = path::open(&path).map_err(|error| os_error(&error, &path))?;
        let page = Page::read(file, offset).map_err(|error| reason(&error))?;
        if page.text.is_empty() && offset > 0 {
            return Ok(format!(
                "... (nothing at offset {offset}: the file ends after {} lines)",
                page.skipped
            ));
        }
        let mut lines = text::lines(&page.text);
        let limit = limit.and_then(|limit| usize::try_from(limit).ok());
        let more = lines.len().saturating_sub(limit.unwrap_or(usize::MAX));
        let note;
        if more > 0 {
            let cut = if page.is_cut { ", read truncated" } else { "" };
            note = format!("... ({more} more lines{cut})");
            lines.truncate(lines.len() - more);
            lines.push(&note);
        } else if page.is_cut {
            note = format!(
                "... (file exceeds {} characters from this offset; read further with a larger \
                 `offset`)",
                commas(READ_LIMIT as u64)
            );
            // Not at the end, which may be cut off below.
            lines.insert(0, &note);
        }
        Ok(capped(&lines.join("\n"), false))
    }

    /// Runs a `write_file` call. The file is replaced as a whole or not at all.
    pub fn write_file(&self, call: &Admitted) -> Answer {
        let [path, content] = arguments::texts(call, "write_file", ["path", "content"], &[])?;
        let target = self.inside(path)?;
        if target == self.root() {
            // Replacing it would begin with a temporary file beside it, which is outside.
            return Err(os_error(
                &io::Error::from_raw_os_error(libc::EISDIR),
                &target,
            ));
        }
        path::replace(&target, content.as_bytes())?;
        Ok(format!("Wrote {} bytes to {path}", text::len(content)))
    }

    /// Runs an `edit_file` call.
    pub fn edit_file(&self, call: &Admitted) -> Answer {
        let needed = ["path", "old_text", "new_text"];
        let [path, old, new] = arguments::texts(call, "edit_file", needed, &[])?;
        let target = self.inside(path)?;
        let file = path::open(&target).map_err(|error| os_error(&error, &target))?;
        let size = file.metadata().map_err(|error| reason(&error))?.len();
        let mut content = Vec::new();
        // One byte more than allowed shows that the file has grown in the meantime.
        file.take(READ_LIMIT as u64 + 1)
            .read_to_end(&mut content)
            .map_err(|error| reason(&error))?;
        let size = size.max(content.len() as u64);
        if size > READ_LIMIT as u64 {
            return Err(format!(
                "{path} is {} bytes; too large to edit in one pass (limit {}). Rewrite it with \
                 write_file.",
                commas(size),
                commas(READ_LIMIT as u64)
            ));
        }
        let content = decode::strict(&content)?;
        match content.matches(old).count() {
            0 => Err(format!(
                "Text not found in {path}. Re-read the file before retrying -- its current \
                 content may differ from what you expect, and old_text must match exactly, \
                 whitespace included."
            )),
            1 => {
                path::replace(&target, content.replacen(old, new, 1).as_bytes())?;
                Ok(format!("Edited {path}"))
            }
            places => Err(format!(
                "old_text matches {places} places in {path}; the edit is ambiguous. Include \
                 enough surrounding context to identify exactly one occurrence."
            )),
        }
    }

    /// Runs a `glob` call.
    pub fn glob(&self, call: &Admitted, cancel: &CancelToken) -> Result<Answer, Cancelled> {
        let matches = arguments::texts(call, "glob", ["pattern"], &[])
            .and_then(|[pattern]| Matches::new(self.root(), pattern));
        let mut matches = match matches {
            Ok(matches) => matches,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let mut found = BTreeSet::new();
        let mut room = OUTPUT_CAP - MORE_MATCHES.len() - 1;
        let mut is_cut = false;
        while let Some(path) = matches.next(cancel)? {
            match path::resolve(&self.root().join(&path)) {
                Ok(resolved) if resolved.starts_with(self.root()) => {}
                Ok(_) => continue,
                Err(refusal) => return Ok(Err(refusal)),
            }
            // Repeated matches count as well, so that the search ends at some point.
            let Some(left) = room.checked_sub(text::len(&path) + 1) else {
                is_cut = true;
                break;
            };
            room = left;
            found.insert(path);
        }
        if found.is_empty() {
            return Ok(Ok("(no matches)".to_owned()));
        }
        let mut lines: Vec<&str> = found.iter().map(String::as_str).collect();
        if is_cut {
            lines.push(MORE_MATCHES);
        }
        Ok(Ok(lines.join("\n")))
    }
}

/// A part of a file, from some line on.
struct Page {
    text: String,
    /// How many lines come before it.
    skipped: u64,
    /// Whether the file goes on after it.
    is_cut: bool,
}

impl Page {
    /// Leaves out `offset` lines and reads at most [`READ_LIMIT`] characters.
    fn read(mut file: impl Read, offset: u64) -> io::Result<Page> {
        let mut page = Page {
            text: String::new(),
            skipped: 0,
            is_cut: false,
        };
        let mut length = 0;
        let mut is_in_line = false;
        let mut decoder = Decoder::default();
        let mut buffer = vec![0; 65_536];
        let mut piece = String::new();
        loop {
            let count = match file.read(&mut buffer) {
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                other => other?,
            };
            piece.clear();
            if count == 0 {
                decoder.finish(&mut piece);
            } else {
                decoder.push(&buffer[..count], &mut piece);
            }
            for character in piece.chars() {
                if page.skipped < offset {
                    is_in_line = character != '\n';
                    page.skipped += u64::from(!is_in_line);
                } else if length < READ_LIMIT {
                    page.text.push(character);
                    length += 1;
                } else {
                    page.is_cut = true;
                    return Ok(page);
                }
            }
            if count == 0 {
                // The last line need not have a line end.
                page.skipped += u64::from(is_in_line);
                return Ok(page);
            }
        }
    }
}
