//! Who asked for a turn, and on what authority.

use crate::ids::MessageId;
use crate::json::{Json, Object};
use crate::object;

/// How far the author of an input is trusted.
///
/// There is no way to read one from text or JSON. A stored record describes the
/// authority that a past turn had; it must not grant it to the next one:
///
/// ```compile_fail,E0277
/// use ml_protocol::run_context::Authority;
/// let authority: Authority = "explicit_human".parse().unwrap();
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authority {
    /// A caller that the entry point authenticated as the human in charge.
    ExplicitHuman,
    /// Another agent. Never more than that, whoever that agent worked for.
    PeerAgent,
    /// Nobody vouched for it.
    Untrusted,
}

impl Authority {
    /// The name used in events.
    pub fn name(self) -> &'static str {
        match self {
            Authority::ExplicitHuman => "explicit_human",
            Authority::PeerAgent => "peer_agent",
            Authority::Untrusted => "untrusted",
        }
    }
}

/// Where the input of one turn comes from. Fixed for the length of the turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunContext {
    message_id: MessageId,
    parent_message_id: Option<MessageId>,
    authority: Authority,
    channel: String,
    actor_id: Option<String>,
    delegated_by: Option<String>,
}

impl RunContext {
    /// For a caller that says nothing about the author.
    pub fn untrusted() -> RunContext {
        RunContext {
            message_id: MessageId::random(),
            parent_message_id: None,
            authority: Authority::Untrusted,
            channel: "internal".to_owned(),
            actor_id: None,
            delegated_by: None,
        }
    }

    /// For an entry point that has authenticated the human.
    pub fn explicit_human(actor_id: Option<String>, channel: impl Into<String>) -> RunContext {
        RunContext {
            authority: Authority::ExplicitHuman,
            channel: channel.into(),
            actor_id,
            ..RunContext::untrusted()
        }
    }

    /// For an input that a known client sent. That says who is responsible for it, not that
    /// a person approved of what it asks for.
    pub fn from_client(actor_id: impl Into<String>, channel: impl Into<String>) -> RunContext {
        RunContext {
            channel: channel.into(),
            actor_id: Some(actor_id.into()),
            ..RunContext::untrusted()
        }
    }

    /// The same input under a given id, for a turn that is replayed.
    pub fn with_message_id(self, message_id: MessageId) -> RunContext {
        RunContext { message_id, ..self }
    }

    /// The context of work that the agent `delegated_by` hands on during this turn.
    pub fn delegate(&self, delegated_by: impl Into<String>) -> RunContext {
        RunContext {
            message_id: MessageId::random(),
            parent_message_id: Some(self.message_id.clone()),
            authority: Authority::PeerAgent,
            channel: "agent".to_owned(),
            actor_id: None,
            delegated_by: Some(delegated_by.into()),
        }
    }

    /// The id that every event and action of the turn carries.
    pub fn message_id(&self) -> &MessageId {
        &self.message_id
    }

    /// The turn that this one was delegated from.
    pub fn parent_message_id(&self) -> Option<&MessageId> {
        self.parent_message_id.as_ref()
    }

    /// How far the author is trusted.
    pub fn authority(&self) -> Authority {
        self.authority
    }

    /// A description for records.
    pub fn to_json(&self) -> Object {
        object! {
            "message_id" => &self.message_id,
            "origin" => if self.authority == Authority::Untrusted { "api" } else { self.authority.name() },
            "actor_id" => self.actor_id.clone(),
            "channel" => &self.channel,
            "authority" => self.authority.name(),
            "delegated_by" => self.delegated_by.clone(),
            "parent_message_id" => self.parent_message_id.as_ref().map(Json::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegation_never_passes_human_authority_on() {
        let human = RunContext::explicit_human(Some("ada".to_owned()), "http");
        let child = human.delegate("main").delegate("main>explore");
        assert_eq!(child.authority(), Authority::PeerAgent);
        assert_eq!(child.to_json().get("actor_id"), Some(&Json::Null));
        assert_eq!(
            human.delegate("main").parent_message_id(),
            Some(human.message_id())
        );
        assert_ne!(human.delegate("main").message_id(), human.message_id());
    }

    #[test]
    fn an_unnamed_author_is_untrusted() {
        assert_eq!(RunContext::untrusted().authority(), Authority::Untrusted);
        assert_eq!(RunContext::untrusted().to_json().str("origin"), Some("api"));
    }
}
