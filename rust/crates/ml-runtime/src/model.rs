//! One request to the model, with everything that is written down about it.

use std::sync::Arc;
use std::time::Instant;

use ml_context::{cache, shrink};
use ml_protocol::message::estimated_tokens;
use ml_protocol::text::{head, round3};
use ml_protocol::{Event, Json, Message, Object, Secrets, Style, ids, object};
use ml_provider::budget::Exhausted;
use ml_provider::{CallError, Host, Reply, Request};

use crate::agent::{Turn, fingerprint};
use crate::call::Scope;
use crate::transcript::Transcript;

/// What a request is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// The next step of the conversation.
    Turn,
    /// A summary that replaces the conversation.
    Summary,
}

impl Purpose {
    fn name(self) -> &'static str {
        match self {
            Purpose::Turn => "agent_turn",
            Purpose::Summary => "compaction",
        }
    }
}

/// A reply of the model.
pub(crate) struct Answer {
    pub reply: Reply,
    /// The id under which clients saw it being written.
    pub stream_id: Option<String>,
    /// The id of the request, to which the calls in the reply refer.
    pub span: String,
}

/// Why there is no reply.
pub(crate) enum NoReply {
    /// The turn was stopped. Clients had seen this much.
    Cancelled { shown: String },
    /// The budget of the turn is spent.
    Exhausted(Exhausted),
    /// The provider failed. The text says how.
    Failed(String),
}

