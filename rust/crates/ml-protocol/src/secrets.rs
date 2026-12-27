//! Keeping credentials out of everything that is recorded or shown.
//!
//! Injection is narrow and masking is wide. A command receives only the secrets whose
//! names it mentions, so an unrelated `printenv` finds nothing. But whatever is written
//! down is searched for the values of all of them, because a value can turn up without
//! its name, for example as a token inside a git remote.
//!
//! What runs keeps the real value; the command would not work otherwise. So does the
//! transcript in memory, which goes back to the provider that already has it.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use crate::json::{Json, Object};
use crate::text;

/// Written in place of a secret.
pub const MASK: &str = "<secret-hidden>";
/// A shorter value is more likely to be a common word than a credential, and hiding it
/// would garble unrelated text.
pub const MIN_LENGTH: usize = 8;

const NAME_ENDINGS: [&str; 9] = [
    "_API_KEY",
    "_APIKEY",
    "_TOKEN",
    "_SECRET",
    "_SECRET_KEY",
    "_PASSWORD",
    "_PASSWD",
    "_CREDENTIALS",
    "_PRIVATE_KEY",
];
const NAMES: [&str; 3] = [
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    "MINILOOP_API_TOKENS",
];

fn server_auth(name: &str) -> bool {
    name.eq_ignore_ascii_case("MINILOOP_API_TOKEN")
        || name.eq_ignore_ascii_case("MINILOOP_API_TOKENS")
}

fn tokens(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(',')
        .filter_map(|entry| text::strip(entry).split_once(':').map(|(_, token)| token))
}

/// A value from which every registered secret has been removed.
///
/// Only [`Secrets`] makes one out of data, so a function that takes `Masked<T>` cannot
/// be handed text that nobody searched:
///
/// ```compile_fail,E0423
/// use ml_protocol::secrets::Masked;
/// let unchecked = Masked("text from a tool".to_owned());
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Masked<T>(T);

impl<T> Masked<T> {
    /// The value, no longer known to be masked.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> Deref for Masked<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl Masked<String> {
    /// Text that is part of this program and therefore holds no secret.
    pub fn literal(text: &'static str) -> Masked<String> {
        Masked(text.to_owned())
    }

    /// The first `count` characters. Cutting comes after masking: the other way round
    /// leaves a piece of the secret that no longer looks like it.
    pub fn head(&self, count: usize) -> Masked<String> {
        Masked(text::head(&self.0, count).to_owned())
    }
}

impl Masked<Object> {
    /// The fields of both. Where both have one, that of `other` counts.
    pub fn with(mut self, other: Masked<Object>) -> Masked<Object> {
        for (key, value) in other.0.iter() {
            self.0.insert(key, value.clone());
        }
        self
    }
}

/// The secrets of this process. Clones share them.
#[derive(Clone, Default)]
pub struct Secrets(Arc<Known>);

#[derive(Default)]
struct Known {
    /// By name.
    named: Vec<(String, String)>,
    /// The values to hide, longest first: one may contain another.
    hidden: Vec<String>,
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Secrets")
            .field(&self.names().collect::<Vec<_>>())
            .finish()
    }
}

impl Secrets {
    /// The given names and values. Empty values are left out; a repeated name takes the
    /// last value.
    pub fn new(named: impl IntoIterator<Item = (String, String)>) -> Secrets {
        let mut known: Vec<(String, String)> = Vec::new();
        for (name, value) in named {
            known.retain(|(earlier, _)| *earlier != name);
            if !value.is_empty() {
                known.push((name, value));
            }
        }
        known.sort();
        let mut hidden: Vec<String> = known.iter().map(|(_, value)| value.clone()).collect();
        // Auth strips whitespace from a single setting or each owner:token entry.
        // Protect a token even if the rest of its setting is absent from the output.
        for (name, value) in &known {
            if name.eq_ignore_ascii_case("MINILOOP_API_TOKENS") {
                hidden.extend(tokens(value).map(str::to_owned));
            } else if name.eq_ignore_ascii_case("MINILOOP_API_TOKEN") {
                hidden.push(text::strip(value).to_owned());
            }
        }
        hidden.retain(|value| text::len(value) >= MIN_LENGTH);
        hidden.sort_by_key(|value| std::cmp::Reverse(text::len(value)));
        hidden.dedup();
        Secrets(Arc::new(Known {
            named: known,
            hidden,
        }))
    }

