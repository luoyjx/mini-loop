//! What happens during a turn, as it is told to clients and to the log.

use crate::json::{Json, Object};

/// Something that happened. A session numbers it, dates it and masks it before anybody
/// else sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// What happened, for example `tool_start`.
    pub kind: &'static str,
    /// The particulars, in the order in which they are written.
    pub fields: Object,
    /// Whether this is progress for whoever is watching, such as a piece of streamed
    /// text, and not worth a row in the log.
    pub ephemeral: bool,
    /// Particulars that only the trajectory keeps, for example a whole tool result where
    /// `fields` has its beginning. They replace fields of the same name there.
    pub detail: Object,
}

impl Event {
    /// An event for clients and for the log.
    pub fn new(kind: &'static str, fields: Object) -> Event {
        Event {
            kind,
            fields,
            ephemeral: false,
            detail: Object::new(),
        }
    }

    /// An event for whoever is watching.
    pub fn progress(kind: &'static str, fields: Object) -> Event {
        Event {
            ephemeral: true,
            ..Event::new(kind, fields)
        }
    }

    /// The same event with one more field.
    pub fn with(mut self, key: &str, value: impl Into<Json>) -> Event {
        self.fields.insert(key, value);
        self
    }

    /// The same event with particulars for the trajectory.
    pub fn with_detail(self, detail: Object) -> Event {
        Event { detail, ..self }
    }
}
