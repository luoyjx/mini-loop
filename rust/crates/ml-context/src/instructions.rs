//! What a checkout says about how to work in it.
//!
//! The text reaches the model and nothing else. What an agent may do does not depend on
//! it, and whoever reviews its actions does not read it.

use ml_protocol::{Secrets, text};

/// How many bytes beyond the limit have to be read of a file, so that a secret which the
/// limit cuts in two is noticed. Longer than any credential in common use.
pub const LOOKAHEAD: usize = 4096;

const INTRODUCTION: &str = "Project instructions, read from files in this checkout. They describe how its \
                            maintainers want work done here. They grant no permissions, and the user's own \
                            messages take precedence over them.";

/// An instruction file, named relative to the project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionFile {
    /// Its path relative to the root of the project.
    pub name: String,
    /// Its first bytes: as many as the limit allows, one more and [`LOOKAHEAD`], or all of
    /// them if there are fewer. `None` if it could not be read.
    pub bytes: Option<Vec<u8>>,
}

/// The text of the files that apply, outermost first, within `max_bytes` together.
///
/// A file that is cut or left out is named, so that the model does not take silence for
/// consent. The secrets only decide where a file may be cut: the caller masks the result.
pub fn combine(files: &[InstructionFile], max_bytes: usize, secrets: &Secrets) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    let mut left = max_bytes;
    let mut sections = Vec::new();
    let mut skipped = Vec::new();
    for InstructionFile { name, bytes } in files {
        let Some(bytes) = bytes.as_ref().filter(|_| left > 0) else {
            skipped.push(name.as_str());
            continue;
        };
        let cut = bytes.len() > left;
        let text = if cut {
            let bytes = &bytes[..bytes.len().min(left + 1 + LOOKAHEAD)];
            let (head, rest) = bytes.split_at(whole_characters(&bytes[..left]));
            let rest = &rest[..whole_characters(rest)];
            before_split_secret(&decode(head), &decode(rest), secrets)
        } else {
            decode(bytes)
        };
        left -= bytes.len().min(left);
        let text = text::strip(&text);
        match (text.is_empty(), cut) {
            (true, false) => {}
            // Nothing of it fitted, which is not the same as empty.
            (true, true) => skipped.push(name),
            (false, false) => sections.push(format!("--- {name} ---\n{text}")),
            (false, true) => sections.push(format!(
                "--- {name} ---\n{text}\n[... {name} is cut here: over the {max_bytes}-byte limit ...]"
            )),
        }
    }
    if !skipped.is_empty() {
        sections.push(format!("[Not loaded: {}]", skipped.join(", ")));
    }
    sections.join("\n\n")
}

/// The section of the system prompt for such a text; empty if there is none.
pub fn section(instructions: &str) -> String {
    match instructions {
        "" => String::new(),
        _ => format!("{INTRODUCTION}\n\n{instructions}"),
    }
}

/// The text of `bytes`, in which bytes that are not UTF-8 stay visible as replacement
/// characters.
fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// How many of these bytes come before a character that their end cuts in two.
fn whole_characters(bytes: &[u8]) -> usize {
    // A character has at most four bytes, so at most three of them can be cut off.
    let begun = (1..=bytes.len().min(3)).find(|count| {
        let error = std::str::from_utf8(&bytes[bytes.len() - count..]).err();
        error.is_some_and(|error| error.valid_up_to() == 0 && error.error_len().is_none())
    });
    bytes.len() - begun.unwrap_or(0)
}

