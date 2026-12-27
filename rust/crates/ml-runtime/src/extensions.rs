//! Optional services mounted by the host. Each tool still runs through the normal gate.

use crate::{Session, Tool};
use ml_protocol::Object;
use ml_provider::Request;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// A trusted host extension. Hooks run synchronously. Do not wait for the
/// active turn or take another session's locks from a callback.
pub trait Extension: Send + Sync {
    /// Observe session registration, including restore and fork.
    fn opened(&self, _session: &Session) {}
    /// Check a user turn before recording or dispatch.
    fn before_turn(&self, _session: &Session, _message: &str) -> Result<(), String> {
        Ok(())
    }
    /// Reject an original tool request. Approval remains the gate's responsibility.
    fn before_tool(&self, _session: &Session, _call: &ml_protocol::ToolCall) -> Result<(), String> {
        Ok(())
    }
    /// Observe a masked result after the journal has been updated.
    fn after_tool(&self, _session: &Session, _name: &str, _output: &str) {}
    /// Observe a terminal result after the session has recorded it.
    fn after_turn(&self, _session: &Session, _ok: bool) {}
    /// Add model-visible tools at startup. Conflicting names fail startup.
    fn tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        Vec::new()
    }
    /// Paths relative to /sessions/{id}/. Only called after owner checks.
    fn route(
        &self,
        _session: &Arc<Session>,
        _method: &str,
        _path: &[&str],
        _body: &Object,
    ) -> Option<Result<Object, String>> {
        None
    }
    /// Plain text, untrusted contextual data, for the root model.
    fn context(&self, _session: &Session) -> Option<String> {
        None
    }
    /// Amend the operator prompt once, before hashing or annotating it.
    fn system_prompt(&self, _session: &Session, _prompt: &mut String) {}
    /// Disable provider cache annotations. Any veto wins.
    fn cache_enabled(&self, _session: &Session) -> bool {
        true
    }
    /// Reduce the compaction threshold for this session.
    fn context_limit(&self, _session: &Session) -> Option<usize> {
        None
    }
    /// Apply a request policy before metering and generation.
    fn prepare(&self, _session: &Session, _request: &mut Request) {}
    /// Called once per scheduler pass, with UTC seconds.
    fn tick(&self, _session: &Arc<Session>, _now: u64) {}
    /// Choose an alternate, already confined checkout for a whole call.
    fn workspace(&self, _session: &Session) -> Option<Arc<ml_exec::Workspace>> {
        None
    }
    /// Receive a successful explicit human exchange, with secrets masked.
    fn completed(&self, _session: &Session, _input: &str, _answer: &str) {}
    /// Stop work owned by this session.
    fn close(&self, _session: &Session) {}
    /// Close all remaining module resources.
    fn stop(&self) {}
}

/// Trusted host options. Read them from Settings to get the CLI defaults.
#[derive(Clone, PartialEq)]
pub struct Options {
    /// Disable external discovery for configuration inspection.
    pub inspect: bool,
    /// Mount the tools selected by MINILOOP_FEATURES=all.
    pub all: bool,
    /// Directory of deployment skills, replacing the embedded catalogue.
    pub skills_dir: Option<PathBuf>,
    /// Memory files managed by the operator.
    pub memory_root: Option<PathBuf>,
    /// Separate memory and skill directories per owner.
    pub user_resources_root: Option<PathBuf>,
    /// Repository that may create session worktrees.
    pub repo_root: Option<PathBuf>,
    /// Stdio server definitions. Keep the raw JSON private.
    pub mcp: Option<String>,
    /// Allow read-only workflow runs.
    pub workflows: bool,
    /// Allow sandboxed acceptance checks.
    pub verify: bool,
    /// Allow isolated, reviewable Git proposals.
    pub improve: bool,
    /// Request policy mode (off, shadow, enforce).
    pub efficiency: String,
    /// Typed decision provider (off, llm, jev).
    pub decisions: String,
    /// Private Jev credential.
    pub typesafe_key: Option<String>,
    /// Absolute path of an operator-selected AST executable.
    pub ast_binary: Option<PathBuf>,
    /// Optional expected SHA-256 digest of the executable.
    pub ast_sha256: Option<String>,
    /// Deadline for a single AST operation.
    pub ast_timeout: Duration,
    /// Maximum bytes from a single AST operation.
    pub ast_max_bytes: usize,
    /// Serve the local reminder and review workspace.
    pub assistant: bool,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("all", &self.all)
            .field("mcp_configured", &self.mcp.is_some())
            .field("workflows", &self.workflows)
            .field("verify", &self.verify)
            .field("improve", &self.improve)
            .field("assistant", &self.assistant)
            .field("decisions", &self.decisions)
            .field("efficiency", &self.efficiency)
            .finish_non_exhaustive()
    }
}

