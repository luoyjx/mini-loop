//! Reading JSON that was cut off.

use ml_protocol::Json;
use ml_protocol::json::{JsonError, JsonErrorKind, MAX_DEPTH};

/// Reads the arguments of a tool call, which stop anywhere if the reply was cut off at its
/// limit. What is complete counts, and what was still being written is left out.
///
/// The provider's own SDK reads them like this, and its tolerance is copied as well: a
/// container ends where a value is followed by anything but a comma, and nobody looks at
/// what follows the outermost value.
pub(super) fn parse(text: &str) -> Result<Json, JsonError> {
    let mut reader = Reader { text, at: 0 };
    reader
        .value(0)?
        .ok_or(reader.error(JsonErrorKind::UnexpectedEnd))
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn error(&self, kind: JsonErrorKind) -> JsonError {
        JsonError {
            kind,
            offset: self.at,
        }
    }

    /// What is left, from the next character that is not white space.
    fn rest(&mut self) -> &'a str {
        let rest = self.text[self.at..].trim_start_matches([' ', '\t', '\n', '\r']);
        self.at = self.text.len() - rest.len();
        rest
    }

    /// Steps over `character` if it comes next.
    fn take(&mut self, character: char) -> bool {
        let found = self.rest().starts_with(character);
        if found {
            self.at += character.len_utf8();
        }
        found
    }

    /// The next value inside `depth` containers, or `None` if the text stops before it is
    /// complete. A container is complete enough as soon as it is open.
    fn value(&mut self, depth: usize) -> Result<Option<Json>, JsonError> {
        if self.rest().starts_with(['[', '{']) && depth == MAX_DEPTH {
            return Err(self.error(JsonErrorKind::TooDeep));
        }
        if self.take('[') {
            let mut items = Vec::new();
            if !self.take(']') {
                while let Some(item) = self.value(depth + 1)? {
                    items.push(item);
                    if !self.take(',') {
                        self.take(']');
                        break;
                    }
                }
            }
            Ok(Some(Json::Array(items)))
        } else if self.take('{') {
            let mut members = Vec::new();
            if !self.take('}') {
                while let Some(member) = self.member(depth)? {
                    members.push(member);
                    if !self.take(',') {
                        self.take('}');
                        break;
                    }
                }
            }
            Ok(Some(Json::Object(members.into_iter().collect())))
        } else {
            self.scalar()
        }
    }

    fn member(&mut self, depth: usize) -> Result<Option<(String, Json)>, JsonError> {
        let start = self.at;
        let key = match self.scalar()? {
            None => return Ok(None),
            Some(Json::Str(key)) => key,
            Some(_) => {
                self.at = start;
                return Err(self.error(JsonErrorKind::Syntax("expected a key")));
            }
        };
        if !self.take(':') {
            return if self.rest().is_empty() {
                Ok(None)
            } else {
                Err(self.error(JsonErrorKind::Syntax("expected ':'")))
            };
        }
        Ok(self.value(depth + 1)?.map(|value| (key, value)))
    }

    /// The next string, number or word, or `None` if the text stops before it is complete.
    fn scalar(&mut self) -> Result<Option<Json>, JsonError> {
        let rest = self.rest();
        let error = match Json::parse(rest) {
            Ok(value) => {
                self.at = self.text.len();
                return Ok(Some(value));
            }
            Err(error) => error,
        };
        // The usual error is that something follows the value.
        if let Some(Ok(value)) = rest.get(..error.offset).map(Json::parse) {
            self.at += error.offset;
            return Ok(Some(value));
        }
        if stops_early(rest, error) {
            self.at = self.text.len();
            return Ok(None);
        }
        self.at += error.offset;
        Err(self.error(error.kind))
    }
}

