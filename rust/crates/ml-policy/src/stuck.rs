//! Noticing that an agent keeps running into the same wall.
//!
//! The limit on rounds cannot tell thirty rounds of work from thirty repetitions of one
//! refused call. This looks at the shape of what happened lately.

use std::collections::{HashSet, VecDeque};

use ml_protocol::{Json, ToolCall};

use crate::fingerprint::step_hash;

/// How many recent calls are kept.
const WINDOW: usize = 20;

/// A finished tool call, reduced to what is compared. Two calls are the same if the model
/// asked for the same thing and got the same thing back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The tool.
    pub tool: String,
    /// Stands for the arguments.
    pub input: String,
    /// Stands for the result.
    pub output: String,
    /// How it ended.
    pub outcome: Outcome,
}

/// Whether a tool call got anywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// It ran.
    Done,
    /// It ran and reported a failure.
    Failed,
    /// It was not allowed to run.
    Denied,
}

impl Step {
    /// Records a call and what came back.
    pub fn new(call: &ToolCall, output: &str, outcome: Outcome) -> Step {
        let input = step_hash(&Json::from(call.input.clone()));
        Step {
            tool: call.name.clone(),
            input,
            output: step_hash(&Json::from(output)),
            outcome,
        }
    }

    fn same_call(&self, other: &Step) -> bool {
        self.tool == other.tool && self.input == other.input
    }

    fn same_result(&self, other: &Step) -> bool {
        self.same_call(other) && self.output == other.output
    }
}

/// How often something has to repeat before it counts. Zero turns a rule off.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The same call with the same result.
    pub same_result: usize,
    /// The same call, failing or refused every time.
    pub same_failure: usize,
    /// Two calls taking turns.
    pub alternating: usize,
    /// Replies without a tool call, each of which something made the model continue.
    pub monologue: usize,
    /// One tool failing or refused within the window, whatever its arguments.
    pub unproductive_tool: usize,
    /// How often the agent is told before the turn is stopped.
    pub nudges: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            same_result: 4,
            same_failure: 3,
            alternating: 6,
            monologue: 3,
            unproductive_tool: 5,
            nudges: 1,
        }
    }
}

/// A pattern that gets nowhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    /// Its name.
    pub pattern: &'static str,
    /// What was seen.
    pub detail: String,
    /// The tool it is about.
    pub tool: Option<String>,
    /// What the model should do instead.
    pub advice: String,
}

impl Signal {
    fn new(pattern: &'static str, detail: String, tool: Option<&str>) -> Signal {
        let advice = "Stop repeating this call. Either change your approach, use a different tool, or explain to \
                      the user why you cannot proceed.";
        Signal {
            pattern,
            detail,
            tool: tool.map(str::to_owned),
            advice: advice.to_owned(),
        }
    }

    /// The text that is put into the conversation.
    pub fn reminder(&self) -> String {
        format!(
            "<stuck pattern=\"{}\">{} {}</stuck>",
            self.pattern, self.detail, self.advice
        )
    }
}

/// What an agent did lately. Starts empty with every turn, since repetition only means
/// something in relation to what was asked.
#[derive(Clone, Debug, Default)]
pub struct Activity {
    steps: VecDeque<Step>,
    /// Consecutive replies without a tool call.
    pub rounds_without_tools: usize,
}

impl Activity {
    /// Records a finished call.
    pub fn push(&mut self, step: Step) {
        if self.steps.len() == WINDOW {
            self.steps.pop_front();
        }
        self.steps.push_back(step);
    }

    /// Looks for a pattern that gets nowhere.
    pub fn inspect(&self, limits: &Limits) -> Option<Signal> {
        self.monologue(limits.monologue)
            .or_else(|| self.same_failure(limits.same_failure))
            .or_else(|| self.unproductive_tool(limits.unproductive_tool))
            .or_else(|| self.same_result(limits.same_result))
            .or_else(|| self.alternating(limits.alternating))
    }

    /// The latest `count` steps, if there are as many.
    fn latest(&self, count: usize) -> Option<Vec<&Step>> {
        let skipped = self.steps.len().checked_sub(count)?;
        (count > 0).then(|| self.steps.iter().skip(skipped).collect())
    }

    fn monologue(&self, limit: usize) -> Option<Signal> {
        let rounds = self.rounds_without_tools;
        (limit > 0 && rounds >= limit).then(|| {
            let detail = format!(
                "The model produced {rounds} consecutive turns with no tool call, and a stop hook keeps resuming it."
            );
            Signal::new("monologue", detail, None)
        })
    }

    fn same_result(&self, limit: usize) -> Option<Signal> {
        let steps = self.latest(limit)?;
        steps.iter().all(|step| steps[0].same_result(step)).then(|| {
            let tool = &steps[0].tool;
            let detail =
                format!("The last {limit} tool calls were all `{tool}` with identical input and identical output.");
            Signal::new("repeat_action_result", detail, Some(tool))
        })
    }

    fn same_failure(&self, limit: usize) -> Option<Signal> {
        let steps = self.latest(limit)?;
        steps.iter().all(|step| steps[0].same_call(step) && step.outcome != Outcome::Done).then(|| {
            let tool = &steps[0].tool;
            let denied = steps.iter().all(|step| step.outcome == Outcome::Denied);
            let ended = if denied { "denied" } else { "failed" };
            let detail = format!(
                "The last {limit} tool calls were all `{tool}` with identical input and every one of them {ended}."
            );
            Signal::new("repeat_action_error", detail, Some(tool))
        })
    }

    /// The other rules need consecutive and identical calls, so they miss a model that
    /// varies the arguments or does something else in between. A tool that sometimes
    /// works does not count: that is a flaky tool and not a stuck agent.
    fn unproductive_tool(&self, limit: usize) -> Option<Signal> {
        if limit == 0 || self.steps.len() < limit {
            return None;
        }
        let worked: HashSet<&str> = self
            .steps
            .iter()
            .filter(|step| step.outcome == Outcome::Done)
            .map(|step| step.tool.as_str())
            .collect();
        let tool = self
            .steps
            .iter()
            .map(|step| step.tool.as_str())
            .find(|tool| {
                !worked.contains(tool)
                    && self.steps.iter().filter(|step| step.tool == *tool).count() >= limit
            })?;
        let count = self.steps.iter().filter(|step| step.tool == tool).count();
        let detail = format!(
            "`{tool}` failed or was denied {count} times in the last {} tool calls and never once succeeded, however \
             it was called.",
            self.steps.len()
        );
        let advice = format!(
            "`{tool}` is not going to start working. Do not call it again with different arguments. Either reach the \
             goal another way, or tell the user what is blocking you."
        );
        Some(Signal {
            advice,
            ..Signal::new("unproductive_tool", detail, Some(tool))
        })
    }

    fn alternating(&self, limit: usize) -> Option<Signal> {
        // Fewer than two rounds of two calls are no pattern.
        let steps = self.latest(limit).filter(|_| limit >= 4)?;
        let repeats = steps
            .iter()
            .zip(&steps[2..])
            .all(|(step, later)| step.same_result(later));
        (repeats && !steps[0].same_result(steps[1])).then(|| {
            let (first, second) = (&steps[0].tool, &steps[1].tool);
            let detail = format!(
                "The last {limit} tool calls alternated between `{first}` and `{second}` with identical inputs and \
                 identical outputs each cycle."
            );
            Signal::new("alternating", detail, Some(first))
        })
    }
}
