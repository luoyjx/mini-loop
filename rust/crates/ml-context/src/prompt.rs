//! The system prompt, and the state that must stay out of it.
//!
//! A provider caches a request by its beginning. One changed byte in the system prompt
//! would lose the cache of the whole conversation, so only what holds still for the life
//! of an agent is in it. What changes is sent as a message.

use crate::instructions;

/// How many of the tools that were left out are named. More of them would bring back
/// what leaving them out was to save.
const NAMED: usize = 20;

/// What the system prompt is made from.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// The workspace as the model should write it.
    pub workspace: &'a str,
    /// The tools that the request defines.
    pub tools: &'a [String],
    /// The tools that it leaves out because they did not fit.
    pub omitted: &'a [String],
    /// How shell commands are confined, if they are.
    pub sandbox: Option<&'a str>,
    /// What the checkout says; see [`crate::instructions::combine`].
    pub instructions: &'a str,
}

/// The system prompt of an agent that was not given one of its own.
pub fn system(facts: &Facts<'_>) -> String {
    let mut parts = vec![format!(
        "You are a coding agent working in {}.\n\
         Use the provided tools to act; prefer doing over explaining.\n\
         Before calling tools, send one concise user-facing progress update; it is commentary, not the final \
         answer. After the work is complete, send a concise final answer.\n\
         For multi-step work, lay out a plan with TodoWrite and keep it updated.\n\
         Delegate large side-quests to a subagent via `task` to keep your context clean.\n\
         Tools available: {}",
        facts.workspace,
        facts.tools.join(", ")
    )];
    if !facts.omitted.is_empty() {
        let (named, more) = facts.omitted.split_at(facts.omitted.len().min(NAMED));
        let more = match more.len() {
            0 => String::new(),
            count => format!(", and {count} more"),
        };
        parts.push(format!(
            "{} registered tool(s) are NOT included in this request because the combined tool definitions exceed \
             the per-request budget: {}{more}. Their definitions were not sent, so they cannot be called reliably; \
             if one is needed, it is unavailable.",
            facts.omitted.len(),
            named.join(", ")
        ));
    }
    // An agent that does not know of the boundary takes a refusal of the system for a
    // broken tool, and tries to get around it.
    if let Some(sandbox) = facts.sandbox {
        parts.push(format!(
            "Shell commands are confined: {sandbox}.\n\
             Work inside the workspace. A permission error outside it is that boundary, not a broken tool, and \
             retrying or escalating will not get past it."
        ));
    }
    if !facts.instructions.is_empty() {
        parts.push(instructions::section(facts.instructions));
    }
    parts.join("\n\n")
}

/// The state that changes from round to round, empty if there is nothing to say. `todos` is
/// the rendered plan, or empty; `used` and `threshold` count tokens.
///
/// It is sent again whenever it changes. So it tells how full the context is in coarse
/// steps, and only once that matters.
pub fn runtime_facts(todos: &str, used: usize, threshold: usize) -> String {
    let mut parts = Vec::new();
    if !todos.is_empty() {
        parts.push(format!("Current TodoWrite state:\n{todos}"));
    }
    let over = |fraction| threshold > 0 && used as f64 >= threshold as f64 * fraction;
    let bands = [(0.90, "over 90%"), (0.75, "over 75%")];
    if let Some((_, band)) = bands.into_iter().find(|(fraction, _)| over(*fraction)) {
        parts.push(format!(
            "Context is {band} full; older tool output may be cleared automatically to make room. The `compress` \
             tool frees space deliberately."
        ));
    }
    parts.join("\n\n")
}

/// The message that tells the model about them.
pub fn wrap_runtime_facts(facts: &str) -> String {
    format!("<runtime-state>\n{facts}\n</runtime-state>")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(count: usize) -> Vec<String> {
        (1..=count).map(|number| format!("t{number}")).collect()
    }

    fn facts<'a>(tools: &'a [String], omitted: &'a [String]) -> Facts<'a> {
        Facts {
            workspace: "/w",
            tools,
            omitted,
            sandbox: None,
            instructions: "",
        }
    }

    #[test]
    fn tools_that_are_left_out_are_named_up_to_twenty() {
        let tools = names(2);
        let part = |count| {
            let omitted = names(count);
            let text = system(&facts(&tools, &omitted));
            text.split_once("\n\n").map(|(_, part)| part.to_owned())
        };
        assert_eq!(part(0), None);
        assert!(system(&facts(&tools, &[])).ends_with("\nTools available: t1, t2"));
        let twenty = part(20).unwrap();
        assert!(twenty.starts_with("20 registered tool(s) are NOT included"));
        assert!(twenty.contains("budget: t1, t2, ") && twenty.contains(", t20. Their"));
        let more = part(22).unwrap();
        assert!(more.starts_with("22 registered tool(s) are NOT included"));
        assert!(more.contains(", t20, and 2 more. Their"), "{more}");
    }

    #[test]
    fn the_sandbox_and_the_instructions_follow_in_this_order() {
        let omitted = names(1);
        let text = system(&Facts {
            sandbox: Some("no network"),
            instructions: "--- AGENTS.md ---\nbe kind\n\n--- b ---\nx",
            ..facts(&[], &omitted)
        });
        let parts: Vec<&str> = text.split("\n\n").collect();
        assert_eq!(parts.len(), 6);
        assert!(parts[1].starts_with("1 registered tool(s)"));
        assert_eq!(
            parts[2],
            "Shell commands are confined: no network.\nWork inside the workspace. A permission error outside it is \
             that boundary, not a broken tool, and retrying or escalating will not get past it."
        );
        assert!(parts[3].starts_with("Project instructions, read from files"));
        assert_eq!(parts[4..], ["--- AGENTS.md ---\nbe kind", "--- b ---\nx"]);
    }

    #[test]
    fn a_filling_context_is_told_in_two_steps() {
        let said = |used, threshold| {
            let facts = runtime_facts("", used, threshold);
            match facts.as_str() {
                "" => 0,
                _ if facts.starts_with("Context is over 75% full;") => 75,
                _ if facts.starts_with("Context is over 90% full;") => 90,
                _ => panic!("{facts}"),
            }
        };
        assert_eq!(
            [0, 74, 75, 89, 90, 500].map(|used| said(used, 100)),
            [0, 0, 75, 75, 90, 90]
        );
        assert_eq!(
            [0, 7, 8, 9, 10].map(|used| said(used, 10)),
            [0, 0, 75, 90, 90]
        );
        assert_eq!(said(5, 0), 0, "without a threshold nothing is full");
    }

    #[test]
    fn the_plan_comes_before_the_context() {
        assert_eq!(runtime_facts("", 0, 100), "");
        assert_eq!(
            runtime_facts("[ ] a", 0, 100),
            "Current TodoWrite state:\n[ ] a"
        );
        let both = runtime_facts("[ ] a", 80, 100);
        assert!(both.starts_with("Current TodoWrite state:\n[ ] a\n\nContext is over"));
        assert_eq!(
            wrap_runtime_facts("a\nb"),
            "<runtime-state>\na\nb\n</runtime-state>"
        );
    }
}
