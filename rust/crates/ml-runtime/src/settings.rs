//! What the operator decided, read from the environment.
//!
//! A value that is not understood stops the program. Guessing would mean to run with
//! somebody else's configuration, for example with recording on for an operator who
//! misspelled `false`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ml_protocol::text::{quoted, strip};
use ml_protocol::{Json, Object, object};

use crate::paths::resolve;

/// What shell commands may do besides working in their workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confinement {
    /// Nothing.
    On,
    /// Use the network.
    Network,
    /// Whatever the user of this program may do.
    Off,
}

impl Confinement {
    fn name(self) -> &'static str {
        match self {
            Confinement::On => "on",
            Confinement::Network => "network",
            Confinement::Off => "off",
        }
    }
}

/// The settings of a process.
#[derive(Clone, PartialEq)]
pub struct Settings {
    /// Optional deployment features.
    pub features: crate::extensions::Options,
    /// The model that answers.
    pub model: String,
    /// Where it answers, if not at Anthropic.
    pub base_url: Option<String>,
    /// The credential for it.
    pub api_key: Option<String>,
    /// The model to use after repeated overload.
    pub fallback_model: Option<String>,
    /// Whether a scripted model answers, for trying the program without a key.
    pub fake_llm: bool,
    /// The most tokens of one reply.
    pub max_tokens: u64,
    /// The number of tokens at which the context is summarized.
    pub token_threshold: usize,
    /// How many requests may be under way.
    pub max_concurrent_llm: usize,
    /// How many tools that may run together do so.
    pub max_concurrent_tools: usize,
    /// How many rounds a turn may take.
    pub max_turns: usize,
    /// How many rounds a subagent may take.
    pub subagent_max_rounds: usize,
    /// How deep subagents may nest.
    pub subagent_max_depth: usize,
    /// The tokens that a turn may spend together with its subagents; 0 for no limit.
    pub turn_token_budget: u64,
    /// How long a command may run.
    pub bash_timeout: Duration,
    /// How long a turn waits for a human.
    pub approval_timeout: Duration,
    /// Requests per client and minute that start work; 0 for no limit.
    pub rate_limit_per_minute: u64,
    /// Whether a reviewing agent answers questions before a human does.
    pub guardian: bool,
    /// How many bytes of `AGENTS.md` a session in a checkout is given; 0 for none.
    pub project_doc_max_bytes: usize,
    /// Where sessions get a directory of their own.
    pub workspace_root: PathBuf,
    /// The directories in which sessions may be bound to an existing one.
    pub bindable_roots: Vec<PathBuf>,
    /// Only the trusted terminal caller may work in the directory that contains
    /// its own data. A server never accepts this setting from the environment.
    pub local_terminal: bool,
    /// Where output goes that is too long for the model.
    pub spill_dir: Option<PathBuf>,
    /// Whether turns are recorded in files.
    pub trajectories: bool,
    /// Where, if not below the root of the workspaces.
    pub trajectory_root: Option<PathBuf>,
    /// Whether what people and models wrote is part of the recording.
    pub trajectory_capture_content: bool,
    /// The database for sessions that outlive the process. Without it, none does.
    pub state_db: Option<PathBuf>,
    /// How shell commands are confined.
    pub sandbox: Confinement,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("settings", &self.to_json())
            .field("features", &self.features)
            .finish()
    }
}

impl Settings {
    /// Reads the settings of this process.
    pub fn from_environment() -> Result<Settings, String> {
        let unreadable = std::env::vars_os().find(|(name, value)| {
            let ours = |name: &str| name.starts_with("MINILOOP_") || name.starts_with("ANTHROPIC_");
            name.to_str().is_some_and(ours) && value.to_str().is_none()
        });
        if let Some((name, _)) = unreadable {
            return Err(format!("{} is not UTF-8 text", name.to_string_lossy()));
        }
        Settings::read(&|name| std::env::var(name).ok())
    }

