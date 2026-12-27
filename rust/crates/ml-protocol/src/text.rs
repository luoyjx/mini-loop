//! The few string operations whose Python meaning the contracts depend on.
//!
//! Python counts code points where Rust counts bytes, and calls four control
//! characters whitespace that Rust does not.

use std::fmt::Write as _;

/// Whether `str.isspace()` is true for this character.
pub fn is_space(character: char) -> bool {
    character.is_whitespace() || matches!(character, '\u{1c}'..='\u{1f}')
}

/// `text.strip()`
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `text.split()`
pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(is_space).filter(|word| !word.is_empty())
}

/// `len(text)`
pub fn len(text: &str) -> usize {
    text.chars().count()
}

/// `text[:count]`
pub fn head(text: &str, count: usize) -> &str {
    text.char_indices()
        .nth(count)
        .map_or(text, |(at, _)| &text[..at])
}

/// `text[-count:]`, and nothing for zero, where Python would return everything.
pub fn tail(text: &str, count: usize) -> &str {
    if count == 0 {
        return "";
    }
    text.char_indices()
        .rev()
        .nth(count - 1)
        .map_or(text, |(at, _)| &text[at..])
}

/// `text.splitlines()`
pub fn lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((at, character)) = characters.next() {
        let mut end = at + character.len_utf8();
        match character {
            '\r' => {
                if let Some((next, _)) = characters.next_if(|(_, next)| *next == '\n') {
                    end = next + 1;
                }
            }
            '\n' | '\u{b}' | '\u{c}' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}' => {
            }
            _ => continue,
        }
        lines.push(&text[start..at]);
        start = end;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// `f"{number:,}"`
pub fn commas(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// `repr(text)`
pub fn quoted(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for character in text.chars() {
        let code = character as u32;
        // Writing to a string cannot fail.
        let _ = match character {
            '\n' => out.write_str("\\n"),
            '\r' => out.write_str("\\r"),
            '\t' => out.write_str("\\t"),
            '\\' => out.write_str("\\\\"),
            _ if character == quote => write!(out, "\\{quote}"),
            _ if is_printable(character) => out.write_char(character),
            ..='\u{ff}' => write!(out, "\\x{code:02x}"),
            ..='\u{ffff}' => write!(out, "\\u{code:04x}"),
            _ => write!(out, "\\U{code:08x}"),
        };
    }
    out.push(quote);
    out
}

/// Whether `character` can be shown. The standard library tells only through what it
/// escapes; the letter before it is there because a combining character is escaped when it
/// has nothing to combine with.
fn is_printable(character: char) -> bool {
    matches!(character, '\'' | '"')
        || format!("a{character}").escape_debug().nth(1) == Some(character)
}

/// `round(value, 3)`, for durations in events.
pub fn round3(value: f64) -> f64 {
    // Both round the exact binary value to the nearest decimal, ties to even.
    format!("{value:.3}").parse().unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_is_pythons() {
        assert_eq!(strip("\u{1c}\u{a0}\u{3000} a b\t\u{1f}\u{85}"), "a b");
        assert_eq!(
            strip("\u{200b}a"),
            "\u{200b}a",
            "a zero-width space is not whitespace"
        );
        assert_eq!(
            words(" a\u{1d}b \n c ").collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(words(" \n").count(), 0);
    }

    #[test]
    fn lengths_and_slices_count_code_points() {
        assert_eq!(len("aé😀"), 3);
        assert_eq!(
            (head("aé😀b", 3), head("ab", 5), head("ab", 0)),
            ("aé😀", "ab", "")
        );
        assert_eq!(
            (
                tail("aé😀b", 2),
                tail("ab", 5),
                tail("ab", 0),
                tail("ab", 2)
            ),
            ("😀b", "ab", "", "ab")
        );
    }

    #[test]
    fn lines_split_where_python_splits() {
        assert_eq!(
            lines("a\nb\r\nc\rd\u{b}e\u{2028}f\n"),
            ["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(lines("\n\n"), ["", ""]);
        assert_eq!(lines("\r\r\n"), ["", ""]);
        assert!(lines("").is_empty());
        assert_eq!(lines("a\u{1f}b"), ["a\u{1f}b"]);
    }

    #[test]
    fn numbers_are_grouped_and_rounded() {
        assert_eq!(
            [0, 999, 1_000, 1_234_567].map(commas),
            ["0", "999", "1,000", "1,234,567"]
        );
        // CPython gives the same: 1.0005 is a little less than it looks, 2.0005 a little more.
        assert_eq!(
            [round3(1.0005), round3(2.0005), round3(12.34567)],
            [1.0, 2.001, 12.346]
        );
    }
}
