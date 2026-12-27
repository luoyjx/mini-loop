//! The arguments of a tool call, checked before anything happens.

use ml_protocol::{Json, ToolCall};

use ml_protocol::text::quoted;

/// The texts that a call of `tool` has to give, in the order of `needed`.
///
/// An argument that the tool does not know is refused, not ignored: the model meant
/// something by it, and would take the answer for one that does what it asked.
pub(crate) fn texts<'a, const N: usize>(
    call: &'a ToolCall,
    tool: &str,
    needed: [&str; N],
    optional: &[&str],
) -> Result<[&'a str; N], String> {
    if call.name != tool {
        return Err(format!("{} was admitted, not {tool}", call.name));
    }
    let is_known = |name: &str| needed.contains(&name) || optional.contains(&name);
    if let Some((unknown, _)) = call.input.iter().find(|(name, _)| !is_known(name)) {
        return Err(format!(
            "_{tool}() got an unexpected keyword argument '{unknown}'"
        ));
    }
    let missing = needed
        .iter()
        .filter(|name| !call.input.contains_key(name))
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>();
    let listed = match missing.as_slice() {
        [] => String::new(),
        [one] => format!(": {one}"),
        [one, other] => format!("s: {one} and {other}"),
        [first @ .., last] => format!("s: {}, and {last}", first.join(", ")),
    };
    if !missing.is_empty() {
        return Err(format!(
            "_{tool}() missing {} required positional argument{listed}",
            missing.len()
        ));
    }
    let mut texts = [""; N];
    for (text, name) in texts.iter_mut().zip(needed) {
        *text = match call.input.get(name) {
            Some(Json::Str(text)) => text,
            // The recorded contracts have this wording for a command.
            other if name == "command" => {
                return Err(format!("'{}' object has no attribute 'split'", kind(other)));
            }
            other => return Err(format!("{name} must be str, not {}", kind(other))),
        };
    }
    Ok(texts)
}

/// An optional number of lines. A negative one counts as zero. Models also write a number
/// as text or with a fraction, which is cut off.
pub(crate) fn count(call: &ToolCall, name: &str) -> Result<Option<u64>, String> {
    let value = call.input.get(name);
    Ok(Some(match value {
        None | Some(Json::Null) => return Ok(None),
        Some(Json::Bool(yes)) => u64::from(*yes),
        Some(Json::Int(number)) => match number.as_u64() {
            Some(number) => number,
            None if number.as_f64() < 0.0 => 0,
            None => u64::MAX,
        },
        Some(Json::Float(number)) => *number as u64,
        Some(Json::Str(text)) => match text.parse::<i64>() {
            Ok(number) => u64::try_from(number).unwrap_or(0),
            Err(_) => {
                return Err(format!(
                    "invalid literal for int() with base 10: {}",
                    quoted(text)
                ));
            }
        },
        Some(Json::Array(_) | Json::Object(_)) => {
            return Err(format!("{name} must be int, not {}", kind(value)));
        }
    }))
}

/// The type of a value, by the name that the other runtimes tell the model.
fn kind(value: Option<&Json>) -> &'static str {
    match value {
        None | Some(Json::Null) => "NoneType",
        Some(Json::Bool(_)) => "bool",
        Some(Json::Int(_)) => "int",
        Some(Json::Float(_)) => "float",
        Some(Json::Str(_)) => "str",
        Some(Json::Array(_)) => "list",
        Some(Json::Object(_)) => "dict",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(input: &str) -> ToolCall {
        let Json::Object(input) = Json::parse(input).unwrap() else {
            panic!("{input} is not an object")
        };
        ToolCall {
            id: "t".into(),
            name: "edit_file".into(),
            input,
        }
    }

    fn refusal(input: &str) -> String {
        let needed = ["path", "old_text", "new_text"];
        texts(&call(input), "edit_file", needed, &["limit"]).unwrap_err()
    }

    #[test]
    fn what_a_tool_does_not_know_or_lacks_is_named() {
        let good = call(r#"{"new_text": "c", "path": "a", "old_text": "b", "limit": 1}"#);
        let texts = texts(
            &good,
            "edit_file",
            ["path", "old_text", "new_text"],
            &["limit"],
        );
        assert_eq!(texts, Ok(["a", "b", "c"]));
        assert_eq!(
            refusal(r#"{"file": "a", "text": "b"}"#),
            "_edit_file() got an unexpected keyword argument 'file'"
        );
        assert_eq!(
            refusal("{}"),
            "_edit_file() missing 3 required positional arguments: 'path', 'old_text', and \
             'new_text'"
        );
        assert_eq!(
            refusal(r#"{"path": "a"}"#),
            "_edit_file() missing 2 required positional arguments: 'old_text' and 'new_text'"
        );
        assert_eq!(
            refusal(r#"{"path": "a", "old_text": "b"}"#),
            "_edit_file() missing 1 required positional argument: 'new_text'"
        );
        assert_eq!(
            refusal(r#"{"path": "a", "old_text": null, "new_text": 1}"#),
            "old_text must be str, not NoneType"
        );
    }

    #[test]
    fn a_call_is_good_only_for_the_tool_it_was_admitted_for() {
        let call = call(r#"{"command": "x"}"#);
        let refusal = texts(&call, "bash", ["command"], &[]);
        assert_eq!(refusal, Err("edit_file was admitted, not bash".into()));
    }

    #[test]
    fn numbers_are_read_as_models_write_them() {
        let count = |value: &str| count(&call(&format!(r#"{{"limit": {value}}}"#)), "limit");
        for (value, expected) in [
            ("null", None),
            ("0", Some(0)),
            ("7", Some(7)),
            ("-7", Some(0)),
            ("true", Some(1)),
            ("2.9", Some(2)),
            ("-2.9", Some(0)),
            ("1e300", Some(u64::MAX)),
            ("99999999999999999999999", Some(u64::MAX)),
            ("-99999999999999999999999", Some(0)),
            (r#""12""#, Some(12)),
            (r#""+3""#, Some(3)),
            (r#""-3""#, Some(0)),
        ] {
            assert_eq!(count(value), Ok(expected), "{value}");
        }
        assert_eq!(super::count(&call("{}"), "limit"), Ok(None));
        assert_eq!(count("[1]"), Err("limit must be int, not list".into()));
        assert_eq!(
            count(r#""it's""#),
            Err(r#"invalid literal for int() with base 10: "it's""#.into())
        );
    }
}
