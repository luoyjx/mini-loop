//! The Anthropic messages API over HTTP.

mod curl;
mod plain;

use std::fmt;
use std::io::{self, BufRead, Read};
use std::net::Ipv6Addr;
use std::time::Duration;

use ml_protocol::json::Style;
use ml_protocol::secrets::MASK;
use ml_protocol::{CancelToken, Cancelled, Object, object};

use crate::wire::{self, Stream};
use crate::{Delta, ErrorKind, ModelPermit, Provider, ProviderError, Reply, Request};

const ANTHROPIC: &str = "https://api.anthropic.com";
/// How long a connection may take to come about.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long to wait for the next byte. There is no limit for the whole reply: a long one
/// takes many minutes, and the provider gives a sign of life every few seconds.
const IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// Most bytes of a reply. Far more than a model writes; an endpoint that never stops must
/// not take all memory.
const REPLY_LIMIT: usize = 64 * 1024 * 1024;
/// Most bytes of an error response that are read.
const ERROR_LIMIT: u64 = 64 * 1024;
/// Most bytes of the status line and the header of a response.
const HEAD_LIMIT: u64 = 64 * 1024;

/// The messages API at `api.anthropic.com` or a compatible endpoint. Always streams.
pub struct Http {
    name: &'static str,
    /// The base URL as it was given.
    endpoint: String,
    api_key: Option<String>,
    transport: Box<dyn Transport>,
}

/// Sends a request and waits for the head of the response.
///
/// This is everything that has to be known about whatever speaks TLS. For now that is curl,
/// in a process of its own, because no TLS library is approved for this program. One would
/// take its place here, and nothing else would change.
trait Transport: Send + Sync {
    /// The call returns early if the work is told to stop. What it returns then does not
    /// matter.
    fn post(
        &self,
        header: &[(&str, &str)],
        body: &[u8],
        cancel: &CancelToken,
    ) -> io::Result<Response>;
}

struct Response {
    head: Head,
    /// What follows the head, without the marks of the transfer. Reading it ends early if
    /// the work is told to stop, and dropping it ends the connection.
    body: Box<dyn Read>,
}

struct Head {
    status: u16,
    /// Names in lower case, and values.
    fields: Vec<(String, String)>,
}

impl Http {
    /// `base_url` is the part before `/v1/messages`; `None` means Anthropic.
    pub fn new(base_url: Option<&str>, api_key: Option<String>) -> Result<Http, String> {
        let given = base_url.filter(|url| !url.is_empty());
        let endpoint = given.unwrap_or(ANTHROPIC);
        // The error does not repeat the URL, which may hold a password.
        let address = Address::parse(endpoint).map_err(|error| format!("the base URL {error}"))?;
        let transport: Box<dyn Transport> = if address.secure {
            let url = format!("https://{}{}", address.authority, address.path);
            Box::new(curl::Curl::new(url))
        } else {
            Box::new(plain::Plain {
                address,
                idle_timeout: IDLE_TIMEOUT,
            })
        };
        let api_key = api_key.filter(|key| !key.is_empty());
        let printable = |key: &String| key.bytes().all(|byte| byte.is_ascii_graphic());
        if !api_key.as_ref().is_none_or(printable) {
            return Err("the API key contains characters that no key has".to_owned());
        }
        Ok(Http {
            name: match given {
                None => "anthropic",
                Some(_) => "anthropic-compatible",
            },
            endpoint: endpoint.to_owned(),
            api_key,
            transport,
        })
    }

