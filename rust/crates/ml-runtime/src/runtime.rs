//! The sessions of this process.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use ml_exec::{Sandbox, Workspace};
use ml_policy::stuck::Limits;
use ml_policy::{Gate, Mode};
use ml_protocol::{Object, Problems, Secrets, SessionId, Slots, clock, ids, object};
use ml_provider::Caller;
use ml_store::{Journal, Spill, Store, Trajectories};

use crate::approvals::Approvals;
use crate::paths::resolve;
use crate::session::{Birth, Session};
use crate::settings::Settings;
use crate::tool::{Tool, Toolbox};

/// Deleted sessions whose owner is remembered, for recordings that do not name one.
const MAX_OWNERS: usize = 10_000;
/// How long a turn may go on after its session was deleted.
const DELETE_GRACE: Duration = Duration::from_secs(5);
/// How long the turns get to end by themselves when the program stops.
const STOP_GRACE: Duration = Duration::from_millis(250);

/// What all sessions of a process have in common.
pub(crate) struct Shared {
    pub harness: crate::extensions::Harness,
    pub settings: Settings,
    pub caller: Caller,
    pub tool_slots: Slots,
    pub tools: Arc<Toolbox>,
    pub gate: Gate,
    pub limits: Limits,
    pub secrets: Secrets,
    pub journal: Journal,
    pub store: Option<Store>,
    pub spill: Option<Spill>,
    pub trajectories: Option<Trajectories>,
    pub approvals: Approvals,
    pub sandbox: Arc<dyn Sandbox>,
    /// This process, as it is named when it claims a session.
    pub instance: String,
    /// Which program this is, for records.
    pub build: String,
    pub problems: Arc<Problems>,
}

/// What a runtime is made from.
pub struct Parts {
    /// The settings.
    pub settings: Settings,
    /// Who talks to the model.
    pub caller: Caller,
    /// The tools that every session has, in the order in which the model sees them.
    pub tools: Vec<Arc<dyn Tool>>,
    /// The rules for tool calls.
    pub gate: Gate,
    /// When an agent counts as stuck.
    pub limits: Limits,
    /// What must not leave the process.
    pub secrets: Secrets,
    /// How commands are confined. Each session gets the same for its own directory.
    pub sandbox: Arc<dyn Sandbox>,
    /// The database, if sessions are to outlive the process.
    pub store: Option<Store>,
    /// Which program this is, for records.
    pub build: String,
}

/// Why a session was not created, forked or restored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The caller asked for something that does not make sense.
    Invalid(String),
    /// The operator does not allow it.
    Forbidden(String),
    /// It is not possible now.
    Conflict(String),
    /// The program is stopping.
    Stopped,
    /// The machine did not do it.
    Failed(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Invalid(text)
            | Refusal::Forbidden(text)
            | Refusal::Conflict(text)
            | Refusal::Failed(text) => f.write_str(text),
            Refusal::Stopped => f.write_str("session manager is stopped"),
        }
    }
}

impl std::error::Error for Refusal {}

/// What a new session should be like.
#[derive(Clone, Debug, Default)]
pub struct NewSession {
    /// A system prompt of its own.
    pub system: Option<String>,
    /// Another model than the usual one.
    pub model: Option<String>,
    /// How much it asks.
    pub mode: Mode,
    /// Whose it is.
    pub owner: String,
    /// An existing directory to work in, instead of a new one.
    pub workspace: Option<PathBuf>,
}

/// The sessions of this process, and everything that they share.
pub struct Runtime {
    pub(crate) shared: Arc<Shared>,
    sessions: RwLock<HashMap<SessionId, Arc<Session>>>,
    state: Mutex<State>,
    // Session registrations and their durable side effects must appear together.
    // A turn never holds this lock.
    membership: Mutex<()>,
}

#[derive(Default)]
struct State {
    stopped: bool,
    /// Whose the deleted sessions were, oldest first.
    owners: VecDeque<(SessionId, String)>,
    /// Threads that still clean up after a deleted session.
    cleaning: Vec<thread::JoinHandle<()>>,
}

impl Runtime {
    /// Puts a runtime together. Nothing runs yet.
    pub fn new(parts: Parts) -> io::Result<Runtime> {
        Self::with_harness(parts, crate::extensions::Harness::default())
    }

