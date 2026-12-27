//! One conversation, and the turns that advance it one after the other.

use std::any::Any;
use std::collections::VecDeque;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use ml_context::todo::Todos;
use ml_exec::Workspace;
use ml_policy::Mode;
use ml_policy::stuck::Activity;
use ml_protocol::message::Role;
use ml_protocol::slots::Ticket;
use ml_protocol::text::{head, len};
use ml_protocol::{
    Block, CancelToken, Event, Json, Masked, Message, Object, RunContext, SessionId, Slots, clock,
    object,
};
use ml_store::{SessionRow, Store, StoreError};

use crate::agent::Agent;
use crate::instructions;
use crate::record::{Origin, Record, Watcher};
use crate::runtime::Shared;
use crate::transcript::{NOT_RUN_RESULT, Transcript, UNKNOWN_RESULT};

/// The longest instruction that is put between two rounds, in characters.
const MAX_STEER: usize = 16_000;
/// How many of them wait at most. The oldest makes room: the latest is what counts.
const MAX_STEERS: usize = 100;

/// Why a turn has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnError {
    /// The session takes no more turns, because it was deleted or the program is stopping.
    Closed(String),
    /// Another process has the session.
    Lost(String),
    /// Somebody stopped the turn.
    Cancelled,
    /// Something failed without which the turn could not go on.
    Failed(String),
}

impl fmt::Display for TurnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TurnError::Closed(text) | TurnError::Lost(text) | TurnError::Failed(text) => {
                f.write_str(text)
            }
            TurnError::Cancelled => f.write_str("the turn was cancelled"),
        }
    }
}

impl std::error::Error for TurnError {}

/// A turn that was asked for. It goes on whether or not anybody waits for it.
#[derive(Clone, Debug)]
pub struct Turn(Arc<Outcome>);

#[derive(Debug, Default)]
struct Outcome {
    result: Mutex<Option<Result<String, TurnError>>>,
    known: Condvar,
}

impl Turn {
    /// Waits for the answer.
    pub fn wait(&self) -> Result<String, TurnError> {
        loop {
            if let Some(result) = self.wait_for(Duration::from_secs(3600)) {
                return result;
            }
        }
    }

    /// Waits for the answer, but not longer than `time`.
    pub fn wait_for(&self, time: Duration) -> Option<Result<String, TurnError>> {
        let result = self.0.result.lock().unwrap_or_else(PoisonError::into_inner);
        self.0
            .known
            .wait_timeout_while(result, time, |result| result.is_none())
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .clone()
    }

    fn end(&self, result: Result<String, TurnError>) {
        *self.0.result.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        self.0.known.notify_all();
    }
}

/// What can be changed while a turn runs.
struct Control {
    mode: Mode,
    /// Changes of the mode that the model has not been told yet.
    notes: Vec<String>,
    steering: VecDeque<String>,
    status: String,
    run_count: u64,
    running: Option<(CancelToken, Turn)>,
    /// Why the turn has to end, if it was not a person who stopped it.
    failure: Option<TurnError>,
    closed: Option<String>,
    cancel_reason: Option<String>,
}

/// What a session is created with.
pub(crate) struct Birth {
    pub id: SessionId,
    pub workspace: Workspace,
    pub bound: bool,
    pub system: Option<String>,
    pub model: Option<String>,
    pub owner: String,
    pub mode: Mode,
    pub created_at: f64,
    pub forked_from: Option<Object>,
}

/// One conversation. Turns run one after the other; different sessions run at the same time.
pub struct Session {
    pub(crate) jobs: crate::background::Jobs,
    pub(crate) observations: crate::proactive::Jobs,
    pub(crate) planner: crate::assistant::State,
    pub(crate) features: Mutex<std::collections::HashMap<String, Object>>,
    pub(crate) id: SessionId,
    pub(crate) shared: Arc<Shared>,
    pub(crate) workspace: Workspace,
    pub(crate) owner: String,
    pub(crate) model: String,
    pub(crate) transcript: Transcript,
    pub(crate) todos: Arc<Mutex<Todos>>,
    pub(crate) activity: Arc<Mutex<Activity>>,
    /// What its checkout says about how to work in it.
    instructions: String,
    bound: bool,
    system: Option<String>,
    created_at: f64,
    forked_from: Option<Object>,
    control: Mutex<Control>,
    pub(crate) gate: Slots,
    agent: Mutex<Agent>,
    record: Mutex<Record>,
}