    /// Reads the settings from `variable`, which returns the value of a name if it is set.
    pub fn read(variable: &dyn Fn(&str) -> Option<String>) -> Result<Settings, String> {
        let text = |name: &str| variable(name).filter(|value| !value.is_empty());
        let path = |name: &str| text(name).map(|value| resolve(Path::new(&value)));
        let whole = |name: &str, default: i64| -> Result<i64, String> {
            let Some(value) = variable(name).filter(|value| !strip(value).is_empty()) else {
                return Ok(default);
            };
            integer(&value).ok_or_else(|| refuse(name, &value, "an integer"))
        };
        let flag = |name: &str, default: bool| -> Result<bool, String> {
            let Some(value) = variable(name) else {
                return Ok(default);
            };
            match strip(&value).to_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => Ok(true),
                "" | "0" | "false" | "no" | "off" => Ok(false),
                _ => Err(refuse(
                    name,
                    &value,
                    "a boolean (1/true/yes/on or 0/false/no/off)",
                )),
            }
        };
        let at_least_one = |name: &str, label: &str, default: i64| -> Result<u64, String> {
            match whole(name, default)? {
                value if value >= 1 => Ok(value.unsigned_abs()),
                _ => Err(format!("{label} must be at least 1")),
            }
        };
        let or_off = |name: &str, label: &str| -> Result<u64, String> {
            u64::try_from(whole(name, 0)?)
                .map_err(|_| format!("{label} must be 0 (off) or positive"))
        };
        let max_concurrent_tools =
            at_least_one("MINILOOP_MAX_CONCURRENT_TOOLS", "max_concurrent_tools", 8)?;
        let max_concurrent_llm =
            at_least_one("MINILOOP_MAX_CONCURRENT_LLM", "max_concurrent_llm", 8)?;
        let approval_timeout = match whole("MINILOOP_APPROVAL_TIMEOUT", 300)? {
            seconds if seconds > 0 => Duration::from_secs(seconds.unsigned_abs()),
            _ => return Err("approval_timeout must be positive".to_owned()),
        };
        let sandbox = match strip(&variable("MINILOOP_SANDBOX").unwrap_or_default()) {
            "" | "on" => Confinement::On,
            "network" => Confinement::Network,
            "off" => Confinement::Off,
            other => return Err(refuse("MINILOOP_SANDBOX", other, "on, network or off")),
        };
        let spill = variable("MINILOOP_SPILL_DIR").unwrap_or_else(|| "./var/spill".to_owned());
        let choice = |name: &str, values: &[&str]| -> Result<String, String> {
            let value = strip(&variable(name).unwrap_or_else(|| "off".into())).to_ascii_lowercase();
            let name = match name {
                "MINILOOP_DECISIONS" => "decision_mode",
                "MINILOOP_TOKEN_EFFICIENCY_MODE" => "token_efficiency_mode",
                other => other,
            };
            if !values.contains(&value.as_str()) {
                return Err(format!("{name} must be one of: {}", values.join(", ")));
            }
            Ok(value)
        };
        let ast = flag("MINILOOP_AST_OUTLINE_ENABLED", false)?;
        let ast_path =
            variable("MINILOOP_AST_OUTLINE_BINARY").unwrap_or_else(|| "ast-outline".into());
        let ast_path = strip(&ast_path).to_owned();
        if ast_path.is_empty() {
            return Err("ast_outline_binary must not be empty".into());
        }
        let digest = text("MINILOOP_AST_OUTLINE_SHA256")
            .map(|v| strip(&v).to_ascii_lowercase())
            .filter(|v| !v.is_empty());
        if digest
            .as_ref()
            .is_some_and(|s| s.len() != 64 || !s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err("ast_outline_sha256 must be 64 lowercase hex characters".into());
        }
        if ast && !Path::new(&ast_path).is_absolute() {
            return Err(
                "enabled ast-outline requires an operator-pinned absolute binary path".into(),
            );
        }

