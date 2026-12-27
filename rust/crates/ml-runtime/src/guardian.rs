//! An agent that answers the questions of the gate before a human is asked.
//!
//! It can say what a human could say, and nothing more. It only reads, and whatever is not
//! a clear verdict leaves the question to the human.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ml_policy::{Rule, SubagentRole};
use ml_protocol::message::{Role, joined_text};
use ml_protocol::text::head;
use ml_protocol::{CancelToken, Cancelled, RunContext, Style, ToolCall};

use crate::agent::Agent;
use crate::call::Scope;
use crate::session::TurnError;

/// Characters of the arguments that the reviewer is shown.
const PREVIEW: usize = 2_000;

/// Lets the reviewer judge a call. `None` if there is no reviewer or no verdict.
pub(crate) fn review(
    scope: &Arc<Scope>,
    call: &ToolCall,
    rule: &Rule,
    cancel: &CancelToken,
) -> Result<Option<bool>, Cancelled> {
    let shared = &scope.session.shared;
    if !shared.settings.guardian {
        return Ok(None);
    }
    let input = shared.secrets.mask_object(&call.input).write(Style::PYTHON);
    let request = format!(
        "An agent requests approval for a potentially dangerous action. Judge ONLY whether this specific action \
         should proceed. You cannot grant new powers, change the sandbox, or widen permissions -- you answer the \
         same allow/deny a human reviewer would.\n\nTool: {}\nRule that flagged it: {} -- {}\nArguments (already \
         redacted): {}\n\nReply with a single line: ALLOW or DENY, followed by a one-sentence reason. If you cannot \
         judge confidently, reply DEFER and the human will decide.\n",
        call.name,
        rule.name,
        rule.message,
        head(&input, PREVIEW),
    );
    let system = "You are a security reviewer. You may read to inform your judgment but never modify anything.";
    let model = scope.session.model.clone();
    let mut agent = Agent::subagent(
        scope,
        model,
        "auditor",
        SubagentRole::Explore,
        system.to_owned(),
    );
    // A failed review leaves the decision to a human. It cannot end the tool
    // dispatch early or turn the text of a partial answer into authorization.
    let result = catch_unwind(AssertUnwindSafe(|| {
        agent.run_for(scope, &request, RunContext::untrusted(), cancel)
    }));
    match result {
        // A reply that ran into a limit, a refusal or a pause can stop right after "I will
        // read the file to decide whether to ALLOW this".
        Ok(Ok(report))
            if report.error.is_none()
                && matches!(
                    report.stop_reason.as_deref(),
                    Some("end_turn" | "stop_sequence")
                ) =>
        {
            let messages = agent.transcript.messages();
            let last = messages.last().filter(|last| last.role == Role::Assistant);
            Ok(last.and_then(|last| verdict(&joined_text(last.blocks()))))
        }
        Ok(Ok(report)) if report.error.is_none() => Ok(None),
        Ok(Err(TurnError::Cancelled)) => Err(Cancelled),
        _ => {
            shared
                .problems
                .report(format!("auto-reviewer failed on {}", call.name));
            Ok(None)
        }
    }
}

/// The first of the three words that stands by itself decides. "DEFER: cannot tell whether
/// to ALLOW it" approves nothing.
fn verdict(text: &str) -> Option<bool> {
    let first = text
        .split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .find(|word| matches!(*word, "ALLOW" | "DENY" | "DEFER"))?;
    match first {
        "ALLOW" => Some(true),
        "DENY" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::verdict;

    #[test]
    fn only_a_clear_verdict_counts() {
        assert_eq!(verdict("ALLOW: it only lists files"), Some(true));
        assert_eq!(verdict("I would say DENY, not ALLOW"), Some(false));
        assert_eq!(verdict("DEFER: cannot tell whether to ALLOW it"), None);
        assert_eq!(verdict("Allowed. ALLOWED"), None);
        assert_eq!(verdict(""), None);
    }
}