impl Session {
    pub(crate) fn new(shared: &Arc<Shared>, birth: Birth) -> Arc<Session> {
        let transcript = Transcript::default();
        let (todos, activity) = (Arc::default(), Arc::default());
        let agent = Agent::of_session(
            shared,
            &birth,
            transcript.clone(),
            Arc::clone(&todos),
            Arc::clone(&activity),
        );
        let settings = &shared.settings;
        let instructions = if birth.bound {
            let (roots, limit) = (&settings.bindable_roots, settings.project_doc_max_bytes);
            instructions::load(birth.workspace.root(), roots, limit, &shared.secrets)
        } else {
            String::new()
        };
        Arc::new(Session {
            features: Mutex::default(),
            jobs: Default::default(),
            observations: Default::default(),
            planner: Default::default(),
            record: Mutex::new(Record::new(shared.store.clone(), &shared.instance)),
            shared: shared.clone(),
            model: birth.model.unwrap_or_else(|| shared.settings.model.clone()),
            id: birth.id,
            workspace: birth.workspace,
            owner: birth.owner,
            transcript,
            todos,
            activity,
            instructions,
            bound: birth.bound,
            system: birth.system,
            created_at: birth.created_at,
            forked_from: birth.forked_from,
            control: Mutex::new(Control {
                mode: birth.mode,
                notes: Vec::new(),
                steering: VecDeque::new(),
                status: "idle".to_owned(),
                run_count: 0,
                running: None,
                failure: None,
                closed: None,
                cancel_reason: None,
            }),
            gate: Slots::new(1),
            agent: Mutex::new(agent),
        })
    }

