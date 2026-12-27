//! The gate that every tool call passes.
//!
//! What runs a tool takes an [`Admitted`] call, and only [`Gate::admit`] makes one. It is
//! the last step before the call runs and hands over the very call that it judged, so
//! nothing can change the arguments afterwards.

use std::ops::Deref;
use std::sync::Arc;

use ml_protocol::text::{is_space, words};
use ml_protocol::{Cancelled, ToolCall};

use crate::tool::{Risk, ToolSpec};
use crate::{command, is_shell};

/// Commands that never run, whoever agrees. Against accidents, not against intent: the
/// boundary is the sandbox.
pub const DENIED_COMMANDS: [&str; 8] = [
    "rm -rf /", "sudo", "shutdown", "reboot", "> /dev/", ":(){", "mkfs", "dd if=",
];

/// How much a session asks. Not stored: a restored session asks again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Refuses everything that can change something, without asking.
    ReadOnly,
    /// Asks before anything risky.
    #[default]
    Interactive,
    /// Allows what it would have asked about, and records that. Still refuses what is
    /// refused: this means no more questions, not no more limits.
    Auto,
}

impl Mode {
    /// Reads the name used by clients.
    pub fn from_name(name: &str) -> Option<Mode> {
        [Mode::ReadOnly, Mode::Interactive, Mode::Auto]
            .into_iter()
            .find(|mode| mode.name() == name)
    }

    /// The name used by clients.
    pub fn name(self) -> &'static str {
        match self {
            Mode::ReadOnly => "readonly",
            Mode::Interactive => "interactive",
            Mode::Auto => "auto",
        }
    }
}

/// A tool call that the gate let through.
///
/// ```compile_fail,E0423
/// use ml_policy::Admitted;
/// use ml_protocol::{Object, ToolCall};
/// let call = ToolCall { id: "t".into(), name: "bash".into(), input: Object::new() };
/// let admitted = Admitted(call);
/// ```
#[derive(Debug)]
pub struct Admitted(ToolCall);

impl Deref for Admitted {
    type Target = ToolCall;
    fn deref(&self) -> &ToolCall {
        &self.0
    }
}

/// What the gate made of a call.
#[derive(Debug)]
pub enum Verdict {
    /// It may run.
    Admitted(Admitted),
    /// It may not. The text is the answer that the model gets.
    Refused(String),
}

/// One decision, for the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruling<'a> {
    /// What was decided.
    pub allowed: bool,
    /// The rule that decided it.
    pub rule: &'a str,
    /// The tool that was called.
    pub tool: &'a str,
    /// Why.
    pub reason: String,
}

/// Whoever answers the questions of the gate and keeps its record.
pub trait Overseer {
    /// Asks whether `call` may run although `rule` objects, and waits for the answer.
    /// `None` means that there is nobody to ask, which counts as no.
    fn ask(&self, call: &ToolCall, rule: &Rule) -> Result<Option<bool>, Cancelled>;

    /// Records a decision.
    fn record(&self, ruling: Ruling<'_>);
}

/// What the gate has to know about a call besides the call itself.
pub struct Situation<'a> {
    /// How much this session asks.
    pub mode: Mode,
    /// The contract of the tool, or `None` if there is no such tool.
    pub tool: Option<&'a ToolSpec>,
    /// Whether a path, as a file tool would resolve it, lies in the workspace.
    pub inside_workspace: &'a dyn Fn(&str) -> bool,
}

