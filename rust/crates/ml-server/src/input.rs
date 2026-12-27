//! Reads requests from a connection.
//!
//! A proxy in front of this server reads the same bytes. Where the two disagree about the
//! end of a request, a client can hide a second request in the first one. So whatever can
//! be read in more than one way is refused, also where other servers guess.

use std::io::{self, Read};

use crate::http::Request;

/// Most bytes of a request line and its headers together, line ends included.
const HEAD: usize = 64 * 1024;

const MALFORMED: End = End::Refused(400);

/// Why there is no request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The client has left, so nobody waits for an answer.
    Gone,
    /// The answer is this status, and the connection ends.
    Refused(u16),
}

impl From<io::Error> for End {
    fn from(error: io::Error) -> End {
        match error.kind() {
            io::ErrorKind::TimedOut => End::Refused(408),
            _ => End::Gone,
        }
    }
}

/// A request without its body, and what else its first lines say.
#[derive(Debug, PartialEq)]
pub(crate) struct Head {
    pub request: Request,
    pub length: Length,
    /// Whether the client sends the body only after it is told to.
    pub waits: bool,
    pub terms: Terms,
}

/// Where a body ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Length {
    /// After this many bytes.
    Known(usize),
    /// After a chunk that has no bytes.
    Chunks,
}

/// What an answer has to look like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Terms {
    /// Whether the client wants the headers without the body.
    pub headers_only: bool,
    /// Whether the client understands chunks, which HTTP/1.0 did not have.
    pub chunks: bool,
    /// Whether the connection ends with this answer.
    pub last: bool,
}

impl Terms {
    /// For an answer to something that is not a request.
    pub(crate) const REFUSED: Terms = Terms {
        headers_only: false,
        chunks: false,
        last: true,
    };
}

/// What a client sends. `source` gives up with [`io::ErrorKind::TimedOut`].
pub(crate) struct Input<R> {
    pub source: R,
    /// What has arrived. The first `used` bytes are done with.
    buffer: Vec<u8>,
    used: usize,
}

impl<R: Read> Input<R> {
    pub(crate) fn new(source: R) -> Input<R> {
        Input {
            source,
            buffer: Vec::new(),
            used: 0,
        }
    }

    /// Waits for the first byte of a request. Returns whether there is one.
    pub(crate) fn begins(&mut self) -> bool {
        self.used < self.buffer.len() || self.fill().is_ok()
    }

    /// Reads up to the end of the headers. `most` is the longest body that is taken.
    pub(crate) fn head(&mut self, most: usize) -> Result<Head, End> {
        let mut room = HEAD;
        let mut line = self.line(&mut room)?;
        // Some clients end a body with a line end that they do not count.
        while line.is_empty() {
            line = self.line(&mut room)?;
        }
        let parts: Vec<&str> = line.split(' ').collect();
        let [method, target, version @ ("HTTP/1.0" | "HTTP/1.1")] = parts[..] else {
            return Err(MALFORMED);
        };
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let is_plain = target
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'#');
        if !is_token(method) || !is_plain || !path.starts_with('/') || !unescape(path).1 {
            return Err(MALFORMED);
        }