    /// Build the runtime with additional trusted lifecycle and policy hooks.
    pub fn with_harness(
        mut parts: Parts,
        mut harness: crate::extensions::Harness,
    ) -> io::Result<Runtime> {
        let settings = parts.settings;
        harness
            .install(&settings, &mut parts.tools)
            .map_err(io::Error::other)?;
        let problems = Arc::new(Problems::default());
        let tools = Toolbox::new(parts.tools);
        if let Some(problem) = tools.catalog().problem() {
            problems.report(problem);
        }
        let too_short: Vec<&str> = parts.secrets.too_short().collect();
        if !too_short.is_empty() {
            problems.report(format!(
                "secrets too short to be hidden: {}",
                too_short.join(", ")
            ));
        }
        let trajectories = settings
            .recordings()
            .map(|root| Trajectories::open(&root, settings.trajectory_capture_content))
            .transpose()?;
        let approvals = Approvals::new(
            settings.approval_timeout,
            parts.store.clone(),
            parts.secrets.clone(),
            problems.clone(),
        );
        Ok(Runtime {
            shared: Arc::new(Shared {
                harness,
                caller: parts.caller,
                tool_slots: Slots::new(settings.max_concurrent_tools),
                tools: Arc::new(tools),
                gate: parts.gate,
                limits: parts.limits,
                secrets: parts.secrets,
                journal: parts
                    .store
                    .clone()
                    .map_or_else(Journal::in_memory, Journal::durable),
                store: parts.store,
                spill: settings.spill_dir.clone().map(Spill::new),
                trajectories,
                approvals,
                sandbox: parts.sandbox,
                instance: format!("{}-{}", std::process::id(), ids::random_hex(4)),
                build: parts.build,
                problems,
                settings,
            }),
            sessions: RwLock::default(),
            state: Mutex::default(),
            membership: Mutex::new(()),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn changing_sessions(&self) -> MutexGuard<'_, ()> {
        self.membership
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn check_running(&self) -> Result<(), Refusal> {
        if self.state().stopped {
            Err(Refusal::Stopped)
        } else {
            Ok(())
        }
    }

    fn add(&self, session: &Arc<Session>) {
        for module in &self.shared.harness.modules {
            module.opened(session)
        }
        let mut sessions = self
            .sessions
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        sessions.insert(session.id.clone(), session.clone());
    }

    // -- looking

    /// The settings.
    pub fn settings(&self) -> &Settings {
        &self.shared.settings
    }

    /// What waits for a human.
    pub fn approvals(&self) -> &Approvals {
        &self.shared.approvals
    }

    /// The recorded turns, if turns are recorded.
    pub fn trajectories(&self) -> Option<&Trajectories> {
        self.shared.trajectories.as_ref()
    }

    /// The tools of every session.
    pub fn tools(&self) -> &Toolbox {
        &self.shared.tools
    }

    /// What must not leave the process.
    pub fn secrets(&self) -> &Secrets {
        &self.shared.secrets
    }

    /// The database, if there is one.
    pub fn store(&self) -> Option<&Store> {
        self.shared.store.as_ref()
    }

    /// Which program this is.
    pub fn build(&self) -> &str {
        &self.shared.build
    }

    /// Which protections are at work, under the names of the Python version, so that
    /// `python -m mini_loop.audit --url` can judge this program too. Counts what is missing
    /// and does not name it, because everybody can ask.
    pub fn posture(&self, is_authenticated: bool) -> Object {
        let shared = &self.shared;
        let is_stored = shared.store.is_some();
        let sandbox = &shared.sandbox;
        let is_missing = sandbox.kind() == "UnavailableSandbox";
        let reason = sandbox.describe().replacen("unavailable: ", "", 1);
        object! {
            "authenticated" => is_authenticated,
            "state_store" => if is_stored { "SQLiteStateStore" } else { "NullStateStore" },
            "state_store_error" => self.list().iter().find_map(|session| session.record().persist_error()),
            "action_journal" => if is_stored { "DurableActionJournal" } else { "InMemoryActionJournal" },
            "secrets" => "SecretRegistry",
            // Whatever looks like a credential is registered, and no command inherits it. One
            // that is too short to be hidden is reported as a problem.
            "secrets_unregistered" => 0,
            "sandbox" => sandbox.kind(),
            "sandbox_reason" => is_missing.then_some(reason),
            "cache_policy" => "DefaultCachePolicy",
            "stuck_detector" => "DefaultStuckDetector",
            "user_resources" => shared.settings.features.user_resources_root.is_some(),
            "workflows" => shared.settings.features.workflows,
            "trajectories" => shared.trajectories.is_some(),
        }
    }

    /// What the operator should know, without anything that a session said.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = self.shared.problems.list();
        problems.extend(self.shared.journal.problems());
        problems.extend(
            self.shared
                .trajectories
                .iter()
                .flat_map(Trajectories::problems),
        );
        problems
    }

    /// The session with this id.
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        let sessions = self.sessions.read().unwrap_or_else(PoisonError::into_inner);
        sessions.get(&SessionId::new(id)).cloned()
    }

    /// All sessions, oldest first.
    pub fn list(&self) -> Vec<Arc<Session>> {
        let sessions = self.sessions.read().unwrap_or_else(PoisonError::into_inner);
        let mut sessions: Vec<_> = sessions.values().cloned().collect();
        sessions.sort_by(|a, b| {
            a.created_at()
                .total_cmp(&b.created_at())
                .then_with(|| a.id.cmp(&b.id))
        });
        sessions
    }

    /// Whose a session is or was, also after it was deleted.
    pub fn owner_of(&self, id: &str) -> Option<String> {
        if let Some(session) = self.get(id) {
            return Some(session.owner.clone());
        }
        let state = self.state();
        let deleted = state
            .owners
            .iter()
            .rev()
            .find(|(session, _)| session.as_str() == id);
        deleted.map(|(_, owner)| owner.clone())
    }

    // -- creating

    /// Creates a session, in a directory of its own unless it is bound to another.
    pub fn create(&self, new: NewSession) -> Result<Arc<Session>, Refusal> {
        let _change = self.changing_sessions();
        self.check_running()?;
        if new.owner.is_empty() {
            return Err(Refusal::Invalid(
                "owner must be a non-empty string".to_owned(),
            ));
        }
        let bound = new
            .workspace
            .as_deref()
            .map(|path| self.bind(path))
            .transpose()?;
        self.begin(new, bound, None)
    }

    fn begin(
        &self,
        new: NewSession,
        bound: Option<PathBuf>,
        forked_from: Option<Object>,
    ) -> Result<Arc<Session>, Refusal> {
        let id = SessionId::random();
        let is_bound = bound.is_some();
        let directory =
            bound.unwrap_or_else(|| self.shared.settings.workspace_root.join(id.as_str()));
        let session = Session::new(
            &self.shared,
            Birth {
                workspace: self.open(&directory).map_err(Refusal::Failed)?,
                id,
                bound: is_bound,
                system: new.system,
                model: new.model,
                owner: new.owner,
                mode: new.mode,
                created_at: clock::now(),
                forked_from,
            },
        );
        let mut record = session.record();
        record.save_row(&session);
        record.claim_quietly(&session);
        drop(record);
        self.add(&session);
        Ok(session)
    }

    fn open(&self, directory: &Path) -> Result<Workspace, String> {
        let shared = &self.shared;
        Workspace::open(
            directory,
            shared.settings.bash_timeout,
            shared.secrets.clone(),
            &*shared.sandbox,
        )
        .map_err(|error| format!("cannot use {}: {error}", directory.display()))
    }

    // A broad binding root must not make service data accessible to file tools.
    // Check at restore as well, since directories or their links can have changed.
    fn check_binding(&self, path: &Path) -> Result<(), Refusal> {
        let settings = &self.shared.settings;
        let managed = resolve(&settings.workspace_root);
        let private = [
            settings.state_db.clone(),
            settings.recordings(),
            settings.spill_dir.clone(),
            settings.features.skills_dir.clone(),
            settings.features.memory_root.clone(),
            settings.features.user_resources_root.clone(),
        ];
        if path.starts_with(&managed)
            || (!settings.local_terminal
                && (managed.starts_with(path)
                    || private.iter().flatten().any(|reserved| {
                        let reserved = resolve(reserved);
                        path.starts_with(&reserved) || reserved.starts_with(path)
                    })))
        {
            return Err(Refusal::Forbidden(format!(
                "cannot bind {}: it overlaps service data or managed workspaces",
                path.display()
            )));
        }
        Ok(())
    }

    /// The directory that a session may be bound to, or why not. Whether it exists is said
    /// last: to anybody else, the answer would tell which paths there are.
    fn bind(&self, requested: &Path) -> Result<PathBuf, Refusal> {
        let settings = &self.shared.settings;
        let shown = requested.display();
        if settings.bindable_roots.is_empty() {
            return Err(Refusal::Forbidden(
                "workspace binding is disabled: set MINILOOP_BINDABLE_ROOTS to the directories sessions may be bound \
                 to"
                .to_owned(),
            ));
        }
        let path = resolve(&expand_home(requested));
        self.check_binding(&path)?;
        if !settings
            .bindable_roots
            .iter()
            .any(|root| path.starts_with(root))
        {
            return Err(Refusal::Forbidden(format!(
                "cannot bind {shown}: outside every bindable root"
            )));
        }
        if !path.is_dir() {
            return Err(Refusal::Invalid(format!(
                "cannot bind {shown}: not an existing directory"
            )));
        }
        Ok(path)
    }

    /// Creates a session that goes on from the conversation of another one, in a directory
    /// of its own.
    pub fn fork(&self, source: &Arc<Session>) -> Result<Arc<Session>, Refusal> {
        let _change = self.changing_sessions();
        self.check_running()?;
        if !Arc::ptr_eq(&self.shared, &source.shared) || !source.is_accepting() {
            return Err(Refusal::Conflict(
                "the source session is not active here".to_owned(),
            ));
        }
        let mut record = source.record();
        if source.is_busy() {
            return Err(Refusal::Conflict(
                "cannot fork a busy session: its transcript tail is an open turn, not a completed boundary. Wait for \
                 the turn to finish or cancel it."
                .to_owned(),
            ));
        }
        // With the claim the conversation is up to date. Without it, it is as this process
        // knows it, and may end in a turn that another one still runs.
        let claimed = record.claim(source).is_ok();
        let messages = source.messages();
        drop(record);
        let count = messages.len();
        let child = self.begin(
            NewSession {
                system: source.system().map(str::to_owned),
                model: None,
                mode: source.mode(),
                owner: source.owner.clone(),
                workspace: None,
            },
            None,
            Some(object! {"session" => source.id.as_str(), "message_count" => count}),
        )?;
        child.transcript.replace(messages);
        if !claimed {
            child.close_open_turn(&[]);
        }
        child.record().save(&child);
        if claimed {
            let forked = object! {"child" => child.id.as_str(), "message_count" => count};
            source.emit(None, ml_protocol::Event::new("session_forked", forked));
        }
        Ok(child)
    }

    /// Brings back the sessions of the database. One that another process still has comes
    /// back as it is recorded, and is read again when this process gets it. One that cannot
    /// be read stays in the database as it is, and keeps nobody from using the others; that
    /// there is one is the error.
    pub fn restore(&self) -> Result<(), Refusal> {
        let _change = self.changing_sessions();
        self.check_running()?;
        let Some(store) = &self.shared.store else {
            return Ok(());
        };
        let mut failure = None;
        for id in store
            .session_ids()
            .map_err(|error| Refusal::Failed(error.to_string()))?
        {
            if self.get(id.as_str()).is_some() {
                continue;
            }
            match self.restore_one(store, &id) {
                Ok(()) => {}
                Err(Refusal::Stopped) => return Err(Refusal::Stopped),
                Err(refusal) => {
                    failure.get_or_insert(Refusal::Failed(format!(
                        "session {}: {refusal}",
                        id.as_str()
                    )));
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    fn restore_one(&self, store: &Store, id: &SessionId) -> Result<(), Refusal> {
        let row = store
            .load_session(id)
            .map_err(|error| Refusal::Failed(error.to_string()))?;
        // Deleted since the ids were listed.
        let Some(row) = row else {
            return Ok(());
        };
        if row.workspace_bound {
            self.check_binding(&resolve(Path::new(&row.workspace)))?;
        }
        let session = Session::new(
            &self.shared,
            Birth {
                id: row.id,
                workspace: self
                    .open(Path::new(&row.workspace))
                    .map_err(Refusal::Failed)?,
                bound: row.workspace_bound,
                system: row.system,
                model: None,
                owner: row.owner,
                mode: Mode::Interactive,
                created_at: row.created_at,
                forked_from: None,
            },
        );
        let mut record = session.record();
        record.claim_quietly(&session);
        // Read again now: until it was claimed, another process could have moved it on.
        match record.restore(&session) {
            Ok(found) => {
                drop(record);
                if found {
                    self.add(&session);
                }
                Ok(())
            }
            Err(error) => {
                record.release(&session);
                Err(Refusal::Failed(error))
            }
        }
    }

    // -- ending

    /// Deletes a session if this runtime owns it. The session remains usable after
    /// a refused or failed deletion.
    pub fn delete(&self, id: &str, with_trajectories: bool) -> Result<bool, Refusal> {
        let _change = self.changing_sessions();
        self.check_running()?;
        let Some(session) = self.get(id) else {
            return Ok(false);
        };
        {
            let mut record = session.record();
            if let Some(store) = &self.shared.store {
                record.check_owner(&session).map_err(Refusal::Conflict)?;
                store
                    .delete_session(&session.id)
                    .map_err(|error| Refusal::Failed(error.to_string()))?;
            }
            // No new turn or late event may recreate the rows just removed.
            session.close("session deleted");
            record.detach();
        }
        for module in &self.shared.harness.modules {
            module.close(&session)
        }
        self.sessions
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&session.id);
        {
            let mut state = self.state();
            if state.owners.len() == MAX_OWNERS {
                state.owners.pop_front();
            }
            state
                .owners
                .push_back((session.id.clone(), session.owner.clone()));
        }
        self.shared.approvals.drop_session(&session.id);
        let keeps_directory = session.is_bound()
            || self
                .list()
                .iter()
                .any(|other| other.directory() == session.directory());
        let shared = self.shared.clone();
        let clean = move || {
            if !session.wait_idle(DELETE_GRACE) {
                session.cancel("session deleted");
            }
            // Only now: a running command still has the directory as its own.
            if !keeps_directory && let Err(error) = remove_scratch(&session) {
                shared
                    .problems
                    .report(format!("a workspace was not removed: {error}"));
            }
            if with_trajectories
                && let Some(trajectories) = &shared.trajectories
                && let Err(error) = trajectories.delete_for_session(&session.id)
            {
                shared
                    .problems
                    .report(format!("recordings were not removed: {error}"));
            }
        };
        // The answer does not wait for the turn to end.
        match thread::Builder::new()
            .name("cleanup".to_owned())
            .spawn(clean)
        {
            Ok(cleaning) => self.state().cleaning.push(cleaning),
            Err(error) => self
                .shared
                .problems
                .report(format!("cannot clean up: {error}")),
        }
        Ok(true)
    }

    /// Ends all turns and gives the sessions back, so that another process can go on with
    /// them at once.
    pub fn stop(&self) {
        let change = self.changing_sessions();
        if std::mem::replace(&mut self.state().stopped, true) {
            return;
        }
        let sessions = self.list();
        for session in &sessions {
            session.close("session manager stopped");
            self.shared.approvals.drop_session(&session.id);
        }
        drop(change);
        let deadline = Instant::now() + STOP_GRACE;
        for session in &sessions {
            session.wait_idle(deadline.saturating_duration_since(Instant::now()));
        }
        thread::scope(|scope| {
            for session in &sessions {
                scope.spawn(|| session.cancel("session manager stopped"));
            }
        });
        for session in &sessions {
            for module in &self.shared.harness.modules {
                module.close(session)
            }
            session.record().release(session);
        }
        for module in &self.shared.harness.modules {
            module.stop()
        }
        let cleaning = std::mem::take(&mut self.state().cleaning);
        for thread in cleaning {
            // A panic in it was reported by the thread itself.
            let _ = thread.join();
        }
    }
}

/// A stored path alone is not permission to delete a tree. A scratch directory is
/// a direct child of this runtime's workspace root and named after the session.
fn remove_scratch(session: &Session) -> io::Result<()> {
    let directory = session.directory();
    let root = &session.shared.settings.workspace_root;
    if directory.parent() != Some(root.as_path())
        || directory.file_name().and_then(|s| s.to_str()) != Some(session.id.as_str())
        || root.canonicalize()? != *root
    {
        return Ok(());
    }
    match fs::symlink_metadata(directory) {
        Ok(found) if found.is_dir() => fs::remove_dir_all(directory),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn expand_home(path: &Path) -> PathBuf {
    match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => Path::new(&home).join(rest),
        _ => path.to_owned(),
    }
}
