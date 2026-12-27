//! Running the tool calls of one reply.
//!
//! Every call runs on a thread of its own, which does all of it: ask the gate, look into
//! the journal, run the tool, record the result. If the turn is stopped and a tool does
//! not listen, the turn goes on without it, and the journal still learns how it ended.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ml_context::todo::Todos;
use ml_policy::fingerprint::{action_id, input_hash};
use ml_policy::stuck::{self, Step};
use ml_policy::{Admitted, Mode, Overseer, Rule, Ruling, Situation, SubagentRole, Verdict};
use ml_protocol::text::{head, round3};
use ml_protocol::{
    ActionId, Block, CancelToken, Cancelled, Event, Json, Object, RunContext, Slot, ToolCall, ids,
    object,
};
use ml_provider::Budget;
use ml_store::{Status, journal};

use crate::record::Origin;
use crate::session::Session;
use crate::tool::{Effect, Outcome, Tool, ToolContext, Toolbox};
use crate::transcript::{OpenBatch, UNKNOWN_RESULT};
use crate::{guardian, labels};

/// Characters of an output that clients are shown.
pub(crate) const SHOWN: usize = 2_000;
/// How long a stopped turn waits for its tools.
const GRACE: Duration = Duration::from_secs(5);
/// Room for a subagent, which runs on the thread of its call.
pub(crate) const STACK: usize = 8 << 20;

const RECONCILED_RESULT: &str = "[reconciled] This tool was dispatched before the process terminated, and a check \
     confirms it already took effect. It has not been run again.";

/// What a tool call has to know about the agent that makes it. Lives as long as one turn
/// of that agent.
pub(crate) struct Scope {
    pub session: Arc<Session>,
    pub origin: Origin,
    pub run: RunContext,
    /// What the agent is for, if it is a subagent.
    pub role: Option<SubagentRole>,
    pub tools: Arc<Toolbox>,
    pub budget: Arc<Budget>,
    pub todos: Arc<Mutex<Todos>>,
    /// Set by the model when it wants its context to be summarized.
    pub compress: AtomicBool,
    pub parent: Option<Arc<Scope>>,
    pub closed: AtomicBool,
}

impl Scope {
    /// Tells clients and the log about something. Nothing any more once the turn is over: a
    /// tool that did not stop with it must not speak in the next one.
    pub fn emit(&self, event: Event) {
        if self.is_open() {
            self.session.emit(Some(&self.origin), event);
        }
    }

    fn is_open(&self) -> bool {
        !self.closed.load(Ordering::Acquire)
            && self.parent.as_ref().is_none_or(|parent| parent.is_open())
    }

    /// How much this agent may do without asking. A subagent has nobody to ask, and never
    /// may more than its session.
    pub fn mode(&self) -> Mode {
        if self.run.to_json().str("channel") == Some("assistant")
            || self
                .parent
                .as_ref()
                .is_some_and(|p| p.mode() == Mode::ReadOnly)
        {
            return Mode::ReadOnly;
        }
        match (self.role, self.session.mode()) {
            (None, mode) => mode,
            (Some(SubagentRole::Explore), _) | (_, Mode::ReadOnly) => Mode::ReadOnly,
            (Some(SubagentRole::Worker), _) => Mode::Interactive,
        }
    }
}

/// One call on its way.
struct Job {
    scope: Arc<Scope>,
    call: ToolCall,
    action: ActionId,
    span: String,
    parent_span: String,
    cancel: CancelToken,
}

/// What came of a call.
struct Ended {
    output: String,
    outcome: stuck::Outcome,
    /// Whether the answer is the record of an earlier run.
    replayed: bool,
    /// How the command ended, if it was one.
    command: Option<Object>,
}

impl Ended {
    fn new(output: impl Into<String>, outcome: stuck::Outcome) -> Ended {
        Ended {
            output: output.into(),
            outcome,
            replayed: false,
            command: None,
        }
    }

    fn failed(output: impl Into<String>) -> Ended {
        Ended::new(output, stuck::Outcome::Failed)
    }

    fn replayed(output: impl Into<String>) -> Ended {
        Ended {
            replayed: true,
            ..Ended::new(output, stuck::Outcome::Done)
        }
    }
}

impl Job {
    fn new(
        scope: &Arc<Scope>,
        call: &ToolCall,
        parent_span: &str,
        activity: Option<&str>,
        cancel: &CancelToken,
    ) -> Job {
        let job = Job {
            scope: scope.clone(),
            action: action_id(&scope.session.id, scope.run.message_id(), call),
            call: call.clone(),
            span: format!("tool_{}", ids::random_hex(8)),
            parent_span: parent_span.to_owned(),
            cancel: cancel.clone(),
        };
        let input = scope
            .session
            .shared
            .secrets
            .mask_object(&call.input)
            .into_inner();
        job.scope.emit(Event::new(
            "tool_use",
            object! {
                "name" => &call.name,
                "display" => labels::tool(&call.name, &input),
                "input" => input,
                "id" => &call.id,
                "span_id" => &job.span,
                "parent_span_id" => parent_span,
                "action_id" => &job.action,
                "activity_id" => activity,
            },
        ));
        job
    }