    fn exchange(
        &self,
        request: &Request,
        progress: &mut dyn FnMut(Delta<'_>),
        cancel: &CancelToken,
    ) -> Result<Reply, ProviderError> {
        cancel.check()?;
        let mut header = vec![
            ("accept", "application/json"),
            ("anthropic-version", "2023-06-01"),
            ("content-type", "application/json"),
            (
                "user-agent",
                concat!("mini-loop/", env!("CARGO_PKG_VERSION")),
            ),
        ];
        if let Some(key) = &self.api_key {
            header.push(("x-api-key", key));
        }
        let body = wire::body(request).write(Style::COMPACT);
        let failed = |error: io::Error| {
            let kind = match error.kind() {
                // There is no curl, or none that can do this. Waiting will not help.
                io::ErrorKind::NotFound
                | io::ErrorKind::PermissionDenied
                | io::ErrorKind::Unsupported => ErrorKind::Other,
                _ => ErrorKind::Unavailable,
            };
            ProviderError::new(kind, error.to_string())
        };
        let Response { head, mut body } = self
            .transport
            .post(&header, body.as_bytes(), cancel)
            .map_err(failed)?;
        // What comes in one piece is no reply, whatever the status says: this asked for a
        // stream.
        let whole = head
            .get("content-type")
            .is_some_and(|it| it.to_ascii_lowercase().starts_with("application/json"));
        if whole || !(200..300).contains(&head.status) {
            let mut said = Vec::new();
            // Whatever arrives is enough: the status alone tells what to do.
            let _ = body.take(ERROR_LIMIT).read_to_end(&mut said);
            let retry_after = head.get("retry-after").and_then(seconds);
            return Err(ProviderError::reported(
                Some(head.status),
                &said,
                retry_after,
            ));
        }
        let mut stream = Stream::default();
        let mut buffer = [0; 16 * 1024];
        let mut length = 0;
        while !stream.is_complete() {
            cancel.check()?;
            let count = match body.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(failed(error)),
            };
            length += count;
            if length > REPLY_LIMIT {
                let message = "the reply is longer than any that a model writes";
                return Err(ProviderError::new(ErrorKind::Other, message));
            }
            stream.push(&buffer[..count], progress)?;
        }
        stream.finish()
    }
}

impl Provider for Http {
    fn send(
        &self,
        _permit: &ModelPermit<'_>,
        request: &Request,
        progress: &mut dyn FnMut(Delta<'_>),
        cancel: &CancelToken,
    ) -> Result<Reply, ProviderError> {
        self.exchange(request, progress, cancel).map_err(|error| {
            // Ending the connection makes some step fail. Which one says nothing.
            if cancel.is_cancelled() {
                return Cancelled.into();
            }
            // A server may repeat what it was sent.
            let message = match &self.api_key {
                Some(key) => error.message.replace(key, MASK),
                None => error.message,
            };
            ProviderError { message, ..error }
        })
    }

    fn describe(&self) -> Object {
        object! {
            "name" => self.name,
            "wire" => "anthropic",
            "endpoint" => &self.endpoint,
            "credential" => if self.api_key.is_some() { "<set>" } else { "<absent>" },
        }
    }
}

impl fmt::Debug for Http {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Http{}", self.describe().write(Style::UNICODE))
    }
}

/// The value of `retry-after`, if it is a number of seconds. A negative one, one that is
/// not finite and a date are no such number.
pub(crate) fn seconds(value: &str) -> Option<Duration> {
    let seconds: f64 = value.trim().parse().ok()?;
    (seconds.is_finite() && seconds >= 0.0)
        .then(|| Duration::try_from_secs_f64(seconds).unwrap_or(Duration::MAX))
}

/// A base URL, taken apart.
struct Address {
    /// Whether it begins with `https`.
    secure: bool,
    /// Host and port as they were written.
    authority: String,
    host: String,
    port: u16,
    /// The path of the messages endpoint.
    path: String,
}

impl Address {
    /// The error completes a sentence that begins with "the base URL".
    fn parse(url: &str) -> Result<Address, &'static str> {
        let plain = |byte: u8| byte.is_ascii_graphic() && !b"\"<>`{}".contains(&byte);
        if !url.bytes().all(plain) {
            return Err("may only contain characters that need no percent-encoding");
        }
        let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return Err("has to begin with https:// or http://"),
        };
        let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        if authority.contains('@') {
            return Err("must not contain a user or a password");
        }
        if path.contains(['?', '#']) {
            return Err("must not have a query or a fragment");
        }
        if path.split('/').any(|part| matches!(part, "." | "..")) {
            return Err("must not have . or .. in its path");
        }
        // The colons of an IPv6 address stand in brackets.
        let from = authority.rfind(']').unwrap_or(0);
        let colon = authority[from..].find(':');
        let (host, port) = authority.split_at(colon.map_or(authority.len(), |at| from + at));
        let port = match port.strip_prefix(':') {
            None if secure => 443,
            None => 80,
            // `parse` would accept a sign.
            Some(digits) if digits.starts_with('+') => return Err("has no valid port"),
            Some(digits) => match digits.parse() {
                Ok(0) | Err(_) => return Err("has no valid port"),
                Ok(port) => port,
            },
        };
        let name = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_');
        let host = match host.strip_prefix('[').and_then(|it| it.strip_suffix(']')) {
            Some(address) if address.parse::<Ipv6Addr>().is_ok() => address,
            None if !host.is_empty() && host.bytes().all(name) => host,
            _ => return Err("has no valid host"),
        };
        Ok(Address {
            secure,
            authority: authority.to_owned(),
            host: host.to_owned(),
            port,
            path: format!("{}/v1/messages", path.strip_suffix('/').unwrap_or(path)),
        })
    }
}