type Check = dyn Fn(&ToolCall, &Situation<'_>) -> bool + Send + Sync;

/// Something to object to.
#[derive(Clone)]
pub struct Rule {
    /// The name in events and in the record.
    pub name: &'static str,
    /// What a human is told.
    pub message: &'static str,
    /// Whether a human may allow it all the same.
    pub negotiable: bool,
    /// Whether the rule objects to a call.
    pub objects: Arc<Check>,
}

/// The rules that apply to every call.
#[derive(Clone)]
pub struct Gate {
    rules: Vec<Rule>,
}

impl Default for Gate {
    fn default() -> Gate {
        Gate::new([
            Rule {
                name: "workspace-boundary",
                message: "Path escapes the workspace",
                negotiable: false,
                objects: Arc::new(|call, situation| {
                    matches!(call.name.as_str(), "write_file" | "edit_file")
                        && !(situation.inside_workspace)(call.str("path").unwrap_or(""))
                }),
            },
            Rule {
                name: "destructive-shell",
                message: "Potentially destructive shell command",
                negotiable: true,
                objects: Arc::new(|call, _| is_shell(&call.name) && is_destructive(command(call))),
            },
            Rule {
                name: "external-action",
                message: "Tool acts outside this machine",
                negotiable: true,
                objects: Arc::new(|_, situation| {
                    situation
                        .tool
                        .is_some_and(|tool| tool.risk == Some(Risk::External))
                }),
            },
            Rule {
                name: "unclassified-tool",
                message: "Tool declares no risk level; treated as external until classified",
                negotiable: true,
                objects: Arc::new(|_, situation| {
                    situation.tool.is_some_and(|tool| tool.risk.is_none())
                }),
            },
        ])
    }
}

impl Gate {
    /// A gate with these rules, checked in order, and the limits that no rule can lift.
    pub fn new(rules: impl IntoIterator<Item = Rule>) -> Gate {
        Gate {
            rules: rules.into_iter().collect(),
        }
    }

    /// Adds a rule after the others.
    pub fn with_rule(mut self, rule: Rule) -> Gate {
        self.rules.push(rule);
        self
    }

    /// Decides whether `call` may run, asking a human where a rule leaves it to one.
    ///
    /// A tool that does not exist passes: there is nothing to allow, and the answer that
    /// helps the model is that there is no such tool, not that nobody approved it.
    pub fn admit(
        &self,
        call: ToolCall,
        situation: &Situation<'_>,
        overseer: &dyn Overseer,
    ) -> Result<Verdict, Cancelled> {
        let refuse = |rule: &str, reason: String, answer: String| {
            overseer.record(Ruling {
                allowed: false,
                rule,
                tool: &call.name,
                reason,
            });
            Ok(Verdict::Refused(format!("Permission denied: {answer}")))
        };
        if is_shell(&call.name) {
            let denied = DENIED_COMMANDS
                .into_iter()
                .find(|pattern| command(&call).contains(pattern));
            if let Some(pattern) = denied {
                return refuse(
                    "immutable-deny-list",
                    pattern.to_owned(),
                    format!("'{pattern}' is blocked"),
                );
            }
        }
        if let (Mode::ReadOnly, Some(tool)) = (situation.mode, situation.tool)
            && tool.risk != Some(Risk::Read)
        {
            let risk = tool.risk.map_or("unclassified", Risk::name);
            let answer = format!("this session is read-only (tool risk: {risk})");
            return refuse(
                "readonly-mode",
                format!("risk={}", tool.risk.map_or("None", Risk::name)),
                answer,
            );
        }
        for rule in self
            .rules
            .iter()
            .filter(|rule| (rule.objects)(&call, situation))
        {
            let allow = |reason: &str| {
                overseer.record(Ruling {
                    allowed: true,
                    rule: rule.name,
                    tool: &call.name,
                    reason: reason.to_owned(),
                });
            };
            if rule.negotiable && situation.mode == Mode::Auto {
                allow("auto mode");
                continue;
            }
            let answer = if rule.negotiable {
                overseer.ask(&call, rule)?
            } else {
                Some(false)
            };
            match answer {
                Some(true) => allow(rule.message),
                Some(false) => {
                    return refuse(rule.name, rule.message.to_owned(), rule.message.to_owned());
                }
                None => {
                    let answer = format!("{} (approval required)", rule.message);
                    return refuse(rule.name, rule.message.to_owned(), answer);
                }
            }
        }
        Ok(Verdict::Admitted(Admitted(call)))
    }
}

/// Whether a shell command deletes, resets or overwrites something in a common way. A
/// reason to ask, not a boundary: there are countless ways to write the same thing.
fn is_destructive(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    let mut may_begin = true;
    for (at, character) in command.char_indices() {
        let rest = &command[at..];
        if may_begin && begins_destructively(rest) {
            return true;
        }
        if character == '>' && rest[1..].trim_start_matches(is_space).starts_with("/etc/") {
            return true;
        }
        may_begin = matches!(character, ';' | '&' | '|' | '\n') || may_begin && is_space(character);
    }
    false
}

fn begins_destructively(text: &str) -> bool {
    /// What follows `word` and the space after it.
    fn after<'a>(text: &'a str, word: &str) -> Option<&'a str> {
        let rest = text.strip_prefix(word)?;
        let trimmed = rest.trim_start_matches(is_space);
        (trimmed.len() < rest.len()).then_some(trimmed)
    }
    let git = |rest: &str| {
        after(rest, "reset").is_some_and(|rest| rest.starts_with("--hard"))
            || after(rest, "clean").is_some_and(|rest| rest.starts_with('-'))
    };
    after(text, "rm").is_some()
        || after(text, "git").is_some_and(git)
        || after(text, "chmod")
            .is_some_and(|rest| after(rest, "-r").or(after(rest, "777")).is_some())
        || after(text, "chown").is_some_and(|rest| rest.starts_with("-r"))
}