    /// Runs the call to its end and tells how it ended.
    fn run(&self) -> Result<(String, Step), Cancelled> {
        let started = Instant::now();
        let ended = self.dispatch()?;
        // Everything after this gets the masked text: the journal has it already, and the
        // conversation, clients and the log are next.
        let output = self
            .scope
            .session
            .shared
            .secrets
            .mask(&ended.output)
            .into_inner();
        for module in &self.scope.session.shared.harness.modules {
            module.after_tool(&self.scope.session, &self.call.name, &output);
        }
        let mut fields = object! {
            "name" => &self.call.name,
            "output" => head(&output, SHOWN),
            "id" => &self.call.id,
            "span_id" => &self.span,
            "parent_span_id" => &self.parent_span,
            "action_id" => &self.action,
            "error" => ended.outcome == stuck::Outcome::Failed,
            "duration_ms" => round3(started.elapsed().as_secs_f64() * 1000.0),
        };
        if ended.outcome == stuck::Outcome::Denied {
            fields.insert("denied", true);
        }
        if ended.replayed {
            fields.insert("replayed", true);
        }
        if let Some(command) = ended.command {
            fields.insert("command_result", command);
        }
        let detail = object! {"output" => output.as_str()};
        self.scope
            .emit(Event::new("tool_result", fields).with_detail(detail));
        let step = Step::new(&self.call, &output, ended.outcome);
        Ok((output, step))
    }

    fn dispatch(&self) -> Result<Ended, Cancelled> {
        let session = &self.scope.session;
        if !session.is_accepting() {
            return Err(Cancelled);
        }
        let shared = &session.shared;
        let tool = self.scope.tools.find(&self.call.name).cloned();
        for module in &shared.harness.modules {
            if let Err(reason) = module.before_tool(session, &self.call) {
                return Ok(Ended::new(
                    format!("Error: {reason}"),
                    stuck::Outcome::Denied,
                ));
            }
        }
        let selected = shared
            .harness
            .modules
            .iter()
            .find_map(|module| module.workspace(session));
        let workspace = selected.as_deref().unwrap_or(&session.workspace);
        let situation = Situation {
            mode: self.scope.mode(),
            tool: tool.as_ref().map(|tool| tool.spec()),
            inside_workspace: &|path| workspace.contains(path),
        };
        // The gate comes last before the journal and the tool, and hands over the very call
        // that it judged.
        let call = match shared.gate.admit(self.call.clone(), &situation, self)? {
            Verdict::Admitted(call) => call,
            Verdict::Refused(text) => return Ok(Ended::new(text, stuck::Outcome::Denied)),
        };
        self.cancel.check()?;
        if self.scope.mode() == Mode::ReadOnly
            && situation.mode != Mode::ReadOnly
            && situation
                .tool
                .is_none_or(|t| t.risk != Some(ml_policy::Risk::Read))
        {
            return Ok(Ended::new(
                "Session became read-only during approval",
                stuck::Outcome::Denied,
            ));
        }
        let lease = session.record().verify_lease(session);
        if let Err(error) = lease {
            session.fail(crate::TurnError::Lost(error));
            return Err(Cancelled);
        }
        let recorded = shared.journal.begin(journal::Call {
            id: &self.action,
            session: &session.id,
            message: self.scope.run.message_id(),
            tool_use_id: &call.id,
            tool_name: &call.name,
            input_hash: &input_hash(&call.input),
        });
        let recorded = match recorded {
            Ok(recorded) => recorded,
            Err(error) => return Ok(Ended::failed(format!("Error: {error}"))),
        };
        let context = ToolContext {
            workspace,
            run: &self.scope.run,
            cancel: &self.cancel,
            scope: &self.scope,
        };
        let is_repeated = recorded.is_some();
        if let Some(recorded) = recorded {
            match recorded.status {
                // A concurrent execution may still be writing. Only restore under the
                // session lease can convert an abandoned start into an unknown result.
                Status::Started => return Ok(Ended::replayed(UNKNOWN_RESULT)),
                Status::Unknown => {
                    if let Some(answer) = self.reconcile(tool.as_deref(), &context) {
                        return Ok(Ended::replayed(answer));
                    }
                }
                // It ran already. The side effect must not happen twice.
                _ => return Ok(Ended::replayed(recorded.result.unwrap_or_default())),
            }
        }
        let ended = match &tool {
            Some(tool) => self.run_tool(&**tool, &call, &context),
            None => Ok(Ended::failed(format!("Unknown tool: {}", call.name))),
        };
        let settled = match &ended {
            Err(Cancelled) => shared.journal.finish(&self.action, Status::Cancelled, None),
            Ok(ended) => {
                let status = match ended.outcome {
                    stuck::Outcome::Done => Status::Completed,
                    stuck::Outcome::Failed | stuck::Outcome::Denied => Status::Failed,
                };
                let result = shared.secrets.mask(&ended.output);
                if is_repeated {
                    shared.journal.reconcile(&self.action, status, &result)
                } else {
                    shared.journal.finish(&self.action, status, Some(&result))
                }
            }
        };
        if let Err(error) = settled {
            // It stays on record as started, which is the truth as far as anybody can tell.
            shared
                .problems
                .report(format!("the end of an action was not recorded: {error}"));
        }
        ended
    }