    /// The record of what happened. Lock it before `control`, never after.
    pub(crate) fn record(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn control(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // -- facts

    /// Its id.
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    /// Whose it is.
    pub fn owner(&self) -> &str {
        &self.owner
    }

    /// When it was created.
    pub fn created_at(&self) -> f64 {
        self.created_at
    }

    /// Its directory.
    pub fn directory(&self) -> &Path {
        self.workspace.root()
    }

    /// Whether that directory was there before the session and has to outlive it.
    pub fn is_bound(&self) -> bool {
        self.bound
    }

    /// Whether a turn is running.
    pub fn is_busy(&self) -> bool {
        self.control().running.is_some()
    }

    /// The conversation as the model sees it. Not masked.
    pub fn messages(&self) -> Vec<Arc<Message>> {
        self.transcript.messages()
    }

    /// Which version of the conversation that is.
    pub fn epoch(&self) -> u64 {
        self.record().epoch()
    }

    pub(crate) fn mode(&self) -> Mode {
        if self.planner.restricted() {
            Mode::ReadOnly
        } else {
            self.control().mode
        }
    }

    pub(crate) fn system(&self) -> Option<&str> {
        self.system.as_deref()
    }

    pub(crate) fn instructions(&self) -> &str {
        &self.instructions
    }

    /// What clients are told about the session.
    pub fn info(&self) -> Object {
        let record = self.record();
        let waiting = !self.shared.approvals.list(Some(&self.id)).is_empty();
        let stuck = {
            let activity = self.activity.lock().unwrap_or_else(PoisonError::into_inner);
            activity.inspect(&self.shared.limits).is_some()
        };
        let todos = self
            .todos
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_json();
        let control = self.control();
        let activity = match control.status.as_str() {
            "running" if waiting => "awaiting_approval",
            "running" if stuck => "stuck",
            status => status,
        };
        let mut info = object! {
            "id" => self.id.as_str(),
            "status" => control.status.as_str(),
            "activity" => activity,
            "busy" => control.running.is_some(),
            "cancel_reason" => control.cancel_reason.clone(),
            "created_at" => Json::float(self.created_at),
            "run_count" => control.run_count,
            "permission_mode" => control.mode.name(),
            "pending_steering" => control.steering.len(),
            "workspace" => self.workspace.root().display().to_string(),
            "workspace_bound" => self.bound,
            "model" => self.model.as_str(),
            "message_count" => self.transcript.len(),
            "todos" => todos,
        };
        for (key, value) in record.describe() {
            info.insert(key, value);
        }
        if self.planner.restricted() {
            info.insert("plan_mode", true);
            info.insert("permission_mode", "readonly");
        }
        info.insert("sink_error", Json::Null);
        info.insert("forked_from", self.forked_from.clone());
        info.insert("workflows", Json::Array(Vec::new()));
        info
    }

    /// The row that stands for the session in the database.
    pub(crate) fn row(&self) -> SessionRow<Masked<Json>> {
        let secrets = &self.shared.secrets;
        let todos = self
            .todos
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .to_json();
        let control = self.control();
        SessionRow {
            id: self.id.clone(),
            workspace: self.workspace.root().display().to_string(),
            workspace_bound: self.bound,
            system: self.system.clone(),
            created_at: self.created_at,
            run_count: control.run_count,
            status: control.status.clone(),
            owner: self.owner.clone(),
            todos: secrets.mask_json(&todos),
            steering: secrets.mask_json(&control.steering.iter().map(String::as_str).collect()),
        }
    }

    // -- events

    /// The events from now on. With `replay`, recent ones come first.
    pub fn watch(&self, replay: bool) -> Watcher {
        self.record().watch(replay)
    }

    /// Records an event and tells clients. If it turns out that another process has the
    /// session, the turn ends.
    pub(crate) fn emit(&self, origin: Option<&Origin>, event: Event) {
        let taken = self.record().take(self, origin, event);
        if let Err(lost) = taken {
            self.fail(TurnError::Lost(lost.0));
        }
    }

    /// Ends the turn for a reason that is not a person's.
    pub(crate) fn fail(&self, error: TurnError) {
        let running = {
            let mut control = self.control();
            control.failure.get_or_insert(error);
            control.running.as_ref().map(|(cancel, _)| cancel.clone())
        };
        if let Some(cancel) = running {
            cancel.cancel();
        }
    }

    // -- control

    /// Puts an instruction into the running turn, or into the next one if none runs.
    /// Returns how many wait.
    pub fn steer(&self, text: &str) -> Result<usize, TurnError> {
        let mut record = self.record();
        if let Some(reason) = self.control().closed.clone() {
            return Err(TurnError::Closed(reason));
        }
        // Before the text is added, because it may read the queue anew. To say "queued"
        // without the claim would be a promise that this process cannot keep.
        if self.is_busy() {
            record.verify_lease(self).map_err(TurnError::Lost)?;
        } else {
            record.claim(self).map_err(TurnError::Lost)?;
        }
        let mut text = text.to_owned();
        if len(&text) > MAX_STEER {
            text = format!("{}\n[steer truncated]", head(&text, MAX_STEER));
        }
        let waiting = {
            let mut control = self.control();
            if control.steering.len() == MAX_STEERS {
                control.steering.pop_front();
            }
            control.steering.push_back(text);
            control.steering.len()
        };
        record.save_row(self);
        Ok(waiting)
    }

    pub(crate) fn take_steering(&self) -> Vec<String> {
        self.control().steering.drain(..).collect()
    }

    /// Changes how much the session asks. In the middle of a conversation the model is told:
    /// otherwise it finds out by running into the new rules.
    pub fn set_mode(&self, mode: Mode) {
        let mut control = self.control();
        let old = std::mem::replace(&mut control.mode, mode);
        if old != mode && control.run_count > 0 {
            let meaning = match mode {
                Mode::ReadOnly => "mutating tools are now refused outright",
                Mode::Interactive => "risky actions now ask for approval",
                Mode::Auto => "actions now run without asking; the deny-list still applies",
            };
            let (old, new) = (old.name(), mode.name());
            control.notes.push(format!(
                "Permission posture changed by the operator: {old} -> {new}. {meaning}"
            ));
        }
    }

    pub(crate) fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut self.control().notes)
    }

    pub(crate) fn is_accepting(&self) -> bool {
        self.control().closed.is_none()
    }

    /// Refuses further turns, also those that already wait.
    pub(crate) fn close(&self, reason: &str) {
        self.control()
            .closed
            .get_or_insert_with(|| reason.to_owned());
    }

    /// Stops the running turn and waits until its end was told. False if there was none, or
    /// if it was done before it could be stopped.
    pub fn cancel(&self, reason: &str) -> bool {
        let (cancel, turn) = {
            let mut control = self.control();
            let Some(running) = control.running.clone() else {
                return false;
            };
            control.cancel_reason = Some(reason.to_owned());
            running
        };
        cancel.cancel();
        turn.wait() == Err(TurnError::Cancelled)
    }

    /// Waits for the running turn, but not longer than `time`. False if it still runs.
    pub(crate) fn wait_idle(&self, time: Duration) -> bool {
        let running = self.control().running.clone();
        running.is_none_or(|(_, turn)| turn.wait_for(time).is_some())
    }

    // -- turns

    /// Starts a turn. If one is running, the new one waits for it; turns run in the order
    /// in which they were asked for.
    pub fn submit(self: &Arc<Self>, message: &str, context: RunContext) -> Result<Turn, TurnError> {
        self.schedule(message, context, CancelToken::new())
    }