impl Head {
    /// Reads status line and header, and leaves `source` at the beginning of the body.
    fn read(source: &mut impl BufRead) -> io::Result<Head> {
        let mut source = source.take(HEAD_LIMIT);
        loop {
            let status_line = head_line(&mut source)?;
            let mut words = status_line.split_ascii_whitespace();
            let version = words.next().unwrap_or("");
            let status = words.next().and_then(|status| status.parse().ok());
            let Some(status) = status.filter(|_| version.starts_with("HTTP/")) else {
                return Err(broken("the answer is not HTTP"));
            };
            let mut fields = Vec::new();
            loop {
                let line = head_line(&mut source)?;
                if line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    fields.push((name.to_ascii_lowercase(), value.trim().to_owned()));
                }
            }
            // A head with one of these is only a notice, and the real one follows it.
            if !(100..200).contains(&status) {
                return Ok(Head { status, fields });
            }
        }
    }

    fn get(&self, name: &str) -> Option<&str> {
        let field = self.fields.iter().find(|(field, _)| field == name);
        field.map(|(_, value)| value.as_str())
    }
}

/// The next line, without its end.
fn head_line(source: &mut impl BufRead) -> io::Result<String> {
    let mut line = Vec::new();
    source.take(HEAD_LIMIT).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") {
        return Err(broken("the connection ended before the answer began"));
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
}

