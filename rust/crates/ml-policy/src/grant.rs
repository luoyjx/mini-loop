//! What a human's yes covers beyond the call it was given for.

use ml_protocol::{Json, ToolCall, text};

use crate::{command, is_shell};

/// Words of a command that a yes covers unless the model proposed more.
const DEFAULT_WORDS: usize = 2;
/// More than this is the whole command and not a prefix.
const MAX_WORDS: usize = 6;
/// Commands of which a prefix covers anything at all: interpreters, privilege changes,
/// deletion, downloads. A human can allow one, but not all that follow.
const TOO_BROAD: [&str; 28] = [
    "bash", "sh", "zsh", "dash", "ksh", "python", "python3", "node", "deno", "perl", "ruby", "php",
    "sudo", "doas", "su", "rm", "eval", "exec", "env", "xargs", "find", "curl", "wget", "nc",
    "chmod", "chown", "dd", "mkfs",
];

/// A tool and, for a shell, the first words of a command. Covers the calls that begin the
/// same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant(Vec<String>);

impl Grant {
    /// What a yes to `call` covers when the model proposed nothing: the tool, and for a
    /// shell the first two words. A single word would cover everything that one program
    /// can do, so a command that has no more offers nothing to remember.
    pub fn offered(call: &ToolCall) -> Option<Grant> {
        let mut grant = vec![call.name.clone()];
        if is_shell(&call.name) {
            grant.extend(
                text::words(command(call))
                    .take(DEFAULT_WORDS)
                    .map(str::to_owned),
            );
            if grant.len() <= DEFAULT_WORDS {
                return None;
            }
        }
        Some(Grant(grant))
    }

    /// What the model proposed as `approval_prefix`, if it is honest: the first words of
    /// the very command, at least two, and not of a kind that covers anything.
    pub fn proposed(call: &ToolCall) -> Option<Grant> {
        let proposal = call.input.get("approval_prefix").and_then(Json::as_array)?;
        if !is_shell(&call.name) || !(DEFAULT_WORDS..=MAX_WORDS).contains(&proposal.len()) {
            return None;
        }
        let mut words = text::words(command(call));
        if !proposal
            .iter()
            .all(|word| word.as_str().is_some_and(|word| words.next() == Some(word)))
        {
            return None;
        }
        let words = proposal.iter().filter_map(Json::as_str).map(str::to_owned);
        let grant = Grant(std::iter::once(call.name.clone()).chain(words).collect());
        (!grant.is_too_broad()).then_some(grant)
    }

    /// Whether a prefix like this covers effectively anything, so that it is not remembered.
    pub fn is_too_broad(&self) -> bool {
        self.0
            .get(1)
            .is_some_and(|head| TOO_BROAD.contains(&head.as_str()))
    }

    /// Whether `call` is one that this was given for.
    pub fn covers(&self, call: &ToolCall) -> bool {
        let Some((tool, prefix)) = self.0.split_first() else {
            return false;
        };
        if *tool != call.name {
            return false;
        }
        if !is_shell(tool) {
            return true;
        }
        let mut words = text::words(command(call));
        !prefix.is_empty() && prefix.iter().all(|word| words.next() == Some(word))
    }

    /// The tool, then the words.
    pub fn parts(&self) -> &[String] {
        &self.0
    }
}

impl From<&Grant> for Json {
    fn from(grant: &Grant) -> Json {
        grant.0.iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_protocol::{Object, object};

    fn bash(command: &str) -> ToolCall {
        ToolCall {
            id: "t".into(),
            name: "bash".into(),
            input: object! {"command" => command},
        }
    }

    #[test]
    fn a_grant_covers_what_begins_the_same_way() {
        let grant = Grant::offered(&bash("git status --short")).unwrap();
        assert_eq!(grant.parts(), ["bash", "git", "status"]);
        assert!(
            grant.covers(&bash("git  status"))
                && !grant.covers(&bash("git statusx"))
                && !grant.covers(&bash("git"))
        );
        assert!(!grant.covers(&ToolCall {
            name: "background_run".into(),
            ..bash("git status")
        }));
    }

    #[test]
    fn another_tool_is_remembered_whole() {
        let call = ToolCall {
            id: String::new(),
            name: "deploy".into(),
            input: Object::new(),
        };
        let grant = Grant::offered(&call).unwrap();
        assert!(grant.covers(&call) && !grant.is_too_broad());
    }
}
