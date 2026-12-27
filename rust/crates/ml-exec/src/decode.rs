//! From bytes to text: UTF-8 with one kind of line end.

use std::mem;
use std::str;

/// Decodes text that arrives in pieces. Each part that is not UTF-8 becomes U+FFFD.
#[derive(Default)]
pub(crate) struct Decoder {
    /// The beginning of a character whose end has not arrived.
    begun: Vec<u8>,
    /// Whether the last character was a carriage return. It has been passed on as a line
    /// feed, and a line feed that follows belongs to the same line end.
    returned: bool,
}

impl Decoder {
    /// Appends the text of `bytes` to `out`.
    pub(crate) fn push(&mut self, bytes: &[u8], out: &mut String) {
        self.begun.extend_from_slice(bytes);
        let bytes = mem::take(&mut self.begun);
        let mut chunks = bytes.utf8_chunks().peekable();
        while let Some(chunk) = chunks.next() {
            self.append(chunk.valid(), out);
            let invalid = chunk.invalid();
            let may_go_on = |error: str::Utf8Error| error.error_len().is_none();
            if chunks.peek().is_none() && str::from_utf8(invalid).is_err_and(may_go_on) {
                self.begun = invalid.to_vec();
            } else if !invalid.is_empty() {
                self.append("\u{fffd}", out);
            }
        }
    }

    /// Appends what is left when there are no more bytes.
    pub(crate) fn finish(&mut self, out: &mut String) {
        if !mem::take(&mut self.begun).is_empty() {
            self.append("\u{fffd}", out);
        }
    }

    fn append(&mut self, text: &str, out: &mut String) {
        for character in text.chars() {
            match character {
                '\n' if self.returned => {}
                '\r' => out.push('\n'),
                _ => out.push(character),
            }
            self.returned = character == '\r';
        }
    }
}

/// The text of `bytes`, or what is wrong with the first part that is not UTF-8.
pub(crate) fn strict(bytes: &[u8]) -> Result<String, String> {
    let error = match str::from_utf8(bytes) {
        Ok(text) => return Ok(text.replace("\r\n", "\n").replace('\r', "\n")),
        Err(error) => error,
    };
    let invalid = &bytes[error.valid_up_to()..];
    let (length, reason) = match (error.error_len(), invalid[0]) {
        (None, _) => (invalid.len(), "unexpected end of data"),
        (Some(length), 0xc2..=0xf4) => (length, "invalid continuation byte"),
        (Some(length), _) => (length, "invalid start byte"),
    };
    let start = error.valid_up_to();
    Err(match length {
        1 => format!(
            "'utf-8' codec can't decode byte 0x{:02x} in position {start}: {reason}",
            invalid[0]
        ),
        _ => format!(
            "'utf-8' codec can't decode bytes in position {start}-{}: {reason}",
            start + length - 1
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(pieces: &[&[u8]]) -> String {
        let (mut decoder, mut out) = (Decoder::default(), String::new());
        for piece in pieces {
            decoder.push(piece, &mut out);
        }
        decoder.finish(&mut out);
        out
    }

    #[test]
    fn it_does_not_matter_where_the_bytes_are_cut() {
        let bytes = b"a\r\n\xe6\x96\x87\r\r\n\xff\xe2\x82\n\xf0\x9f\x98\x80\xf0\x9f\r";
        let text = "a\n文\n\n\u{fffd}\u{fffd}\n😀\u{fffd}\n";
        assert_eq!(decode(&[bytes]), text);
        for first in 0..=bytes.len() {
            for second in first..=bytes.len() {
                let pieces = [&bytes[..first], &bytes[first..second], &bytes[second..]];
                assert_eq!(decode(&pieces), text, "cut at {first} and {second}");
            }
        }
        let single: Vec<&[u8]> = bytes.chunks(1).collect();
        assert_eq!(decode(&single), text);
    }

    #[test]
    fn nothing_and_unfinished_characters() {
        assert_eq!(decode(&[]), "");
        assert_eq!(decode(&[b""]), "");
        for unfinished in [&b"\xc3"[..], b"\xe2\x82", b"\xf0\x9f\x98"] {
            assert_eq!(decode(&[unfinished]), "\u{fffd}");
            assert_eq!(decode(&[unfinished, b"a"]), "\u{fffd}a");
        }
        assert_eq!(decode(&[b"\xed\xa0", b"\x80"]), "\u{fffd}".repeat(3));
    }

    #[test]
    fn strict_text_has_one_kind_of_line_end() {
        assert_eq!(strict(b"a\r\nb\rc\n\r\n"), Ok("a\nb\nc\n\n".into()));
        assert_eq!(strict(b""), Ok(String::new()));
    }

    #[test]
    fn the_first_invalid_part_is_described() {
        for (bytes, complaint) in [
            (&b"a\xff"[..], "byte 0xff in position 1: invalid start byte"),
            (b"\x80", "byte 0x80 in position 0: invalid start byte"),
            (
                b"\xc3(",
                "byte 0xc3 in position 0: invalid continuation byte",
            ),
            (
                b"\xed\xa0\x80",
                "byte 0xed in position 0: invalid continuation byte",
            ),
            (
                b"a\xe2\x82(",
                "bytes in position 1-2: invalid continuation byte",
            ),
            (
                b"\xf0\x9f\x98(",
                "bytes in position 0-2: invalid continuation byte",
            ),
            (b"a\xe2", "byte 0xe2 in position 1: unexpected end of data"),
            (
                b"a\xe2\x82",
                "bytes in position 1-2: unexpected end of data",
            ),
        ] {
            let complaint = format!("'utf-8' codec can't decode {complaint}");
            assert_eq!(strict(bytes), Err(complaint));
        }
    }
}