        let headers = self.headers(&mut room)?;
        let all = |name: &'static str| {
            let named = headers.iter().filter(move |(other, _)| other == name);
            named.map(|(_, value)| value.as_str())
        };
        let only = |name: &'static str| {
            let mut values = all(name);
            let first = values.next();
            values.next().map_or(Ok(first), |_| Err(MALFORMED))
        };

        let chunks = version == "HTTP/1.1";
        if only("host")?.is_none() && chunks {
            return Err(MALFORMED);
        }
        let length = match (only("content-length")?, only("transfer-encoding")?) {
            (None, None) => Length::Known(0),
            (Some(length), None) => Length::Known(count(length, 10)?),
            (None, Some(coding)) if chunks && coding.eq_ignore_ascii_case("chunked") => {
                Length::Chunks
            }
            _ => return Err(MALFORMED),
        };
        if matches!(length, Length::Known(length) if length > most) {
            return Err(End::Refused(413));
        }
        let says = |name, word: &str| {
            let mut words = all(name).flat_map(|value| value.split(','));
            words.any(|other| other.trim().eq_ignore_ascii_case(word))
        };
        let terms = Terms {
            headers_only: method == "HEAD",
            chunks,
            last: !chunks || says("connection", "close"),
        };
        let waits = chunks && length != Length::Known(0) && says("expect", "100-continue");
        let request = Request {
            method: method.to_owned(),
            target: target.to_owned(),
            path: path.to_owned(),
            query: parameters(query),
            headers,
            body: Vec::new(),
        };
        Ok(Head {
            request,
            length,
            waits,
            terms,
        })
    }

    /// Reads a body of at most `most` bytes.
    pub(crate) fn body(&mut self, length: Length, most: usize) -> Result<Vec<u8>, End> {
        let mut body = Vec::new();
        if let Length::Known(length) = length {
            self.take(length, &mut body)?;
            return Ok(body);
        }
        loop {
            let mut room = HEAD;
            let line = self.line(&mut room)?;
            // The size may be followed by a semicolon and remarks, which nobody uses. To some
            // programs a line end between quotation marks belongs to the remark.
            if line.contains('"') {
                return Err(MALFORMED);
            }
            let size = count(line.split(';').next().unwrap_or_default(), 16)?;
            if size == 0 {
                break;
            }
            if size > most - body.len() {
                return Err(End::Refused(413));
            }
            self.take(size, &mut body)?;
            let mut end = Vec::new();
            self.take(2, &mut end)?;
            if end != b"\r\n" {
                return Err(MALFORMED);
            }
        }
        // More headers may follow the last chunk. Nobody uses them either. But whatever is not
        // a header could be the next request, and one of these could be meant for this body.
        let mut room = HEAD;
        let trailers = self.headers(&mut room)?;
        let is_length = |name: &str| matches!(name, "content-length" | "transfer-encoding");
        if trailers.iter().any(|(name, _)| is_length(name)) {
            return Err(MALFORMED);
        }
        Ok(body)
    }

    /// Reads headers up to the empty line that ends them. `room` is as in [`Input::line`].
    fn headers(&mut self, room: &mut usize) -> Result<Vec<(String, String)>, End> {
        let mut headers = Vec::new();
        loop {
            let line = self.line(room)?;
            if line.is_empty() {
                return Ok(headers);
            }
            // A line that continues the one before begins with a space, and so has no name.
            let (name, value) = line.split_once(':').ok_or(MALFORMED)?;
            if !is_token(name) {
                return Err(MALFORMED);
            }
            let value = value.trim_matches([' ', '\t']);
            headers.push((name.to_ascii_lowercase(), value.to_owned()));
        }
    }

    /// The next line without its end, one character for each byte. `room` is how long it
    /// may be with its end; what it took is subtracted.
    fn line(&mut self, room: &mut usize) -> Result<String, End> {
        let mut length = 0;
        let mut last = 0;
        loop {
            while let Some(&byte) = self.buffer.get(self.used + length) {
                if *room == 0 {
                    return Err(End::Refused(431));
                }
                *room -= 1;
                length += 1;
                let is_control = byte.is_ascii_control() && !matches!(byte, b'\t' | b'\r' | b'\n');
                // The two bytes of a line end are never apart. Some programs take either
                // of them for a line end, and would see other lines than this one does.
                if is_control || (last == b'\r') != (byte == b'\n') {
                    return Err(MALFORMED);
                }
                if byte == b'\n' {
                    let line = &self.buffer[self.used..self.used + length - 2];
                    let line = line.iter().map(|&byte| char::from(byte)).collect();
                    self.used += length;
                    return Ok(line);
                }
                last = byte;
            }
            self.fill()?;
        }
    }

    /// Moves the next `count` bytes to the end of `into`.
    fn take(&mut self, mut count: usize, into: &mut Vec<u8>) -> Result<(), End> {
        loop {
            let there = &self.buffer[self.used..];
            let there = &there[..there.len().min(count)];
            into.extend_from_slice(there);
            self.used += there.len();
            count -= there.len();
            if count == 0 {
                return Ok(());
            }
            self.fill()?;
        }
    }

    /// Waits for more bytes.
    fn fill(&mut self) -> Result<(), End> {
        self.buffer.drain(..self.used);
        self.used = 0;
        let mut arrived = [0; 16 * 1024];
        match self.source.read(&mut arrived)? {
            0 => Err(End::Gone),
            count => {
                self.buffer.extend_from_slice(&arrived[..count]);
                Ok(())
            }
        }
    }
}

/// Whether `text` can be a method or the name of a header.
fn is_token(text: &str) -> bool {
    let is_part = |byte: u8| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte);
    !text.is_empty() && text.bytes().all(is_part)
}

