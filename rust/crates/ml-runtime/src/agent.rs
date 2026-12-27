//! The loop: ask the model, run the tools that it calls, and ask again until it is done.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ml_context::meter::Meter;
use ml_context::prompt;
use ml_context::todo::Todos;
use ml_policy::SubagentRole;
use ml_policy::stuck::{Activity, Signal};
use ml_protocol::message::joined_text;
use ml_protocol::{
    Block, CancelToken, Cancelled, Event, Message, Object, RunContext, Style, ids, object, sha256,
};
use ml_provider::{Budget, Reply};

use crate::call::{self, SHOWN, Scope};
use crate::labels;
use crate::model::{NoReply, Purpose};
use crate::record::Origin;
use crate::runtime::Shared;
use crate::session::{Birth, Session, TurnError};
use crate::tool::Toolbox;
use crate::transcript::{OpenBatch, Transcript};

/// How often a paused reply is taken up again within one turn.
const RESUMPTIONS: usize = 8;
/// Rounds without a look at the plan after which the model is reminded of it.
const PLAN_REMINDER: usize = 3;
/// Fingerprints that an agent remembers to have logged.
const MAX_TOLD: usize = 512;
const REFUSAL: &str = "[the model declined to answer this request and returned no content]";

/// An agent between its turns: what it remembers.
pub(crate) struct Agent {
    pub label: String,
    pub depth: usize,
    pub tools: Arc<Toolbox>,
    pub transcript: Transcript,
    pub meter: Meter,
    /// The model that answers; another one after repeated overload.
    pub model: String,
    /// What clients saw of a reply that was cut short.
    pub shown: String,
    /// The calls that the last turn left without an answer.
    pub unanswered: Vec<String>,
    role: Option<SubagentRole>,
    max_rounds: usize,
    system: Option<String>,
    todos: Arc<Mutex<Todos>>,
    activity: Arc<Mutex<Activity>>,
    /// The state that the model was told last.
    facts: String,
    told: Told,
    rounds_without_plan: usize,
}

/// Definitions and prompts that the log has already.
#[derive(Default)]
pub(crate) struct Told(HashSet<String>);

impl Told {
    /// Whether this is new. After many of them it starts over: a second copy in the log
    /// does no harm.
    pub fn is_new(&mut self, fingerprint: &str) -> bool {
        if self.0.len() >= MAX_TOLD {
            self.0.clear();
        }
        self.0.insert(fingerprint.to_owned())
    }
}

/// How a turn of an agent ended.
pub(crate) struct Report {
    /// The answer.
    pub text: String,
    /// What went wrong, if the provider failed.
    pub error: Option<String>,
    /// Why the last reply ended.
    pub stop_reason: Option<String>,
}

impl Agent {
    /// The agent that holds the conversation of a session.
    pub fn of_session(
        shared: &Shared,
        birth: &Birth,
        transcript: Transcript,
        todos: Arc<Mutex<Todos>>,
        activity: Arc<Mutex<Activity>>,
    ) -> Agent {
        Agent {
            label: "main".to_owned(),
            depth: 0,
            tools: shared.tools.clone(),
            transcript,
            meter: Meter::default(),
            model: birth
                .model
                .clone()
                .unwrap_or_else(|| shared.settings.model.clone()),
            shown: String::new(),
            unanswered: Vec::new(),
            role: None,
            max_rounds: shared.settings.max_turns,
            system: birth.system.clone(),
            todos,
            activity,
            facts: String::new(),
            told: Told::default(),
            rounds_without_plan: 0,
        }
    }

    /// An agent that works for another one and ends with its task.
    pub fn subagent(
        parent: &Scope,
        model: String,
        name: &str,
        role: SubagentRole,
        system: String,
    ) -> Agent {
        Agent {
            label: format!("{}>{name}", parent.origin.label),
            depth: parent.origin.depth + 1,
            tools: Arc::new(parent.tools.for_role(role)),
            transcript: Transcript::default(),
            meter: Meter::default(),
            model,
            shown: String::new(),
            unanswered: Vec::new(),
            role: Some(role),
            max_rounds: parent.session.shared.settings.subagent_max_rounds,
            system: Some(system),
            todos: Arc::default(),
            activity: Arc::default(),
            facts: String::new(),
            told: Told::default(),
            rounds_without_plan: 0,
        }
    }

