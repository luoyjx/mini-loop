//! A directory to run sessions in, a model that does as it is told, and tools that do too.

// Every test file has its own copy of this module and uses a part of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use ml_contracts::{Expect, fixture};
use ml_exec::sandbox::Unconfined;
use ml_policy::{Admitted, Gate, Risk, ToolSpec, stuck};
use ml_protocol::{
    Block, CancelToken, Cancelled, Json, Object, RunContext, Secrets, Slots, Usage, ids, object,
};
use ml_provider::scripted::Scripted;
use ml_provider::{Caller, Delta, ModelPermit, Provider, ProviderError, Reply, Request};
use ml_runtime::{
    Frame, NewSession, Outcome, Parts, Runtime, Session, Settings, Tool, ToolContext, TurnError,
    Watcher, builtins,
};
use ml_store::Store;

/// Longer than anything here takes. What waits for so long fails instead of hanging.
pub const LONG: Duration = Duration::from_secs(20);

/// A directory of its own for one test, and what a runtime in it is made from.
pub struct Lab {
    /// The directory, without symbolic links. It is removed in the end.
    pub root: PathBuf,
    variables: BTreeMap<String, String>,
    /// The tools of the runtime.
    pub tools: Vec<Arc<dyn Tool>>,
    pub gate: Gate,
    pub limits: stuck::Limits,
    pub secrets: Secrets,
}

impl Lab {
    pub fn new(name: &str) -> Lab {
        let root = env::temp_dir().join(format!("ml-runtime-{name}-{}", ids::random_hex(6)));
        fs::create_dir_all(&root).unwrap();
        let lab = Lab {
            root: root.canonicalize().unwrap(),
            variables: BTreeMap::new(),
            tools: builtins::tools(),
            gate: Gate::default(),
            limits: stuck::Limits::default(),
            secrets: Secrets::default(),
        };
        let below = |name: &str| lab.root.join(name).display().to_string();
        let (workspaces, spill) = (below("workspaces"), below("spill"));
        lab.set("MINILOOP_WORKSPACE_ROOT", &workspaces)
            .set("MINILOOP_SPILL_DIR", &spill)
            .set("MINILOOP_TRAJECTORIES", "0")
    }

    /// Sets an environment variable that the runtime reads.
    pub fn set(mut self, name: &str, value: &str) -> Lab {
        self.variables.insert(name.to_owned(), value.to_owned());
        self
    }

    /// Keeps sessions in a database.
    pub fn stored(self) -> Lab {
        let path = self.database().display().to_string();
        self.set("MINILOOP_STATE_DB", &path)
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("state.db")
    }

    /// Replaces the tool of the same name, or adds one.
    pub fn tool(mut self, tool: impl Tool + 'static) -> Lab {
        let tool: Arc<dyn Tool> = Arc::new(tool);
        match self
            .tools
            .iter_mut()
            .find(|other| other.spec().name == tool.spec().name)
        {
            Some(other) => *other = tool,
            None => self.tools.push(tool),
        }
        self
    }

    /// Offers exactly the tools that a session in Python has without optional features. The
    /// one for skills only stands there, so that the model is sent the same definitions.
    pub fn python_tools(mut self) -> Lab {
        let recorded = fixture("lifecycle");
        let events = recorded.list("cases")[0].list("events");
        let catalog = events
            .iter()
            .find(|event| event.text("type") == "tool_catalog")
            .unwrap();
        let schemas = catalog.list("schemas");
        let position = schemas
            .iter()
            .position(|schema| schema.text("name") == "load_skill")
            .unwrap();
        let schema = &schemas[position];
        let spec = ToolSpec::new(
            schema.text("name"),
            schema.text("description"),
            schema.map("input_schema").clone(),
        );
        self.tools.insert(
            position,
            Arc::new(Fake::new(spec.risk(Risk::Read), |_, _| {
                Ok(Outcome::Failed("there are no skills here".to_owned()))
            })),
        );
        self
    }

    pub fn settings(&self) -> Settings {
        Settings::read(&|name| self.variables.get(name).cloned()).unwrap()
    }

    pub fn runtime(&self, provider: impl Provider + 'static) -> Runtime {
        self.runtime_with(Arc::new(provider))
    }

    pub fn runtime_with(&self, provider: Arc<dyn Provider>) -> Runtime {
        self.assemble(provider, self.settings())
    }

