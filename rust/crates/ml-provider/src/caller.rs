//! One answer from the model, whatever it takes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ml_protocol::json::Style;
use ml_protocol::message::estimated_tokens;
use ml_protocol::{
    Block, CancelToken, Cancelled, Event, Message, Object, Secrets, Slots, Usage, ids, object, text,
};

use crate::budget::{Budget, Exhausted};
use crate::progress::{Pieces, hidden_values};
use crate::{ErrorKind, Provider, ProviderError, Reply, Request};

/// How often a request is repeated when the provider is not available.
const RETRIES: u32 = 10;
/// The wait before the first repetition. Each one after it is twice as long …
const FIRST_DELAY: Duration = Duration::from_millis(500);
/// … up to this many doublings, which is 32 seconds.
const DOUBLINGS: u32 = 6;
/// The longest wait that the provider can ask for.
const LONGEST_DELAY: Duration = Duration::from_secs(300);
/// The longest time that one answer spends waiting. Without this limit the provider could
/// hold a turn for most of an hour.
const LONGEST_WAIT: Duration = Duration::from_secs(300);
/// So many overloads, and another model is asked.
const OVERLOADS: u32 = 3;
/// How often a reply that was cut off is continued.
const CONTINUATIONS: u32 = 3;
/// What a reply that was cut off may have when it is written again.
const RAISED_LIMIT: u64 = 64_000;
/// Writing everything again is worth it for half as much more. From a limit above this one,
/// the reply is continued instead.
const RAISED_FROM: u64 = RAISED_LIMIT * 2 / 3;
/// Most characters of what the provider said about a failure.
const QUOTED: usize = 500;
const CONTINUE: &str = "Continue exactly where the truncated response stopped. Do not repeat \
                        completed content.";

/// What recovery needs from whoever makes the request.
pub trait Host {
    /// Tells clients and the log.
    fn emit(&mut self, event: Event);

    /// A shorter version of `messages` for a request that was too long, or the same if
    /// there is nothing to drop. With `retain`, what the user said is kept.
    fn shorten(&self, messages: &[Arc<Message>], retain: bool) -> Vec<Arc<Message>>;

    /// Shortens the conversation itself in the same way, so that the next request is not
    /// too long again. Does nothing for a request that is not the conversation.
    fn shorten_history(&mut self, retain: bool);

    /// Uses another model from now on.
    fn switch_model(&mut self, model: &str);
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq)]
pub enum CallError {
    /// The work was told to stop. `shown` is the text that clients had already seen.
    Cancelled {
        /// Text of the unfinished answer, as the model wrote it: not masked. Empty if
        /// nothing was shown or if the last reply was complete.
        shown: String,
    },
    /// The budget is spent.
    Exhausted(Exhausted),
    /// The provider failed, and so did every attempt to recover.
    Failed(ProviderError),
}

/// Sends requests and recovers from failures.
#[derive(Clone)]
pub struct Caller {
    /// Who answers.
    pub provider: Arc<dyn Provider>,
    /// How many requests may be under way in this process.
    pub slots: Slots,
    /// The model to use after repeated overload.
    pub fallback_model: Option<String>,
    /// Whether to emit pieces of an answer while it is written.
    pub show_progress: bool,
    /// What must not be shown.
    pub secrets: Secrets,
}

impl Caller {
    /// Gets one answer to `request`.
    pub fn call(
        &self,
        request: Request,
        budget: &Budget,
        host: &mut dyn Host,
        cancel: &CancelToken,
    ) -> Result<Answer, CallError> {
        self.call_with(request, budget, host, cancel, &System, RETRIES)
    }

    fn call_with(
        &self,
        request: Request,
        budget: &Budget,
        host: &mut dyn Host,
        cancel: &CancelToken,
        world: &dyn World,
        retries: u32,
    ) -> Result<Answer, CallError> {
        let work = Work {
            caller: self,
            budget,
            host,
            cancel,
            world,
            retries_left: retries,
            hidden: hidden_values(&self.secrets),
            request,
            stream_id: None,
            shown: String::new(),
            said: Vec::new(),
            last: Reply::default(),
            raised: false,
            raised_from: None,
            again: false,
            continuations: 0,
            retried: 0,
            waited: Duration::ZERO,
            overloads: 0,
            shortened: 0,
        };
        work.run()
    }
}

/// An answer, put together from as many replies as it took.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// The answer as if it had come in one reply. Usage is that of the last request, which
    /// says how full the context is now.
    pub reply: Reply,
    /// The id under which pieces of it were shown last, if any were.
    pub stream_id: Option<String>,
}

/// Time and chance. Tests bring their own.
trait World {
    fn now(&self) -> Instant;

    /// Waits, or returns early if the work is told to stop.
    fn wait(&self, time: Duration, cancel: &CancelToken) -> Result<(), Cancelled>;

    /// At least 0 and less than 1.
    fn chance(&self) -> f64;
}

struct System;

impl World for System {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn wait(&self, time: Duration, cancel: &CancelToken) -> Result<(), Cancelled> {
        cancel.wait(time)
    }

    fn chance(&self) -> f64 {
        let bits = u32::from_str_radix(&ids::random_hex(4), 16).unwrap_or(0);
        f64::from(bits) / (f64::from(u32::MAX) + 1.0)
    }
}

/// The work on one answer.
struct Work<'a> {
    caller: &'a Caller,
    budget: &'a Budget,
    host: &'a mut dyn Host,
    cancel: &'a CancelToken,
    world: &'a dyn World,
    hidden: Vec<String>,

    /// The next request.
    request: Request,
    stream_id: Option<String>,
    /// What clients have seen of a reply that did not become complete.
    shown: String,

    /// The answer so far: replies that were cut off. The budget may refuse the rest, and
    /// this much is paid for.
    said: Vec<Block>,
    /// The last of those replies, without its content.
    last: Reply,
    /// Whether the limit was raised. That is tried once.
    raised: bool,
    /// The limit before, unless it is in force again.
    raised_from: Option<u64>,
    /// Whether the answer is being written again from its beginning. Until that has worked,
    /// `said` is what the smaller limit left of it.
    again: bool,
    continuations: u32,

    retries_left: u32,
    retried: u32,
    waited: Duration,
    overloads: u32,
    /// How often the conversation was shortened.
    shortened: u32,
}