    /// Like submit, but the caller can stop this particular turn before it starts,
    /// without stopping another turn that is running in the same session.
    pub fn submit_cancellable(
        self: &Arc<Self>,
        message: &str,
        context: RunContext,
        cancel: &CancelToken,
    ) -> Result<Turn, TurnError> {
        self.schedule(message, context, cancel.child())
    }

    fn schedule(
        self: &Arc<Self>,
        message: &str,
        context: RunContext,
        cancel: CancelToken,
    ) -> Result<Turn, TurnError> {
        if let Some(reason) = self.control().closed.clone() {
            return Err(TurnError::Closed(reason));
        }
        let ticket = self.gate.enqueue();
        let turn = Turn(Arc::default());
        let (session, told, message) = (self.clone(), turn.clone(), message.to_owned());
        let work = move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                session.run(ticket, &told, &message, context, &cancel)
            }));
            told.end(result.unwrap_or_else(|panic| Err(panicked(&*panic))));
        };
        thread::Builder::new()
            .name("turn".to_owned())
            .spawn(work)
            .map_err(|error| TurnError::Failed(format!("cannot start a turn: {error}")))?;
        Ok(turn)
    }

    fn run(
        self: &Arc<Self>,
        ticket: Ticket,
        turn: &Turn,
        message: &str,
        context: RunContext,
        cancel: &CancelToken,
    ) -> Result<String, TurnError> {
        let _place = ticket.wait(cancel).map_err(|_| TurnError::Cancelled)?;
        for ext in &self.shared.harness.modules {
            ext.before_turn(self, message).map_err(|reason| {
                TurnError::Failed(self.shared.secrets.mask(&reason).into_inner())
            })?;
        }
        let human = context.authority() == ml_protocol::run_context::Authority::ExplicitHuman
            || (context.to_json().str("channel") == Some("http") && self.owner() != "anonymous");
        let run_index = self.begin(cancel, turn)?;
        let _busy = Busy(self);
        let mut agent = self.agent.lock().unwrap_or_else(PoisonError::into_inner);
        let metadata = object! {
            "model" => self.model.as_str(),
            "workspace" => self.workspace.root().display().to_string(),
            "build" => self.shared.build.as_str(),
            "agent" => agent.label.as_str(),
            "system" => agent.system_prompt(self),
            "tools" => agent.tools.names().collect::<Json>(),
        };
        let recording = {
            let mut record = self.record();
            record.begin(self, run_index, message, &metadata);
            record.is_recording()
        };
        if recording {
            self.emit(
                None,
                Event::new("trajectory_start", object! {"run_index" => run_index}),
            );
        }
        self.emit(None, Event::new("status", object! {"status" => "running"}));
        let result = catch_unwind(AssertUnwindSafe(|| {
            agent.run(self, message, context, cancel)
        }));
        let result = self.finish(
            &mut agent,
            result.unwrap_or_else(|panic| Err(panicked(&*panic))),
        );
        drop(agent);
        for ext in &self.shared.harness.modules {
            ext.after_turn(self, result.is_ok());
            if human && let Ok(answer) = &result {
                ext.completed(
                    self,
                    &self.shared.secrets.mask(message),
                    &self.shared.secrets.mask(answer),
                );
            }
        }
        result
    }

    /// Makes this the running turn, if there may be one.
    fn begin(&self, cancel: &CancelToken, turn: &Turn) -> Result<u64, TurnError> {
        let mut record = self.record();
        // Asked again: the session may have been closed while this turn waited.
        if let Some(reason) = self.control().closed.clone() {
            return Err(TurnError::Closed(reason));
        }
        record.claim(self).map_err(TurnError::Lost)?;
        let mut control = self.control();
        control.running = Some((cancel.clone(), turn.clone()));
        control.failure = None;
        control.cancel_reason = None;
        control.status = "running".to_owned();
        control.run_count += 1;
        Ok(control.run_count)
    }

    /// Tells how the turn ended and leaves a conversation that can go on.
    fn finish(
        &self,
        agent: &mut Agent,
        result: Result<String, TurnError>,
    ) -> Result<String, TurnError> {
        let result = match self.control().failure.take() {
            Some(error) => Err(error),
            None => result,
        };
        let status = |status: &str| self.control().status = status.to_owned();
        let repaired = self.transcript.close_open_calls(|_| UNKNOWN_RESULT);
        let unanswered = [std::mem::take(&mut agent.unanswered), repaired].concat();
        let ended = match &result {
            Ok(text) => {
                status("idle");
                let done = object! {"text" => text.as_str(), "phase" => "final_answer"};
                let mut record = self.record();
                let outcome = if record.has_failed() {
                    "error"
                } else {
                    "completed"
                };
                record.end(self, outcome, Event::new("done", done), Some(text), None)
            }
            Err(TurnError::Cancelled) => {
                status("idle");
                let idle = object! {"status" => "idle", "cancelled" => true};
                let ended =
                    self.record()
                        .end(self, "cancelled", Event::new("status", idle), None, None);
                self.tell_cancelled(agent, unanswered);
                ended
            }
            Err(error) => {
                status("error");
                let detail = match error {
                    TurnError::Lost(text) if !text.starts_with("LeaseLost") => {
                        format!("LeaseLost: {text}")
                    }
                    error => error.to_string(),
                };
                let event = Event::new("error", object! {"error" => detail.as_str()});
                self.record().end(self, "error", event, None, Some(detail))
            }
        };
        match ended {
            Err(lost) if result.is_ok() => Err(TurnError::Lost(lost.0)),
            _ => result,
        }
    }

    /// Leaves a note in the conversation that its turn was cut short, and tells clients.
    fn tell_cancelled(&self, agent: &mut Agent, unanswered: Vec<String>) {
        let reason = self.control().cancel_reason.clone().unwrap_or_default();
        let shown = std::mem::take(&mut agent.shown);
        // Calls without an answer already say so, and their answers have to follow at once.
        if unanswered.is_empty() {
            let note = format!("[Turn interrupted: {reason}]");
            let text = match shown.trim() {
                "" => note,
                shown => format!("{shown}\n{note}"),
            };
            self.transcript
                .push(Message::assistant(vec![Block::text(text)]));
        }
        let cancelled = object! {
            "reason" => reason,
            "repaired_tool_uses" => unanswered.iter().map(String::as_str).collect::<Json>(),
        };
        let mut record = self.record();
        // Before the event: for clients it means that the conversation can be read again.
        // Lost sessions are told to the clients all the same.
        let _ = record.settle(self);
        let _ = record.take(self, None, Event::new("cancelled", cancelled));
    }

    // -- a session from the database

    /// Takes over what is stored, and returns how many messages that are.
    pub(crate) fn adopt(
        &self,
        row: &SessionRow<Json>,
        messages: Vec<Json>,
    ) -> Result<usize, String> {
        let messages = messages
            .into_iter()
            .map(|message| Message::from_json(message).map(Arc::new))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                format!(
                    "the stored conversation of session {}: {error}",
                    self.id.as_str()
                )
            })?;
        let count = messages.len();
        self.transcript.replace(messages);
        *self.todos.lock().unwrap_or_else(PoisonError::into_inner) = Todos::restore(&row.todos);
        let mut control = self.control();
        control.run_count = row.run_count;
        control.status.clone_from(&row.status);
        let steering = row.steering.as_array().unwrap_or_default();
        control.steering = steering
            .iter()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect();
        Ok(count)
    }

    /// Ends the questions of a process that is gone, and returns the calls that waited for
    /// an answer. They never ran.
    pub(crate) fn expire_approvals(&self, store: &Store) -> Result<Vec<String>, StoreError> {
        let mut parked = Vec::new();
        for question in store.read_approvals(&self.id, Some("pending"))? {
            store.resolve_approval(&question.id, "expired", clock::now())?;
            parked.extend(question.tool_use_id);
        }
        Ok(parked)
    }

    /// Completes a conversation that ends in the middle of a turn which nobody will finish.
    /// False if it did not.
    pub(crate) fn close_open_turn(&self, parked: &[String]) -> bool {
        let closed = self.transcript.close_open_calls(|id| {
            if parked.iter().any(|parked| parked == id) {
                NOT_RUN_RESULT
            } else {
                UNKNOWN_RESULT
            }
        });
        if !closed.is_empty() {
            return true;
        }
        let unanswered = self.transcript.read(|_, messages| {
            messages
                .last()
                .is_some_and(|last| last.role == Role::User && !last.has_tool_results())
        });
        if unanswered {
            let note = "[Turn interrupted: process stopped mid-generation]";
            self.transcript
                .push(Message::assistant(vec![Block::text(note)]));
        }
        unanswered
    }
}

/// A session whose turn is running, until it is dropped. That happens before the next turn
/// gets its place.
struct Busy<'a>(&'a Session);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut control = self.0.control();
        control.running = None;
        if thread::panicking() {
            "error".clone_into(&mut control.status);
        }
    }
}

fn panicked(panic: &(dyn Any + Send)) -> TurnError {
    let text = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("without a message");
    TurnError::Failed(format!("Panic: {text}"))
}
