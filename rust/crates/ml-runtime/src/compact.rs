//! Making room in the context, in the cheapest way that suffices: first the largest
//! results of the last round go to files, then the middle of a long conversation and
//! results that were dealt with, and at last the model writes a summary.
//!
//! Every such step costs the provider's cache of the conversation, so below half of the
//! threshold nothing but the first is done.

use std::io;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ml_context::shrink::Shorter;
use ml_context::{retain, shrink, summary};
use ml_protocol::message::{estimated_tokens, joined_text};
use ml_protocol::text::{head, strip};
use ml_protocol::{Json, Message, Object, Style, object};

use crate::agent::{Next, Turn};
use crate::model::{NoReply, Purpose};
use crate::session::TurnError;

/// Bytes of results that one round may leave in the conversation.
const MAX_RESULTS: usize = 200_000;
/// Messages after which the middle of the conversation is cut out under pressure.
const MAX_MESSAGES: usize = 50;
/// Tokens for a summary if the turn has a budget. One that is cut short is refused, and
/// there may be nothing left for a second attempt.
const MAX_TOKENS_ON_BUDGET: u64 = 8_000;

/// Why there is no summary. The conversation is as it was.
enum NoSummary {
    Cancelled,
    Exhausted(String),
    Failed(String),
}

impl Turn<'_> {
    /// Makes room for the next request. That it fails is no reason to end the turn: the
    /// request may fit all the same, and if it does not, its own error says so.
    pub fn shorten(&mut self) -> Result<(), TurnError> {
        self.move_out_results();
        let threshold = self.scope.session.shared.settings.token_threshold;
        let secrets = self.scope.session.shared.secrets.clone();
        if self.used() > threshold / 2 {
            let shorter = shrink::snip(
                &self.agent.transcript.messages(),
                MAX_MESSAGES,
                retain::budget(threshold),
                &secrets,
            );
            self.replace(shorter, "snip", "removed");
        }
        if self.used() > threshold / 2 {
            let shorter = shrink::clear_old_results(&self.agent.transcript.messages());
            self.replace(shorter, "micro", "cleared");
        }
        let used = self.used();
        // Over the threshold, and with something to gain.
        let grown = self.agent.meter.grown(used);
        if used > threshold && grown > threshold / 2 {
            match self.summarize() {
                Ok(()) => {}
                Err(NoSummary::Cancelled) => return Err(TurnError::Cancelled),
                Err(NoSummary::Exhausted(error) | NoSummary::Failed(error)) => self.report(&error),
            }
        }
        Ok(())
    }

    /// Summarizes because the model asked for it.
    pub fn compress(&mut self) -> Result<Next, TurnError> {
        match self.summarize() {
            Ok(()) => {}
            Err(NoSummary::Cancelled) => return Err(TurnError::Cancelled),
            Err(NoSummary::Exhausted(_)) => {
                self.is_out_of_budget();
                return Ok(Next::End);
            }
            Err(NoSummary::Failed(error)) => self.report(&error),
        }
        Ok(Next::Round)
    }

    fn report(&self, error: &str) {
        self.emit(
            "compact",
            object! {"kind" => "failed", "error" => head(error, 500)},
        );
    }

    fn replace(&self, shorter: Option<Shorter>, kind: &str, count: &str) {
        if let Some(shorter) = shorter {
            self.agent.transcript.replace(shorter.messages);
            self.emit("compact", object! {"kind" => kind, count => shorter.count});
        }
    }

    fn move_out_results(&mut self) {
        let workspace = &self.scope.session.workspace;
        let secrets = &self.scope.session.shared.secrets;
        let keep = |id: &str, text: &str| -> io::Result<String> {
            let name: String = id
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "._-".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .take(100)
                .collect();
            let name = format!(".task_outputs/tool-results/{name}-{}.txt", milliseconds());
            let kept = workspace.keep(&name, &secrets.mask(text))?;
            Ok(kept.display().to_string())
        };
        match shrink::move_out_results(&self.agent.transcript.messages(), MAX_RESULTS, keep) {
            Ok(shorter) => self.replace(shorter, "budget", "persisted"),
            Err(error) => self.report(&format!("OSError: {error}")),
        }
    }

    /// Replaces the conversation by a summary that the model writes.
    fn summarize(&mut self) -> Result<(), NoSummary> {
        let session = self.scope.session.clone();
        let secrets = &session.shared.secrets;
        let messages = self.agent.transcript.messages();
        let mut whole = String::new();
        for message in &messages {
            secrets
                .mask_json(&message.to_json())
                .write_to(Style::PYTHON, &mut whole);
            whole.push('\n');
        }
        let name = format!(".transcripts/transcript_{}.jsonl", milliseconds());
        let file = session
            .workspace
            .keep(&name, &secrets.mask(&whole))
            .map_err(|error| NoSummary::Failed(format!("OSError: {error}")))?;
        let file = file.display().to_string();
        let on_budget = session.shared.settings.turn_token_budget > 0;
        let max_tokens = if on_budget {
            MAX_TOKENS_ON_BUDGET
        } else {
            summary::MAX_TOKENS
        };
        let request = Arc::new(Message::user(summary::request(&messages, secrets)));
        let reply = match self.ask(Purpose::Summary, vec![request], max_tokens) {
            Ok(answer) => answer.reply,
            Err(NoReply::Cancelled { .. }) => return Err(NoSummary::Cancelled),
            Err(NoReply::Exhausted(spent)) => {
                return Err(NoSummary::Exhausted(format!(
                    "TokenBudgetExhausted: turn token budget exhausted ({} of {})",
                    spent.used, spent.limit
                )));
            }
            Err(NoReply::Failed(detail)) => return Err(NoSummary::Failed(detail)),
        };
        if reply.stop_reason.as_deref() == Some("max_tokens")
            && self.scope.budget.exhausted().is_some()
        {
            // As an answer, a part is better than nothing. As the only record of the work
            // that it replaces, it is worse than to wait.
            let error = "TokenBudgetExhausted: the turn token budget ran out before the compaction summary was \
                         complete; the transcript is unchanged";
            return Err(NoSummary::Exhausted(error.to_owned()));
        }
        let text = joined_text(&reply.content);
        if strip(&text).is_empty() {
            let error = "RuntimeError: compaction summary came back empty; refusing to replace the transcript with \
                         nothing";
            return Err(NoSummary::Failed(error.to_owned()));
        }
        let threshold = session.shared.settings.token_threshold;
        let handoff = summary::replace(&messages, &secrets.mask(&text), &file, threshold, secrets);
        let usage = |key: &str| {
            reply
                .usage
                .as_ref()
                .and_then(|usage| usage.0.get(key).cloned())
        };
        let fields: Object = object! {
            "kind" => "auto",
            "transcript" => file,
            "replaced_messages" => messages.len(),
            "replaced_tokens_estimate" => estimated_tokens(messages.iter().map(|message| &**message)),
            "retained_user_messages" => handoff.kept,
            "omitted_user_messages" => handoff.omitted,
            "summary_input_tokens" => usage("input_tokens"),
            "summary_output_tokens" => usage("output_tokens"),
            "summary_model" => reply.model.clone().map(Json::Str),
        };
        self.agent.transcript.replace(handoff.messages);
        let left = self.used();
        self.agent.meter.summarized(left);
        self.emit("compact", fields);
        Ok(())
    }
}

/// The time for a file name.
fn milliseconds() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis())
}