    /// The system prompt. It stays the same for the life of the agent, because the provider
    /// caches a conversation by its beginning.
    pub fn system_prompt(&mut self, session: &Session) -> &str {
        let tools = &self.tools;
        self.system.get_or_insert_with(|| {
            let catalog = tools.catalog();
            let sandbox = session.workspace.sandbox();
            let description = sandbox.describe();
            let mut prompt = prompt::system(&prompt::Facts {
                workspace: &session.workspace.root().display().to_string(),
                tools: &catalog.sent,
                omitted: &catalog.omitted,
                sandbox: sandbox.confined().then_some(description.as_str()),
                instructions: session.instructions(),
            });
            for module in &session.shared.harness.modules {
                module.system_prompt(session, &mut prompt);
            }
            session.shared.secrets.mask(&prompt).into_inner()
        })
    }

    /// Runs one turn of a session.
    pub fn run(
        &mut self,
        session: &Arc<Session>,
        message: &str,
        context: RunContext,
        cancel: &CancelToken,
    ) -> Result<String, TurnError> {
        let budget = Arc::new(Budget::new(session.shared.settings.turn_token_budget));
        self.work(session, message, context, budget, None, cancel)
            .map(|report| report.text)
    }

    /// Runs a task for the agent of `parent`, on its budget.
    pub fn run_for(
        &mut self,
        parent: &Arc<Scope>,
        task: &str,
        context: RunContext,
        cancel: &CancelToken,
    ) -> Result<Report, TurnError> {
        let budget = parent.budget.clone();
        self.work(
            &parent.session,
            task,
            context,
            budget,
            Some(parent.clone()),
            cancel,
        )
    }

    fn work(
        &mut self,
        session: &Arc<Session>,
        message: &str,
        context: RunContext,
        budget: Arc<Budget>,
        parent: Option<Arc<Scope>>,
        cancel: &CancelToken,
    ) -> Result<Report, TurnError> {
        // A new turn is a new intent: what was repeated before it says nothing about it.
        *self.activity.lock().unwrap_or_else(PoisonError::into_inner) = Activity::default();
        self.shown.clear();
        self.unanswered.clear();
        let scope = Arc::new(Scope {
            session: session.clone(),
            origin: Origin {
                label: self.label.clone(),
                depth: self.depth,
                message: context.message_id().clone(),
                parent: context.parent_message_id().cloned(),
            },
            run: context,
            role: self.role,
            tools: self.tools.clone(),
            budget,
            todos: self.todos.clone(),
            compress: AtomicBool::new(false),
            parent,
            closed: AtomicBool::new(false),
        });
        let _closing = Closing(scope.clone());
        let mut turn = Turn {
            agent: self,
            scope,
            cancel,
            text: String::new(),
            stop_reason: None,
            error: None,
            resumptions: 0,
            nudges: 0,
            reminded: false,
            heading: None,
            plan: String::new(),
        };
        turn.run(message)?;
        Ok(Report {
            text: turn.text,
            error: turn.error,
            stop_reason: turn.stop_reason,
        })
    }
}

/// Ends the scope of a turn however the turn ends.
struct Closing(Arc<Scope>);

impl Drop for Closing {
    fn drop(&mut self) {
        self.0.closed.store(true, Ordering::Release);
    }
}

/// One turn of one agent. Everything here starts anew with the next turn.
pub(crate) struct Turn<'a> {
    pub agent: &'a mut Agent,
    pub scope: Arc<Scope>,
    pub cancel: &'a CancelToken,
    /// What the turn answers if it ends now.
    text: String,
    stop_reason: Option<String>,
    error: Option<String>,
    resumptions: usize,
    nudges: usize,
    reminded: bool,
    /// The heading under which clients show the calls that follow.
    heading: Option<String>,
    /// Stands for what the agent may do in this round.
    pub plan: String,
}

/// Whether the loop goes on.
#[derive(PartialEq, Eq)]
pub(crate) enum Next {
    Round,
    End,
}