        let timeout = variable("MINILOOP_AST_OUTLINE_TIMEOUT")
            .filter(|v| !strip(v).is_empty())
            .unwrap_or_else(|| "10".into());
        let ast_timeout = strip(&timeout)
            .parse::<f64>()
            .ok()
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .filter(|v| !v.is_zero())
            .ok_or("ast_outline_timeout must be positive")?;
        let ast_max_bytes = whole("MINILOOP_AST_OUTLINE_MAX_OUTPUT_BYTES", 1_000_000)?;
        if ast_max_bytes < 1 {
            return Err("ast_outline_max_output_bytes must be positive".into());
        }
        let decisions = choice("MINILOOP_DECISIONS", &["off", "llm", "jev"])?;
        let typesafe_key = text("TYPESAFE_API_KEY")
            .map(|v| strip(&v).to_owned())
            .filter(|v| !v.is_empty());
        if decisions == "jev" && typesafe_key.is_none() {
            return Err("Jev decisions require TYPESAFE_API_KEY".into());
        }
        let features = crate::extensions::Options {
            inspect: false,
            all: matches!(
                choice(
                    "MINILOOP_FEATURES",
                    &["all", "true", "1", "false", "0", "off"]
                )?
                .as_str(),
                "all" | "true" | "1"
            ),
            skills_dir: path("MINILOOP_SKILLS_DIR"),
            memory_root: path("MINILOOP_MEMORY_ROOT"),
            user_resources_root: path("MINILOOP_USER_RESOURCES_ROOT"),
            repo_root: path("MINILOOP_REPO_ROOT"),
            mcp: text("MINILOOP_MCP_SERVERS"),
            workflows: flag("MINILOOP_EXPERIMENTAL_WORKFLOWS", false)?,
            verify: flag("MINILOOP_VERIFY", false)?,
            improve: flag("MINILOOP_IMPROVE", false)?,
            efficiency: choice(
                "MINILOOP_TOKEN_EFFICIENCY_MODE",
                &["off", "shadow", "enforce"],
            )?,
            decisions,
            typesafe_key,
            ast_binary: ast.then(|| PathBuf::from(ast_path)),
            ast_sha256: digest,
            ast_timeout,
            ast_max_bytes: size(ast_max_bytes.unsigned_abs()),
            assistant: flag("MINILOOP_ASSISTANT", false)?,
        };
        Ok(Settings {
            features,
            model: variable("MODEL_ID").unwrap_or_else(|| "claude-sonnet-4-6".to_owned()),
            base_url: text("ANTHROPIC_BASE_URL"),
            api_key: text("ANTHROPIC_API_KEY"),
            fallback_model: text("MINILOOP_FALLBACK_MODEL"),
            // As the other runtimes read it: anything but these three spellings is a yes.
            fake_llm: !["", "0", "false"]
                .contains(&variable("MINILOOP_FAKE_LLM").unwrap_or_default().as_str()),
            max_tokens: at_least_one("MINILOOP_MAX_TOKENS", "max_tokens", 8000)?,
            token_threshold: size(at_least_one(
                "MINILOOP_TOKEN_THRESHOLD",
                "token_threshold",
                100_000,
            )?),
            max_concurrent_llm: size(max_concurrent_llm),
            max_concurrent_tools: size(max_concurrent_tools),
            max_turns: size(at_least_one("MINILOOP_MAX_TURNS", "max_turns", 50)?),
            subagent_max_rounds: size(at_least_one(
                "MINILOOP_SUBAGENT_MAX_ROUNDS",
                "subagent_max_rounds",
                30,
            )?),
            subagent_max_depth: size(at_least_one(
                "MINILOOP_SUBAGENT_MAX_DEPTH",
                "subagent_max_depth",
                2,
            )?),
            turn_token_budget: or_off("MINILOOP_TURN_TOKEN_BUDGET", "turn_token_budget")?,
            bash_timeout: Duration::from_secs(at_least_one(
                "MINILOOP_BASH_TIMEOUT",
                "bash_timeout",
                120,
            )?),
            approval_timeout,
            rate_limit_per_minute: or_off(
                "MINILOOP_RATE_LIMIT_PER_MINUTE",
                "rate_limit_per_minute",
            )?,
            guardian: flag("MINILOOP_GUARDIAN", false)?,
            project_doc_max_bytes: size(or_off(
                "MINILOOP_PROJECT_DOC_MAX_BYTES",
                "project_doc_max_bytes",
            )?),
            workspace_root: resolve(Path::new(
                &variable("MINILOOP_WORKSPACE_ROOT").unwrap_or_else(|| "./workspaces".to_owned()),
            )),
            bindable_roots: variable("MINILOOP_BINDABLE_ROOTS")
                .unwrap_or_default()
                .split(':')
                .filter(|root| !strip(root).is_empty())
                .map(|root| resolve(Path::new(root)))
                .collect(),
            local_terminal: false,
            spill_dir: (!strip(&spill).is_empty()).then(|| resolve(Path::new(&spill))),
            trajectories: flag("MINILOOP_TRAJECTORIES", true)?,
            trajectory_root: path("MINILOOP_TRAJECTORY_ROOT"),
            trajectory_capture_content: flag("MINILOOP_TRAJECTORY_CAPTURE_CONTENT", true)?,
            state_db: path("MINILOOP_STATE_DB"),
            sandbox,
        })
    }

    /// Where turns are recorded, if they are.
    pub fn recordings(&self) -> Option<PathBuf> {
        let root = || {
            let below_workspaces = || self.workspace_root.join(".trajectories");
            self.trajectory_root
                .clone()
                .unwrap_or_else(below_workspaces)
        };
        self.trajectories.then(root)
    }

    /// The settings for whoever wants to check them. Of a credential, only whether it is set.
    pub fn to_json(&self) -> Object {
        let path = |path: &Path| Json::from(path.display().to_string());
        let optional = |value: &Option<PathBuf>| value.as_deref().map(path).unwrap_or(Json::Null);
        object! {
            "enable_features"=>self.features.all,
            "enable_workflows"=>self.features.workflows,
            "decision_mode"=>self.features.decisions.as_str(),
            "token_efficiency_mode"=>self.features.efficiency.as_str(),
            "ast_outline_enabled"=>self.features.ast_binary.is_some(),
            "ast_outline_max_output_bytes"=>self.features.ast_max_bytes,
            "ast_outline_sha256"=>self.features.ast_sha256.as_deref(),
            "ast_outline_timeout"=>Json::float(self.features.ast_timeout.as_secs_f64()),
            "memory_root"=>optional(&self.features.memory_root),
            "repo_root"=>optional(&self.features.repo_root),
            "user_resources_root"=>optional(&self.features.user_resources_root),
            "skills_dir"=>self.features.skills_dir.as_deref().map(path).unwrap_or_else(||Json::from("<builtin>")),
            "model" => self.model.as_str(),
            // Diagnostics run before the HTTP client rejects embedded credentials.
            "base_url" => self.base_url.as_deref().map(|url| {
                if url.contains(['@', '?', '#']) { "<redacted>" } else { url }
            }),
            "api_key" => self.api_key.as_ref().map(|_| "<set>"),
            "max_tokens" => self.max_tokens,
            "token_threshold" => self.token_threshold,
            "max_concurrent_llm" => self.max_concurrent_llm,
            "max_concurrent_tools" => self.max_concurrent_tools,
            "max_turns" => self.max_turns,
            "subagent_max_rounds" => self.subagent_max_rounds,
            "subagent_max_depth" => self.subagent_max_depth,
            "turn_token_budget" => self.turn_token_budget,
            "bash_timeout" => self.bash_timeout.as_secs(),
            "fallback_model" => self.fallback_model.clone(),
            "rate_limit_per_minute" => self.rate_limit_per_minute,
            "approval_timeout" => Json::float(self.approval_timeout.as_secs_f64()),
            "workspace_root" => path(&self.workspace_root),
            "bindable_roots" => self.bindable_roots.iter().map(|root| path(root)).collect::<Json>(),
            "project_doc_max_bytes" => self.project_doc_max_bytes,
            "spill_dir" => optional(&self.spill_dir),
            "trajectory_root" => optional(&self.trajectory_root),
            "trajectory_enabled" => self.trajectories,
            "trajectory_capture_content" => self.trajectory_capture_content,
            "fake_llm" => self.fake_llm,
            "guardian_enabled" => self.guardian,
            "state_db" => optional(&self.state_db),
            "sandbox" => self.sandbox.name(),
        }
    }
}

fn refuse(name: &str, value: &str, expected: &str) -> String {
    let value = quoted(value);
    format!("{name}={value} is not {expected}; refusing to guess. Unset {name} to use the default.")
}

/// Reads a number as Python does: with a sign, and with underscores between digits.
fn integer(text: &str) -> Option<i64> {
    let text = text.trim();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let grouped = digits
        .split('_')
        .all(|group| !group.is_empty() && group.bytes().all(|byte| byte.is_ascii_digit()));
    let number = grouped.then(|| text.replace('_', ""))?;
    number.parse().ok()
}

/// A number that counts things in memory.
fn size(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}