impl Work<'_> {
    fn run(mut self) -> Result<Answer, CallError> {
        loop {
            let reply = match self.send() {
                Ok(reply) => self.judge(reply)?,
                Err(CallError::Failed(error)) => self.recover(error)?,
                Err(CallError::Exhausted(exhausted)) => {
                    let paid = self.paid_for();
                    Some(paid.ok_or(CallError::Exhausted(exhausted))?)
                }
                Err(cancelled) => return Err(cancelled),
            };
            if let Some(reply) = reply {
                return Ok(Answer {
                    reply,
                    stream_id: self.stream_id,
                });
            }
        }
    }

    /// Sends the request once, and charges what it cost.
    fn send(&mut self) -> Result<Reply, CallError> {
        let Ok(_slot) = self.caller.slots.acquire(self.cancel) else {
            return Err(self.cancelled());
        };
        if self.cancel.check().is_err() {
            return Err(self.cancelled());
        }
        // Not before there is a place: while this waited, others may have spent the rest.
        let permit = self.budget.permit().map_err(CallError::Exhausted)?;
        let (host, world) = (&mut *self.host, self.world);
        let mut pieces = self
            .caller
            .show_progress
            .then(|| Pieces::start(&self.caller.secrets, &self.hidden, world.now(), host));
        if let Some(pieces) = &pieces {
            self.stream_id = Some(pieces.stream_id.clone());
        }
        let mut progress = |piece: crate::Delta<'_>| {
            if let Some(pieces) = &mut pieces {
                pieces.add(piece, world.now(), host);
            }
        };
        let provider = &self.caller.provider;
        match provider.send(&permit, &self.request, &mut progress, self.cancel) {
            Ok(reply) => {
                if let Some(pieces) = pieces {
                    pieces.finish(host);
                }
                self.shown.clear();
                permit.settle(cost(&self.request, &reply));
                Ok(reply)
            }
            Err(error) => {
                self.shown = pieces.map(|pieces| pieces.shown).unwrap_or_default();
                // The connection may have failed because it was ended from here.
                if error.kind == ErrorKind::Cancelled || self.cancel.is_cancelled() {
                    Err(self.cancelled())
                } else {
                    Err(CallError::Failed(error))
                }
            }
        }
    }

    /// Returns the answer if `reply` completes it, and otherwise prepares the request for
    /// the rest.
    fn judge(&mut self, mut reply: Reply) -> Result<Option<Reply>, CallError> {
        self.overloads = 0;
        if std::mem::take(&mut self.again) {
            self.said.clear();
        }
        let content = std::mem::take(&mut reply.content);
        let cut_off = reply.stop_reason.as_deref() == Some("max_tokens");
        if cut_off && let Some(exhausted) = self.budget.exhausted() {
            // The rest would be refused.
            self.said.extend(content);
            self.last = reply;
            let paid = self.paid_for();
            return paid.map(Some).ok_or(CallError::Exhausted(exhausted));
        }
        let limit = self.request.max_tokens;
        if cut_off && !self.raised && limit <= RAISED_FROM {
            self.raised = true;
            self.raised_from = Some(limit);
            self.again = true;
            self.request.max_tokens = RAISED_LIMIT;
            self.said = content;
            self.last = reply;
            self.tell(
                "escalate_tokens",
                object! {"max_tokens" => RAISED_LIMIT, "capped" => false},
            );
            return Ok(None);
        }
        if cut_off && self.continuations < CONTINUATIONS && can_go_on(&content) {
            self.continuations += 1;
            self.last = reply;
            self.ask_for_the_rest(content);
            self.tell(
                "continue_truncated",
                object! {"attempt" => self.continuations},
            );
            return Ok(None);
        }
        self.said.extend(content);
        reply.content = std::mem::take(&mut self.said);
        Ok(Some(reply))
    }

    fn ask_for_the_rest(&mut self, content: Vec<Block>) {
        self.said.extend(content.iter().cloned());
        let messages = &mut self.request.messages;
        messages.push(Arc::new(Message::assistant(content)));
        messages.push(Arc::new(Message::user(CONTINUE)));
    }

    /// The text that was bought before the budget refused the rest, if there is any.
    ///
    /// Without tool calls: the last one may have lost half of its arguments, and the turn
    /// ends before the model could see what running it did.
    fn paid_for(&mut self) -> Option<Reply> {
        self.said.retain(|block| block.kind() != "tool_use");
        let mut texts = self.said.iter().filter_map(Block::as_text);
        texts
            .any(|said| !text::strip(said).is_empty())
            .then(|| Reply {
                content: std::mem::take(&mut self.said),
                ..std::mem::take(&mut self.last)
            })
    }

    /// Prepares another request after a failure, or gives up. Returns the answer if there
    /// is one all the same.
    fn recover(&mut self, error: ProviderError) -> Result<Option<Reply>, CallError> {
        match error.kind {
            ErrorKind::Overloaded | ErrorKind::RateLimited | ErrorKind::Unavailable
                if self.retries_left > 0 =>
            {
                self.wait_and_retry(error)?;
                Ok(None)
            }
            // The same request was fine with the smaller limit. So whatever the provider
            // says is wrong with it, the reason is the larger one.
            ErrorKind::OutputLimit | ErrorKind::PromptTooLong | ErrorKind::Other if self.again => {
                Ok(self.take_back_the_limit())
            }
            // It was accepted once, but there is less space now, or the model is another.
            ErrorKind::OutputLimit if self.raised_from.is_some() => Ok(self.take_back_the_limit()),
            ErrorKind::PromptTooLong if self.shortened < 2 => {
                self.shorten(error)?;
                Ok(None)
            }
            _ => Err(self.give_up(error, None)),
        }
    }

    fn wait_and_retry(&mut self, error: ProviderError) -> Result<(), CallError> {
        let delay = match error.retry_after {
            Some(delay) => delay.min(LONGEST_DELAY),
            None => {
                let delay = FIRST_DELAY * (1 << self.retried.min(DOUBLINGS));
                delay.mul_f64(1.0 + self.world.chance() / 4.0)
            }
        };
        if self.waited + delay > LONGEST_WAIT {
            let reason = "total retry wait would exceed 300s; a turn does not wait politely \
                          forever";
            return Err(self.give_up(error, Some(reason)));
        }
        if error.kind == ErrorKind::Overloaded {
            self.overloads += 1;
            if self.overloads >= OVERLOADS
                && let Some(model) = &self.caller.fallback_model
            {
                self.overloads = 0;
                self.request.model.clone_from(model);
                self.host.switch_model(model);
                self.tell("fallback_model", object! {"model" => model});
            }
        }
        self.retries_left -= 1;
        self.retried += 1;
        self.tell(
            "retry",
            object! {"attempt" => self.retried, "error" => format!("{:?}", error.kind)},
        );
        if self.world.wait(delay, self.cancel).is_err() {
            return Err(self.cancelled());
        }
        self.waited += delay;
        Ok(())
    }

    /// Goes back to the limit that worked, and to the reply that it had cut off. That is the
    /// answer if the model cannot go on with it.
    fn take_back_the_limit(&mut self) -> Option<Reply> {
        let limit = self.raised_from.take()?;
        self.request.max_tokens = limit;
        self.tell(
            "unescalate_tokens",
            object! {"max_tokens" => limit, "reason" => "the provider refuses the larger limit"},
        );
        if !std::mem::take(&mut self.again) {
            // The request asks for the rest already.
            return None;
        }
        let content = std::mem::take(&mut self.said);
        if can_go_on(&content) {
            self.ask_for_the_rest(content);
            return None;
        }
        Some(Reply {
            content,
            ..std::mem::take(&mut self.last)
        })
    }

    /// Shortens a conversation that is too long. The first time, what the user said is
    /// kept; if that is still too much, or saves nothing, it goes as well.
    fn shorten(&mut self, error: ProviderError) -> Result<(), CallError> {
        let size = |messages: &[Arc<Message>]| estimated_tokens(messages.iter().map(|it| &**it));
        let before = size(&self.request.messages);
        let mut retain = self.shortened == 0;
        let mut shorter = self.host.shorten(&self.request.messages, retain);
        if retain && size(&shorter) >= before {
            retain = false;
            self.shortened += 1;
            shorter = self.host.shorten(&self.request.messages, retain);
        }
        if size(&shorter) >= before {
            let reason = "context overflow, and compaction could not shrink the surface; \
                          retrying the same prompt would fail identically";
            return Err(self.give_up(error, Some(reason)));
        }
        self.request.messages = shorter;
        self.host.shorten_history(retain);
        self.shortened += 1;
        self.tell("reactive_compact", Object::new());
        Ok(())
    }

    fn give_up(&mut self, error: ProviderError, reason: Option<&str>) -> CallError {
        // The provider may repeat what it was sent. Masking comes before cutting, or half of
        // a secret would stay.
        let message = self.caller.secrets.mask(&error.message).head(QUOTED);
        let message = message.into_inner();
        let error = ProviderError { message, ..error };
        let mut fields = object! {"error" => format!("{:?}: {error}", error.kind)};
        if let Some(reason) = reason {
            fields.insert("reason", reason);
        }
        self.tell("failed", fields);
        CallError::Failed(error)
    }

    fn tell(&mut self, action: &str, fields: Object) {
        let mut event = Event::new("recovery", object! {"action" => action});
        for (key, value) in fields {
            event = event.with(&key, value);
        }
        self.host.emit(event);
    }

    fn cancelled(&mut self) -> CallError {
        CallError::Cancelled {
            shown: std::mem::take(&mut self.shown),
        }
    }
}

