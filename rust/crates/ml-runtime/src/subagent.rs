//! Work that an agent hands on to another one, which starts with an empty context and
//! answers with a summary.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ml_context::instructions;
use ml_policy::{Admitted, SubagentRole};
use ml_protocol::text::{head, strip};
use ml_protocol::{Cancelled, Event, Object, ids, object};

use crate::agent::Agent;
use crate::call::{SHOWN, Scope};
use crate::session::TurnError;
use crate::tool::{Outcome, ToolContext};

/// Cancellation can outlive the turn's grace period. Whichever of the cancelling
/// thread and the worker reaches this record first owns the terminal event.
struct Started {
    scope: Arc<Scope>,
    id: String,
    kind: String,
    ended: AtomicBool,
}

impl Started {
    fn fields(&self, mut fields: Object) -> Object {
        fields.insert("run_id", &self.id);
        fields.insert("agent_type", &self.kind);
        fields
    }

    fn end(&self, status: &str, summary: &str, error: Option<&str>) {
        if self.ended.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut fields =
            self.fields(object! {"status" => status, "summary" => head(summary, SHOWN)});
        if let Some(error) = error {
            fields.insert("error", error);
        }
        let event = Event::new("subagent_end", fields);
        self.scope
            .emit(event.with_detail(object! {"summary" => summary}));
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        self.end("failed", "", Some("subagent did not return"));
    }
}

/// Runs a `task` call. Every start that is told is followed by exactly one end.
pub(crate) fn task(call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
    let Some(prompt) = call.str("prompt") else {
        return Ok(Outcome::Failed("prompt must be text".to_owned()));
    };
    let kind = call.str("agent_type").unwrap_or("Explore");
    delegate(context, prompt, kind, None)
}

/// A named worker runs under the same job, cancellation, budget and gate as a task.
pub(crate) fn teammate(
    context: &ToolContext<'_>,
    name: &str,
    prompt: &str,
) -> Result<Outcome, Cancelled> {
    delegate(context, prompt, "general-purpose", Some(name))
}

fn delegate(
    context: &ToolContext<'_>,
    prompt: &str,
    kind: &str,
    teammate: Option<&str>,
) -> Result<Outcome, Cancelled> {
    let scope = context.scope;
    let limit = scope.session.shared.settings.subagent_max_depth;
    let depth = scope.origin.depth + 1;
    if depth > limit {
        context.emit(Event::new(
            "subagent_refused",
            object! {
                "agent_type" => kind, "reason" => "depth", "child_depth" => depth, "limit" => limit,
            },
        ));
        let msg = format!(
            "(delegation refused: depth {depth} exceeds subagent_max_depth={limit}; do the work directly)"
        );
        return Ok(if teammate.is_some() {
            Outcome::Failed(msg)
        } else {
            Outcome::Done(msg)
        });
    }
    context.cancel.check()?;
    let run = Arc::new(Started {
        scope: scope.clone(),
        id: format!("sub_{}", ids::random_hex(6)),
        kind: kind.to_owned(),
        ended: AtomicBool::new(false),
    });
    let started = Event::new(
        "subagent_start",
        run.fields(object! {"prompt" => head(prompt, SHOWN)}),
    );
    context.emit(started.with_detail(object! {"prompt" => prompt}));
    let stopped = run.clone();
    let _guard = context
        .cancel
        .on_cancel(move || stopped.end("cancelled", "", None));
    context.cancel.check()?;
    let Some(role) = SubagentRole::from_name(kind) else {
        let error = format!("unknown agent type '{kind}'; use Explore or general-purpose");
        run.end("failed", "", Some(&error));
        return Ok(Outcome::Failed(error));
    };
    let rules = instructions::section(scope.session.instructions());
    let system = format!(
        "You are a {kind} subagent in {}. Use tools to {}, then give a concise final summary. No preamble.{}{rules}",
        context.workspace.root().display(),
        if role == SubagentRole::Explore {
            "explore and report"
        } else {
            "complete the task"
        },
        if rules.is_empty() { "" } else { "\n\n" },
    );
    let model = scope.session.model.clone();
    let mut agent = Agent::subagent(scope, model, &strip(kind).to_lowercase(), role, system);
    if let Some(name) = teammate {
        agent.label = format!("{}>teammate:{name}", scope.origin.label);
        // Team membership only confers the narrow set of session-local participant
        // actions. Workers cannot spawn others, arm jobs or approve their own plans.
        let participant = [
            "send_message",
            "read_inbox",
            "broadcast",
            "list_teammates",
            "submit_plan",
            "list_protocols",
            "list_tasks",
            "get_task",
            "claim_task",
            "complete_task",
        ];
        let selected = scope
            .tools
            .names()
            .filter(|name| agent.tools.find(name).is_some() || participant.contains(name))
            .filter_map(|name| scope.tools.find(name).cloned());
        agent.tools = Arc::new(crate::Toolbox::new(selected));
    }
    let run_context = context.run.delegate(scope.origin.label.as_str());
    match agent.run_for(scope, prompt, run_context, context.cancel) {
        Ok(report) => {
            // What went wrong is what the parent has to read, so it is the answer all the
            // same. It only must not be told as a finished task.
            let status = if report.error.is_some() {
                "failed"
            } else {
                "completed"
            };
            run.end(status, &report.text, report.error.as_deref());
            if teammate.is_some()
                && let Some(error) = report.error
            {
                return Ok(Outcome::Failed(error));
            }
            Ok(Outcome::Done(if report.text.is_empty() {
                "(subagent produced no summary)".to_owned()
            } else {
                report.text
            }))
        }
        Err(TurnError::Cancelled) => {
            run.end("cancelled", "", None);
            Err(Cancelled)
        }
        Err(error) => {
            let error = error.to_string();
            run.end("failed", "", Some(&error));
            Ok(Outcome::Failed(error))
        }
    }
}
