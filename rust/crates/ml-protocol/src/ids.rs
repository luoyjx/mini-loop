//! Identifiers, each with a type of its own.

use std::fmt;

/// `count` random bytes as hexadecimal digits, from the operating system.
pub fn random_hex(count: usize) -> String {
    let mut bytes = [0_u8; 32];
    assert!(
        count <= bytes.len(),
        "an identifier has at most 32 random bytes"
    );
    // Identifiers of approvals and sessions must not be predictable, so there is
    // nothing to fall back to.
    assert!(
        fill_random(&mut bytes[..count]),
        "the operating system gave no random bytes"
    );
    crate::sha256::to_hex(&bytes[..count])
}

/// Fills at most 32 bytes, which both systems do in one piece.
#[allow(unsafe_code)]
fn fill_random(bytes: &mut [u8]) -> bool {
    let (start, length) = (bytes.as_mut_ptr().cast(), bytes.len());
    // SAFETY: the pointer and the length describe `bytes`.
    #[cfg(target_os = "linux")]
    let filled = unsafe { libc::getrandom(start, length, 0) } == length.cast_signed();
    // SAFETY: the pointer and the length describe `bytes`.
    #[cfg(not(target_os = "linux"))]
    let filled = unsafe { libc::getentropy(start, length) } == 0;
    filled
}

macro_rules! text_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Takes an identifier from outside as it is.
            pub fn new(value: impl Into<String>) -> $name {
                $name(value.into())
            }

            /// The identifier as text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&$name> for crate::json::Json {
            fn from(id: &$name) -> crate::json::Json {
                crate::json::Json::from(id.as_str())
            }
        }
    };
}

text_id! {
    /// A session: one conversation, one workspace.
    SessionId
}
text_id! {
    /// The input that started a turn. Every event of the turn carries it.
    MessageId
}
text_id! {
    /// One tool call, stable when the same call is replayed after a restart.
    ActionId
}
text_id! {
    /// A question that waits for a human.
    ApprovalId
}

impl SessionId {
    /// A new session id.
    pub fn random() -> SessionId {
        SessionId(random_hex(6))
    }
}

impl MessageId {
    /// A new message id.
    pub fn random() -> MessageId {
        MessageId(format!("msg_{}", random_hex(16)))
    }
}

impl ApprovalId {
    /// A new approval id.
    pub fn random() -> ApprovalId {
        ApprovalId(format!("apr_{}", random_hex(6)))
    }
}

/// The number of an event, given out in order and never twice within a session.
///
/// Streamed fragments use up numbers but are not stored, so this runs ahead of the
/// number of stored rows. The two counts have been mistaken for each other, which is
/// why [`RowOrdinal`] is another type and neither converts into the other:
///
/// ```compile_fail,E0308
/// use ml_protocol::ids::{EventSeq, RowOrdinal};
/// let row: RowOrdinal = EventSeq(3);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventSeq(pub u64);

/// The position of a row among the rows that a session has in one table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowOrdinal(pub u64);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_identifiers_have_the_known_shapes() {
        let session = SessionId::random();
        assert_eq!(session.as_str().len(), 12);
        assert!(session.as_str().bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(session, SessionId::random());
        assert_eq!(MessageId::random().as_str().len(), "msg_".len() + 32);
        assert_eq!(ApprovalId::random().as_str().len(), "apr_".len() + 12);
    }
}