/// Whether the model can go on after a message with this content. A tool call needs its
/// result before anything else can be said, and the provider refuses an empty message.
fn can_go_on(content: &[Block]) -> bool {
    !content.is_empty() && content.iter().all(|block| block.kind() != "tool_use")
}

/// What a request cost, or a guess if the provider does not say: a limit that it could
/// never reach would be none.
fn cost(request: &Request, reply: &Reply) -> u64 {
    let counted = reply.usage.as_ref().and_then(Usage::billable_tokens);
    counted.unwrap_or_else(|| {
        let asked = estimated_tokens(request.messages.iter().map(|it| &**it));
        // The same guess for the blocks alone: a quarter of the characters of the list.
        let sizes = reply
            .content
            .iter()
            .map(|block| block.as_object().write(Style::PYTHON).len() + 2);
        let said = sizes.sum::<usize>().max(2) / 4;
        (asked + said) as u64
    })
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ml_contracts::{Expect, fixture};
    use ml_protocol::Json;

    use super::*;
    use crate::http::seconds;
    use crate::scripted::Scripted;
    use crate::{Delta, ModelPermit, wire};

    type Answered = Result<Reply, ProviderError>;
    type EventHook<'a> = Box<dyn FnMut(&Event) + 'a>;

    /// Who makes the requests. Keeps what it is told.
    #[derive(Default)]
    struct Client<'a> {
        events: Vec<Event>,
        /// The conversation that the requests are about.
        history: Vec<Arc<Message>>,
        model: Option<String>,
        /// What happens at the same time as an event.
        meanwhile: Option<EventHook<'a>>,
    }

    impl Host for Client<'_> {
        fn emit(&mut self, event: Event) {
            if let Some(meanwhile) = &mut self.meanwhile {
                meanwhile(&event);
            }
            self.events.push(event);
        }

        /// The last six messages, and the call that the first of them may answer.
        fn shorten(&self, messages: &[Arc<Message>], _retain: bool) -> Vec<Arc<Message>> {
            let Some(mut start) = messages.len().checked_sub(6).filter(|start| *start > 0) else {
                return messages.to_vec();
            };
            let before = messages[start - 1].tool_use_ids().next();
            start -= usize::from(messages[start].has_tool_results() && before.is_some());
            let mark = "[Reactive compact: older turns dropped to fit context.]";
            let mark = Arc::new(Message::user(mark));
            [mark]
                .into_iter()
                .chain(messages[start..].iter().cloned())
                .collect()
        }

        fn shorten_history(&mut self, retain: bool) {
            self.history = self.shorten(&self.history, retain);
        }

        fn switch_model(&mut self, model: &str) {
            self.model = Some(model.to_owned());
        }
    }

    impl Client<'_> {
        /// What recovery did.
        fn actions(&self) -> Vec<&str> {
            let events = self.events.iter().filter(|event| event.kind == "recovery");
            events.map(|event| event.fields.text("action")).collect()
        }
    }

    /// Time that passes only where something waits or looks at it.
    struct Clock {
        now: Cell<Instant>,
        /// How much passes between two looks.
        tick: Duration,
        waits: RefCell<Vec<Duration>>,
        chance: f64,
    }

    impl World for Clock {
        fn now(&self) -> Instant {
            self.now.set(self.now.get() + self.tick);
            self.now.get()
        }

        fn wait(&self, time: Duration, cancel: &CancelToken) -> Result<(), Cancelled> {
            cancel.check()?;
            self.now.set(self.now.get() + time);
            self.waits.borrow_mut().push(time);
            Ok(())
        }

        fn chance(&self) -> f64 {
            self.chance
        }
    }

    /// A model with a script, and everything that a request to it needs.
    struct Stage<'a> {
        model: Arc<Scripted>,
        caller: Caller,
        client: Client<'a>,
        clock: Clock,
        limit: u64,
    }

    impl<'a> Stage<'a> {
        fn new(model: Scripted) -> Stage<'a> {
            let model = Arc::new(model);
            Stage {
                caller: Caller {
                    provider: model.clone(),
                    slots: Slots::new(1),
                    fallback_model: None,
                    show_progress: false,
                    secrets: Secrets::default(),
                },
                model,
                client: Client::default(),
                clock: Clock {
                    now: Cell::new(Instant::now()),
                    tick: Duration::ZERO,
                    waits: RefCell::default(),
                    chance: 0.0,
                },
                limit: 8000,
            }
        }

        fn answering(replies: impl IntoIterator<Item = Answered>) -> Stage<'a> {
            Stage::new(Scripted::new(replies))
        }

        fn request(&self) -> Request {
            Request {
                model: "main".into(),
                max_tokens: self.limit,
                system: None,
                messages: vec![Arc::new(Message::user("write"))],
                tools: None,
            }
        }

        fn call(&mut self) -> Result<Answer, CallError> {
            self.call_with(&Budget::new(0), &CancelToken::new())
        }

        fn call_with(
            &mut self,
            budget: &Budget,
            cancel: &CancelToken,
        ) -> Result<Answer, CallError> {
            let request = self.request();
            let client = &mut self.client;
            self.caller
                .call_with(request, budget, client, cancel, &self.clock, RETRIES)
        }

        fn waits(&self) -> Vec<f64> {
            let waits = self.clock.waits.borrow();
            waits.iter().map(Duration::as_secs_f64).collect()
        }

        /// The limits of the requests so far.
        fn limits(&self) -> Vec<u64> {
            let requests = self.model.requests();
            requests.iter().map(|request| request.max_tokens).collect()
        }

        /// What the last request says, one line for each message.
        fn said_last(&self) -> Vec<String> {
            let requests = self.model.requests();
            let messages = &requests.last().unwrap().messages;
            let line = |message: &Arc<Message>| {
                message
                    .to_json()
                    .get("content")
                    .unwrap()
                    .write(Style::COMPACT)
            };
            messages.iter().map(line).collect()
        }
    }

    /// A reply with these blocks that ended for `reason`.
    fn reply(content: Vec<Block>, reason: &str) -> Reply {
        Reply {
            content,
            stop_reason: Some(reason.to_owned()),
            usage: Some(Usage(object! {"input_tokens" => 21, "output_tokens" => 4})),
            ..Reply::default()
        }
    }

    fn done(text: &str) -> Answered {
        Ok(reply(vec![Block::text(text)], "end_turn"))
    }

    fn cut_off(text: &str) -> Answered {
        Ok(reply(vec![Block::text(text)], "max_tokens"))
    }

    fn tool_call() -> Block {
        Block::new_tool_use("u", "bash", object! {"command" => "pwd"})
    }

    fn failure(kind: ErrorKind) -> Answered {
        Err(ProviderError::new(kind, "no"))
    }

    fn after(seconds: f64) -> Answered {
        Err(ProviderError {
            retry_after: Some(Duration::from_secs_f64(seconds)),
            ..ProviderError::new(ErrorKind::RateLimited, "slow down")
        })
    }

    fn texts(answer: Result<Answer, CallError>) -> Vec<String> {
        let content = answer.unwrap().reply.content;
        let text = |block: &Block| block.as_text().unwrap_or(block.kind()).to_owned();
        content.iter().map(text).collect()
    }

    #[test]
    fn failures_are_handled_as_recorded() {
        let contract = fixture("recovery");
        let (mut replayed, mut skipped) = (0, Vec::new());
        for case in contract.list("cases") {
            let name = case.text("name");
            // A way to do without recovery, and the limit of the SDK for requests that do
            // not stream. Neither exists here.
            if ["direct", "known-escalation"].contains(&name) {
                skipped.push(name);
                continue;
            }
            // Where nothing is to be raised, the limit is one that cannot be.
            let limit = match name {
                "small-headroom" => 43_000,
                _ if case.get("escalate").is_some() => RAISED_LIMIT,
                _ => 8000,
            };
            let steps = case.list("steps").to_vec();
            let answered = AtomicUsize::new(0);
            let mut stage = Stage::new(Scripted::answering(move |_| {
                let at = answered.fetch_add(1, Ordering::SeqCst);
                step(&steps[at.min(steps.len() - 1)])
            }));
            stage.limit = limit;
            stage.caller.fallback_model = case
                .get("fallback")
                .and_then(Json::as_str)
                .map(str::to_owned);
            let recorded = case.list("calls");
            let message = |message: &Json| Arc::new(Message::from_json(message.clone()).unwrap());
            let mut request = stage.request();
            request.model = recorded[0].text("model").to_owned();
            request.messages = recorded[0].list("messages").iter().map(message).collect();
            stage.client.history.clone_from(&request.messages);
            let retries = case.get("retries").and_then(Json::as_u64);
            let retries = retries.map_or(RETRIES, |retries| u32::try_from(retries).unwrap());
            let client = &mut stage.client;
            let (budget, cancel) = (Budget::new(0), CancelToken::new());
            let answer =
                stage
                    .caller
                    .call_with(request, &budget, client, &cancel, &stage.clock, retries);

            let calls: Vec<Json> = stage
                .model
                .requests()
                .iter()
                .map(|request| {
                    let mut body = wire::body(request);
                    body.remove("stream");
                    Json::Object(body)
                })
                .collect();
            let expected: Vec<Json> = recorded
                .iter()
                .map(|call| {
                    let mut call = call.as_object().unwrap().clone();
                    if call.get("max_tokens") == Some(&Json::from(8000)) {
                        call.insert("max_tokens", limit);
                    }
                    Json::Object(call)
                })
                .collect();
            assert_eq!(calls, expected, "{name}");
            assert_eq!(
                stage.client.events.len(),
                case.list("events").len(),
                "{name}"
            );
            for (event, recorded) in stage.client.events.iter().zip(case.list("events")) {
                assert_eq!(event.kind, recorded.text("type"));
                assert!(!event.ephemeral);
                assert_eq!(
                    comparable(&event.fields),
                    comparable(recorded.as_object().unwrap()),
                    "{name}"
                );
            }
            let waits: Vec<f64> = case.list("waits").iter().filter_map(Json::as_f64).collect();
            assert_eq!(stage.waits(), waits, "{name}");
            assert_eq!(answer.is_err(), case.at("final").is_null(), "{name}");
            assert_eq!(answer.is_err(), !case.at("error_class").is_null(), "{name}");
            if let Ok(Answer { reply, stream_id }) = answer {
                let recorded = case.at("final");
                assert_eq!(stream_id, None);
                assert_eq!(reply.id.as_deref(), recorded.at("id").as_str());
                assert_eq!(reply.model.as_deref(), recorded.at("model").as_str());
                assert_eq!(
                    reply.stop_reason.as_deref(),
                    recorded.at("stop_reason").as_str()
                );
                assert_eq!(&Json::Object(reply.usage.unwrap().0), recorded.at("usage"));
                let content: Json = reply
                    .content
                    .iter()
                    .map(|it| it.as_object().clone())
                    .collect();
                assert_eq!(&content, recorded.at("content"), "{name}");
            }
            let history: Json = stage.client.history.iter().map(|it| it.to_json()).collect();
            assert_eq!(&history, case.at("live"), "{name}");
            assert_eq!(
                stage.client.model.as_deref(),
                case.at("model_override").as_str()
            );
            replayed += 1;
        }
        assert_eq!(
            (replayed, skipped),
            (22, vec!["direct", "known-escalation"])
        );
    }

    /// What the recorded model did in one step.
    fn step(step: &Json) -> Answered {
        if let Some(text) = step.get("text").and_then(Json::as_str) {
            let mut content = vec![Block::text(text)];
            content.extend(step.get("tool").map(|_| tool_call()));
            return Ok(Reply {
                id: Some("message".into()),
                model: Some("served".into()),
                usage: Some(Usage(object! {
                    "input_tokens" => 21, "output_tokens" => 4, "cache_read_input_tokens" => 0,
                    "cache_creation_input_tokens" => 0, "service_tier" => "standard",
                })),
                ..reply(content, step.text("stop"))
            });
        }
        let message = step.text("message");
        let retry_after = match step.at("after") {
            Json::Null => None,
            Json::Str(text) => seconds(text),
            number => seconds(&number.write(Style::PYTHON)),
        };
        Err(match (step.text("error"), message) {
            ("ConnectionError" | "TimeoutError", _) => {
                ProviderError::new(ErrorKind::Unavailable, message)
            }
            // Said by the SDK. Here it is the provider who refuses the larger limit.
            (_, "Streaming is required") => ProviderError::new(ErrorKind::OutputLimit, message),
            _ => {
                let status = u16::try_from(step.number("status"))
                    .ok()
                    .filter(|status| *status > 0);
                ProviderError::reported(status, message.as_bytes(), retry_after)
            }
        })
    }

    /// The fields of an event without the words that differ: an error has a kind here and a
    /// class there, and the larger limit is refused for another reason.
    fn comparable(fields: &Object) -> Object {
        let mut fields = fields.clone();
        fields.remove("type");
        if fields.str("action") == Some("retry") {
            fields.remove("error");
        }
        if fields.str("action") == Some("unescalate_tokens") {
            fields.remove("reason");
        }
        if let Some(Json::Str(error)) = fields.get_mut("error") {
            *error = error.rsplit(": ").next().unwrap().to_owned();
        }
        fields
    }

    #[test]
    fn a_request_is_repeated_ten_times() {
        let failures =
            |count| std::iter::repeat_with(|| failure(ErrorKind::Unavailable)).take(count);
        let mut stage = Stage::answering(failures(10).chain([done("at last")]));
        assert_eq!(texts(stage.call()), ["at last"]);
        assert_eq!(
            stage.waits(),
            [0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 32.0, 32.0, 32.0]
        );
        assert_eq!(stage.client.actions(), ["retry"; 10]);
        let mut stage = Stage::answering(failures(11).chain([done("too late")]));
        assert!(matches!(stage.call(), Err(CallError::Failed(error)) if error.message == "no"));
        assert_eq!(stage.model.requests().len(), 11);
        assert_eq!(stage.client.actions().last(), Some(&"failed"));
    }

    #[test]
    fn chance_makes_a_wait_up_to_a_quarter_longer() {
        let mut stage = Stage::answering([failure(ErrorKind::Unavailable), after(7.0), done("")]);
        stage.clock.chance = 0.5;
        stage.call().unwrap();
        // How long the provider asks to wait is not up to chance.
        assert_eq!(stage.waits(), [0.5625, 7.0]);
        let chances: Vec<f64> = (0..200).map(|_| System.chance()).collect();
        assert!(chances.iter().all(|chance| (0.0..1.0).contains(chance)));
        assert!(chances.iter().any(|chance| *chance < 0.3));
        assert!(chances.iter().any(|chance| *chance > 0.7));
    }

    #[test]
    fn all_waits_together_have_a_limit() {
        let mut stage = Stage::answering([after(100.0), after(200.0), done("in time")]);
        assert_eq!(texts(stage.call()), ["in time"]);
        let mut stage = Stage::answering([after(100.0), after(200.001), done("too late")]);
        assert!(matches!(stage.call(), Err(CallError::Failed(_))));
        assert_eq!(stage.waits(), [100.0]);
        assert_eq!(stage.client.actions(), ["retry", "failed"]);
        let reason = stage.client.events[1].fields.text("reason");
        assert_eq!(
            reason,
            "total retry wait would exceed 300s; a turn does not wait politely forever"
        );
    }

    #[test]
    fn three_overloads_before_a_reply_bring_another_model() {
        use ErrorKind::{Overloaded, RateLimited, Unavailable};
        let kinds = [
            Overloaded,
            RateLimited,
            Overloaded,
            Unavailable,
            Overloaded,
            Overloaded,
            Overloaded,
            Overloaded,
        ];
        let steps = || kinds.map(failure).into_iter().chain([done("")]);
        let mut stage = Stage::answering(steps());
        stage.caller.fallback_model = Some("other".into());
        stage.call().unwrap();
        let models: Vec<String> = stage
            .model
            .requests()
            .into_iter()
            .map(|it| it.model)
            .collect();
        assert_eq!(
            models,
            [
                "main", "main", "main", "main", "main", "other", "other", "other", "other"
            ]
        );
        assert_eq!(stage.client.model.as_deref(), Some("other"));
        let switches = stage
            .client
            .actions()
            .iter()
            .filter(|it| **it == "fallback_model")
            .count();
        assert_eq!(switches, 2);

        let mut stage = Stage::answering(steps());
        stage.call().unwrap();
        assert_eq!(stage.client.actions(), ["retry"; 8]);

        let overload = || failure(Overloaded);
        let mut stage = Stage::answering([
            overload(),
            overload(),
            cut_off("a"),
            overload(),
            overload(),
            done("b"),
        ]);
        stage.caller.fallback_model = Some("other".into());
        stage.call().unwrap();
        assert_eq!(stage.client.model, None, "a reply came in between");
    }

    #[test]
    fn nobody_is_kept_waiting_by_a_wait() {
        let (slots, free) = (Slots::new(1), Cell::new(false));
        let mut stage = Stage::answering([failure(ErrorKind::Unavailable), done("")]);
        stage.caller.slots = slots.clone();
        stage.client.meanwhile = Some(Box::new(|event| {
            // Emitted right before the wait.
            if event.fields.str("action") == Some("retry") {
                free.set(slots.try_acquire().is_some());
            }
        }));
        stage.call().unwrap();
        assert!(free.get());
    }

    #[test]
    fn the_budget_is_asked_last() {
        let budget = Budget::new(1);
        budget.permit().unwrap().settle(1);
        let mut stage = Stage::answering([done("")]);
        stage.caller.show_progress = true;
        let spent = budget.exhausted().unwrap();
        let answer = stage.call_with(&budget, &CancelToken::new());
        assert_eq!(answer, Err(CallError::Exhausted(spent)));
        assert_eq!(
            stage.client.events,
            [],
            "nobody hears of a reply that never begins"
        );
        // Whoever waits for a place asks when it is there, and not before: until then
        // others may spend the rest.
        let cancel = CancelToken::new();
        cancel.cancel();
        let answer = stage.call_with(&budget, &cancel);
        assert_eq!(
            answer,
            Err(CallError::Cancelled {
                shown: String::new()
            })
        );
        assert!(stage.model.requests().is_empty());
    }

    #[test]
    fn only_a_reply_is_charged() {
        let cost = |reply: Answered| {
            let budget = Budget::new(1);
            let answer = Stage::answering([reply]).call_with(&budget, &CancelToken::new());
            (answer.is_ok(), budget.exhausted().map(|spent| spent.used))
        };
        assert_eq!(cost(done("")), (true, Some(25)));
        assert_eq!(cost(failure(ErrorKind::Other)), (false, None));
    }

    #[test]
    fn what_a_provider_does_not_count_is_guessed() {
        let request = Request {
            messages: vec![Arc::new(Message::user("write a poem about 世界 😀"))],
            ..Stage::answering([]).request()
        };
        let text = |text: &str| Block::text(text);
        let call = Block::new_tool_use("t1", "bash", object! {"command" => "echo 1.0"});
        // Recorded from the Python runtime.
        for (content, expected) in [
            (vec![], 19),
            (vec![text("a")], 26),
            (vec![text("héllo 世界 \"q\"\n"), call], 55),
            (vec![text("x"), text("xx"), text("xxx")], 43),
        ] {
            for usage in [None, Some(Usage::default())] {
                let reply = Reply {
                    content: content.clone(),
                    usage,
                    ..Reply::default()
                };
                assert_eq!(cost(&request, &reply), expected, "{content:?}");
            }
        }
        let counted = Usage(object! {"input_tokens" => 0, "output_tokens" => 0});
        let reply = Reply {
            usage: Some(counted),
            ..Reply::default()
        };
        assert_eq!(cost(&request, &reply), 0, "a count of zero is a count");
    }

    #[test]
    fn the_limit_is_raised_only_for_half_as_much_more() {
        for (limit, limits) in [
            (1, [1, 64_000]),
            (42_666, [42_666, 64_000]),
            (42_667, [42_667, 42_667]),
            (63_999, [63_999, 63_999]),
            (64_000, [64_000, 64_000]),
            (100_000, [100_000, 100_000]),
        ] {
            let mut stage = Stage::answering([cut_off("a"), done("b")]);
            stage.limit = limit;
            let raised = limits[0] != limits[1];
            assert_eq!(
                texts(stage.call()),
                if raised { vec!["b"] } else { vec!["a", "b"] }
            );
            assert_eq!(stage.limits(), limits);
            let action = if raised {
                "escalate_tokens"
            } else {
                "continue_truncated"
            };
            assert_eq!(stage.client.actions(), [action]);
        }
    }

    #[test]
    fn a_limit_that_is_refused_is_taken_back() {
        for kind in [ErrorKind::OutputLimit, ErrorKind::Other] {
            let mut stage =
                Stage::answering([cut_off("a"), failure(kind), cut_off("b"), done("c")]);
            assert_eq!(texts(stage.call()), ["a", "b", "c"], "{kind:?}");
            assert_eq!(stage.limits(), [8000, 64_000, 8000, 8000]);
            assert_eq!(
                stage.client.actions(),
                ["escalate_tokens", "unescalate_tokens", "continue_truncated"]
            );
        }
        let mut stage = Stage::answering([failure(ErrorKind::OutputLimit), done("")]);
        assert!(
            matches!(stage.call(), Err(CallError::Failed(_))),
            "it was never raised"
        );
    }

    #[test]
    fn a_limit_that_is_refused_does_not_cost_the_tool_call() {
        let content = vec![Block::text("I will look"), tool_call()];
        let first = Ok(reply(content.clone(), "max_tokens"));
        let mut stage = Stage::answering([first, failure(ErrorKind::OutputLimit), done("")]);
        let answer = stage.call().unwrap();
        assert_eq!(answer.reply, reply(content, "max_tokens"));
        assert_eq!(stage.limits(), [8000, 64_000]);
    }

    #[test]
    fn another_model_may_refuse_a_limit_that_the_first_one_took() {
        let overload = || failure(ErrorKind::Overloaded);
        let steps = [
            cut_off("a"),
            cut_off("b"),
            overload(),
            overload(),
            overload(),
            failure(ErrorKind::OutputLimit),
            done("c"),
        ];
        let mut stage = Stage::answering(steps);
        stage.caller.fallback_model = Some("smaller".into());
        assert_eq!(texts(stage.call()), ["b", "c"]);
        assert_eq!(
            stage.limits(),
            [8000, 64_000, 64_000, 64_000, 64_000, 64_000, 8000]
        );
        assert_eq!(
            stage.said_last().len(),
            3,
            "the rest is asked for only once"
        );
    }

    #[test]
    fn a_reply_that_cannot_be_sent_back_is_the_answer() {
        for content in [
            vec![],
            vec![Block::text("a"), tool_call()],
            vec![tool_call()],
        ] {
            let mut stage = Stage::answering([Ok(reply(content.clone(), "max_tokens"))]);
            stage.limit = RAISED_LIMIT;
            assert_eq!(stage.call().unwrap().reply.content, content);
            let steps = [cut_off("front"), Ok(reply(content.clone(), "max_tokens"))];
            let mut stage = Stage::answering(steps);
            stage.limit = RAISED_LIMIT;
            let all = [vec![Block::text("front")], content].concat();
            assert_eq!(stage.call().unwrap().reply.content, all);
        }
    }

    #[test]
    fn nothing_is_lost_when_the_budget_refuses_the_rest() {
        let blank = || Block::text(" \n");
        let said = || Block::text("said");
        for (limit, steps, expected) in [
            // The reply that was cut off spends everything itself.
            (25, vec![vec![said()]], Some(vec![said()])),
            (25, vec![vec![said(), tool_call()]], Some(vec![said()])),
            (25, vec![vec![blank(), tool_call()]], None),
            (25, vec![vec![]], None),
            // The one that is written again with a larger limit counts, not the first.
            (
                50,
                vec![vec![Block::text("draft")], vec![said()]],
                Some(vec![said()]),
            ),
            (50, vec![vec![Block::text("draft")], vec![blank()]], None),
            (
                75,
                vec![vec![Block::text("draft")], vec![said()], vec![blank()]],
                Some(vec![said(), blank()]),
            ),
        ] {
            let budget = Budget::new(limit);
            let replies = steps
                .iter()
                .map(|content| Ok(reply(content.clone(), "max_tokens")));
            let mut stage = Stage::answering(replies);
            let answer = stage.call_with(&budget, &CancelToken::new());
            let spent = budget.exhausted().unwrap();
            assert_eq!(stage.model.requests().len(), steps.len());
            match expected {
                Some(content) => assert_eq!(answer.unwrap().reply, reply(content, "max_tokens")),
                None => assert_eq!(answer, Err(CallError::Exhausted(spent))),
            }
        }
    }

    #[test]
    fn nothing_is_lost_when_others_spend_the_rest() {
        for (event, steps) in [
            (
                "escalate_tokens",
                vec![vec![Block::text("said"), tool_call()]],
            ),
            (
                "continue_truncated",
                vec![vec![Block::text("draft")], vec![Block::text("said")]],
            ),
        ] {
            let budget = Budget::new(1000);
            let replies = steps
                .iter()
                .map(|content| Ok(reply(content.clone(), "max_tokens")));
            let mut stage = Stage::answering(replies.chain([done("never asked for")]));
            stage.client.meanwhile = Some(Box::new(|emitted| {
                if emitted.fields.str("action") == Some(event) {
                    budget.permit().unwrap().settle(1000);
                }
            }));
            let answer = stage.call_with(&budget, &CancelToken::new());
            assert_eq!(
                answer.unwrap().reply,
                reply(vec![Block::text("said")], "max_tokens")
            );
            assert_eq!(stage.model.requests().len(), steps.len());
        }
        let budget = Budget::new(1000);
        let mut stage =
            Stage::answering([failure(ErrorKind::Unavailable), done("never asked for")]);
        stage.client.meanwhile = Some(Box::new(|_| budget.permit().unwrap().settle(1000)));
        let answer = stage.call_with(&budget, &CancelToken::new());
        assert_eq!(
            answer,
            Err(CallError::Exhausted(budget.exhausted().unwrap()))
        );
    }

    /// Shortens every conversation to a text of a given length, one for the first time and
    /// one for the second.
    struct Shortener {
        sizes: [usize; 2],
        asked: RefCell<Vec<bool>>,
        history: Vec<bool>,
        events: Vec<Event>,
    }

    impl Host for Shortener {
        fn emit(&mut self, event: Event) {
            self.events.push(event);
        }

        fn shorten(&self, _messages: &[Arc<Message>], retain: bool) -> Vec<Arc<Message>> {
            self.asked.borrow_mut().push(retain);
            let size = self.sizes[usize::from(!retain)];
            vec![Arc::new(Message::user("x".repeat(size)))]
        }

        fn shorten_history(&mut self, retain: bool) {
            self.history.push(retain);
        }

        fn switch_model(&mut self, _model: &str) {}
    }

    #[test]
    fn a_conversation_that_is_too_long_is_shortened_twice_at_most() {
        // How long the two shorter versions are, how often the provider refuses, and then:
        // which versions were asked for, how the conversation itself was shortened, and
        // whether there was an answer.
        for (sizes, refusals, asked, history, answered) in [
            ([600, 200], 1, vec![true], vec![true], true),
            ([600, 200], 2, vec![true, false], vec![true, false], true),
            ([600, 200], 3, vec![true, false], vec![true, false], false),
            // What was kept outweighs what was dropped.
            ([1000, 200], 1, vec![true, false], vec![false], true),
            ([1000, 200], 2, vec![true, false], vec![false], false),
            ([1000, 1000], 1, vec![true, false], vec![], false),
            ([600, 600], 2, vec![true, false], vec![true], false),
        ] {
            let mut host = Shortener {
                sizes,
                asked: RefCell::default(),
                history: vec![],
                events: vec![],
            };
            let refused =
                std::iter::repeat_with(|| failure(ErrorKind::PromptTooLong)).take(refusals);
            let stage = Stage::answering(refused.chain([done("")]));
            let mut request = stage.request();
            request.messages = vec![Arc::new(Message::user("x".repeat(1000)))];
            let (budget, cancel) = (Budget::new(0), CancelToken::new());
            let answer =
                stage
                    .caller
                    .call_with(request, &budget, &mut host, &cancel, &stage.clock, RETRIES);
            assert_eq!(answer.is_ok(), answered, "{sizes:?}, {refusals}");
            assert_eq!((host.asked.take(), host.history), (asked, history));
        }
    }

    /// Everything that can happen on the way to one answer.
    fn eventful() -> Stage<'static> {
        let reasoning =
            object! {"type" => "thinking", "thinking" => "let me see", "signature" => "s"};
        let reasoning = Block::from_json(Json::Object(reasoning)).unwrap();
        let first = vec![reasoning, Block::text("one two ")];
        let mut stage = Stage::answering([
            failure(ErrorKind::Unavailable),
            failure(ErrorKind::Overloaded),
            failure(ErrorKind::Overloaded),
            failure(ErrorKind::Overloaded),
            Ok(reply(first, "max_tokens")),
            failure(ErrorKind::OutputLimit),
            cut_off("three four "),
            failure(ErrorKind::PromptTooLong),
            done("five six"),
        ]);
        stage.caller.fallback_model = Some("other".into());
        stage.caller.show_progress = true;
        // Every piece is shown by itself.
        stage.clock.tick = Duration::from_secs(1);
        stage
    }

    /// What clients saw of the last reply, reasoning included.
    fn seen(events: &[Event]) -> String {
        let last = events
            .iter()
            .rposition(|event| event.kind == "stream_start");
        let events = &events[last.unwrap_or(events.len())..];
        let deltas = events
            .iter()
            .filter(|event| event.kind == "assistant_delta");
        deltas.map(|event| event.fields.text("text")).collect()
    }

    #[test]
    fn stopping_works_at_every_point() {
        let whole = ["let me seeone two ", "three four ", "five six"];
        let mut shown_at = Vec::new();
        let mut point = 1;
        let points = loop {
            let mut stage = eventful();
            let long = "x".repeat(1000);
            let messages = (0..7)
                .map(|_| Arc::new(Message::user(long.as_str())))
                .collect();
            let request = Request {
                messages,
                ..stage.request()
            };
            let (budget, cancel) = (Budget::new(0), CancelToken::cancelling_at(point));
            let answer = stage.caller.call_with(
                request,
                &budget,
                &mut stage.client,
                &cancel,
                &stage.clock,
                RETRIES,
            );
            assert!(
                stage.caller.slots.try_acquire().is_some(),
                "a place is lost"
            );
            let seen = seen(&stage.client.events);
            match answer {
                Ok(answer) => {
                    let content = texts(Ok(answer));
                    assert_eq!(content, ["thinking", "one two ", "three four ", "five six"]);
                    break point - 1;
                }
                Err(CallError::Cancelled { shown }) => {
                    let finished = whole.contains(&seen.as_str());
                    let spoken = seen.strip_prefix("let me see").unwrap_or(&seen);
                    let spoken = if "let me see".starts_with(&seen) {
                        ""
                    } else {
                        spoken
                    };
                    assert_eq!(shown, if finished { "" } else { spoken }, "point {point}");
                    shown_at.push(shown);
                }
                Err(other) => panic!("point {point}: {other:?}"),
            }
            assert!(cancel.is_cancelled());
            point += 1;
        };
        // A look before each of the nine requests, one inside of each, one in each of the
        // four waits and one before each piece of a reply.
        assert_eq!(points, 9 + 9 + 4 + (4 + 4) + 4 + 4);
        assert!(
            shown_at.iter().any(|shown| shown == "one tw"),
            "{shown_at:?}"
        );
    }

    #[test]
    fn stopping_ends_the_wait_for_a_place() {
        let mut stage = Stage::answering([done("")]);
        let _held = stage.caller.slots.try_acquire().unwrap();
        let cancel = CancelToken::new();
        let same = cancel.clone();
        let other = std::thread::spawn(move || same.cancel());
        let answer = stage.call_with(&Budget::new(0), &cancel);
        assert_eq!(
            answer,
            Err(CallError::Cancelled {
                shown: String::new()
            })
        );
        assert!(stage.model.requests().is_empty());
        other.join().unwrap();
    }

    #[test]
    fn stopping_ends_a_wait_of_minutes() {
        let mut stage = Stage::answering([after(300.0), done("")]);
        let cancel = CancelToken::new();
        let same = cancel.clone();
        stage.client.meanwhile = Some(Box::new(move |_| {
            let same = same.clone();
            std::thread::spawn(move || same.cancel());
        }));
        let request = stage.request();
        let answer = stage
            .caller
            .call(request, &Budget::new(0), &mut stage.client, &cancel);
        assert_eq!(
            answer,
            Err(CallError::Cancelled {
                shown: String::new()
            })
        );
        assert_eq!(stage.model.requests().len(), 1);
    }

    /// Passes on some pieces and fails.
    struct BreaksOff(Vec<Delta<'static>>);

    impl Provider for BreaksOff {
        fn send(
            &self,
            _permit: &ModelPermit<'_>,
            _request: &Request,
            progress: &mut dyn FnMut(Delta<'_>),
            _cancel: &CancelToken,
        ) -> Result<Reply, ProviderError> {
            self.0.iter().for_each(|piece| progress(*piece));
            Err(ProviderError::new(ErrorKind::Unavailable, "gone"))
        }

        fn describe(&self) -> Object {
            Object::new()
        }
    }

    #[test]
    fn what_was_shown_of_a_reply_that_broke_off_is_known() {
        let pieces = vec![
            Delta::Thinking("hm "),
            Delta::Text("It is "),
            Delta::Text("so"),
            Delta::Text(""),
        ];
        for (tick, seen_text, expected) in [(1, "hm It is so", "It is so"), (0, "", "")] {
            let mut stage = Stage::answering([]);
            stage.caller.provider = Arc::new(BreaksOff(pieces.clone()));
            stage.caller.show_progress = true;
            stage.clock.tick = Duration::from_secs(tick);
            // The first look is before the request, the second one in the wait after it.
            let answer = stage.call_with(&Budget::new(0), &CancelToken::cancelling_at(2));
            assert_eq!(
                answer,
                Err(CallError::Cancelled {
                    shown: expected.to_owned()
                })
            );
            assert_eq!(seen(&stage.client.events), seen_text);
        }
    }

    #[test]
    fn every_attempt_is_shown_under_its_own_id() {
        let mut stage =
            Stage::answering([failure(ErrorKind::Unavailable), cut_off("a"), done("b")]);
        stage.caller.show_progress = true;
        let answer = stage.call().unwrap();
        let events = &stage.client.events;
        let ids = |kind: &str| -> Vec<String> {
            let events = events.iter().filter(|event| event.kind == kind);
            events
                .map(|event| event.fields.text("stream_id").to_owned())
                .collect()
        };
        let (begun, shown) = (ids("stream_start"), ids("assistant_delta"));
        assert_eq!(begun.len(), 3);
        assert!(begun[0] != begun[1] && begun[1] != begun[2]);
        assert_eq!(shown, begun[1..]);
        assert_eq!(answer.stream_id.as_ref(), begun.last());
        stage.caller.show_progress = false;
        stage.caller.provider = Arc::new(Scripted::new([done("c")]));
        assert_eq!(stage.call().unwrap().stream_id, None);
    }

    fn secret() -> String {
        ["sk", "fixture", "0123456789"].join("-")
    }

    #[test]
    fn a_secret_that_the_provider_repeats_is_not_passed_on() {
        // Where a long message is cut, half of the secret may be left.
        for before in [0, 480, 490, 499] {
            let message = format!("{} {} is wrong", "x".repeat(before), secret());
            let error = ProviderError::new(ErrorKind::Other, message);
            let mut stage = Stage::answering([Err(error)]);
            stage.caller.secrets = Secrets::new([("FIXTURE_TOKEN".to_owned(), secret())]);
            let Err(CallError::Failed(error)) = stage.call() else {
                panic!("the call has to fail");
            };
            let told = stage.client.events[0].fields.text("error");
            for text in [error.message.as_str(), told] {
                assert!(!text.contains("sk-f"), "{text}");
            }
        }
    }

    #[test]
    fn a_long_message_is_cut() {
        let error = ProviderError::new(ErrorKind::Other, "\u{754c}".repeat(5000));
        let mut stage = Stage::answering([Err(error)]);
        let Err(CallError::Failed(error)) = stage.call() else {
            panic!("the call has to fail");
        };
        assert_eq!(text::len(&error.message), 500);
        assert_eq!(
            text::len(stage.client.events[0].fields.text("error")),
            "Other: ".len() + 500
        );
    }
}
