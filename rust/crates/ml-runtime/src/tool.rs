//! What a tool is, and the set of tools that an agent has.

use std::sync::Arc;

use ml_exec::{CommandResult, Workspace};
use ml_policy::{Admitted, Catalog, SubagentRole, ToolSpec};
use ml_protocol::{CancelToken, Cancelled, Event, RunContext, Secrets, SessionId, ToolCall};

use crate::call::Scope;

/// How a call ended.
#[derive(Clone, Debug)]
pub enum Outcome {
    /// It did what it was asked. The text is the answer that the model gets.
    Done(String),
    /// It did not. The text says why, and the model gets it after `Error: `.
    Failed(String),
    /// It ran a command, which may have failed.
    Command(CommandResult),
}

/// Whether a call that was started by a process that is gone had its effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// It did, so it must not run again.
    Present,
    /// It did not, so it can run.
    Absent,
    /// Nobody can tell this time.
    Unclear,
    /// This tool can never tell.
    Unknowable,
}

/// What a tool can use while it runs.
pub struct ToolContext<'a> {
    /// The workspace of the session.
    pub workspace: &'a Workspace,
    /// Where the input of the turn came from.
    pub run: &'a RunContext,
    /// Tells the tool to stop.
    pub cancel: &'a CancelToken,
    pub(crate) scope: &'a Arc<Scope>,
}

impl ToolContext<'_> {
    /// The session in which it runs.
    pub fn session(&self) -> &SessionId {
        &self.scope.session.id
    }

    /// What must not leave the process. Answers and events are masked in any case.
    pub fn secrets(&self) -> &Secrets {
        &self.scope.session.shared.secrets
    }

    /// Tells clients and the log about something.
    pub fn emit(&self, event: Event) {
        self.scope.emit(event);
    }
}

/// Something that a model can call.
pub trait Tool: Send + Sync {
    /// Its contract.
    fn spec(&self) -> &ToolSpec;

    /// Whether this very call may run at the same time as others. Asked when it is the
    /// call's turn.
    fn parallel(&self, _call: &ToolCall) -> bool {
        self.spec().parallel
    }

    /// Runs a call that the gate let through. It runs on a thread of its own and should end
    /// soon after it is told to stop.
    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled>;

    /// Finds out whether a call had its effect, without repeating it.
    fn effect(&self, _call: &ToolCall, _context: &ToolContext<'_>) -> Effect {
        Effect::Unknowable
    }
}

/// The tools of an agent, and their definitions as they are sent with every request.
#[derive(Clone)]
pub struct Toolbox {
    tools: Vec<Arc<dyn Tool>>,
    catalog: Catalog,
}

impl Toolbox {
    /// A set of tools in the order in which the model sees them. Of two with the same name
    /// the later one counts.
    pub fn new(tools: impl IntoIterator<Item = Arc<dyn Tool>>) -> Toolbox {
        let mut kept: Vec<Arc<dyn Tool>> = Vec::new();
        for tool in tools {
            match kept
                .iter_mut()
                .find(|other| other.spec().name == tool.spec().name)
            {
                Some(other) => *other = tool,
                None => kept.push(tool),
            }
        }
        let catalog = Catalog::new(kept.iter().map(|tool| tool.spec()));
        Toolbox {
            tools: kept,
            catalog,
        }
    }

    /// The tools that belong to a role.
    pub fn for_role(&self, role: SubagentRole) -> Toolbox {
        let tools = self.tools.iter().filter(|tool| role.may_use(tool.spec()));
        Toolbox::new(tools.cloned())
    }

    /// The tool of this name.
    pub fn find(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.iter().find(|tool| tool.spec().name == name)
    }

    /// The names of all tools.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.tools.iter().map(|tool| tool.spec().name.as_str())
    }

    /// The definitions that are sent, and what had to be left out.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }
}
