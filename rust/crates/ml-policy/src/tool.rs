//! What a tool says about itself, and which tools a subagent gets.

use ml_protocol::{Object, object};

/// How far the consequences of a tool reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    /// Looks at something.
    Read,
    /// Changes files or the state of the session.
    Write,
    /// Runs code, or starts an agent that can.
    Exec,
    /// Acts outside this machine.
    External,
}

impl Risk {
    /// The name used in events and messages.
    pub fn name(self) -> &'static str {
        match self {
            Risk::Read => "read",
            Risk::Write => "write",
            Risk::Exec => "exec",
            Risk::External => "external",
        }
    }
}

/// The contract of a tool: what the model is told, and what the gate goes by.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSpec {
    /// The name by which the model calls it.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// The JSON schema of its arguments.
    pub input_schema: Object,
    /// How far its consequences reach. A tool that does not say is treated like one that
    /// acts outside this machine: a missing claim must not open the gate.
    pub risk: Option<Risk>,
    /// Whether it may run at the same time as other such tools.
    pub parallel: bool,
    /// What it lets an agent do. A subagent gets the tools whose capabilities all belong
    /// to its role, and none that names no capability.
    pub capabilities: Vec<String>,
}

impl ToolSpec {
    /// A tool of which nothing but its schema is known.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Object,
    ) -> ToolSpec {
        ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema,
            risk: None,
            parallel: false,
            capabilities: Vec::new(),
        }
    }

    /// Declares the risk.
    pub fn risk(self, risk: Risk) -> ToolSpec {
        ToolSpec {
            risk: Some(risk),
            ..self
        }
    }

    /// Declares that it may run at the same time as other such tools.
    pub fn parallel(self) -> ToolSpec {
        ToolSpec {
            parallel: true,
            ..self
        }
    }

    /// Declares what it lets an agent do.
    pub fn capability(mut self, name: &str) -> ToolSpec {
        self.capabilities.push(name.to_owned());
        self
    }

    /// The definition that is sent to the model, with its description cut to `limit`.
    pub(crate) fn definition(&self, limit: usize) -> Object {
        let cut = ml_protocol::text::head(&self.description, limit);
        let ellipsis = if cut.len() < self.description.len() {
            "..."
        } else {
            ""
        };
        object! {
            "name" => &self.name,
            "description" => format!("{cut}{ellipsis}"),
            "input_schema" => self.input_schema.clone(),
        }
    }
}

/// What a subagent is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentRole {
    /// Finds something out and changes nothing.
    Explore,
    /// Completes a task, and may edit files and run commands.
    Worker,
}

impl SubagentRole {
    /// Reads the name that a model gives, in any case.
    pub fn from_name(name: &str) -> Option<SubagentRole> {
        match ml_protocol::text::strip(name).to_lowercase().as_str() {
            "explore" => Some(SubagentRole::Explore),
            "worker" | "general-purpose" => Some(SubagentRole::Worker),
            _ => None,
        }
    }

    /// Whether everything that `tool` lets an agent do belongs to this role.
    pub fn may_use(self, tool: &ToolSpec) -> bool {
        let allowed = |capability: &String| match capability.as_str() {
            "repo.read"
            | "repo.search"
            | "repo.semantic_outline"
            | "repo.symbol"
            | "repo.references" => true,
            "workspace.write" | "process.exec" | "observation.recover" => {
                self == SubagentRole::Worker
            }
            _ => false,
        };
        !tool.capabilities.is_empty() && tool.capabilities.iter().all(allowed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(capabilities: &[&str]) -> ToolSpec {
        capabilities
            .iter()
            .fold(ToolSpec::new("t", "", Object::new()), |tool, name| {
                tool.capability(name)
            })
    }

    #[test]
    fn a_role_gets_only_tools_that_fit_completely() {
        let (explore, worker) = (SubagentRole::Explore, SubagentRole::Worker);
        assert!(explore.may_use(&tool(&["repo.read", "repo.search"])));
        assert!(!explore.may_use(&tool(&["repo.read", "workspace.write"])));
        assert!(worker.may_use(&tool(&["repo.read", "workspace.write", "process.exec"])));
        assert!(!worker.may_use(&tool(&["repo.read", "team.manage"])));
        assert!(!worker.may_use(&tool(&[])), "no claim is no permission");
    }

    #[test]
    fn roles_are_read_as_models_write_them() {
        assert_eq!(
            SubagentRole::from_name(" Explore\n"),
            Some(SubagentRole::Explore)
        );
        assert_eq!(
            SubagentRole::from_name("General-Purpose"),
            Some(SubagentRole::Worker)
        );
        assert_eq!(SubagentRole::from_name("reviewer"), None);
    }
}