impl Turn<'_> {
    pub fn emit(&self, kind: &'static str, fields: Object) {
        self.scope.emit(Event::new(kind, fields));
    }

    fn run(&mut self, message: &str) -> Result<(), TurnError> {
        self.agent.transcript.push(Message::user(message));
        for _ in 0..self.agent.max_rounds {
            // Before anything is delivered: a turn that asks nothing any more would swallow
            // it unread.
            if self.is_out_of_budget() || self.round()? == Next::End {
                return Ok(());
            }
        }
        let rounds = self.agent.max_rounds;
        self.emit(
            "error",
            object! {"error" => format!("Hit max_rounds ({rounds}) without finishing")},
        );
        self.stop(format!("[stopped after {rounds} rounds without finishing]"));
        Ok(())
    }

    fn round(&mut self) -> Result<Next, TurnError> {
        self.cancel.check()?;
        self.deliver();
        self.shorten()?;
        self.repeat_facts();
        self.cover()?;
        self.log_tools();
        let messages = self.agent.transcript.messages();
        let max_tokens = self.scope.session.shared.settings.max_tokens;
        let answer = match self.ask(Purpose::Turn, messages, max_tokens) {
            Ok(answer) => answer,
            Err(NoReply::Cancelled { shown }) => {
                self.agent.shown = shown;
                return Err(TurnError::Cancelled);
            }
            // Spent since the last look, by a summary or by a sibling.
            Err(NoReply::Exhausted(_)) => {
                self.is_out_of_budget();
                return Ok(Next::End);
            }
            Err(NoReply::Failed(detail)) => {
                self.text = format!("[Error] {detail}");
                let said = Message::assistant(vec![Block::text(self.text.as_str())]);
                self.agent.transcript.push(said);
                self.emit("error", object! {"error" => detail.as_str()});
                self.error = Some(detail);
                return Ok(Next::End);
            }
        };
        self.take(answer.reply, answer.stream_id, answer.span)
    }

    /// Goes on from a reply. What counts is what the reply contains: providers are not
    /// always consistent about why it ended.
    fn take(
        &mut self,
        reply: Reply,
        stream: Option<String>,
        span: String,
    ) -> Result<Next, TurnError> {
        let calls: Vec<Block> = reply
            .content
            .iter()
            .filter(|block| block.tool_use().is_some())
            .cloned()
            .collect();
        let text = joined_text(&reply.content);
        if !text.is_empty() {
            self.text.clone_from(&text);
        }
        self.stop_reason.clone_from(&reply.stop_reason);
        let message = Message::assistant(reply.content);
        let say = |turn: &Turn<'_>, phase: &str| {
            if text.is_empty() {
                return;
            }
            let mut fields = object! {"text" => text.as_str(), "phase" => phase};
            if let Some(stream) = &stream {
                fields.insert("stream_id", stream);
            }
            turn.emit("assistant_text", fields);
        };
        if calls.is_empty() {
            self.agent.transcript.push(message);
            return Ok(self.end_or_resume(say));
        }
        let mut batch = OpenBatch::open(&self.agent.transcript, message);
        say(self, "commentary");
        // What the model says before a batch names the phase that the batch belongs to.
        if let Some(title) = labels::title(&text) {
            let id = format!("act_{}", ids::random_hex(4));
            self.emit(
                "activity_update",
                object! {
                    "activity_id" => id.as_str(),
                    "title" => title,
                    "source" => "commentary",
                    "provisional" => false,
                },
            );
            self.heading = Some(id);
        }
        self.activity(|activity| activity.rounds_without_tools = 0);
        self.scope.compress.store(false, Ordering::Relaxed);
        let (steps, ran) = call::run_batch(
            &self.scope,
            &mut batch,
            &calls,
            &span,
            self.heading.as_deref(),
            self.cancel,
        );
        self.activity(|activity| steps.into_iter().for_each(|step| activity.push(step)));
        let halted = if ran.is_ok() {
            self.advise(&calls, &mut batch)
        } else {
            false
        };
        self.agent.unanswered = batch.close();
        ran?;
        if halted {
            return Ok(Next::End);
        }
        if self.scope.compress.swap(false, Ordering::Relaxed)
            && self.scope.budget.exhausted().is_none()
        {
            return self.compress();
        }
        Ok(Next::Round)
    }

    /// Decides what a reply without a tool call means.
    fn end_or_resume(&mut self, say: impl Fn(&Turn<'_>, &str)) -> Next {
        let reason = self.stop_reason.clone().unwrap_or_default();
        let unhandled = |turn: &Turn<'_>, detail: String| {
            let fields = object! {"stop_reason" => reason.as_str(), "detail" => detail};
            turn.emit("provider_stop_unhandled", fields);
        };
        match reason.as_str() {
            "max_tokens" if self.scope.budget.exhausted().is_some() => {
                // Cut short, and there is nothing left for the rest. By itself, half an
                // answer reads like a whole one.
                say(self, "commentary");
                self.is_out_of_budget();
                return Next::End;
            }
            "pause_turn" => {
                self.resumptions += 1;
                if self.resumptions <= RESUMPTIONS {
                    say(self, "commentary");
                    self.emit(
                        "turn_paused",
                        object! {
                            "stop_reason" => reason.as_str(),
                            "resumption" => self.resumptions,
                        },
                    );
                    // The provider wants its own words back, and nothing else.
                    return Next::Round;
                }
                unhandled(
                    self,
                    format!("still paused after {RESUMPTIONS} resumptions"),
                );
            }
            "refusal" => {
                self.emit(
                    "provider_refusal",
                    object! {"stop_reason" => reason.as_str()},
                );
                if self.text.is_empty() {
                    REFUSAL.clone_into(&mut self.text);
                }
            }
            "" | "end_turn" | "tool_use" | "max_tokens" | "stop_sequence" => {}
            // It may still be a usable answer, but it must not look like any other.
            _ => unhandled(
                self,
                "unrecognized stop reason, treated as end of turn".to_owned(),
            ),
        }
        self.activity(|activity| activity.rounds_without_tools += 1);
        say(self, "final_answer");
        Next::End
    }

    /// Adds to the answers of a round what the model should know. True if the turn has to
    /// end, because the model keeps running into the same wall.
    fn advise(&mut self, calls: &[Block], batch: &mut OpenBatch) -> bool {
        let planned = calls
            .iter()
            .filter_map(Block::tool_use)
            .any(|call| call.name == "TodoWrite");
        let waits = &mut self.agent.rounds_without_plan;
        *waits = if planned { 0 } else { *waits + 1 };
        let open = self
            .agent
            .todos
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .has_open_items();
        if open && *waits >= PLAN_REMINDER {
            batch.note("<reminder>Update your todos.</reminder>");
            *waits = 0;
        }
        if !self.reminded
            && let Some(reminder) = self.scope.budget.reminder()
        {
            batch.note(reminder);
            self.reminded = true;
        }
        let limits = self.scope.session.shared.limits;
        let Some(signal) = self.activity(|activity| activity.inspect(&limits)) else {
            return false;
        };
        let halted = self.nudges >= limits.nudges;
        self.emit(
            "stuck",
            object! {
                "pattern" => signal.pattern,
                "detail" => signal.detail.as_str(),
                "tool" => signal.tool.clone(),
                "halted" => halted,
                "nudges_used" => self.nudges,
            },
        );
        if halted {
            let Signal { detail, .. } = signal;
            self.stop(format!("[stopped: {detail}]"));
            return true;
        }
        self.nudges += 1;
        // It was answered. The same evidence must not count again before the model had a
        // chance to do something else.
        self.activity(|activity| *activity = Activity::default());
        batch.note(signal.reminder());
        false
    }

    /// Tells what has been waiting for the next round: instructions, a changed mode, and
    /// the state of the plan and the context.
    fn deliver(&mut self) {
        if self.agent.depth == 0 {
            let steering = self.scope.session.take_steering();
            if !steering.is_empty() {
                let text = steering.join("\n\n");
                let fields = object! {
                    "count" => steering.len(),
                    "text" => ml_protocol::text::head(&text, SHOWN),
                };
                let detail = object! {"text" => text.as_str()};
                self.scope
                    .emit(Event::new("steering_delivered", fields).with_detail(detail));
                self.tell(format!("<user_interjection>\n{text}\n</user_interjection>"));
            }
            let notes = self.scope.session.take_notes();
            if !notes.is_empty() {
                let text = notes.join("\n");
                self.emit(
                    "posture_update",
                    object! {"count" => notes.len(), "text" => text.as_str()},
                );
                self.tell(format!("<posture_update>\n{text}\n</posture_update>"));
            }
        }
        self.tell_facts();
    }

    fn tell(&self, text: String) {
        self.agent.transcript.push(Message::user(text));
    }

    /// Tells the model about the state that changes, if it has changed.
    fn tell_facts(&mut self) {
        let used = self.used();
        let threshold = self.scope.session.context_limit();
        let plan = {
            let todos = self
                .agent
                .todos
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if todos.is_empty() {
                String::new()
            } else {
                todos.render()
            }
        };
        let facts = prompt::runtime_facts(&plan, used, threshold);
        if facts != self.agent.facts {
            self.agent.facts.clone_from(&facts);
            if !facts.is_empty() {
                self.tell(prompt::wrap_runtime_facts(&facts));
            }
        }
    }

    /// Tells it again if a summary has replaced the message with the state.
    fn repeat_facts(&mut self) {
        if self.agent.facts.is_empty() {
            return;
        }
        let told = Message::user(prompt::wrap_runtime_facts(&self.agent.facts));
        let present = |messages: &[Arc<Message>]| messages.iter().any(|message| **message == told);
        if !self.agent.transcript.read(|_, messages| present(messages)) {
            self.agent.facts.clear();
            self.tell_facts();
        }
    }

    /// Makes sure that whatever the model is about to see can be found in the log.
    fn cover(&self) -> Result<(), TurnError> {
        if self.agent.depth > 0 {
            return Ok(());
        }
        let session = &self.scope.session;
        let covered = session.record().cover(session);
        covered.map_err(|text| match text.strip_prefix("LeaseLost: ") {
            Some(lost) => TurnError::Lost(lost.to_owned()),
            None => TurnError::Failed(text),
        })
    }

    /// Writes down which tools the model is offered, and what it may do with them.
    fn log_tools(&mut self) {
        let catalog = self.agent.tools.catalog();
        if self.agent.told.is_new(&catalog.fingerprint) {
            self.scope.emit(Event::new(
                "tool_catalog",
                object! {
                    "fingerprint" => catalog.fingerprint.as_str(),
                    "schemas" => catalog.definitions.clone(),
                },
            ));
        }
        let sandbox = self.scope.session.workspace.sandbox();
        let plan = object! {
            "catalog_fingerprint" => catalog.fingerprint.as_str(),
            "permission_mode" => self.scope.mode().name(),
            "sandbox" => sandbox.kind(),
            "sandbox_confined" => sandbox.confined(),
        };
        self.plan = fingerprint(&plan.write(Style::PYTHON.sorted()));
        if self.agent.told.is_new(&self.plan) {
            let mut fields = object! {"fingerprint" => self.plan.as_str()};
            for (key, value) in plan {
                fields.insert(key, value);
            }
            self.emit("capability_plan", fields);
        }
    }

    /// Whether the system prompt with this hash still has to be logged.
    pub fn is_new_prompt(&mut self, hash: &str) -> bool {
        self.agent.told.is_new(hash)
    }

    /// How many tokens the next request takes.
    pub fn used(&mut self) -> usize {
        let envelope = self.envelope();
        self.agent
            .transcript
            .read(|_, messages| self.agent.meter.used(messages, &envelope))
    }

    /// Stands for what goes with the conversation in a request. What the provider counted
    /// for one says nothing about another.
    pub fn envelope(&mut self) -> String {
        let session = self.scope.session.clone();
        let system = fingerprint(self.agent.system_prompt(&session));
        format!("{}:{system}", self.agent.tools.catalog().fingerprint)
    }

    fn activity<T>(&self, look: impl FnOnce(&mut Activity) -> T) -> T {
        look(
            &mut self
                .agent
                .activity
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Ends the turn if everything is spent.
    pub fn is_out_of_budget(&mut self) -> bool {
        let Some(spent) = self.scope.budget.exhausted() else {
            return false;
        };
        let (used, limit) = (spent.used, spent.limit);
        self.emit(
            "token_budget_exhausted",
            object! {"limit" => limit, "used" => used},
        );
        self.stop(format!(
            "[stopped: turn token budget exhausted ({used} of {limit})]"
        ));
        true
    }

    /// Says first that the turn did not finish, and then what the model said last. The
    /// other way round, a remark in passing would read like the result.
    fn stop(&mut self, headline: String) {
        self.text = if self.text.is_empty() {
            headline
        } else {
            format!("{headline}\nPartial output before the stop:\n{}", self.text)
        };
    }
}

impl From<Cancelled> for TurnError {
    fn from(_: Cancelled) -> TurnError {
        TurnError::Cancelled
    }
}

/// The first 16 digits of a hash.
pub(crate) fn fingerprint(text: &str) -> String {
    sha256::hex(text)[..16].to_owned()
}