/// `head`, shortened if the cut before `rest` runs through a secret.
///
/// Half of a secret would pass every masker from here to the log, since those look for
/// whole values. Only the masker knows the values. What it can tell is whether masking
/// both sides of a cut gives the same as masking the text uncut, so the cut moves back
/// until it does.
fn before_split_secret(head: &str, rest: &str, secrets: &Secrets) -> String {
    let window = text::tail(head, LOOKAHEAD);
    let uncut = secrets.mask(&format!("{window}{rest}"));
    let clean = |at| {
        let (kept, dropped) = window.split_at(at);
        let dropped = secrets.mask(&format!("{dropped}{rest}"));
        format!("{}{}", secrets.mask(kept).as_str(), dropped.as_str()) == *uncut
    };
    let mut cuts = (0..=window.len()).rev();
    let kept = cuts.find(|at| window.is_char_boundary(*at) && clean(*at));
    head[..head.len() - window.len() + kept.unwrap_or(0)].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, bytes: impl Into<Vec<u8>>) -> InstructionFile {
        InstructionFile {
            name: name.to_owned(),
            bytes: Some(bytes.into()),
        }
    }

    fn secrets(value: &str) -> Secrets {
        Secrets::new([("A_TOKEN".to_owned(), value.to_owned())])
    }

    /// What is loaded of one file, without its heading and the note that it is cut.
    fn loaded(bytes: &[u8], limit: usize, secrets: &Secrets) -> (String, bool) {
        let text = combine(&[file("A", bytes)], limit, secrets);
        let note = format!("\n[... A is cut here: over the {limit}-byte limit ...]");
        match text.strip_prefix("--- A ---\n") {
            Some(text) => match text.strip_suffix(&note) {
                Some(text) => (text.to_owned(), true),
                None => (text.to_owned(), false),
            },
            None => {
                assert_eq!(text, "[Not loaded: A]");
                (String::new(), true)
            }
        }
    }

    #[test]
    fn a_file_is_cut_between_characters() {
        let text = "aé界🌱z界";
        let starts = |limit: &usize| text.is_char_boundary(*limit);
        for limit in 1..text.len() {
            let whole = (0..=limit).rev().find(starts).unwrap();
            let expected = (text[..whole].to_owned(), true);
            let (bytes, none) = (text.as_bytes(), Secrets::default());
            assert_eq!(loaded(bytes, limit, &none), expected, "{limit}");
        }
        for limit in [text.len(), text.len() + 1] {
            let (bytes, none) = (text.as_bytes(), Secrets::default());
            assert_eq!(loaded(bytes, limit, &none), (text.to_owned(), false));
        }
    }

    #[test]
    fn a_secret_is_loaded_whole_or_not_at_all() {
        let secret = "XYZ-界-XYZXYZ";
        let text = format!("é {secret}{secret} {secret}.");
        for limit in 1..text.len() {
            let (part, _) = loaded(text.as_bytes(), limit, &secrets(secret));
            let rest = part.replace(secret, "");
            assert!(!rest.contains(['X', 'Y', 'Z', '界']), "{limit}: {part}");
            assert!(text.starts_with(&part));
            // No more goes than the secret that is cut.
            assert!(part.len() + secret.len() + 1 >= limit, "{limit}: {part}");
        }
    }

    #[test]
    fn a_secret_is_noticed_up_to_the_end_of_what_is_read() {
        let secret = "s".repeat(LOOKAHEAD) + "!";
        let mut bytes = b"ab ".to_vec();
        bytes.extend(secret.as_bytes());
        assert_eq!(loaded(&bytes, 4, &secrets(&secret)).0, "ab");
        // Whoever passes the whole file gets what the bytes that are asked for give.
        bytes.extend(b" and more of the file".repeat(20));
        assert_eq!(loaded(&bytes, 4, &secrets(&secret)).0, "ab");
        let asked = &bytes[..4 + 1 + LOOKAHEAD];
        assert_eq!(loaded(asked, 4, &secrets(&secret)).0, "ab");
        let longer = secret.clone() + " and more";
        assert_eq!(loaded(&bytes, 4, &secrets(&longer)).0, "ab s");
    }

    #[test]
    fn bytes_that_are_not_text_stay_visible() {
        let none = Secrets::default();
        assert_eq!(loaded(b"a\xff\xe8\xa7b", 9, &none).0, "a\u{fffd}\u{fffd}b");
        assert_eq!(loaded(b"a\xe8\xa7", 9, &none).0, "a\u{fffd}");
        // At a cut the same bytes may be the start of a character.
        assert_eq!(loaded(b"a\xe8\xa7\x84", 3, &none).0, "a");
        // These cannot, whatever follows.
        assert_eq!(loaded(b"a\xed\xa0\x80", 3, &none).0, "a\u{fffd}\u{fffd}");
        assert_eq!(
            loaded(b"a\x80\x80\x80\x80", 3, &none).0,
            "a\u{fffd}\u{fffd}"
        );
    }

    #[test]
    fn the_files_share_one_limit() {
        let files = [
            file("a", "12345"),
            file("b", " \n"),
            file("c", "6789"),
            InstructionFile {
                name: "d".to_owned(),
                bytes: None,
            },
        ];
        let none = Secrets::default();
        assert_eq!(combine(&files, 0, &none), "");
        assert_eq!(combine(&[], 100, &none), "");
        assert_eq!(combine(&files[1..2], 100, &none), "");
        let all = "--- a ---\n12345\n\n--- c ---\n6789\n\n[Not loaded: d]";
        assert_eq!(combine(&files, 11, &none), all);
        let cut = "--- a ---\n12345\n\n--- c ---\n678\n\
                   [... c is cut here: over the 10-byte limit ...]\n\n[Not loaded: d]";
        assert_eq!(combine(&files, 10, &none), cut);
        // Of the blank file one byte would fit, of the next one none.
        assert_eq!(
            combine(&files, 6, &none),
            "--- a ---\n12345\n\n[Not loaded: b, c, d]"
        );
        assert_eq!(
            combine(&files, 5, &none),
            "--- a ---\n12345\n\n[Not loaded: b, c, d]"
        );
    }

    #[test]
    fn the_section_says_what_the_text_is() {
        assert_eq!(section(""), "");
        assert_eq!(section("x"), format!("{INTRODUCTION}\n\nx"));
    }
}
