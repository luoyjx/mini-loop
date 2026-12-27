//! The tools that every session has.

use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use ml_policy::{Admitted, Risk, ToolSpec};
use ml_protocol::{Cancelled, Event, Json, Object, ToolCall, object};

use crate::subagent;
use crate::tool::{Effect, Outcome, Tool, ToolContext};

/// The built-in tools in the order in which the model sees them.
pub fn tools() -> Vec<Arc<dyn Tool>> {
    let files = ml_exec::specs().into_iter().filter_map(|spec| {
        let run: Run = match spec.name.as_str() {
            "bash" => bash,
            "read_file" => |call, context| answer(context.workspace.read_file(call)),
            "write_file" => |call, context| answer(context.workspace.write_file(call)),
            "edit_file" => |call, context| answer(context.workspace.edit_file(call)),
            "glob" => |call, context| answer(context.workspace.glob(call, context.cancel)?),
            _ => return None,
        };
        Some(Builtin { spec, run })
    });
    let own = [
        (todo_spec(), todo as Run),
        (task_spec(), subagent::task),
        (compress_spec(), compress),
        (ask_spec(), ask),
    ];
    files
        .chain(own.map(|(spec, run)| Builtin { spec, run }))
        .map(|tool| Arc::new(tool) as Arc<dyn Tool>)
        .collect()
}

type Run = fn(&Admitted, &ToolContext<'_>) -> Result<Outcome, Cancelled>;

struct Builtin {
    spec: ToolSpec,
    run: Run,
}

impl Tool for Builtin {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        (self.run)(call, context)
    }

    /// Only a file that was written as a whole shows whether it was written.
    fn effect(&self, call: &ToolCall, context: &ToolContext<'_>) -> Effect {
        if self.spec.name != "write_file" {
            return Effect::Unknowable;
        }
        let (Some(path), Some(content)) = (call.str("path"), call.str("content")) else {
            return Effect::Unclear;
        };
        match context.workspace.matches_file(path, content.as_bytes()) {
            Some(true) => Effect::Present,
            Some(false) => Effect::Absent,
            None => Effect::Unclear,
        }
    }
}

fn answer(answer: Result<String, String>) -> Result<Outcome, Cancelled> {
    Ok(answer.map_or_else(Outcome::Failed, Outcome::Done))
}

fn bash(call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
    if let Some(value) = call.input.get("run_in_background") {
        match value.as_bool() {
            Some(true) => return crate::background::launch(call, context),
            None => {
                return Ok(Outcome::Failed(
                    "run_in_background must be a boolean".into(),
                ));
            }
            Some(false) => {}
        }
    }
    context
        .workspace
        .bash(call, context.cancel)
        .map(Outcome::Command)
}

fn todo(call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
    let items = call.input.get("items").unwrap_or(&Json::Null);
    let updated = {
        let mut todos = context
            .scope
            .todos
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        todos
            .update(items)
            .map(|()| (todos.to_json(), todos.render()))
    };
    Ok(match updated {
        Ok((items, shown)) => {
            context.emit(Event::new("todo", object! {"items" => items}));
            Outcome::Done(shown)
        }
        Err(error) => Outcome::Failed(error),
    })
}

fn compress(_call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
    // Afterwards, because the answers of this round still have to be added.
    context.scope.compress.store(true, Ordering::Relaxed);
    Ok(Outcome::Done("Compressing conversation...".to_owned()))
}

fn ask(call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
    let Some(question) = call.str("question") else {
        return Ok(Outcome::Failed("question must be text".to_owned()));
    };
    let approvals = &context.scope.session.shared.approvals;
    let answer = approvals.ask_question(context.scope, &call.id, question, context.cancel)?;
    Ok(Outcome::Done(match answer {
        Some(answer) => format!("The user answered: {answer}"),
        None => "[no answer] The user declined or did not respond in time. Proceed on your best judgment and say \
                 what you assumed."
            .to_owned(),
    }))
}

fn text() -> Object {
    object! {"type" => "string"}
}

fn one_of(names: &[&str]) -> Object {
    object! {"type" => "string", "enum" => names.iter().copied().collect::<Json>()}
}

fn schema(properties: Object, required: &[&str]) -> Object {
    object! {
        "type" => "object",
        "properties" => properties,
        "required" => required.iter().copied().collect::<Json>(),
    }
}

fn todo_spec() -> ToolSpec {
    let step = object! {
        "content" => text(),
        "status" => one_of(&["pending", "in_progress", "completed"]),
        "activeForm" => text(),
    };
    let steps =
        object! {"type" => "array", "items" => schema(step, &["content", "status", "activeForm"])};
    ToolSpec::new(
        "TodoWrite",
        "Create/replace the task checklist. Use for multi-step work.",
        schema(object! {"items" => steps}, &["items"]),
    )
    .risk(Risk::Write)
}

fn task_spec() -> ToolSpec {
    let arguments = object! {
        "prompt" => text(),
        "agent_type" => one_of(&["Explore", "general-purpose"]),
    };
    ToolSpec::new(
        "task",
        "Delegate isolated work to a subagent with a fresh context. 'Explore' is read-only; 'general-purpose' may \
         also edit files. Returns only the subagent's final summary.",
        schema(arguments, &["prompt"]),
    )
    .risk(Risk::Exec)
}

fn compress_spec() -> ToolSpec {
    ToolSpec::new(
        "compress",
        "Manually compress the conversation to free context.",
        object! {"type" => "object", "properties" => Object::new()},
    )
    .risk(Risk::Write)
}

fn ask_spec() -> ToolSpec {
    ToolSpec::new(
        "ask_user",
        "Ask the human operator one clarifying question and wait for their reply. Use sparingly -- prefer acting on \
         the information you have. The reply may take a while; if nobody answers, you will be told so.",
        schema(object! {"question" => text()}, &["question"]),
    )
    .risk(Risk::Read)
}