/// Reads a length, which consists of digits and nothing else. One that is too great for
/// this machine is the greatest, and so is refused like any that is too great.
fn count(text: &str, radix: u32) -> Result<usize, End> {
    if text.is_empty() || !text.chars().all(|digit| digit.is_digit(radix)) {
        return Err(MALFORMED);
    }
    Ok(usize::from_str_radix(text, radix).unwrap_or(usize::MAX))
}

/// The names and values of a query. Nothing depends on them before a route looks at them,
/// so what is not well encoded is taken literally, and what is not text is replaced.
fn parameters(query: &str) -> Vec<(String, String)> {
    let decoded = |text: &str| {
        let (bytes, _) = unescape(&text.replace('+', " "));
        String::from_utf8_lossy(&bytes).into_owned()
    };
    query
        .split('&')
        .filter(|parameter| !parameter.is_empty())
        .map(|parameter| parameter.split_once('=').unwrap_or((parameter, "")))
        .map(|(name, value)| (decoded(name), decoded(value)))
        .collect()
}

/// The bytes that percent-encoded `text` stands for, and whether two digits follow every
/// percent sign. A percent sign without them stands for itself.
pub(crate) fn unescape(text: &str) -> (Vec<u8>, bool) {
    let mut parts = text.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    let mut is_whole = true;
    for part in parts {
        let digits = part.get(..2).and_then(|digits| count(digits, 16).ok());
        match digits.and_then(|value| u8::try_from(value).ok()) {
            Some(byte) => {
                bytes.push(byte);
                bytes.extend_from_slice(&part.as_bytes()[2..]);
            }
            None => {
                is_whole = false;
                bytes.push(b'%');
                bytes.extend_from_slice(part.as_bytes());
            }
        }
    }
    (bytes, is_whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What arrives, in the pieces in which it arrives. Then the client is gone.
    struct Pieces<'a>(Vec<&'a [u8]>);

    impl Read for Pieces<'_> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let Some(piece) = self.0.first_mut() else {
                return Ok(0);
            };
            let count = piece.read(into)?;
            if piece.is_empty() {
                self.0.remove(0);
            }
            Ok(count)
        }
    }

    /// Reads requests until there are no more, with bodies of at most `most` bytes.
    fn read(pieces: Vec<&[u8]>, most: usize) -> (Vec<(Request, Terms)>, End) {
        let pieces = pieces.into_iter().filter(|piece| !piece.is_empty());
        let mut input = Input::new(Pieces(pieces.collect()));
        let mut next = || {
            let mut head = input.head(most)?;
            head.request.body = input.body(head.length, most)?;
            Ok((head.request, head.terms))
        };
        let mut requests = Vec::new();
        loop {
            match next() {
                Ok(request) => requests.push(request),
                Err(end) => return (requests, end),
            }
        }
    }

    fn end_of(bytes: impl AsRef<[u8]>, most: usize) -> End {
        let (requests, end) = read(vec![bytes.as_ref()], most);
        assert!(requests.is_empty(), "{requests:?}");
        end
    }

    const REQUESTS: [&str; 5] = [
        "GET /sessions/a%20b?limit=1&x=%E4%B8%AD HTTP/1.1\r\nHost: localhost:8000\r\n\r\n",
        "\r\nPOST /sessions HTTP/1.1\r\nhost:x\r\nContent-Length: 13\r\nExpect: 100-Continue\r\n\r\n\
         {\"system\":1}\n",
        "POST /a HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: CHUNKED\r\n\r\n\
         5;a=b\r\n\r\n0\r\n\r\n00A\r\n0123456789\r\n0\r\nTrailer: x\r\n\r\n",
        "DELETE /b HTTP/1.1\r\nHost: x\r\nX-Empty:\r\nCookie: \t caf\u{e9}=1; b=2 \r\n\r\n",
        "HEAD / HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\n",
    ];

    #[test]
    fn a_request_is_taken_apart() {
        let all = REQUESTS.concat();
        let (requests, end) = read(vec![all.as_bytes()], 100);
        assert_eq!((requests.len(), end), (5, End::Gone));
        let pairs = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
            pairs.iter().map(owned).collect()
        };
        let (first, terms) = &requests[0];
        assert_eq!(first.method, "GET");
        assert_eq!(first.target, "/sessions/a%20b?limit=1&x=%E4%B8%AD");
        assert_eq!(first.path, "/sessions/a%20b");
        assert_eq!(first.query, pairs(&[("limit", "1"), ("x", "中")]));
        assert_eq!(first.headers, pairs(&[("host", "localhost:8000")]));
        assert_eq!(first.body, b"");
        assert_eq!((terms.chunks, terms.last), (true, false));
        assert_eq!(requests[1].0.body, b"{\"system\":1}\n");
        assert_eq!(requests[2].0.body, b"\r\n0\r\n0123456789");
        assert_eq!(requests[3].0.headers[1], pairs(&[("x-empty", "")])[0]);
        // Each byte is a character, whatever the client meant.
        assert_eq!(requests[3].0.headers[2].1, "caf\u{c3}\u{a9}=1; b=2");
        let terms = requests[4].1;
        assert_eq!(
            (terms.headers_only, terms.chunks, terms.last),
            (true, false, true)
        );
    }

    #[test]
    fn it_does_not_matter_how_the_bytes_arrive() {
        let all = REQUESTS.concat();
        let bytes = all.as_bytes();
        let whole = read(vec![bytes], 100);
        assert_eq!(read(bytes.chunks(1).collect(), 100), whole);
        for cut in 0..bytes.len() {
            let (first, rest) = bytes.split_at(cut);
            assert_eq!(read(vec![first, rest], 100), whole, "cut at {cut}");
        }
    }

    #[test]
    fn a_request_that_stops_early_is_no_request() {
        for request in REQUESTS {
            for cut in 0..request.len() {
                assert_eq!(end_of(&request.as_bytes()[..cut], 100), End::Gone);
            }
        }
    }

    #[test]
    fn whatever_could_be_read_in_two_ways_is_refused() {
        for request in [
            // The first line.
            "GET  / HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET / HTTP/1.1 \r\nHost: x\r\n\r\n",
            " GET / HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /a b HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET\t/ HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /\t HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /\r\nHost: x\r\n\r\n",
            "GET / HTTP/1.2\r\nHost: x\r\n\r\n",
            "GET / HTTP/2.0\r\nHost: x\r\n\r\n",
            "GET / http/1.1\r\nHost: x\r\n\r\n",
            "G(T / HTTP/1.1\r\nHost: x\r\n\r\n",
            // The target.
            "GET a HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET ?a HTTP/1.1\r\nHost: x\r\n\r\n",
            "OPTIONS * HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET http://x/ HTTP/1.1\r\nHost: x\r\n\r\n",
            "CONNECT x:1 HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /a#b HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /\u{e9} HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /?\u{e9} HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /% HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /%4 HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /%4g HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET /%+4 HTTP/1.1\r\nHost: x\r\n\r\n",
            // Line ends.
            "GET / HTTP/1.1\nHost: x\n\n",
            "\nGET / HTTP/1.1\r\nHost: x\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\n\n",
            "GET / HTTP/1.1\r\nHost: x\r\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\rA: b\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\n\rA: b\r\n\r\n",
            // Headers.
            "GET / HTTP/1.1\r\nHost: x\r\nA: b\r\n c\r\n\r\n",
            "GET / HTTP/1.1\r\n Host: x\r\n\r\n",
            "GET / HTTP/1.1\r\nHost : x\r\n\r\n",
            "GET / HTTP/1.1\r\nHost\t: x\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nA\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\n: b\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\n\u{e9}: b\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nA: b\0c\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nA: b\u{b}c\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nA: \u{7f}\r\n\r\n",
            "GET / HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nhost: x\r\n\r\n",
            // Lengths.
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 1, 1\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: +1\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: -1\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 0x1\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 1.0\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 1 1\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length:\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: \u{661}\r\n\r\n1",
            "GET / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n\
             0\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\
             Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: identity\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding:\r\n\r\n",
            "GET / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        ] {
            assert_eq!(end_of(request, 100), MALFORMED, "{request:?}");
        }
        for chunks in [
            "\r\n",
            "x\r\n",
            "-1\r\n",
            "+1\r\na\r\n",
            "0x1\r\na\r\n",
            " 1\r\na\r\n",
            "1 \r\na\r\n",
            ";a\r\n",
            "1\na\r\n",
            "1;\u{0}\r\na\r\n",
            "1;a\nb\r\na\r\n",
            "1;a=\"\r\na\r\n",
            "1\r\nab\r\n",
            "1\r\na\n\r\n",
            "1\r\na\r\r\n",
            // What follows the last chunk. It might also be the next request.
            "0\r\nA: b\n\r\n",
            "0\r\nA\r\n",
            "0\r\nA : b\r\n",
            "0\r\n A: b\r\n",
            "0\r\nA: b\r\n c\r\n",
            "0\r\nGET /b HTTP/1.1\r\nHost: x\r\n\r\n",
            "0\r\nContent-Length: 1\r\n\r\n",
            "0\r\nA: b\r\nTRANSFER-ENCODING: chunked\r\n\r\n",
        ] {
            let head = "GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
            let request = format!("{head}{chunks}0\r\n\r\n");
            assert_eq!(end_of(&request, 100), MALFORMED, "{chunks:?}");
        }
    }

    #[test]
    fn the_first_lines_have_a_limit() {
        let start = "GET / HTTP/1.1\r\nHost: x\r\nA: ";
        for (length, end) in [
            (HEAD - 1, End::Gone),
            (HEAD, End::Gone),
            (HEAD + 1, End::Refused(431)),
        ] {
            let filler = "b".repeat(length - start.len() - 4);
            let request = format!("{start}{filler}\r\n\r\n");
            assert_eq!(request.len(), length);
            let (requests, reason) = read(vec![request.as_bytes()], 0);
            assert_eq!((requests.is_empty(), &reason), (end != End::Gone, &end));
        }
        // Also if it is one line, or nothing but line ends, or never comes to an end.
        assert_eq!(end_of("A".repeat(HEAD + 1), 0), End::Refused(431));
        assert_eq!(end_of("\r\n".repeat(HEAD), 0), End::Refused(431));
        assert_eq!(end_of("A: b\r\n".repeat(HEAD), 0), MALFORMED);
    }

    #[test]
    fn the_lines_of_a_body_have_the_same_limit() {
        let chunked = "GET / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
        // The line of a chunk, that of the last chunk, and all lines after it together.
        for (before, start, after) in [
            ("", "1;", "\r\na\r\n0\r\n\r\n"),
            ("1\r\na\r\n", "0;", "\r\n\r\n"),
            ("0\r\n", "A: b\r\nC: ", "\r\n\r\n"),
        ] {
            let end = if before == "0\r\n" { 4 } else { 2 };
            for (length, is_taken) in [(HEAD - 1, true), (HEAD, true), (HEAD + 1, false)] {
                let filler = "d".repeat(length - start.len() - end);
                let request = format!("{chunked}{before}{start}{filler}{after}");
                let (requests, reason) = read(vec![request.as_bytes()], 1);
                assert_eq!(requests.len(), usize::from(is_taken), "{start} {length}");
                let expected = if is_taken {
                    End::Gone
                } else {
                    End::Refused(431)
                };
                assert_eq!(reason, expected, "{start} {length}");
            }
        }
    }

    #[test]
    fn a_body_has_a_limit_and_is_not_read_beyond_it() {
        let known = |length: &str| {
            format!("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: {length}\r\n\r\n")
        };
        for length in [0, 9, 10] {
            let request = known(&length.to_string()) + &"b".repeat(length);
            let (requests, end) = read(vec![request.as_bytes()], 10);
            assert_eq!((requests[0].0.body.len(), end), (length, End::Gone));
        }
        // The answer does not depend on whether the body, or how much of it, has arrived.
        for length in ["11", "0011", "18446744073709551616", &"9".repeat(1000)] {
            assert_eq!(end_of(known(length), 10), End::Refused(413), "{length}");
        }
        let chunked = "POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
        for (chunks, length) in [
            ("4\r\nabcd\r\n5\r\nabcde\r\n", 9),
            ("A\r\n0123456789\r\n", 10),
        ] {
            let request = format!("{chunked}{chunks}0\r\n\r\n");
            let (requests, end) = read(vec![request.as_bytes()], 10);
            assert_eq!((requests[0].0.body.len(), end), (length, End::Gone));
        }
        for chunks in [
            "b\r\n",
            "A\r\n0123456789\r\n1\r\n",
            "ffffffffffffffffffffff\r\n",
        ] {
            let request = format!("{chunked}{chunks}");
            assert_eq!(end_of(request, 10), End::Refused(413), "{chunks:?}");
        }
    }

    #[test]
    fn a_client_waits_only_for_what_it_will_send() {
        let waits = |version: &str, headers: &str| {
            let request = format!("POST / HTTP/{version}\r\nHost: x\r\n{headers}\r\n");
            let head = Input::new(request.as_bytes()).head(10).unwrap();
            head.waits
        };
        assert!(waits(
            "1.1",
            "Expect: 100-continue\r\nContent-Length: 1\r\n"
        ));
        assert!(waits(
            "1.1",
            "Expect: 100-Continue\r\nTransfer-Encoding: chunked\r\n"
        ));
        assert!(!waits(
            "1.1",
            "Expect: 100-continue\r\nContent-Length: 0\r\n"
        ));
        assert!(!waits("1.1", "Expect: 100-continue\r\n"));
        assert!(!waits("1.1", "Expect: other\r\nContent-Length: 1\r\n"));
        assert!(!waits(
            "1.0",
            "Expect: 100-continue\r\nContent-Length: 1\r\n"
        ));
    }

    #[test]
    fn a_client_says_whether_it_stays() {
        let last = |version: &str, headers: &str| {
            let request = format!("GET / HTTP/{version}\r\nHost: x\r\n{headers}\r\n");
            let head = Input::new(request.as_bytes()).head(10).unwrap();
            head.terms.last
        };
        assert!(!last("1.1", ""));
        assert!(!last("1.1", "Connection: keep-alive\r\nX: close\r\n"));
        assert!(!last("1.1", "Connection: closed\r\n"));
        assert!(last("1.1", "Connection: Close\r\n"));
        assert!(last("1.1", "Connection: keep-alive , CLOSE\r\n"));
        assert!(last("1.1", "Connection: a\r\nConnection: close\r\n"));
        assert!(last("1.0", "Connection: keep-alive\r\n"));
    }

    #[test]
    fn a_query_is_decoded_as_python_does() {
        // The expected values are those of Starlette.
        for (query, expected) in [
            ("", &[][..]),
            ("&&", &[]),
            ("a", &[("a", "")]),
            ("=", &[("", "")]),
            ("a=1&a=2", &[("a", "1"), ("a", "2")]),
            ("a=b=c", &[("a", "b=c")]),
            ("a+b=c+d", &[("a b", "c d")]),
            ("a%2Bb=%26%3d", &[("a+b", "&=")]),
            ("a;b=c;d", &[("a;b", "c;d")]),
            ("%=%", &[("%", "%")]),
            ("a=%4", &[("a", "%4")]),
            ("a=%4g", &[("a", "%4g")]),
            ("a=%%41", &[("a", "%A")]),
            ("a=%+1", &[("a", "% 1")]),
            ("a=%E4%B8%AD", &[("a", "中")]),
            ("a=%E2%82", &[("a", "\u{fffd}")]),
            ("a=%ED%A0%80", &[("a", "\u{fffd}\u{fffd}\u{fffd}")]),
            ("a=%F0%9F%98", &[("a", "\u{fffd}")]),
            ("a=%C3%28", &[("a", "\u{fffd}(")]),
            ("a=%00", &[("a", "\0")]),
        ] {
            let decoded = parameters(query);
            let decoded: Vec<_> = decoded
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            assert_eq!(decoded, expected, "{query}");
        }
    }

    #[test]
    fn no_input_makes_it_fail_or_depend_on_the_pieces() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = move |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % below as u64).unwrap()
        };
        let mut whole_requests = 0;
        for _ in 0..20_000 {
            // Good requests with a few bytes changed, left out or doubled.
            let count = 1 + random(3);
            let requests = (0..count).map(|_| REQUESTS[random(REQUESTS.len())]);
            let mut bytes = requests.collect::<String>().into_bytes();
            for _ in 0..random(4) {
                let at = random(bytes.len());
                match random(3) {
                    0 => bytes[at] = b"\r\n\0 :;%09aA\xff,"[random(13)],
                    1 => drop(bytes.remove(at)),
                    _ => bytes.insert(at, bytes[at]),
                }
            }
            let whole = read(vec![&bytes], 100);
            whole_requests += whole.0.len();
            let (first, rest) = bytes.split_at(random(bytes.len()));
            let (second, third) = rest.split_at(random(rest.len()));
            assert_eq!(
                read(vec![first, second, third], 100),
                whole,
                "{:?}",
                bytes.escape_ascii().to_string()
            );
        }
        assert!(whole_requests > 10_000, "only {whole_requests} were read");
    }
}
