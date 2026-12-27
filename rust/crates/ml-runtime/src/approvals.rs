//! Questions that wait for a human: whether a call may run, or something that the model
//! wants to know.
//!
//! Whoever asks waits on its own thread. Nobody answering is a no.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ml_policy::{Grant, Rule};
use ml_protocol::{
    ApprovalId, CancelToken, Cancelled, Event, Masked, Object, Problems, Secrets, SessionId, Style,
    ToolCall, clock, object,
};
use ml_store::{ApprovalRow, Store};

use crate::call::Scope;

/// Characters of the arguments that a human is shown.
const PREVIEW: usize = 400;
/// Characters of a question that a human is shown.
const QUESTION: usize = 2_000;

/// What a human says to a question.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// Whether the call may run, or whether the question is answered at all.
    pub allow: bool,
    /// The answer to a question.
    pub text: Option<String>,
    /// Whether to allow calls like this one for the rest of the session.
    pub remember: bool,
}

/// Something that waits for a human.
#[derive(Clone, Debug)]
struct Question {
    id: ApprovalId,
    session: SessionId,
    tool: String,
    tool_use_id: String,
    rule: String,
    message: Masked<String>,
    input_preview: Masked<String>,
    created_at: f64,
    is_question: bool,
    grant: Option<Grant>,
    /// Whether the model proposed that grant itself.
    proposed: bool,
    reply: Option<Reply>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Reply {
    Yes(Remembered),
    No,
    Text(String),
}

/// What became of the wish to remember a yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Remembered {
    No,
    Yes,
    TooBroad,
}

impl Question {
    fn new(
        scope: &Scope,
        tool: &str,
        tool_use_id: &str,
        rule: &str,
        message: Masked<String>,
    ) -> Question {
        Question {
            id: ApprovalId::random(),
            session: scope.session.id.clone(),
            tool: tool.to_owned(),
            tool_use_id: tool_use_id.to_owned(),
            rule: rule.to_owned(),
            message,
            input_preview: Masked::literal(""),
            created_at: clock::now(),
            is_question: false,
            grant: None,
            proposed: false,
            reply: None,
        }
    }

    fn kind(&self) -> &'static str {
        if self.is_question {
            "question"
        } else {
            "approval"
        }
    }

    fn to_json(&self) -> Object {
        object! {
            "approval_id" => &self.id,
            "session_id" => &self.session,
            "tool" => &self.tool,
            "tool_use_id" => &self.tool_use_id,
            "rule" => &self.rule,
            "message" => self.message.as_str(),
            "input_preview" => self.input_preview.as_str(),
            "created_at" => self.created_at,
            "kind" => self.kind(),
            "grant_candidate" => self.grant.as_ref(),
            "grant_proposed" => self.proposed,
        }
    }
}

/// The open questions of all sessions, and what humans allowed for good.
pub struct Approvals {
    state: Mutex<State>,
    changed: Condvar,
    timeout: Duration,
    store: Option<Store>,
    secrets: Secrets,
    problems: Arc<Problems>,
}

#[derive(Default)]
struct State {
    open: Vec<Question>,
    /// Ends with the session, and with the process: a new one asks again.
    grants: HashMap<SessionId, Vec<Grant>>,
}