/// What the server sent does not follow the protocol.
fn broken(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
#[path = "../tests/server/mod.rs"]
mod server;

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;

    use ml_contracts::{Expect, fixture};
    use ml_protocol::{Json, Message};

    use super::server::{Server, Step, events, is_left, saying, sends};
    use super::*;
    use crate::Budget;

    /// Looks like a key, and needs quoting.
    fn key() -> String {
        ["sk", "ant", "fixture\\\"0123456789"].join("-")
    }

    fn request() -> Request {
        Request {
            model: "m".into(),
            max_tokens: 100,
            system: None,
            messages: vec![Arc::new(Message::user("h\u{e9}llo \"you\"\n"))],
            tools: None,
        }
    }

    /// The curl that is otherwise used for `https`.
    fn curl(url: &str) -> curl::Curl {
        curl::Curl {
            protocol: "=http",
            ..curl::Curl::new(format!("{url}/v1/messages"))
        }
    }

    fn by(transport: impl Transport + 'static) -> Http {
        Http {
            transport: Box::new(transport),
            ..Http::new(None, Some(key())).unwrap()
        }
    }

    /// Both ways to the server at `url`.
    fn both(url: &str) -> [Http; 2] {
        [Http::new(Some(url), Some(key())).unwrap(), by(curl(url))]
    }

    fn send(http: &Http, cancel: &CancelToken) -> Result<(Reply, String), ProviderError> {
        let budget = Budget::new(0);
        let mut shown = String::new();
        let mut progress = |piece: Delta<'_>| {
            if let Delta::Text(piece) = piece {
                shown.push_str(piece);
            }
        };
        let permit = budget.permit().unwrap();
        let reply = http.send(&permit, &request(), &mut progress, cancel)?;
        Ok((reply, shown))
    }

    /// What both transports make of a server that sends `response`.
    fn answer(response: impl Into<Vec<u8>>) -> Result<(Reply, String), ProviderError> {
        let response = response.into();
        let server = Server::start([sends(response.clone()), sends(response)]);
        let [direct, curl] = both(&server.url()).map(|http| send(&http, &CancelToken::new()));
        server.finish();
        match (&direct, &curl) {
            // How curl puts a failure of the connection is its own business.
            (Err(a), Err(b)) if a.status.is_none() => assert_eq!(a.kind, b.kind, "{a} {b}"),
            _ => assert_eq!(direct, curl),
        }
        direct
    }

    fn text(reply: &Reply) -> String {
        ml_protocol::message::joined_text(&reply.content)
    }

    #[test]
    fn the_request_is_the_same_on_both_ways() {
        let steps: [Step; 2] = [sends(events(&saying("a"))), sends(events(&saying("a")))];
        let server = Server::start(steps);
        for http in both(&server.url()) {
            let (reply, shown) = send(&http, &CancelToken::new()).unwrap();
            assert_eq!((text(&reply).as_str(), shown.as_str()), ("a", "a"));
            assert_eq!(reply.stop_reason.as_deref(), Some("end_turn"));
        }
        let address = server.address.to_string();
        let received = server.finish();
        assert_eq!(received.len(), 2);
        for request in received {
            assert_eq!(request.head[0], "POST /v1/messages HTTP/1.1");
            let mut fields: Vec<String> = request.head[1..]
                .iter()
                .map(|line| line.split(':').next().unwrap().to_ascii_lowercase())
                .filter(|name| name != "connection")
                .collect();
            fields.sort();
            assert_eq!(
                fields,
                [
                    "accept",
                    "anthropic-version",
                    "content-length",
                    "content-type",
                    "host",
                    "user-agent",
                    "x-api-key"
                ]
            );
            assert_eq!(request.field("host"), Some(address.as_str()));
            assert_eq!(request.field("x-api-key"), Some(key().as_str()));
            assert_eq!(request.field("anthropic-version"), Some("2023-06-01"));
            assert_eq!(request.field("content-type"), Some("application/json"));
            let body = String::from_utf8(request.body).unwrap();
            assert_eq!(
                body,
                "{\"max_tokens\":100,\"messages\":[{\"role\":\"user\",\"content\":\
                 \"h\u{e9}llo \\\"you\\\"\\n\"}],\"model\":\"m\",\"stream\":true}"
            );
        }
    }

    #[test]
    fn a_body_ends_by_length_by_pieces_or_with_the_connection() {
        let body = saying("h\u{e9}");
        let ok = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n";
        let mut pieces = format!("{ok}Transfer-Encoding: chunked\r\n\r\n").into_bytes();
        // They end wherever they like, also inside of a character.
        for piece in body.as_bytes().chunks(7) {
            pieces.extend(format!("{:x};note=1\r\n", piece.len()).bytes());
            pieces.extend(piece);
            pieces.extend(b"\r\n");
        }
        pieces.extend(b"0\r\n\r\n");
        let notices = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nlink: x\r\n\r\n";
        for (name, response) in [
            ("length", events(&body).into_bytes()),
            ("connection", format!("{ok}\r\n{body}").into_bytes()),
            ("pieces", pieces),
            ("notices", format!("{notices}{ok}\r\n{body}").into_bytes()),
        ] {
            let (reply, shown) = answer(response).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!((&*text(&reply), &*shown), ("h\u{e9}", "h\u{e9}"), "{name}");
        }
    }

    #[test]
    fn a_reply_that_breaks_off_can_be_asked_for_again() {
        let body = saying("a");
        let half = &body[..body.len() / 2];
        for response in [
            String::new(),
            "HTTP/1.1 200 OK\r\n".to_owned(),
            "HTTP/1.1 200 OK\r\n\r\n".to_owned(),
            format!("HTTP/1.1 200 OK\r\n\r\n{half}"),
            format!("HTTP/1.1 200 OK\r\ncontent-length: 100000\r\n\r\n{half}"),
            format!("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\nffff\r\n{half}"),
            "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n".to_owned(),
        ] {
            let error = answer(response.clone()).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Unavailable, "{response}: {error}");
        }
    }

    #[test]
    fn a_refusal_says_why_and_how_long_to_wait() {
        let body = r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#;
        let refuse = |status: &str, more: &str| {
            let length = body.len();
            let head = format!("HTTP/1.1 {status}\r\n{more}content-length: {length}\r\n\r\n");
            answer(head + body).unwrap_err()
        };
        let error = refuse("429 Too Many Requests", "Retry-After: 7.5\r\n");
        assert_eq!(error.kind, ErrorKind::RateLimited);
        assert_eq!(error.status, Some(429));
        assert_eq!(error.message, "HTTP 429: rate_limit_error: slow down");
        assert_eq!(error.retry_after, Some(Duration::from_millis(7_500)));
        assert_eq!(refuse("429 No", "").retry_after, None);
        let moved = "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:1/\r\n\r\n";
        let error = answer(moved).unwrap_err();
        assert_eq!((error.kind, error.status), (ErrorKind::Other, Some(302)));
        let error = answer("HTTP/1.1 529 \r\n\r\n").unwrap_err();
        assert_eq!(error.message, "HTTP 529");
        assert_eq!(error.kind, ErrorKind::Overloaded);
        let page = format!("HTTP/1.1 502 Bad\r\n\r\n{}", "<p>".repeat(1_000_000));
        let error = answer(page).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Unavailable);
        let read = usize::try_from(ERROR_LIMIT).unwrap();
        assert_eq!(error.message.len(), "HTTP 502: ".len() + read);
    }

    #[test]
    fn only_a_finite_time_from_zero_on_is_a_time_to_wait() {
        assert_eq!(seconds("0"), Some(Duration::ZERO));
        assert_eq!(seconds(" 15 "), Some(Duration::from_secs(15)));
        assert_eq!(seconds("1e300"), Some(Duration::MAX));
        for value in [
            "",
            "-1",
            "-0.5",
            "inf",
            "nan",
            "soon",
            "Tue, 14 Nov 2023 22:13:40 GMT",
        ] {
            assert_eq!(seconds(value), None, "{value}");
        }
    }

    #[test]
    fn the_key_is_never_told() {
        let echo = format!(
            "HTTP/1.1 401 No\r\n\r\n{{\"error\":{{\"type\":\"authentication_error\",\
             \"message\":\"invalid key {}\"}}}}",
            key().replace('\\', "\\\\").replace('"', "\\\"")
        );
        let error = answer(echo).unwrap_err();
        assert_eq!(
            error.message,
            format!("HTTP 401: authentication_error: invalid key {MASK}")
        );
        let http = Http::new(None, Some(key())).unwrap();
        assert_eq!(
            format!("{http:?}"),
            "Http{\"name\": \"anthropic\", \"wire\": \"anthropic\", \"endpoint\": \
             \"https://api.anthropic.com\", \"credential\": \"<set>\"}"
        );
        let refused = Http::new(None, Some(format!("{}\r\nx: y", key()))).unwrap_err();
        assert_eq!(refused, "the API key contains characters that no key has");
        let absent = Http::new(Some("http://localhost"), Some(String::new())).unwrap();
        assert_eq!(absent.describe().str("credential"), Some("<absent>"));
    }

    #[test]
    fn no_part_of_the_key_is_told_wherever_it_stands() {
        let key = ["sk", "ant", "fixture-0123456789"].join("-");
        for before in [0, 470, 480, 490, 500, 5_000] {
            let body = format!("{}{key} is wrong", "x".repeat(before));
            let refused = format!("HTTP/1.1 401 No\r\n\r\n{body}");
            let broken = format!("HTTP/1.1 200 OK\r\n\r\nevent: error\ndata: {body}\n\n");
            let server = Server::start([sends(refused), sends(broken)]);
            let http = Http::new(Some(&server.url()), Some(key.clone())).unwrap();
            for _ in 0..2 {
                let message = send(&http, &CancelToken::new()).unwrap_err().message;
                assert!(message.ends_with("<secret-hidden> is wrong"), "{message}");
                assert!(!message.contains("sk-"), "{message}");
            }
            server.finish();
        }
    }

    #[test]
    fn curl_knows_the_proxy_but_not_the_rest_of_the_environment() {
        const INNER: &str = "ML_PROVIDER_IS_INNER_TEST";
        if std::env::var_os(INNER).is_some() {
            let answer = send(&by(curl("http://fixture.invalid")), &CancelToken::new());
            assert_eq!(answer.unwrap().1, "a");
            return;
        }
        // A process gets its environment when it starts, so this test starts itself.
        let server = Server::start([sends(events(&saying("a")))]);
        let inner = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "http::tests::curl_knows_the_proxy_but_not_the_rest_of_the_environment",
            ])
            .env(INNER, "yes")
            .env("ALL_PROXY", server.url())
            // Curl would prefer this one.
            .env("http_proxy", "http://127.0.0.1:1")
            .output()
            .unwrap();
        assert!(
            inner.status.success(),
            "{}",
            String::from_utf8_lossy(&inner.stdout)
        );
        let received = server.finish();
        assert_eq!(
            received[0].head[0],
            "POST http://fixture.invalid/v1/messages HTTP/1.1"
        );
    }

    #[test]
    fn curl_speaks_only_https() {
        let server = Server::start([]);
        let http = by(curl::Curl::new(server.url()));
        let error = send(&http, &CancelToken::new()).unwrap_err();
        // Curl will not learn it by the next attempt.
        assert_eq!(error.kind, ErrorKind::Other, "{error}");
        assert!(server.finish().is_empty());
    }

    #[test]
    fn without_a_key_no_header_is_sent() {
        let server = Server::start([sends(events(&saying("a")))]);
        let http = Http::new(Some(&server.url()), None).unwrap();
        send(&http, &CancelToken::new()).unwrap();
        assert_eq!(server.finish()[0].field("x-api-key"), None);
    }

    #[test]
    fn a_base_url_is_taken_apart() {
        for (url, secure, host, port, path) in [
            ("https://a.b", true, "a.b", 443, "/v1/messages"),
            ("HTTPS://a.b/", true, "a.b", 443, "/v1/messages"),
            (
                "http://a_b-1:8080/x/y/",
                false,
                "a_b-1",
                8080,
                "/x/y/v1/messages",
            ),
            (
                "http://127.0.0.1:1/x//",
                false,
                "127.0.0.1",
                1,
                "/x//v1/messages",
            ),
            ("http://[::1]", false, "::1", 80, "/v1/messages"),
            (
                "http://[::1]:65535/@:x",
                false,
                "::1",
                65535,
                "/@:x/v1/messages",
            ),
        ] {
            let address = Address::parse(url).unwrap_or_else(|error| panic!("{url}: {error}"));
            assert_eq!(
                (address.secure, &*address.host, address.port, &*address.path),
                (secure, host, port, path),
                "{url}"
            );
        }
        for url in [
            "a.b",
            "ftp://a.b",
            "file:///etc/passwd",
            "https:a.b",
            "https://",
            "https:///x",
            "https://:80",
            "https://a.b:",
            "https://a.b:0",
            "https://a.b:+1",
            "https://a.b:65536",
            "https://a.b:80:80",
            "https://a b",
            "https://a.b/\n",
            "https://b\u{fc}cher.example",
            "https://a.b?x=1",
            "https://a.b/#x",
            "https://[::1",
            "https://[::g]",
            "https://::1",
            "https://a\\b",
            "https://%61.b",
            "https://a.b/{x}",
            "https://a.b/x/../y",
            "https://a.b/.",
        ] {
            assert!(Http::new(Some(url), None).is_err(), "{url}");
        }
    }

    #[test]
    fn a_password_in_the_base_url_is_refused_and_not_repeated() {
        for url in [
            "https://user:hunter22@a.b",
            "http://hunter22@a.b/x",
            "https://user:hunter22@",
            "https://user:hunter22\u{e9}@a.b",
        ] {
            let error = Http::new(Some(url), None).unwrap_err();
            assert!(!error.contains("hunter22"), "{error}");
        }
    }

    #[test]
    fn nobody_listens() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        for http in both(&url) {
            let error = send(&http, &CancelToken::new()).unwrap_err();
            assert_eq!((error.kind, error.status), (ErrorKind::Unavailable, None));
            assert!(!error.message.is_empty());
        }
    }

    #[test]
    fn a_server_may_refuse_before_it_has_read_everything() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .write_all(b"HTTP/1.1 413 Too Large\r\ncontent-length: 3\r\n\r\nbig")
                    .unwrap();
                stream.shutdown(std::net::Shutdown::Write).unwrap();
                assert!(is_left(&mut stream));
            }
        });
        let mut large = request();
        large.messages = vec![Arc::new(Message::user("x".repeat(20_000_000)))];
        let budget = Budget::new(0);
        for http in both(&url) {
            let permit = budget.permit().unwrap();
            let error = http
                .send(&permit, &large, &mut |_| {}, &CancelToken::new())
                .unwrap_err();
            assert_eq!(error.message, "HTTP 413: big");
        }
        server.join().unwrap();
    }

    #[test]
    fn a_server_that_falls_silent_is_given_up() {
        let half = format!("HTTP/1.1 200 OK\r\n\r\n{}", &saying("a")[..200]);
        // Curl looks at the speed of the last five seconds. The test would take that long if
        // anything arrived.
        let server = Server::start([half, String::new()].map(|before| -> Step {
            Box::new(move |stream| {
                stream.write_all(before.as_bytes()).unwrap();
                assert!(is_left(stream));
            })
        }));
        let direct = by(plain::Plain {
            address: Address::parse(&server.url()).unwrap(),
            idle_timeout: Duration::from_millis(50),
        });
        let curl = by(curl::Curl {
            idle_timeout: Duration::from_secs(1),
            ..curl(&server.url())
        });
        for http in [direct, curl] {
            let error = send(&http, &CancelToken::new()).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Unavailable, "{error}");
        }
        server.finish();
    }

    #[test]
    fn what_never_ends_is_cut_off() {
        let endless = || -> Step {
            Box::new(|stream| {
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                let comment = b": still here\n".repeat(10_000);
                while stream.write_all(&comment).is_ok() {}
            })
        };
        let server = Server::start([endless(), endless()]);
        for http in both(&server.url()) {
            let error = send(&http, &CancelToken::new()).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Other, "{error}");
        }
        server.finish();
        let head = format!("HTTP/1.1 200 OK\r\n{}", "x: y\r\n".repeat(100_000));
        assert_eq!(answer(head).unwrap_err().kind, ErrorKind::Unavailable);
    }

    /// Sends `before`, stops the client and waits until it is gone.
    fn stops(before: &str, cancel: &CancelToken) -> Step {
        let (before, cancel) = (before.to_owned(), cancel.clone());
        Box::new(move |stream| {
            stream.write_all(before.as_bytes()).unwrap();
            cancel.cancel();
            assert!(is_left(stream), "the connection is still open");
        })
    }

    #[test]
    fn stopping_ends_what_the_thread_is_blocked_on() {
        let body = saying("a");
        for before in [
            "",
            "HTTP/1.1 200 OK\r\n",
            &format!("HTTP/1.1 200 OK\r\n\r\n{}", &body[..body.len() / 2]),
            "HTTP/1.1 500 No\r\n\r\nhalf of a reason",
        ] {
            let tokens = [CancelToken::new(), CancelToken::new()];
            let server = Server::start(tokens.each_ref().map(|cancel| stops(before, cancel)));
            for (http, cancel) in both(&server.url()).iter().zip(&tokens) {
                let error = send(http, cancel).unwrap_err();
                assert_eq!(error.kind, ErrorKind::Cancelled);
                assert_eq!(error.message, "cancelled");
            }
            server.finish();
        }
    }

    #[test]
    fn stopping_works_at_every_point() {
        for which in [0, 1] {
            let mut point = 1;
            loop {
                let cancel = CancelToken::cancelling_at(point);
                let server = Server::start([sends(events(&saying("a")))]);
                let result = send(&both(&server.url())[which], &cancel);
                if server.received().is_empty() {
                    // The script waits for a request that was never sent.
                    drop(std::net::TcpStream::connect(server.address));
                }
                server.finish();
                match result {
                    Ok(_) => break,
                    Err(error) => assert_eq!(error.kind, ErrorKind::Cancelled, "{point}"),
                }
                point += 1;
            }
            assert!(point > 3, "only {point} points");
        }
    }

    #[test]
    fn two_threads_can_ask_at_once() {
        let server = Server::start((0..8).map(|at| sends(events(&saying(&format!("{at}"))))));
        let https = both(&server.url());
        let mut texts: Vec<String> = std::thread::scope(|scope| {
            let ask = |http: &Http| {
                let ask = |_| text(&send(http, &CancelToken::new()).unwrap().0);
                (0..4).map(ask).collect::<Vec<_>>()
            };
            let threads = https.each_ref().map(|http| scope.spawn(move || ask(http)));
            threads
                .into_iter()
                .flat_map(|thread| thread.join().unwrap())
                .collect()
        });
        texts.sort();
        assert_eq!(texts, ["0", "1", "2", "3", "4", "5", "6", "7"]);
        server.finish();
    }

    #[test]
    fn an_answer_in_one_piece_is_no_reply() {
        let whole = |body: &str| {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: Application/JSON; charset=utf-8\r\n\r\n";
            answer(format!("{head}{body}")).unwrap_err()
        };
        // An endpoint that does not stream would be paid for every attempt.
        let error = whole(r#"{"type":"message","content":[{"type":"text","text":"hi"}]}"#);
        assert_eq!(error.kind, ErrorKind::Other, "{error}");
        let error = whole(r#"{"error":{"type":"overloaded_error","message":"later"}}"#);
        assert_eq!(error.kind, ErrorKind::Overloaded, "{error}");
    }

    #[test]
    fn the_end_of_a_reply_is_enough() {
        let server = Server::start([0, 1].map(|_| -> Step {
            Box::new(|stream| {
                let reply = format!("HTTP/1.1 200 OK\r\n\r\n{}", saying("a"));
                stream.write_all(reply.as_bytes()).unwrap();
                // This end stays open until the client leaves.
                assert!(is_left(stream));
            })
        }));
        for http in both(&server.url()) {
            assert_eq!(send(&http, &CancelToken::new()).unwrap().1, "a");
        }
        server.finish();
    }

    /// Gives the same byte for ever, but not to somebody who wants everything.
    struct Endless(usize);

    impl Read for Endless {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0 += buffer.len();
            assert!(self.0 < 10_000_000, "nobody needs that much");
            buffer.fill(b'1');
            Ok(buffer.len())
        }
    }

    #[test]
    fn a_line_that_never_ends_is_not_collected() {
        let source = || io::BufReader::new(Endless(0));
        assert!(Head::read(&mut source()).is_err());
        assert!(plain::Chunked::new(source()).read(&mut [0; 10]).is_err());
    }

    /// An address on this computer where connecting neither succeeds nor fails: all of the
    /// network 127 belongs to the loopback interface, but only one address of it exists.
    /// Linux answers at every address of it.
    #[cfg(target_os = "macos")]
    const SILENT: &str = "http://127.0.0.2:9";

    #[cfg(target_os = "macos")]
    #[test]
    fn stopping_ends_an_attempt_to_connect() {
        for http in both(SILENT) {
            let cancel = CancelToken::new();
            let same = cancel.clone();
            let other = std::thread::spawn(move || {
                // Nothing tells that the attempt is under way. If it is not, this shows less.
                std::thread::sleep(Duration::from_millis(100));
                same.cancel();
                std::time::Instant::now()
            });
            let error = send(&http, &cancel).unwrap_err();
            let late = other.join().unwrap().elapsed();
            assert_eq!(error.kind, ErrorKind::Cancelled);
            assert!(late < Duration::from_secs(3), "it took {late:?}");
        }
    }

    #[test]
    fn events_that_are_no_reply_are_not_asked_for_again() {
        let error = answer("HTTP/1.1 200 OK\r\n\r\nevent: message_start\ndata: {}\n\n");
        assert_eq!(error.unwrap_err().kind, ErrorKind::Other);
    }

    /// Whether the SDK takes a base URL that is refused here, and why.
    fn refused(url: &str) -> bool {
        let rest = url.split_once("://").map_or("", |(_, rest)| rest);
        let authority = rest.split('/').next().unwrap();
        let encodes =
            |character: char| !character.is_ascii_graphic() || "\"<>`{}".contains(character);
        let dots = |part: &str| part == "." || part == "..";
        // A name that is not ASCII, or a path that the SDK encodes.
        url.contains(encodes)
            // It would be sent, but not to the messages endpoint.
            || url.contains(['?', '#'])
            // A password.
            || authority.contains('@')
            // The SDK works out what they mean.
            || rest.split('/').any(dots)
            // Not a port, or none after its colon.
            || authority.ends_with(':')
            || authority.ends_with(":99999")
            || authority.ends_with(":wrong")
            // No protocol that can be spoken here, or no host.
            || !url.to_lowercase().starts_with("http")
            || authority.is_empty()
            || authority == "[::1"
    }

    #[test]
    fn requests_go_where_the_sdk_sends_them() {
        let mut counts = Vec::new();
        for name in ["url", "endpoint", "transport-wire", "authority-wire"] {
            let (mut sent, mut not_sent) = (0, 0);
            for case in fixture(&format!("provider-{name}")).list("cases") {
                let url = case.at("base_url").as_str();
                let http = Http::new(url, Some("fixture-key".into()));
                if url.is_some_and(|url| !url.is_empty() && refused(url)) {
                    assert!(http.is_err(), "{url:?}");
                    not_sent += 1;
                    continue;
                }
                let http = http.unwrap_or_else(|error| panic!("{url:?}: {error}"));
                if let Some(identity) = case.get("identity") {
                    assert_eq!(&Json::Object(http.describe()), identity);
                }
                let address = Address::parse(&http.endpoint).unwrap();
                let calls = case.get("calls").or(case.get("requests")).unwrap();
                let call = &calls.as_array().unwrap()[0];
                let target = call.get("raw_path").or(call.get("target")).unwrap();
                // A proxy for plain connections would get the whole URL. There is none here.
                let target = target.as_str().unwrap();
                let target = target
                    .strip_prefix("http://fixture.invalid")
                    .unwrap_or(target);
                assert_eq!(address.path, target);
                sent += 1;
            }
            counts.push((name, sent, not_sent));
        }
        let expected = [
            ("url", 28, 40),
            ("endpoint", 192, 32),
            ("transport-wire", 24, 0),
            ("authority-wire", 12, 28),
        ];
        assert_eq!(counts, expected);
    }
}
