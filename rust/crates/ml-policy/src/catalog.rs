//! The tool definitions of one request.

use ml_protocol::{Json, Object, Style, sha256, text};

use crate::tool::ToolSpec;

/// Characters of tool definitions in one request, about 15,000 tokens. They are sent every
/// time, and too many of them make every request fail with an error that names no tool.
pub const MAX_CHARS: usize = 60_000;
/// Lengths to which descriptions are cut, in turn, before a tool is left out. A tool with
/// a short description can still be called.
const DESCRIPTION_LIMITS: [usize; 4] = [1_000, 400, 200, 80];

/// The definitions as they are sent, and what had to be cut to make them fit.
#[derive(Clone, Debug, PartialEq)]
pub struct Catalog {
    /// The definitions, in the order in which the tools were given.
    pub definitions: Json,
    /// Changes exactly when `definitions` does.
    pub fingerprint: String,
    /// The tools that are sent.
    pub sent: Vec<String>,
    /// The tools that did not fit.
    pub omitted: Vec<String>,
    /// The length to which descriptions were cut.
    pub trimmed_to: Option<usize>,
}

impl Catalog {
    /// Makes the definitions of `tools` fit into one request.
    pub fn new<'a>(tools: impl IntoIterator<Item = &'a ToolSpec>) -> Catalog {
        let tools: Vec<&ToolSpec> = tools.into_iter().collect();
        let mut omitted = Vec::new();
        let mut trimmed_to = None;
        let mut definitions = Vec::new();
        for limit in std::iter::once(None).chain(DESCRIPTION_LIMITS.map(Some)) {
            trimmed_to = limit;
            definitions = tools
                .iter()
                .map(|tool| tool.definition(limit.unwrap_or(usize::MAX)))
                .collect();
            // What `json.dumps` puts between the elements of a list and around it.
            let size = 2 + definitions
                .iter()
                .map(|definition| size(definition) + 2)
                .sum::<usize>();
            if size.saturating_sub(2) <= MAX_CHARS {
                return Catalog::freeze(definitions, omitted, trimmed_to);
            }
        }
        let mut used = 0;
        definitions.retain(|definition| {
            let size = size(definition) + 2;
            let fits = used + size <= MAX_CHARS;
            if fits {
                used += size;
            } else {
                omitted.push(definition.str("name").unwrap_or("").to_owned());
            }
            fits
        });
        Catalog::freeze(definitions, omitted, trimmed_to)
    }

    fn freeze(
        definitions: Vec<Object>,
        omitted: Vec<String>,
        trimmed_to: Option<usize>,
    ) -> Catalog {
        let sent = definitions
            .iter()
            .filter_map(|definition| definition.str("name"))
            .map(str::to_owned)
            .collect();
        let text = definitions
            .into_iter()
            .collect::<Json>()
            .write(Style::CANONICAL);
        Catalog {
            fingerprint: sha256::hex(&text),
            // Equal schemas make equal requests, whatever the order of their keys was.
            definitions: Json::parse(&text).unwrap_or(Json::Null),
            sent,
            omitted,
            trimmed_to,
        }
    }

    /// What an operator should know about the cuts, if there were any.
    pub fn problem(&self) -> Option<String> {
        let limit = text::commas(MAX_CHARS as u64);
        if !self.omitted.is_empty() {
            return Some(format!(
                "{} tool(s) omitted from the request: {} tools exceed {limit} characters even with minimal descriptions",
                self.omitted.len(),
                self.sent.len() + self.omitted.len(),
            ));
        }
        self.trimmed_to.map(|trimmed_to| {
            format!(
                "tool descriptions trimmed to {} characters to fit {limit} in the request ({} tools)",
                text::commas(trimmed_to as u64),
                self.sent.len(),
            )
        })
    }
}

fn size(definition: &Object) -> usize {
    // Only ASCII, so bytes are characters.
    definition.write(Style::PYTHON).len()
}