/// Whether `rest`, which is not a value because of `error`, could become one if it went on.
fn stops_early(rest: &str, error: JsonError) -> bool {
    let word = ["null", "true", "false", "NaN", "Infinity", "-Infinity"]
        .iter()
        .any(|word| word.len() > rest.len() && word.starts_with(rest));
    let within = match rest.bytes().next() {
        Some(b'"') => match error.kind {
            JsonErrorKind::UnexpectedEnd => true,
            // Between the two halves of a character that is escaped as a surrogate pair.
            JsonErrorKind::LoneSurrogate => {
                let half = "\\ud83d".len();
                matches!(rest.get(error.offset + half..), Some("" | "\\"))
            }
            _ => false,
        },
        Some(b'-' | b'0'..=b'9') => {
            error.offset == rest.len() && !rest.ends_with(|last: char| last.is_ascii_digit())
        }
        _ => false,
    };
    word || within
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};
    use ml_protocol::json::Style;

    #[test]
    fn arguments_are_read_as_the_sdk_reads_them() {
        let contract = fixture("provider-partial-json");
        let (mut read, mut refused, mut skipped) = (0, 0, Vec::new());
        for case in contract.list("cases") {
            let (name, raw) = (case.text("name"), case.text("raw"));
            let value = parse(raw);
            match case.get("expected_json").and_then(Json::as_str) {
                // Numbers that are not finite are refused by decision.
                Some(json) if json.contains("Infinity") => {
                    assert_eq!(value.unwrap_err().kind, JsonErrorKind::NonFinite, "{raw}");
                    skipped.push(name);
                }
                Some(json) => {
                    assert_eq!(value, Ok(Json::parse(json).unwrap()), "{raw}");
                    read += 1;
                }
                // The depth that is read is that of all JSON here, not that of the SDK.
                None if name == "depth-201-complete" => skipped.push(name),
                None => {
                    assert!(value.is_err(), "{raw} was read as {value:?}");
                    refused += 1;
                }
            }
        }
        assert_eq!(skipped, ["case-32", "case-33", "depth-201-complete"]);
        assert_eq!((read, refused), (24, 15));
    }

    /// Whether `part` is what a text for `whole` can say before it is complete: only the
    /// last value of each container may still change.
    fn begins(part: &Json, whole: &Json) -> bool {
        match (part, whole) {
            (Json::Array(part), Json::Array(whole)) => {
                let last = part.len().saturating_sub(1);
                part.len() <= whole.len()
                    && part[..last] == whole[..last]
                    && part.iter().zip(whole).skip(last).all(|(a, b)| begins(a, b))
            }
            (Json::Object(part), Json::Object(whole)) => {
                let last = part.len().saturating_sub(1);
                part.len() <= whole.len()
                    && part
                        .iter()
                        .zip(whole.iter())
                        .enumerate()
                        .all(|(at, (a, b))| {
                            a.0 == b.0
                                && if at < last {
                                    a.1 == b.1
                                } else {
                                    begins(a.1, b.1)
                                }
                        })
            }
            (Json::Int(_), Json::Float(_)) | (Json::Float(_), Json::Float(_)) => true,
            _ => part == whole,
        }
    }

    #[test]
    fn a_cut_at_any_place_keeps_what_is_complete_and_adds_nothing() {
        let text = r#"{"path":"a \"b\" \u00e9\ud83d\ude00 界", "n":[1,-2.5e+3,{"deep":[true,null]}], "last":false}"#;
        let whole = Json::parse(text).unwrap();
        for (end, _) in text.char_indices().skip(1) {
            let cut = parse(&text[..end]).unwrap_or_else(|error| panic!("{end}: {error}"));
            assert!(begins(&cut, &whole), "{} became {cut:?}", &text[..end]);
        }
        assert_eq!(parse(text), Ok(whole));
        let read = |end: &str| {
            let end = text.find(end).unwrap() + end.len();
            parse(&text[..end]).unwrap().write(Style::COMPACT)
        };
        assert_eq!(read("\"path\":"), "{}");
        assert_eq!(read("界\""), "{\"path\":\"a \\\"b\\\" é😀 界\"}");
        assert!(read("-2.5e+3").ends_with("\"n\":[1,-2500.0]}"));
        assert!(read("[true,").ends_with("\"n\":[1,-2500.0,{\"deep\":[true]}]}"));
        assert!(read("\"last\":fals").ends_with("{\"deep\":[true,null]}]}"));
    }

    #[test]
    fn a_number_at_the_end_counts_if_it_could_end_there() {
        let read = |text: &str| parse(text).map(|value| value.write(Style::COMPACT));
        assert_eq!(read("[1,-"), Ok("[1]".into()));
        assert_eq!(read("[1,-2"), Ok("[1,-2]".into()));
        assert_eq!(read("[1,2."), Ok("[1]".into()));
        assert_eq!(read("[1,2.5"), Ok("[1,2.5]".into()));
        assert_eq!(read("[1,2e"), Ok("[1]".into()));
        assert_eq!(read("[1,2e-"), Ok("[1]".into()));
        assert!(read("[1,2.]").is_err());
        assert!(read("[1,01").is_err());
        assert!(read("[1,-01").is_err());
    }

    #[test]
    fn a_word_at_the_end_counts_only_as_a_whole() {
        let read = |text: &str| parse(text).map(|value| value.write(Style::COMPACT));
        assert_eq!(read("[1,nul"), Ok("[1]".into()));
        assert_eq!(read("[1,null"), Ok("[1,null]".into()));
        assert_eq!(read("[1,Na"), Ok("[1]".into()));
        assert_eq!(parse("[1,NaN").unwrap_err().kind, JsonErrorKind::NonFinite);
        assert_eq!(
            parse("[1,-Infinity").unwrap_err().kind,
            JsonErrorKind::NonFinite
        );
    }

    #[test]
    fn half_a_surrogate_pair_is_only_the_end_of_the_text() {
        assert_eq!(parse(r#"["a","\ud83d"#), parse(r#"["a"]"#));
        assert_eq!(parse(r#"["a","\ud83d\"#), parse(r#"["a"]"#));
        assert_eq!(parse(r#"["a","\ud83d\u"#), parse(r#"["a"]"#));
        for text in [r#"["\ud83d""#, r#"["\ud83dx"#, r#"["\ud83d\n"#] {
            let kind = parse(text).unwrap_err().kind;
            assert_eq!(kind, JsonErrorKind::LoneSurrogate, "{text}");
        }
    }

    #[test]
    fn the_last_of_two_equal_keys_counts_and_many_keys_are_no_trouble() {
        assert_eq!(parse(r#"{"a":1,"a":2"#), parse(r#"{"a":2}"#));
        let mut text = String::from("{");
        for key in 0..40_000 {
            text.push_str(&format!("\"key {key}\":{key},"));
        }
        let read = parse(&text).unwrap();
        assert_eq!(read.as_object().unwrap().len(), 40_000);
    }

    #[test]
    fn nesting_has_a_limit() {
        let depth = |depth: usize| parse(&"[".repeat(depth)).map(|_| ());
        assert_eq!(depth(MAX_DEPTH), Ok(()));
        assert_eq!(
            depth(MAX_DEPTH + 1).unwrap_err().kind,
            JsonErrorKind::TooDeep
        );
        assert!(depth(200_000).is_err());
    }
}