impl Approvals {
    pub(crate) fn new(
        timeout: Duration,
        store: Option<Store>,
        secrets: Secrets,
        problems: Arc<Problems>,
    ) -> Approvals {
        Approvals {
            state: Mutex::default(),
            changed: Condvar::new(),
            timeout,
            store,
            secrets,
            problems,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The questions that wait, of one session if it is given.
    pub fn list(&self, session: Option<&SessionId>) -> Vec<Object> {
        self.state()
            .open
            .iter()
            .filter(|question| question.reply.is_none())
            .filter(|question| session.is_none_or(|session| *session == question.session))
            .map(Question::to_json)
            .collect()
    }

    /// Answers a question. False if there is no such question in this session, or if it was
    /// answered before.
    pub fn resolve(&self, session: &SessionId, id: &str, answer: Answer) -> bool {
        let mut state = self.state();
        let State { open, grants } = &mut *state;
        let Some(question) = open.iter_mut().find(|question| {
            question.id.as_str() == id && question.session == *session && question.reply.is_none()
        }) else {
            return false;
        };
        let text = answer.text.filter(|_| answer.allow);
        let (reply, status) = match (question.is_question, answer.allow, text) {
            (true, _, Some(text)) => (Reply::Text(text), "answered"),
            (true, _, None) => (Reply::No, "declined"),
            (false, false, _) => (Reply::No, "denied"),
            (false, true, _) => {
                let remembered = match &question.grant {
                    Some(grant) if answer.remember && grant.is_too_broad() => Remembered::TooBroad,
                    Some(grant) if answer.remember => {
                        grants
                            .entry(session.clone())
                            .or_default()
                            .push(grant.clone());
                        Remembered::Yes
                    }
                    _ => Remembered::No,
                };
                (Reply::Yes(remembered), "allowed")
            }
        };
        // Written before whoever waits can go on. The other way round, a crash could leave
        // a call that ran on record as one that still waited, which is an invitation to run
        // it again.
        let text = match &reply {
            Reply::Text(text) => Some(self.secrets.mask(text)),
            _ => None,
        };
        self.write(question, status, text);
        question.reply = Some(reply);
        self.changed.notify_all();
        true
    }

    /// Says no to everything that a session asks, and forgets what it was allowed.
    pub(crate) fn drop_session(&self, session: &SessionId) {
        let mut state = self.state();
        state.grants.remove(session);
        let open = state.open.iter_mut();
        for question in
            open.filter(|question| question.session == *session && question.reply.is_none())
        {
            self.write(question, "cancelled", None);
            question.reply = Some(Reply::No);
        }
        self.changed.notify_all();
    }

    /// Asks whether `call` may run although `rule` objects. `review` may answer for a human
    /// and returns `None` if it does not.
    pub(crate) fn ask(
        &self,
        scope: &Scope,
        call: &ToolCall,
        rule: &Rule,
        review: impl FnOnce() -> Result<Option<bool>, Cancelled>,
        cancel: &CancelToken,
    ) -> Result<bool, Cancelled> {
        let session = &scope.session.id;
        let input = self.secrets.mask_object(&call.input).write(Style::PYTHON);
        let mut question = Question::new(
            scope,
            &call.name,
            &call.id,
            rule.name,
            Masked::literal(rule.message),
        );
        question.input_preview = self.secrets.mask(&input).head(PREVIEW);
        let granted = {
            let state = self.state();
            let grants = state.grants.get(session).into_iter().flatten();
            grants.clone().find(|grant| grant.covers(call)).cloned()
        };
        // A yes that a human gave for calls like this one comes before the reviewer, as the
        // human would.
        if let Some(grant) = granted {
            let used = object! {"tool" => &call.name, "rule" => rule.name, "grant" => &grant};
            question.grant = Some(grant);
            self.write(&question, "grant_allowed", None);
            scope.emit(Event::new("approval_grant_used", used));
            return Ok(true);
        }
        if let Some(allowed) = review()? {
            self.write(
                &question,
                if allowed {
                    "auto_allowed"
                } else {
                    "auto_denied"
                },
                None,
            );
            let decision = if allowed { "allow" } else { "deny" };
            let reviewed =
                object! {"tool" => &call.name, "rule" => rule.name, "decision" => decision};
            scope.emit(Event::new("approval_auto_reviewed", reviewed));
            return Ok(allowed);
        }
        let proposed = Grant::proposed(call);
        question.proposed = proposed.is_some();
        question.grant = proposed.or_else(|| Grant::offered(call));
        let grant = question.grant.clone();
        let Some(Reply::Yes(remembered)) = self.park(scope, question, cancel)? else {
            return Ok(false);
        };
        let about = object! {"tool" => &call.name, "grant" => grant.as_ref()};
        match remembered {
            Remembered::Yes => scope.emit(Event::new("approval_grant_recorded", about)),
            Remembered::TooBroad => {
                let reason =
                    "prefix too broad to remember; this run was allowed, the next will ask again";
                scope.emit(Event::new("approval_grant_refused", about).with("reason", reason));
            }
            Remembered::No => {}
        }
        Ok(true)
    }

    /// Asks something that the model wants to know. `None` if there is no answer.
    pub(crate) fn ask_question(
        &self,
        scope: &Scope,
        tool_use_id: &str,
        text: &str,
        cancel: &CancelToken,
    ) -> Result<Option<String>, Cancelled> {
        let text = self.secrets.mask(text).head(QUESTION);
        let mut question = Question::new(scope, "ask_user", tool_use_id, "ask-user", text);
        question.is_question = true;
        Ok(match self.park(scope, question, cancel)? {
            Some(Reply::Text(text)) => Some(text),
            _ => None,
        })
    }

    /// Shows a question and waits for the reply. `None` if the time is up.
    fn park(
        &self,
        scope: &Scope,
        question: Question,
        cancel: &CancelToken,
    ) -> Result<Option<Reply>, Cancelled> {
        let id = question.id.clone();
        self.write(&question, "pending", None);
        let shown = question.to_json();
        self.state().open.push(question);
        scope.emit(Event::new("approval_required", shown));
        let deadline = Instant::now() + self.timeout;
        let shared = scope.session.shared.clone();
        // Under the lock, so that it cannot fall between a look at the token and the wait.
        let _wake = cancel.on_cancel(move || {
            let _state = shared.approvals.state();
            shared.approvals.changed.notify_all();
        });
        let mut state = self.state();
        let status = loop {
            let position = state.open.iter().position(|question| question.id == id);
            let reply = position.and_then(|position| state.open[position].reply.clone());
            let left = deadline.saturating_duration_since(Instant::now());
            let status = match reply {
                Some(_) => "",
                None if cancel.is_cancelled() => "cancelled",
                None if left.is_zero() => "timeout",
                None => {
                    let waited = self.changed.wait_timeout(state, left);
                    state = waited.unwrap_or_else(PoisonError::into_inner).0;
                    continue;
                }
            };
            let question = position.map(|position| state.open.remove(position));
            if let (Some(question), false) = (&question, status.is_empty()) {
                self.write(question, status, None);
            }
            if let Some(reply) = reply {
                drop(state);
                cancel.check()?;
                return Ok(Some(reply));
            }
            break (status, question);
        };
        drop(state);
        cancel.check()?;
        if let ("timeout", Some(question)) = status {
            let waited = self.timeout.as_secs_f64();
            let timeout =
                object! {"approval_id" => &id, "tool" => &question.tool, "waited" => waited};
            scope.emit(Event::new("approval_timeout", timeout));
        }
        Ok(None)
    }

    fn write(&self, question: &Question, status: &str, answer: Option<Masked<String>>) {
        let Some(store) = &self.store else {
            return;
        };
        let written = store.write_approval(&ApprovalRow {
            id: question.id.clone(),
            session: question.session.clone(),
            tool_use_id: Some(question.tool_use_id.clone()),
            tool_name: question.tool.clone(),
            rule: question.rule.clone(),
            message: question.message.clone(),
            input_preview: question.input_preview.clone(),
            status: status.to_owned(),
            created_at: question.created_at,
            resolved_at: (status != "pending").then(clock::now),
            kind: question.kind().to_owned(),
            answer,
        });
        if written.is_err() {
            self.problems.report(
                "approval persistence failed (StoreError); a parked approval lost here restores as UNKNOWN, not \
                 NOT_RUN",
            );
        }
    }
}