    /// Finds out whether a call whose end nobody recorded had its effect. `None` if it
    /// certainly had none, so that it can run.
    fn reconcile(
        &self,
        tool: Option<&dyn Tool>,
        context: &ToolContext<'_>,
    ) -> Option<&'static str> {
        let effect = tool.map_or(Effect::Unknowable, |tool| tool.effect(&self.call, context));
        let verdict = match effect {
            Effect::Present => "already_applied",
            Effect::Absent => "not_applied",
            Effect::Unclear | Effect::Unknowable => "undetermined",
        };
        self.scope.emit(Event::new(
            "reconcile",
            object! {
                "name" => &self.call.name,
                "action_id" => &self.action,
                "verdict" => verdict,
                "verifiable" => effect != Effect::Unknowable,
            },
        ));
        match effect {
            Effect::Present => {
                let shared = &self.scope.session.shared;
                let result = ml_protocol::Masked::literal(RECONCILED_RESULT);
                if let Err(error) =
                    shared
                        .journal
                        .reconcile(&self.action, Status::Completed, &result)
                {
                    shared
                        .problems
                        .report(format!("a reconciled action was not recorded: {error}"));
                }
                Some(RECONCILED_RESULT)
            }
            Effect::Absent => None,
            Effect::Unclear | Effect::Unknowable => Some(UNKNOWN_RESULT),
        }
    }

    fn run_tool(
        &self,
        tool: &dyn Tool,
        call: &Admitted,
        context: &ToolContext<'_>,
    ) -> Result<Ended, Cancelled> {
        // A defect in one tool is an answer that the model can react to. It must not take
        // the other calls of the round with it.
        self.cancel.check()?;
        let outcome = catch_unwind(AssertUnwindSafe(|| tool.run(call, context)));
        let result = match outcome
            .unwrap_or_else(|_| Ok(Outcome::Failed("the tool panicked".to_owned())))?
        {
            Outcome::Done(text) => return Ok(Ended::new(text, stuck::Outcome::Done)),
            Outcome::Failed(text) => return Ok(Ended::failed(format!("Error: {text}"))),
            Outcome::Command(result) => result,
        };
        let failed = result.error.is_some()
            || result.timed_out
            || !matches!(result.exit_code, None | Some(0));
        let mut output = result.render();
        let shared = &self.scope.session.shared;
        if let (Some(whole), Some(spill)) = (result.shortened(), &shared.spill) {
            match spill.save(self.scope.session.id.as_str(), &call.name, &whole) {
                Ok(kept) => output.push_str(&kept.note()),
                Err(error) => shared
                    .problems
                    .report(format!("long output was not kept: {error}")),
            }
        }
        let facts = result.to_json();
        let shown = ["exit_code", "timed_out", "overflowed", "duration_ms"]
            .into_iter()
            .map(|key| (key, facts.get(key).cloned().unwrap_or(Json::Null)));
        Ok(Ended {
            command: Some(shown.collect()),
            ..Ended::new(
                output,
                if failed {
                    stuck::Outcome::Failed
                } else {
                    stuck::Outcome::Done
                },
            )
        })
    }
}

impl Overseer for Job {
    fn ask(&self, call: &ToolCall, rule: &Rule) -> Result<Option<bool>, Cancelled> {
        if self.scope.role.is_some() {
            return Ok(Some(false));
        }
        let approvals = &self.scope.session.shared.approvals;
        let review = || guardian::review(&self.scope, call, rule, &self.cancel);
        approvals
            .ask(&self.scope, call, rule, review, &self.cancel)
            .map(Some)
    }

    fn record(&self, ruling: Ruling<'_>) {
        self.scope.emit(Event::new(
            "permission",
            object! {
                "decision" => if ruling.allowed { "allow" } else { "deny" },
                "rule" => ruling.rule,
                "tool" => ruling.tool,
                "reason" => ruling.reason,
            },
        ));
    }
}