    fn assemble(&self, provider: Arc<dyn Provider>, settings: Settings) -> Runtime {
        self.with_harness(provider, settings, Default::default())
    }
    pub fn with_harness(
        &self,
        provider: Arc<dyn Provider>,
        settings: Settings,
        harness: ml_runtime::extensions::Harness,
    ) -> Runtime {
        let store = settings
            .state_db
            .as_deref()
            .map(|path| Store::open(path).unwrap());
        Runtime::with_harness(
            Parts {
                caller: Caller {
                    provider,
                    slots: Slots::new(settings.max_concurrent_llm),
                    fallback_model: settings.fallback_model.clone(),
                    show_progress: true,
                    secrets: self.secrets.clone(),
                },
                tools: self.tools.clone(),
                gate: self.gate.clone(),
                limits: self.limits,
                secrets: self.secrets.clone(),
                sandbox: Arc::new(Unconfined),
                store,
                build: "test".to_owned(),
                settings,
            },
            harness,
        )
        .unwrap()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        // What is left over in the temporary directory hides nothing.
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A new session of somebody without a name.
pub fn anonymous() -> NewSession {
    NewSession {
        owner: "anonymous".to_owned(),
        ..NewSession::default()
    }
}

/// A reply that says something and may call tools.
pub fn reply(content: Vec<Block>, stop_reason: &str) -> Reply {
    Reply {
        id: None,
        model: Some("claude-sonnet-4-6".to_owned()),
        content,
        stop_reason: Some(stop_reason.to_owned()),
        usage: Some(usage(10, 1)),
    }
}

pub fn usage(input: u64, output: u64) -> Usage {
    Usage(object! {"input_tokens" => input, "output_tokens" => output})
}

/// A reply that only says something.
pub fn says(text: &str) -> Reply {
    reply(vec![Block::text(text)], "end_turn")
}

/// A reply that calls one tool.
pub fn calls(id: &str, name: &str, input: Object) -> Reply {
    reply(vec![Block::new_tool_use(id, name, input)], "tool_use")
}

/// A model that says these things one after the other.
pub fn script(replies: impl IntoIterator<Item = Reply>) -> Scripted {
    Scripted::new(replies.into_iter().map(Ok))
}

/// A model that starts to answer and never ends, until it is stopped.
pub struct Silent;

impl Provider for Silent {
    fn send(
        &self,
        _permit: &ModelPermit<'_>,
        _request: &Request,
        _progress: &mut dyn FnMut(Delta<'_>),
        cancel: &CancelToken,
    ) -> Result<Reply, ProviderError> {
        cancel
            .wait(LONG)
            .map(|()| panic!("nobody stopped it"))
            .map_err(ProviderError::from)
    }

    fn describe(&self) -> Object {
        object! {"provider" => "silent"}
    }
}

type Run = dyn Fn(&Admitted, &ToolContext<'_>) -> Result<Outcome, Cancelled> + Send + Sync;

/// A tool that does what the test says.
pub struct Fake {
    spec: ToolSpec,
    run: Box<Run>,
}

impl Fake {
    pub fn new(
        spec: ToolSpec,
        run: impl Fn(&Admitted, &ToolContext<'_>) -> Result<Outcome, Cancelled> + Send + Sync + 'static,
    ) -> Fake {
        Fake {
            spec,
            run: Box::new(run),
        }
    }

    /// Takes the place of `bash`.
    pub fn bash(
        run: impl Fn(&Admitted, &ToolContext<'_>) -> Result<Outcome, Cancelled> + Send + Sync + 'static,
    ) -> Fake {
        let bash = ml_exec::specs()
            .into_iter()
            .find(|spec| spec.name == "bash")
            .unwrap();
        Fake::new(bash, run)
    }
}

impl Tool for Fake {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        (self.run)(call, context)
    }
}

/// What a client has received so far.
pub fn received(watcher: &Watcher) -> Vec<Frame> {
    std::iter::from_fn(|| watcher.next(Duration::ZERO)).collect()
}

/// Waits until a client gets an event of this kind.
pub fn wait_for(watcher: &Watcher, kind: &str) -> Frame {
    let deadline = Instant::now() + LONG;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let frame = watcher
            .next(left)
            .unwrap_or_else(|| panic!("there was no {kind}"));
        if frame.kind() == kind {
            return frame;
        }
    }
}

/// Waits until something is the case.
pub fn eventually(what: &str, mut is_so: impl FnMut() -> bool) {
    let deadline = Instant::now() + LONG;
    while !is_so() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

/// The kinds of these events, without those that only show progress.
pub fn kinds(frames: &[Frame]) -> Vec<&str> {
    frames
        .iter()
        .filter(|frame| !frame.ephemeral)
        .map(Frame::kind)
        .collect()
}

/// The conversation as JSON.
pub fn conversation(session: &Session) -> Json {
    session
        .messages()
        .iter()
        .map(|message| message.to_json())
        .collect()
}

/// The files below a directory with their contents.
pub fn files(directory: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut open = vec![directory.to_owned()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else {
                let name = path.strip_prefix(directory).unwrap().display().to_string();
                found.insert(name, fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }
    found
}

impl Lab {
    /// A runtime with settings that no variable can express, such as a limit of a few
    /// milliseconds.
    pub fn runtime_after(
        &self,
        provider: impl Provider + 'static,
        change: impl FnOnce(&mut Settings),
    ) -> Runtime {
        let mut settings = self.settings();
        change(&mut settings);
        self.assemble(Arc::new(provider), settings)
    }
}

/// A trigger on a test database models a write error without damaging SQLite's
/// mapped pages. The other tables can still be read to check what was saved.
pub fn reject_inserts(path: &Path, table: &str) {
    assert!(matches!(table, "approvals" | "messages"));
    let script = format!(
        "CREATE TRIGGER refuse BEFORE INSERT ON {table} BEGIN SELECT RAISE(FAIL, 'unavailable'); END"
    );
    let result = std::process::Command::new("python3")
        .args([
            "-I",
            "-c",
            "import sqlite3, sys; sqlite3.connect(sys.argv[1]).execute(sys.argv[2])",
        ])
        .arg(path)
        .arg(script)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// Which agent sends a request: `reviewer`, the role of a subagent, or `main`. A request
/// for a summary has no system prompt and is a `summary`.
pub fn sender(request: &Request) -> String {
    let Some(system) = &request.system else {
        return "summary".to_owned();
    };
    let system = system.write(ml_protocol::Style::UNICODE);
    if system.contains("You are a security reviewer.") {
        return "reviewer".to_owned();
    }
    let role = system.split_once("You are a ").map(|(_, rest)| rest);
    let role = role.and_then(|rest| rest.split_once(" subagent in "));
    role.map_or("main", |(role, _)| role).to_owned()
}

pub mod bench;

/// Asks for a turn and waits for its answer.
pub fn turn(session: &Arc<Session>, message: &str) -> Result<String, TurnError> {
    let turn = session.submit(message, RunContext::untrusted())?;
    turn.wait_for(LONG).expect("the turn does not end")
}