    /// The variables whose names look like those of credentials.
    pub fn from_environment(variables: impl IntoIterator<Item = (String, String)>) -> Secrets {
        Secrets::new(variables.into_iter().filter(|(name, _)| looks_secret(name)))
    }

    /// The registered names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.named.iter().map(|(name, _)| name.as_str())
    }

    /// Names whose value is too short to be hidden. To be reported, not kept quiet.
    pub fn too_short(&self) -> impl Iterator<Item = &str> {
        let short = |(name, value): &&(String, String)| {
            if name.eq_ignore_ascii_case("MINILOOP_API_TOKENS") {
                tokens(value).any(|token| text::len(token) < MIN_LENGTH)
            } else if name.eq_ignore_ascii_case("MINILOOP_API_TOKEN") {
                text::len(text::strip(value)) < MIN_LENGTH
            } else {
                text::len(value) < MIN_LENGTH
            }
        };
        self.0
            .named
            .iter()
            .filter(short)
            .map(|(name, _)| name.as_str())
    }

    /// The credentials that `command` requests by name, excluding server authentication.
    pub fn for_command(&self, command: &str) -> Vec<(String, String)> {
        let command = command.to_lowercase();
        let mentioned = |(name, _): &&(String, String)| {
            !server_auth(name) && command.contains(&name.to_lowercase())
        };
        self.0.named.iter().filter(mentioned).cloned().collect()
    }

    /// Sensitive values used to hold back incomplete secrets in streamed output.
    pub fn redaction_values(&self) -> &[String] {
        &self.0.hidden
    }

    /// Whether `name` is registered, so that a child process must not inherit it.
    pub fn is_registered(&self, name: &str) -> bool {
        self.names().any(|known| known == name)
    }

    /// `text` with every secret replaced, also one that has terminal control sequences
    /// between its characters: a later step may strip those and bring it back.
    pub fn mask(&self, text: &str) -> Masked<String> {
        let mut text = Cow::Borrowed(text);
        for value in &self.0.hidden {
            if let Some(masked) = replace(&text, value) {
                text = Cow::Owned(masked);
            }
        }
        Masked(text.into_owned())
    }

    /// `value` with every string masked, keys included.
    pub fn mask_json(&self, value: &Json) -> Masked<Json> {
        Masked(self.masked(value))
    }

    /// `object` with every string masked, keys included.
    pub fn mask_object(&self, object: &Object) -> Masked<Object> {
        Masked(self.masked_object(object))
    }

    fn masked(&self, value: &Json) -> Json {
        match value {
            _ if self.0.hidden.is_empty() => value.clone(),
            Json::Str(text) => Json::Str(self.mask(text).0),
            Json::Array(items) => items.iter().map(|item| self.masked(item)).collect(),
            Json::Object(object) => Json::Object(self.masked_object(object)),
            Json::Null | Json::Bool(_) | Json::Int(_) | Json::Float(_) => value.clone(),
        }
    }

    fn masked_object(&self, object: &Object) -> Object {
        // Two keys that become the same lose a recorded value, but never leak one.
        object
            .iter()
            .map(|(key, value)| (self.mask(key).0, self.masked(value)))
            .collect()
    }
}

fn looks_secret(name: &str) -> bool {
    let name = name.to_uppercase();
    NAMES.contains(&name.as_str()) || NAME_ENDINGS.iter().any(|ending| name.ends_with(ending))
}

/// `text` with each occurrence of `value` replaced, or `None` if there is none.
fn replace(text: &str, value: &str) -> Option<String> {
    if !text.contains('\u{1b}') {
        return text.contains(value).then(|| text.replace(value, MASK));
    }
    let mut out = String::new();
    let mut copied = 0;
    let mut from = 0;
    let first = value.chars().next()?;
    while let Some(found) = text[from..].find(first) {
        let start = from + found;
        match interleaved(&text.as_bytes()[start..], value.as_bytes()) {
            Some(length) => {
                out.push_str(&text[copied..start]);
                out.push_str(MASK);
                copied = start + length;
                from = copied;
            }
            None => from = start + first.len_utf8(),
        }
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&text[copied..]);
    Some(out)
}

