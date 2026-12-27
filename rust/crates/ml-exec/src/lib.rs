//! Files and shell commands inside one workspace.
//!
//! Everything that a tool call can do here takes an [`Admitted`](ml_policy::Admitted) call,
//! so there is no way to it that goes around the gate.

mod arguments;
mod decode;
mod glob;
mod path;
mod process;
pub mod sandbox;
pub mod shell;
pub mod workspace;

use ml_policy::{Risk, ToolSpec};
use ml_protocol::{Json, Object, object, text};

pub use path::ResourceDir;
pub use process::ChildGroup;
pub use sandbox::Sandbox;
pub use shell::CommandResult;
pub use workspace::{PreparedCommand, Workspace};

/// The longest text that a tool here returns, in characters.
pub const OUTPUT_CAP: usize = 50_000;

/// The contracts of the tools in this crate, in the order in which the model sees them:
/// `bash`, `read_file`, `write_file`, `edit_file`, `glob`.
pub fn specs() -> Vec<ToolSpec> {
    let string = || object! {"type" => "string"};
    let integer = || object! {"type" => "integer"};
    let bash = object! {
        "command" => string(),
        "run_in_background" => object! {
            "type" => "boolean",
            "description" => "Run asynchronously and return a task id immediately.",
        },
        "approval_prefix" => object! {
            "type" => "array",
            "items" => string(),
            "description" => "Optional: when this command will need approval and is part of a \
                routine you expect to repeat, propose the command prefix the human may \
                remember for the rest of the session, e.g. [\"git\", \"pull\"]. It must be \
                the command's own leading words, at least two; interpreter, deleter, and \
                escalator heads are never remembered.",
        },
    };
    vec![
        ToolSpec::new(
            "bash",
            "Run a shell command. The session workspace is the working directory, so \
             relative paths resolve there and no cd is needed unless you mean to work \
             elsewhere. Returns combined stdout+stderr.",
            schema(bash, &["command"]),
        )
        .risk(Risk::Exec)
        .capability("process.exec"),
        ToolSpec::new(
            "read_file",
            "Read a file's contents (workspace-relative path).",
            schema(
                object! {"path" => string(), "limit" => integer(), "offset" => integer()},
                &["path"],
            ),
        )
        .risk(Risk::Read)
        .parallel()
        .capability("repo.read"),
        ToolSpec::new(
            "write_file",
            "Write content to a file (creates parent dirs).",
            schema(
                object! {"path" => string(), "content" => string()},
                &["path", "content"],
            ),
        )
        .risk(Risk::Write)
        .capability("workspace.write"),
        ToolSpec::new(
            "edit_file",
            "Replace the first exact occurrence of old_text with new_text.",
            schema(
                object! {"path" => string(), "old_text" => string(), "new_text" => string()},
                &["path", "old_text", "new_text"],
            ),
        )
        .risk(Risk::Write)
        .capability("workspace.write"),
        ToolSpec::new(
            "glob",
            "Find workspace files matching a glob pattern.",
            schema(object! {"pattern" => string()}, &["pattern"]),
        )
        .risk(Risk::Read)
        .parallel()
        .capability("repo.search"),
    ]
}

fn schema(properties: Object, required: &[&str]) -> Object {
    object! {
        "type" => "object",
        "properties" => properties,
        "required" => required.iter().copied().collect::<Json>(),
    }
}

/// `text`, or if it is longer than [`OUTPUT_CAP`] what fits of it, with a note that says so.
/// With `keep_end` the middle is left out, otherwise the end.
fn capped(text: &str, keep_end: bool) -> String {
    let length = text::len(text);
    if length <= OUTPUT_CAP {
        return text.to_owned();
    }
    let commas = |number: usize| text::commas(number as u64);
    let note = format!(
        "\n[truncated: {} characters capped at {}]",
        commas(length),
        commas(OUTPUT_CAP)
    );
    let room = OUTPUT_CAP - note.len();
    if !keep_end {
        return format!("{}{note}", text::head(text, room));
    }
    let head = OUTPUT_CAP / 2;
    // The line in the middle fits into the other 64 characters.
    let tail = room - head - 64;
    format!(
        "{}\n[... {} characters omitted from the middle ...]\n{}{note}",
        text::head(text, head),
        commas(length - head - tail),
        text::tail(text, tail)
    )
}

/// Run a fixed host program with no stdin, a deadline, a shared output limit,
/// and process-group cleanup. The trusted caller supplies the executable,
/// sanitized environment, arguments and working directory. This API does
/// not grant authority to run arbitrary shell commands from a model.
pub fn run_program(
    command: std::process::Command,
    timeout: std::time::Duration,
    limit: usize,
    cancel: &ml_protocol::CancelToken,
) -> Result<String, String> {
    let result = process::run(command, timeout, limit, cancel)
        .map_err(|error| format!("cannot launch program: {error}"))?
        .ok_or("program cancelled")?;
    if result.timed_out {
        return Err("program timed out".into());
    }
    if result.overflowed {
        return Err("program output exceeded the capture limit".into());
    }
    if result.exit_code != Some(0) {
        let diagnostic = if result.stderr.is_empty() {
            result.stdout.trim()
        } else {
            result.stderr.trim()
        };
        return Err(if diagnostic.is_empty() {
            format!("program exited with status {:?}", result.exit_code)
        } else {
            diagnostic.to_owned()
        });
    }
    Ok(result.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_only_when_it_is_too_long() {
        for keep_end in [false, true] {
            for length in [0, 1, OUTPUT_CAP - 1, OUTPUT_CAP] {
                let text = "字".repeat(length);
                assert_eq!(capped(&text, keep_end), text);
            }
        }
        let text = format!("a{}z", "字".repeat(OUTPUT_CAP - 1));
        let note = "\n[truncated: 50,001 characters capped at 50,000]";

        let start = capped(&text, false);
        assert_eq!(text::len(&start), OUTPUT_CAP);
        assert!(start.starts_with("a字") && start.ends_with(&format!("字{note}")));

        let both = capped(&text, true);
        assert!(text::len(&both) <= OUTPUT_CAP);
        let (head, rest) = both.split_once("\n[... ").unwrap();
        let (omitted, rest) = rest
            .split_once(" characters omitted from the middle ...]\n")
            .unwrap();
        let tail = rest.strip_suffix(note).unwrap();
        assert!(head.starts_with("a字") && tail.ends_with("字z"));
        let omitted: usize = omitted.replace(',', "").parse().unwrap();
        assert_eq!(text::len(head) + omitted + text::len(tail), 50_001);
    }
}