/// The calls of one reply while they run.
struct Round<'a> {
    scope: &'a Arc<Scope>,
    batch: &'a mut OpenBatch,
    cancel: &'a CancelToken,
    steps: Vec<Option<Step>>,
    tell: Sender<Note>,
    told: Receiver<Note>,
    outstanding: usize,
    /// Until when it still waits, once the turn is stopped.
    deadline: Option<Instant>,
}

enum Note {
    Ended(usize, Result<(String, Step), Cancelled>),
    Stopped,
}

/// Runs the calls of a reply and puts the answers into `batch`. Calls that may run at the
/// same time do so if they stand next to each other; any other is a barrier, so a read
/// never moves across a write. Returns the finished calls in the order of the reply, also
/// if the turn was stopped in between.
pub(crate) fn run_batch(
    scope: &Arc<Scope>,
    batch: &mut OpenBatch,
    calls: &[Block],
    parent_span: &str,
    activity: Option<&str>,
    cancel: &CancelToken,
) -> (Vec<Step>, Result<(), Cancelled>) {
    let (tell, told) = mpsc::channel();
    let stop = tell.clone();
    let _wake = cancel.on_cancel(move || {
        // Nobody listens any more if all calls are done.
        let _ = stop.send(Note::Stopped);
    });
    let mut round = Round {
        scope,
        batch,
        cancel,
        steps: calls.iter().map(|_| None).collect(),
        tell,
        told,
        outstanding: 0,
        deadline: None,
    };
    let begun = calls
        .iter()
        .enumerate()
        .take_while(|(position, block)| {
            round.begin(*position, block, parent_span, activity).is_ok()
        })
        .count();
    round.collect();
    (begun..calls.len()).for_each(|position| round.batch.skip(position));
    (round.steps.into_iter().flatten().collect(), cancel.check())
}

impl Round<'_> {
    /// Starts the call at this position as soon as it is its turn. It is not started any
    /// more if the turn is stopped before that.
    fn begin(
        &mut self,
        position: usize,
        block: &Block,
        parent_span: &str,
        activity: Option<&str>,
    ) -> Result<(), Cancelled> {
        self.cancel.check()?;
        let Some(asked) = block.tool_use() else {
            return Ok(());
        };
        let Some(call) = ToolCall::from_use(asked) else {
            let call = ToolCall {
                id: asked.id.into(),
                name: asked.name.into(),
                input: Object::new(),
            };
            self.fail(
                position,
                &call,
                "Error: the arguments of this call are not an object".to_owned(),
            );
            return Ok(());
        };
        let parallel = self
            .scope
            .tools
            .find(&call.name)
            .is_some_and(|tool| tool.parallel(&call));
        let slot = if parallel {
            Some(self.scope.session.shared.tool_slots.acquire(self.cancel)?)
        } else {
            self.collect();
            self.cancel.check()?;
            None
        };
        let job = Job::new(self.scope, &call, parent_span, activity, self.cancel);
        if let Err(text) = self.start(position, job, slot) {
            self.fail(position, &call, text);
        }
        if !parallel {
            self.collect();
        }
        Ok(())
    }

    /// Runs a call on a thread of its own, which gives the slot back when it is done.
    fn start(&mut self, position: usize, job: Job, slot: Option<Slot>) -> Result<(), String> {
        let tell = self.tell.clone();
        let work = move || {
            let ended = catch_unwind(AssertUnwindSafe(|| job.run()));
            drop(slot);
            let ended = ended.unwrap_or_else(|_| {
                let text = "Error: the call panicked".to_owned();
                let step = Step::new(&job.call, &text, stuck::Outcome::Failed);
                Ok((text, step))
            });
            // Nobody listens any more if the turn has given this call up.
            let _ = tell.send(Note::Ended(position, ended));
        };
        let thread = thread::Builder::new()
            .name("tool".to_owned())
            .stack_size(STACK);
        thread
            .spawn(work)
            .map(|_| self.outstanding += 1)
            .map_err(|error| format!("Error: cannot start a thread for this call: {error}"))
    }

    fn fail(&mut self, position: usize, call: &ToolCall, text: String) {
        self.steps[position] = Some(Step::new(call, &text, stuck::Outcome::Failed));
        self.batch.answer(position, text);
    }

    /// Waits for the calls that are under way. Once the turn is stopped it does so only for
    /// a moment; what has not ended by then stays unanswered.
    fn collect(&mut self) {
        while self.outstanding > 0 {
            let note = match self.deadline {
                None => self.told.recv().ok(),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    self.told.recv_timeout(left).ok()
                }
            };
            match note {
                Some(Note::Ended(position, ended)) => {
                    self.outstanding -= 1;
                    if let Ok((output, step)) = ended {
                        self.steps[position] = Some(step);
                        self.batch.answer(position, output);
                    }
                }
                Some(Note::Stopped) => self.deadline = Some(Instant::now() + GRACE),
                None => return,
            }
        }
    }
}