/// How much of the start of `text` spells `value`, control sequences in between included.
///
/// `ESC [` can open a longer sequence or be one by itself, so both readings are tried,
/// the longer one first. A state that failed once is not tried again, which keeps the
/// search linear whatever the text holds.
fn interleaved(text: &[u8], value: &[u8]) -> Option<usize> {
    let mut failed = HashSet::new();
    let mut open = vec![(0, 0)];
    while let Some((mut matched, mut at)) = open.pop() {
        loop {
            if matched == value.len() {
                return Some(at);
            }
            // Nothing is skipped before the first byte or inside a character.
            let between = matched > 0 && value[matched] & 0xc0 != 0x80;
            if between && text.get(at) == Some(&0x1b) {
                if !failed.insert((matched, at)) {
                    break;
                }
                if value[matched] == 0x1b {
                    open.push((matched + 1, at + 1));
                }
                let [long, short] = sequences(&text[at..]);
                open.extend(short.map(|length| (matched, at + length)));
                open.extend(long.map(|length| (matched, at + length)));
                break;
            }
            if text.get(at) != Some(&value[matched]) {
                break;
            }
            matched += 1;
            at += 1;
        }
    }
    None
}

/// The lengths of the control sequences that `text`, which starts with `ESC`, can open with.
fn sequences(text: &[u8]) -> [Option<usize>; 2] {
    let count = |from: usize, class: fn(&u8) -> bool| {
        text[from..].iter().take_while(|byte| class(byte)).count()
    };
    let long = match text.get(1) {
        // Colours and cursor movement.
        Some(b'[') => {
            let end = 2 + count(2, |byte| (0x30..=0x3f).contains(byte));
            let end = end + count(end, |byte| (0x20..=0x2f).contains(byte));
            text.get(end)
                .is_some_and(|byte| (0x40..=0x7e).contains(byte))
                .then_some(end + 1)
        }
        // Titles and links, up to BEL or ESC backslash.
        Some(b']') => {
            let end = 2 + count(2, |byte| !matches!(byte, 0x07 | 0x1b));
            match (text.get(end), text.get(end + 1)) {
                (Some(0x07), _) => Some(end + 1),
                (Some(0x1b), Some(b'\\')) => Some(end + 2),
                _ => None,
            }
        }
        _ => None,
    };
    let short = text
        .get(1)
        .is_some_and(|byte| (0x40..=0x5f).contains(byte))
        .then_some(2);
    [long, short]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Style;
    use crate::object;

    fn secrets(values: &[&str]) -> Secrets {
        Secrets::new(
            values
                .iter()
                .enumerate()
                .map(|(n, value)| (format!("S{n}_TOKEN"), (*value).to_owned())),
        )
    }

    fn mask(values: &[&str], text: &str) -> String {
        secrets(values).mask(text).into_inner()
    }

    #[test]
    fn values_disappear_wherever_they_are() {
        assert_eq!(
            mask(&["topsecret"], "a topsecret, topsecret"),
            "a <secret-hidden>, <secret-hidden>"
        );
        assert_eq!(
            mask(&["topsecret", "topsecret-longer"], "topsecret-longer"),
            MASK
        );
        assert_eq!(mask(&["short"], "short"), "short");
        assert_eq!(
            secrets(&["short"]).too_short().collect::<Vec<_>>(),
            ["S0_TOKEN"]
        );
        assert_eq!(mask(&["sécrét-é"], "xsécrét-éx"), "x<secret-hidden>x");
    }

    #[test]
    fn control_sequences_do_not_hide_a_value() {
        for text in [
            "TOP\u{1b}[31mSECRET",
            "T\u{1b}[0;1mO\u{1b}]8;;http://x\u{7}PSECRET",
            "TOPSEC\u{1b}]0;t\u{1b}\\RET",
            "TOP\u{1b}M\u{1b}[KSECRET",
            // The shorter reading is the only one that spells the value.
            "TOP\u{1b}[SECRET",
        ] {
            assert_eq!(
                mask(&["TOPSECRET"], &format!("<{text}>")),
                "<<secret-hidden>>",
                "{text:?}"
            );
        }
        assert_eq!(
            mask(&["TOPSECRET"], "TOP\u{1b}[31mSECRE"),
            "TOP\u{1b}[31mSECRE"
        );
        assert_eq!(
            mask(&["TOPSECRET"], "\u{1b}[1mTTOPSECRET"),
            "\u{1b}[1mT<secret-hidden>"
        );
        assert_eq!(
            mask(&["TOP\u{1b}SECRET"], "TOP\u{1b}SECRET\u{1b}"),
            "<secret-hidden>\u{1b}"
        );
    }

    #[test]
    fn hostile_text_costs_linear_time() {
        let text = format!("TOP{}SECRE", "\u{1b}[".repeat(200_000));
        assert_eq!(mask(&["TOPSECRET"], &text), text);
    }

    #[test]
    fn keys_are_masked_and_numbers_are_not_touched() {
        let value = Json::from(
            object! {"topsecret" => object! {"n" => 1.5}, "list" => vec![Json::from("x topsecret")]},
        );
        let masked = secrets(&["topsecret"]).mask_json(&value);
        assert_eq!(
            masked.write(Style::COMPACT),
            r#"{"<secret-hidden>":{"n":1.5},"list":["x <secret-hidden>"]}"#
        );
    }

    #[test]
    fn credentials_are_recognised_by_name() {
        let environment = [
            "OPENAI_API_KEY",
            "github_token",
            "AWS_SECRET_ACCESS_KEY",
            "PATH",
            "TOKEN",
            "MY_TOKENS",
        ];
        let found = Secrets::from_environment(
            environment.map(|name| (name.to_owned(), "value-of-it".to_owned())),
        );
        assert_eq!(
            found.names().collect::<Vec<_>>(),
            ["AWS_SECRET_ACCESS_KEY", "OPENAI_API_KEY", "github_token"]
        );
        assert!(found.is_registered("github_token") && !found.is_registered("PATH"));
        assert!(!format!("{found:?}").contains("value-of-it"));
    }

    #[test]
    fn server_credentials_are_masked_but_never_granted_to_commands() {
        let secrets = Secrets::from_environment([
            ("MINILOOP_API_TOKEN".into(), "  local-single  ".into()),
            (
                "MINILOOP_API_TOKENS".into(),
                "a:local-first, b:local:second ".into(),
            ),
        ]);
        for name in ["MINILOOP_API_TOKEN", "MINILOOP_API_TOKENS"] {
            assert!(secrets.is_registered(name));
            assert!(secrets.for_command(&format!("printenv {name}")).is_empty());
        }
        for value in ["local-single", "local-first", "local:second"] {
            assert_eq!(&*secrets.mask(value), MASK);
            assert!(secrets.redaction_values().iter().any(|v| v == value));
        }
        let short = Secrets::from_environment([(
            "MINILOOP_API_TOKENS".into(),
            "a:local-first,b:tiny".into(),
        )]);
        assert_eq!(
            short.too_short().collect::<Vec<_>>(),
            ["MINILOOP_API_TOKENS"]
        );
    }

    #[test]
    fn a_command_gets_only_what_it_names() {
        let secrets = Secrets::new(
            [("A_TOKEN", "aaaaaaaa"), ("B_TOKEN", "bbbbbbbb")].map(|(n, v)| (n.into(), v.into())),
        );
        assert_eq!(
            secrets.for_command("curl -H $a_token"),
            [("A_TOKEN".to_owned(), "aaaaaaaa".to_owned())]
        );
        assert!(secrets.for_command("printenv").is_empty());
    }

    #[test]
    fn masked_text_is_cut_after_masking() {
        let masked = secrets(&["topsecret"]).mask("0123 topsecret");
        assert_eq!(masked.head(8).as_str(), "0123 <se");
    }
}