/// Host composition. A veto cannot bypass permissions, a lease or journal checks.
#[derive(Default, Clone)]
pub struct Harness {
    pub(crate) modules: Vec<Arc<dyn Extension>>,
}
impl Harness {
    /// Register a trusted extension before construction. Per-user state belongs to
    /// the session, never in mutable process-wide settings.
    pub fn with(mut self, extension: Arc<dyn Extension>) -> Self {
        self.modules.push(extension);
        self
    }

    pub(crate) fn install(
        &mut self,
        settings: &crate::Settings,
        tools: &mut Vec<Arc<dyn Tool>>,
    ) -> Result<(), String> {
        let opts = &settings.features;
        let builtins = crate::builtins::tools();
        let default_tools = tools.len() == builtins.len()
            && builtins
                .iter()
                .all(|t| tools.iter().any(|u| u.spec().name == t.spec().name));
        if default_tools
            || opts.all
            || opts.skills_dir.is_some()
            || opts.memory_root.is_some()
            || opts.user_resources_root.is_some()
            || opts.mcp.is_some()
        {
            self.modules
                .push(Arc::new(crate::knowledge::Knowledge::new(settings)?));
        }
        if opts.all {
            self.modules.push(Arc::new(crate::background::Background));
            self.modules
                .push(Arc::new(crate::coordination::Coordination::new(settings)?));
        }
        if opts.all || opts.assistant {
            self.modules
                .push(Arc::new(crate::assistant::Planner::new(opts.assistant)));
        }
        if opts.assistant {
            self.modules
                .push(Arc::new(crate::proactive::Proactive::new()));
        }
        if opts.workflows
            || opts.verify
            || opts.improve
            || opts.efficiency != "off"
            || opts.decisions != "off"
            || opts.ast_binary.is_some()
        {
            self.modules
                .push(Arc::new(crate::workflows::Workflows::new(settings)?));
        }
        for module in &self.modules {
            for tool in module.clone().tools() {
                if tools.iter().any(|t| t.spec().name == tool.spec().name) {
                    return Err(format!("duplicate extension tool {}", tool.spec().name));
                }
                tools.push(tool);
            }
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn context_limit(&self) -> usize {
        self.shared
            .harness
            .modules
            .iter()
            .filter_map(|m| m.context_limit(self))
            .fold(self.shared.settings.token_threshold, usize::min)
            .max(1)
    }
    /// Read a session-private namespace. Missing state starts empty.
    pub fn feature(&self, name: &str) -> Result<Object, String> {
        if let Some(store) = &self.shared.store {
            return store.feature(self.id(), name).map_err(|e| e.to_string());
        }
        Ok(self
            .features
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(name)
            .cloned()
            .unwrap_or_default())
    }
    /// Atomic state change. The closure runs while holding a transaction and
    /// must not perform I/O or call back into the session. Err rolls back.
    pub fn update_feature<T>(
        &self,
        name: &str,
        f: impl FnOnce(&mut Object) -> Result<T, String>,
    ) -> Result<T, String> {
        if !self.is_accepting() {
            return Err("session closed".into());
        }
        let update = |mut data: Object| {
            let result = f(&mut data)?;
            let safe = self.shared.secrets.mask_object(&data);
            if safe.write(ml_protocol::json::Style::COMPACT).len() > 4 * 1024 * 1024 {
                return Err("session extension data exceeds 4 MiB".to_owned());
            }
            Ok((result, safe))
        };
        if let Some(store) = &self.shared.store {
            self.record().check_owner(self)?;
            let mut refused = None;
            let result = store.update_feature(self.id(), &self.shared.instance, name, |data| {
                update(data).inspect_err(|e| refused = Some(e.clone()))
            });
            return result.map_err(|e| refused.unwrap_or_else(|| e.to_string()));
        }
        let mut states = self
            .features
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (result, data) = update(states.get(name).cloned().unwrap_or_default())?;
        states.insert(name.to_owned(), data.into_inner());
        Ok(result)
    }
    /// Called by an authenticated owner after the core routes have been checked.
    pub fn extension_route(
        self: &Arc<Self>,
        method: &str,
        path: &[&str],
        body: &Object,
    ) -> Option<Result<Object, String>> {
        if method != "GET" {
            if !self.is_accepting() {
                return Some(Err("session closed".into()));
            }
            if let Err(reason) = self.record().check_owner(self) {
                return Some(Err(reason));
            }
        }
        let secrets = &self.shared.secrets;
        self.shared
            .harness
            .modules
            .iter()
            .find_map(|ext| ext.route(self, method, path, body))
            .map(|out| {
                out.map(|value| secrets.mask_object(&value).into_inner())
                    .map_err(|error| secrets.mask(&error).into_inner())
            })
    }
}

/// Run one scheduler pass on the host clock. Synchronous embedders can drive
/// this explicitly. No work is scheduled by an offline command.
impl crate::Runtime {
    /// Offer the time in Unix seconds to each live session's services.
    pub fn tick(&self, now: u64) {
        for session in self.list() {
            if session.is_accepting() {
                for ext in &self.shared.harness.modules {
                    ext.tick(&session, now)
                }
            }
        }
    }
}

/// Root-only commands with a small fixed schema. Validation happens again on
/// the actual call. A provider's schema support is never relied on for this.
pub(crate) struct Command {
    spec: ml_policy::ToolSpec,
    fields: &'static [&'static str],
    handle: fn(&Arc<Session>, &str, &Object) -> Result<Object, String>,
}

impl Command {
    pub(crate) fn make(
        name: &str,
        description: &str,
        risk: ml_policy::Risk,
        fields: &'static [&'static str],
        handle: fn(&Arc<Session>, &str, &Object) -> Result<Object, String>,
    ) -> Arc<dyn Tool> {
        use ml_protocol::{Json, object};
        let properties: Object = fields
            .iter()
            .map(|name| (*name, object! {"type"=>"string"}))
            .collect();
        let spec=ml_policy::ToolSpec::new(name,description,object!{
            "type"=>"object","properties"=>properties,"required"=>fields.iter().copied().collect::<Json>(),
            "additionalProperties"=>false,
        }).risk(risk);
        Arc::new(Self {
            spec,
            fields,
            handle,
        })
    }
}

impl Tool for Command {
    fn spec(&self) -> &ml_policy::ToolSpec {
        &self.spec
    }
    fn run(
        &self,
        call: &ml_policy::Admitted,
        ctx: &crate::ToolContext<'_>,
    ) -> Result<crate::Outcome, ml_protocol::Cancelled> {
        use crate::Outcome;
        ctx.cancel.check()?;
        if ctx.scope.role.is_some() {
            return Ok(Outcome::Failed("Requires the root agent".into()));
        }
        if call
            .input
            .iter()
            .any(|(key, _)| !self.fields.contains(&key))
            || self.fields.iter().any(|k| {
                call.str(k)
                    .is_none_or(|v| v.trim().is_empty() || v.len() > 8192)
            })
        {
            return Ok(Outcome::Failed(
                "Invalid arguments, expected bounded non-empty strings".into(),
            ));
        }
        Ok(
            match (self.handle)(&ctx.scope.session, &call.name, &call.input) {
                Ok(data) => Outcome::Done(data.write(ml_protocol::Style::COMPACT)),
                Err(error) => Outcome::Failed(error),
            },
        )
    }
}
