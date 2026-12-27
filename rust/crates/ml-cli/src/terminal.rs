//! One turn in a terminal: the answer goes to the output, everything else to the errors.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use ml_protocol::{CancelToken, Object, RunContext};
use ml_runtime::{Answer, NewSession, Runtime, Session, TurnError};

use crate::signals::Signals;

/// What the turn is about.
pub struct Task {
    /// What to do.
    pub message: String,
    /// A session of the database to go on with.
    pub session: Option<String>,
    /// The directory to work in, if it is a new session.
    pub workspace: Option<PathBuf>,
}

/// Runs the turn. True if it ended with an answer.
pub fn run(runtime: &Arc<Runtime>, task: Task, signals: Signals) -> Result<bool, String> {
    let session = match &task.session {
        Some(id) => runtime
            .get(id)
            .ok_or_else(|| format!("there is no session '{id}' in the database"))?,
        None => runtime
            .create(NewSession {
                owner: "anonymous".to_owned(),
                workspace: task.workspace,
                ..NewSession::default()
            })
            .map_err(|refusal| refusal.to_string())?,
    };
    say(&format!(
        "session {}, in {}",
        session.id().as_str(),
        session.directory().display()
    ));
    let watcher = session.watch(false);
    let context = RunContext::explicit_human(None, "terminal");
    let cancel = CancelToken::new();
    let stopped = cancel.clone();
    thread::Builder::new()
        .spawn(move || {
            signals.wait();
            stopped.cancel();
            signals.wait();
            std::process::exit(i32::from(crate::INTERRUPTED));
        })
        .map_err(|error| error.to_string())?;
    // A terminal read can outlive the question. Keep it off the thread waiting for
    // cancellation or a timeout. Each answer is bound to the question that was shown.
    let (asker, questions) = mpsc::channel::<Arc<Object>>();
    let (owner, target) = (runtime.clone(), session.clone());
    thread::Builder::new()
        .name("questions".to_owned())
        .spawn(move || {
            for event in questions {
                let pending = owner.approvals().list(Some(target.id()));
                if pending
                    .iter()
                    .any(|item| item.str("approval_id") == event.str("approval_id"))
                {
                    ask(&owner, &target, &event);
                }
            }
        })
        .map_err(|error| error.to_string())?;
    let turn = session
        .submit_cancellable(&task.message, context, &cancel)
        .map_err(|error| error.to_string())?;
    loop {
        let result = turn.wait_for(Duration::ZERO);
        let wait = if result.is_some() {
            Duration::ZERO
        } else {
            Duration::from_millis(100)
        };
        match (watcher.next(wait), result) {
            (Some(frame), _) if frame.kind() == "approval_required" => {
                if asker.send(frame.event).is_err() {
                    cancel.cancel();
                    return Err("cannot read an answer from the terminal".to_owned());
                }
            }
            (Some(frame), _) => show(frame.kind(), &frame.event),
            (None, Some(Ok(answer))) => {
                let answer = runtime.secrets().mask(&answer);
                return writeln!(io::stdout(), "{}", answer.as_str())
                    .map(|()| true)
                    .map_err(|error| error.to_string());
            }
            (None, Some(Err(TurnError::Cancelled))) => {
                say("stopped");
                return Ok(false);
            }
            (None, Some(Err(error))) => return Err(error.to_string()),
            (None, None) => {}
        }
    }
}

fn show(kind: &str, event: &Object) {
    let text = |key: &str| event.str(key).unwrap_or_default();
    match kind {
        "activity_update" => say(text("title")),
        "tool_use" => {
            let display = event.get("display");
            let part = |key: &str| {
                display
                    .and_then(|display| display.get(key)?.as_str())
                    .unwrap_or_default()
            };
            say(&format!("  {} {}", part("verb"), part("object")));
        }
        "permission" if text("decision") == "deny" => {
            say(&format!("  refused: {}", text("reason")))
        }
        "error" => say(&format!("error: {}", text("error"))),
        _ => {}
    }
}

/// Asks whoever sits at the terminal. If nobody does, the answer is no at once.
fn ask(runtime: &Runtime, session: &Session, event: &Object) {
    let text = |key: &str| event.str(key).unwrap_or_default();
    let is_question = text("kind") == "question";
    say(text("message"));
    if !is_question {
        say(&format!("  {} {}", text("tool"), text("input_preview")));
    }
    let mut line = String::new();
    if io::stdin().is_terminal() {
        let prompt = if is_question { "> " } else { "Allow? [y/N] " };
        let mut errors = io::stderr();
        // If the prompt cannot be written, nobody reads it, and the answer is empty.
        let _ = errors
            .write_all(prompt.as_bytes())
            .and_then(|()| errors.flush());
        let _ = io::stdin().lock().read_line(&mut line);
    } else {
        say("  nobody is at the terminal to answer, so this is a no");
    }
    let line = line.trim();
    let answer = if is_question {
        Answer {
            allow: !line.is_empty(),
            text: Some(line.to_owned()),
            remember: false,
        }
    } else {
        let allow = matches!(line.to_lowercase().as_str(), "y" | "yes");
        Answer {
            allow,
            ..Answer::default()
        }
    };
    runtime
        .approvals()
        .resolve(session.id(), text("approval_id"), answer);
}

/// Tells whoever sits at the terminal. That nobody can read it is no reason to stop.
pub fn say(text: &str) {
    let _ = writeln!(io::stderr(), "{text}");
}