/// Whether a shell command contains one of [`DENIED_COMMANDS`], however it is spaced.
///
/// The gate compares the text as it is. What runs a command checks this as well, because a
/// doubled space is a typing mistake, and mistakes are what the list is for.
pub fn is_denied(command: &str) -> bool {
    let command = words(command).collect::<Vec<_>>().join(" ");
    DENIED_COMMANDS
        .iter()
        .any(|pattern| command.contains(pattern))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_protocol::{Object, object};
    use std::cell::RefCell;

    /// Gives a fixed answer and remembers what happened.
    struct Human(Option<bool>, RefCell<Vec<String>>);

    impl Overseer for Human {
        fn ask(&self, _: &ToolCall, rule: &Rule) -> Result<Option<bool>, Cancelled> {
            self.1.borrow_mut().push(format!("ask {}", rule.name));
            Ok(self.0)
        }
        fn record(&self, ruling: Ruling<'_>) {
            let word = if ruling.allowed { "allow" } else { "deny" };
            self.1
                .borrow_mut()
                .push(format!("{word} {}: {}", ruling.rule, ruling.reason));
        }
    }

    fn call(name: &str, input: Object) -> ToolCall {
        ToolCall {
            id: "t".into(),
            name: name.into(),
            input,
        }
    }

    fn spec(name: &str, risk: Option<Risk>) -> ToolSpec {
        ToolSpec {
            risk,
            ..ToolSpec::new(name, "", Object::new())
        }
    }

    /// The answer to the model, empty if the call may run, and the record.
    fn judge(
        answer: Option<bool>,
        mode: Mode,
        risk: Option<Risk>,
        call: ToolCall,
    ) -> (String, Vec<String>) {
        let human = Human(answer, RefCell::default());
        let tool = spec(&call.name, risk);
        let inside = |path: &str| !path.starts_with("..");
        let situation = Situation {
            mode,
            tool: Some(&tool),
            inside_workspace: &inside,
        };
        let verdict = Gate::default().admit(call, &situation, &human).unwrap();
        let text = match verdict {
            Verdict::Admitted(_) => String::new(),
            Verdict::Refused(text) => text,
        };
        (text, human.1.into_inner())
    }

    #[test]
    fn nothing_lifts_the_deny_list() {
        for mode in [Mode::ReadOnly, Mode::Interactive, Mode::Auto] {
            let (text, record) = judge(
                Some(true),
                mode,
                Some(Risk::Read),
                call("bash", object! {"command" => "sudo ls"}),
            );
            assert_eq!(text, "Permission denied: 'sudo' is blocked");
            assert_eq!(record, ["deny immutable-deny-list: sudo"]);
        }
    }

    #[test]
    fn a_read_only_session_does_not_even_ask() {
        for (risk, word, reason) in [
            (Some(Risk::Write), "write", "write"),
            (Some(Risk::External), "external", "external"),
            (None, "unclassified", "None"),
        ] {
            let (text, record) = judge(Some(true), Mode::ReadOnly, risk, call("x", Object::new()));
            assert_eq!(
                text,
                format!("Permission denied: this session is read-only (tool risk: {word})")
            );
            assert_eq!(record, [format!("deny readonly-mode: risk={reason}")]);
        }
        assert_eq!(
            judge(
                None,
                Mode::ReadOnly,
                Some(Risk::Read),
                call("x", Object::new())
            ),
            (String::new(), vec![])
        );
    }

    #[test]
    fn a_human_decides_and_silence_is_no() {
        let ask = |answer, mode| {
            judge(
                answer,
                mode,
                Some(Risk::Exec),
                call("bash", object! {"command" => "rm x"}),
            )
        };
        let message = "Potentially destructive shell command";
        assert_eq!(ask(Some(true), Mode::Interactive).0, "");
        assert_eq!(
            ask(Some(false), Mode::Interactive).0,
            format!("Permission denied: {message}")
        );
        assert_eq!(
            ask(None, Mode::Interactive).0,
            format!("Permission denied: {message} (approval required)")
        );
        assert_eq!(
            ask(None, Mode::Auto),
            (
                String::new(),
                vec!["allow destructive-shell: auto mode".to_owned()]
            )
        );
    }

    #[test]
    fn automatic_mode_does_not_open_the_workspace() {
        let write = call("write_file", object! {"path" => "../x"});
        let (text, record) = judge(Some(true), Mode::Auto, Some(Risk::Write), write);
        assert_eq!(text, "Permission denied: Path escapes the workspace");
        assert_eq!(
            record,
            ["deny workspace-boundary: Path escapes the workspace"]
        );
    }

    #[test]
    fn a_missing_tool_is_not_a_question() {
        let human = Human(Some(false), RefCell::default());
        let situation = Situation {
            mode: Mode::ReadOnly,
            tool: None,
            inside_workspace: &|_| true,
        };
        let verdict = Gate::default()
            .admit(call("nope", Object::new()), &situation, &human)
            .unwrap();
        assert!(matches!(verdict, Verdict::Admitted(_)) && human.1.into_inner().is_empty());
    }

    #[test]
    fn destructive_commands_are_noticed_where_a_command_begins() {
        for command in [
            "rm x",
            "RM\tx",
            "ls;rm x",
            "ls && rm x",
            "a |  rm x",
            "a\nrm x",
            "git  reset --hard",
            "git clean -fd",
            "chmod -R 700 .",
            "chmod 777 x",
            "chown -R me .",
            "echo x > /etc/hosts",
            "echo x >/etc/hosts",
            "  rm x",
        ] {
            assert!(is_destructive(command), "{command}");
        }
        for command in [
            "",
            "rm",
            "rmdir x",
            "echo rm x",
            "git reset --soft",
            "git clean",
            "git resets --hard",
            "chmod 7777 x",
            "chmod 700 x",
            "chown me x",
            "cat /etc/hosts",
            "echo '; ls'",
            "farm x",
            "echo > /tmp/etc/",
        ] {
            assert!(!is_destructive(command), "{command}");
        }
    }

    #[test]
    fn the_second_look_at_the_deny_list_ignores_spacing() {
        assert!(is_denied("rm  -rf   /") && is_denied("x >  /dev/sda") && !is_denied("rm -rf x"));
    }

    #[test]
    fn modes_have_names() {
        assert_eq!(Mode::from_name("auto"), Some(Mode::Auto));
        assert_eq!(Mode::from_name("Auto"), None);
    }
}