impl Turn<'_> {
    /// Sends one request and waits for the reply.
    pub fn ask(
        &mut self,
        purpose: Purpose,
        messages: Vec<Arc<Message>>,
        max_tokens: u64,
    ) -> Result<Answer, NoReply> {
        let session = self.scope.session.clone();
        let is_turn = purpose == Purpose::Turn;
        let catalog = self.agent.tools.catalog().clone();
        let (system, messages) = if is_turn {
            let (system, messages) = cache::annotate(self.agent.system_prompt(&session), &messages);
            (Some(system), messages)
        } else {
            (None, messages)
        };
        let tools = is_turn.then(|| catalog.definitions.clone());
        let system_hash = system
            .as_ref()
            .map(|system| fingerprint(&system.write(Style::UNICODE.sorted())));
        if let (Some(hash), Some(system)) = (&system_hash, &system)
            && self.is_new_prompt(hash)
        {
            let fields = object! {"hash" => hash.as_str(), "text" => system.clone()};
            self.emit("system_prompt", fields);
        }
        let request = Request {
            model: self.agent.model.clone(),
            max_tokens,
            system,
            messages,
            tools,
        };
        let span = format!("model_{}", ids::random_hex(8));
        let catalog_fingerprint = is_turn.then_some(catalog.fingerprint.as_str());
        let begins = Event::new(
            "model_start",
            object! {
                "span_id" => span.as_str(),
                "purpose" => purpose.name(),
                "model" => request.model.as_str(),
                "message_count" => request.messages.len(),
                "input_tokens_estimate" => estimated_tokens(request.messages.iter().map(|message| &**message)),
                "tool_count" => if is_turn { catalog.sent.len() } else { 0 },
                "tool_catalog_fingerprint" => catalog_fingerprint,
                "system_hash" => system_hash,
                "capability_fingerprint" => is_turn.then_some(self.plan.as_str()),
                "max_tokens" => max_tokens,
            },
        );
        self.scope
            .emit(self.detailed(begins, || object! {"model_input" => describe(&request)}));
        let started = Instant::now();
        let mut host = Recovery {
            scope: &self.scope,
            secrets: &session.shared.secrets,
            transcript: is_turn.then(|| self.agent.transcript.clone()),
            model: &mut self.agent.model,
        };
        let result =
            session
                .shared
                .caller
                .call(request, &self.scope.budget, &mut host, self.cancel);
        let end = |status: &str| {
            object! {
                "span_id" => span.as_str(),
                "purpose" => purpose.name(),
                "status" => status,
                "duration_ms" => round3(started.elapsed().as_secs_f64() * 1000.0),
            }
        };
        let failed = |turn: &Turn<'_>, detail: &str| {
            let mut fields = end("error");
            fields.insert("error", detail);
            turn.emit("model_end", fields);
        };
        let (reply, stream_id) = match result {
            Ok(answer) => (answer.reply, answer.stream_id),
            Err(CallError::Cancelled { shown }) => {
                self.emit("model_end", end("cancelled"));
                return Err(NoReply::Cancelled { shown });
            }
            Err(CallError::Exhausted(spent)) => {
                let Exhausted { used, limit } = spent;
                failed(
                    self,
                    &format!(
                        "TokenBudgetExhausted: turn token budget exhausted ({used} of {limit})"
                    ),
                );
                return Err(NoReply::Exhausted(spent));
            }
            Err(CallError::Failed(error)) => {
                let detail = head(&format!("{:?}: {error}", error.kind), 500).to_owned();
                failed(self, &detail);
                return Err(NoReply::Failed(detail));
            }
        };
        // The meter follows one conversation. A summary is another request altogether, and
        // counting it would put that in the place of the conversation.
        if is_turn && let Some(usage) = &reply.usage {
            let envelope = self.envelope();
            let messages = self.agent.transcript.messages();
            self.agent.meter.observe(usage, &messages, &envelope);
        }
        let mut fields = end("completed");
        fields.insert("stop_reason", reply.stop_reason.clone());
        fields.insert("usage", reply.usage.as_ref().map(|usage| usage.0.clone()));
        // What answered, not what was asked for: a compatible endpoint may serve another
        // model under the same name.
        fields.insert("served_model", reply.model.clone());
        fields.insert(
            "prompt_tokens",
            reply.usage.as_ref().and_then(|usage| usage.prompt_tokens()),
        );
        fields.insert("tool_catalog_fingerprint", catalog_fingerprint);
        fields.insert("token_meter", self.agent.meter.snapshot());
        let ends = Event::new("model_end", fields);
        self.scope.emit(self.detailed(ends, || {
            let output = reply.content.iter().map(|block| block.as_object().clone());
            object! {"model_output" => output.collect::<Json>()}
        }));
        Ok(Answer {
            reply,
            stream_id,
            span,
        })
    }

    /// Adds particulars for the recording of the turn. They repeat the whole conversation,
    /// so they are only put together if there is a recording.
    fn detailed(&self, event: Event, detail: impl FnOnce() -> Object) -> Event {
        if self.scope.session.record().is_recording() {
            event.with_detail(detail())
        } else {
            event
        }
    }
}

fn describe(request: &Request) -> Object {
    object! {
        "messages" => request.messages.iter().map(|message| message.to_json()).collect::<Json>(),
        "system" => request.system.clone(),
        "tools" => request.tools.clone(),
        "max_tokens" => request.max_tokens,
    }
}

/// What recovery from a failed request may do here.
struct Recovery<'a> {
    scope: &'a Scope,
    secrets: &'a Secrets,
    /// The conversation, if that is what the request is about.
    transcript: Option<Transcript>,
    model: &'a mut String,
}

impl Host for Recovery<'_> {
    fn emit(&mut self, event: Event) {
        self.scope.emit(event);
    }

    fn shorten(&self, messages: &[Arc<Message>], retain: bool) -> Vec<Arc<Message>> {
        shrink::drop_older_turns(messages, retain, self.secrets)
    }

    fn shorten_history(&mut self, retain: bool) {
        if let Some(transcript) = &self.transcript {
            let shorter = shrink::drop_older_turns(&transcript.messages(), retain, self.secrets);
            transcript.replace(shorter);
        }
    }

    fn switch_model(&mut self, model: &str) {
        model.clone_into(self.model);
    }
}
