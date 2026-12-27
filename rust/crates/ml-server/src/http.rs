//! An HTTP/1.1 server with one thread for each connection.
//!
//! It knows nothing about sessions. It reads a request whole, within limits, and writes a
//! response, which may be a stream.

use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use ml_protocol::{CancelToken, Json, Slots, Style, clock, object};

use crate::connection::{Shared, watch};
use crate::date;
use crate::input::unescape;

/// How many clients at a time are told that there are too many. Further ones are cut off.
const REFUSALS: usize = 16;

/// How long the server waits before it tries again to accept a connection.
const PAUSE: Duration = Duration::from_millis(50);

/// How much a client may ask for.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Connections at the same time, at least one. Further ones are answered with 503.
    pub connections: usize,
    /// Bytes of a request body. A longer one is answered with 413, before it is read.
    pub body: usize,
    /// How long a client may take to send a request, and to take a piece of a response.
    /// Also how long a connection may be idle.
    pub patience: Duration,
}

/// A request.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    /// `GET`, `POST` and so on.
    pub method: String,
    /// The path and the query as the client sent them.
    pub target: String,
    /// The path as the client sent it, still percent-encoded, without the query.
    pub path: String,
    /// The names and values of the query, decoded, in order.
    pub query: Vec<(String, String)>,
    /// The names, in lower case, and values of the headers, in order.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Request {
    /// The first header of this name, which is given in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut headers = self.headers.iter();
        headers
            .find(|(other, _)| other == name)
            .map(|(_, value)| value.as_str())
    }

    /// The last query parameter of this name.
    pub fn query(&self, name: &str) -> Option<&str> {
        let mut query = self.query.iter().rev();
        query
            .find(|(other, _)| other == name)
            .map(|(_, value)| value.as_str())
    }

    /// The parts of the path between its slashes, decoded. A path that ends in a slash
    /// has an empty last part, and so has `/`.
    ///
    /// `None` if a part is not text, or holds an encoded slash or NUL: such a part looks
    /// like something else to whoever decodes the path first and splits it afterwards.
    pub fn segments(&self) -> Option<Vec<String>> {
        let parts = self.path.strip_prefix('/')?.split('/');
        parts
            .map(|part| match unescape(part) {
                (bytes, true) => String::from_utf8(bytes)
                    .ok()
                    .filter(|text| !text.contains(['/', '\0'])),
                (_, false) => None,
            })
            .collect()
    }
}

/// Writes a stream to a client. Every call ends with an error once the client is gone.
pub trait Sink {
    /// Sends these bytes now.
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;
}

/// Produces a stream, on the thread of the connection. It ends when this returns.
///
/// The token is cancelled when the server stops or the client is gone. If this returns an
/// error or panics, the stream does not get a proper end, which a client of HTTP/1.1 notices.
pub type Stream = Box<dyn FnOnce(&mut dyn Sink, &CancelToken) -> io::Result<()> + Send>;

/// What a response consists of after its headers.
pub enum Body {
    /// These bytes.
    Bytes(Vec<u8>),
    /// Whatever the function sends. It is not called if the client wants only the headers, or
    /// has left already.
    Stream(Stream),
}

/// A response.
pub struct Response {
    /// The status.
    pub status: u16,
    /// Headers besides those that the server adds itself: `date`, `content-length`,
    /// `transfer-encoding` and `connection`. With one of these, or with a control character
    /// in a value, the client gets a 500 instead.
    pub headers: Vec<(&'static str, String)>,
    /// The body.
    pub body: Body,
}

impl Response {
    /// Bytes of the given type.
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status,
            headers: vec![("content-type", content_type.to_owned())],
            body: Body::Bytes(body.into()),
        }
    }

    /// A JSON document, written as the Python server writes it.
    pub fn json(status: u16, value: &Json) -> Response {
        Response::new(status, "application/json", value.write(Style::COMPACT))
    }

    /// `{"detail": detail}`, which is how every error looks.
    pub fn error(status: u16, detail: impl Into<Json>) -> Response {
        Response::json(status, &object! {"detail" => detail}.into())
    }

    /// A stream of server-sent events.
    pub fn events(stream: Stream) -> Response {
        let response = Response {
            status: 200,
            headers: Vec::new(),
            body: Body::Stream(stream),
        };
        response
            .header("content-type", "text/event-stream; charset=utf-8")
            .header("cache-control", "no-store")
            // Asks a proxy not to collect the events and pass them on in batches.
            .header("x-accel-buffering", "no")
    }

    /// The same response with one more header.
    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Response {
        self.headers.push((name, value.into()));
        self
    }
}

/// One server-sent event, ready to be sent.
pub fn event_frame(id: Option<u64>, event: &str, data: &str) -> Vec<u8> {
    let mut frame = id.map_or_else(String::new, |id| format!("id: {id}\r\n"));
    let event = event.replace(['\r', '\n'], "");
    frame.push_str(&format!("event: {event}\r\n"));
    for line in data.replace("\r\n", "\n").split(['\r', '\n']) {
        frame.push_str(&format!("data: {line}\r\n"));
    }
    frame.push_str("\r\n");
    frame.into_bytes()
}

/// A comment that keeps a quiet stream open and finds out whether the client is still there.
pub fn ping_frame() -> Vec<u8> {
    format!(": ping - {}\r\n\r\n", date::precise(clock::now())).into_bytes()
}

/// Answers requests.
pub trait Handler: Send + Sync {
    /// Answers one. Runs on the thread of the connection and may take as long as it needs.
    /// If it panics, the client gets a 500 and the server goes on.
    fn handle(&self, request: &Request) -> Response;
}

/// A server that listens but does not answer yet.
pub struct Server {
    listener: TcpListener,
    address: SocketAddr,
    limits: Limits,
}

impl Server {
    /// Listens on `address`; port 0 picks a free one.
    pub fn bind(address: SocketAddr, limits: Limits) -> io::Result<Server> {
        let listener = TcpListener::bind(address)?;
        let address = listener.local_addr()?;
        Ok(Server {
            listener,
            address,
            limits,
        })
    }

    /// Where it listens.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Answers requests until `stop` is cancelled. Then it takes no more connections, tells
    /// the streams to end, gives the requests under way up to `grace`, and returns.
    ///
    /// Whoever has not finished by then loses the connection. A handler that is still
    /// running goes on, but nobody receives its answer.
    pub fn run(
        self,
        handler: Arc<dyn Handler>,
        stop: &CancelToken,
        grace: Duration,
    ) -> io::Result<()> {
        let cut = CancelToken::new();
        let (streams, watched) = mpsc::channel();
        let shared = Shared {
            handler,
            limits: self.limits,
            stop: stop.clone(),
            cut: cut.clone(),
            streams,
        };
        // All other threads have a sender of streams. So the one that watches the streams is
        // the last to end, and this one waits for it.
        let (working, end) = mpsc::channel::<()>();
        spawn("http watch", move || {
            watch(&watched);
            drop(working);
        })?;
        let spare = self.listener.try_clone()?;
        spawn("http accept", move || accept(self.listener, &shared))?;

        let _ = stop.wait(Duration::MAX);
        // The thread that waits for connections is woken by one. This needs a descriptor,
        // also if the clients have used up all others.
        drop(spare);
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(100));
        let _ = end.recv_timeout(grace);
        cut.cancel();
        Ok(())
    }
}

/// Takes connections, each on a thread of its own, until the server stops.
fn accept(listener: TcpListener, shared: &Shared) {
    let places = Slots::new(shared.limits.connections);
    let refusals = Slots::new(REFUSALS);
    while !shared.stop.is_cancelled() {
        let Ok((socket, _)) = listener.accept() else {
            // The client has left already, or there is no descriptor. Both will pass.
            let _ = shared.stop.wait(PAUSE);
            continue;
        };
        let place = places.try_acquire();
        let has_place = place.is_some();
        let Some(place) = place.or_else(|| refusals.try_acquire()) else {
            continue;
        };
        let shared = shared.clone();
        // Without a thread the socket is closed, and that tells the client.
        let _ = spawn("http connection", move || {
            shared.serve(socket, has_place);
            drop((shared, place));
        });
    }
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let thread = thread::Builder::new().name(name.to_owned());
    thread.spawn(work).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};

    /// The expected frames are those of sse-starlette.
    #[test]
    fn an_event_cannot_be_mistaken_for_two() {
        for (id, event, data, frame) in [
            (
                Some(7),
                "status",
                r#"{"a": 1}"#,
                "id: 7\nevent: status\ndata: {\"a\": 1}\n\n",
            ),
            (None, "gap", "", "event: gap\ndata: \n\n"),
            (
                Some(u64::MAX),
                "a\r\nb\rc\nd",
                "one\ntwo\r\nthree\rfour\n",
                "id: 18446744073709551615\nevent: abcd\n\
                 data: one\ndata: two\ndata: three\ndata: four\ndata: \n\n",
            ),
            (
                Some(1),
                "x",
                "\r\r\n\n",
                "id: 1\nevent: x\ndata: \ndata: \ndata: \ndata: \n\n",
            ),
            // Not a line end to a browser.
            (
                Some(1),
                "x",
                "中\u{2028}\u{85}",
                "id: 1\nevent: x\ndata: 中\u{2028}\u{85}\n\n",
            ),
        ] {
            let sent = event_frame(id, event, data);
            assert_eq!(
                String::from_utf8(sent).unwrap(),
                frame.replace('\n', "\r\n")
            );
        }
    }

    #[test]
    fn a_ping_is_a_comment_with_the_time() {
        let ping = String::from_utf8(ping_frame()).unwrap();
        let time = ping
            .strip_prefix(": ping - ")
            .and_then(|it| it.strip_suffix("\r\n\r\n"));
        let pattern = "0000-00-00 00:00:00.000000+00:00";
        let digits = |text: &str| text.replace(|it: char| it.is_ascii_digit(), "0");
        assert_eq!(time.map(digits).as_deref(), Some(pattern));
    }

    #[test]
    fn json_is_written_as_fastapi_does() {
        let bytes = |response: Response| {
            assert_eq!(
                response.headers,
                [("content-type", "application/json".to_owned())]
            );
            match response.body {
                Body::Bytes(bytes) => String::from_utf8(bytes).unwrap(),
                Body::Stream(_) => panic!("this is a stream"),
            }
        };
        let detail = bytes(Response::error(400, "中 \"q\" \\ / \u{2028} \u{7f} \u{1}"));
        assert_eq!(
            detail,
            "{\"detail\":\"中 \\\"q\\\" \\\\ / \u{2028} \u{7f} \\u0001\"}"
        );
        let mixed = r#"{"a": [1, 2.0, null, true], "b": {}}"#;
        let written = bytes(Response::json(200, &Json::parse(mixed).unwrap()));
        assert_eq!(written, mixed.replace(' ', ""));
        // The recorded errors, by the byte.
        let contract = fixture("webui");
        let mut count = 0;
        for case in contract.list("cases") {
            if let Some(body) = case.at("body").as_str().filter(|body| !body.is_empty()) {
                let parsed = Json::parse(body).unwrap();
                assert_eq!(bytes(Response::error(400, parsed.at("detail"))), body);
                count += 1;
            }
        }
        assert_eq!(count, 8);
    }

    #[test]
    fn a_path_is_split_before_it_is_decoded() {
        let segments = |path: &str| {
            let request = Request {
                method: "GET".to_owned(),
                target: path.to_owned(),
                path: path.to_owned(),
                query: Vec::new(),
                headers: Vec::new(),
                body: Vec::new(),
            };
            request.segments().map(|parts| parts.join("|"))
        };
        for (path, parts) in [
            ("/", ""),
            ("//", "|"),
            ("/ui", "ui"),
            ("/ui/", "ui|"),
            ("//ui", "|ui"),
            ("/sessions/a%20b+c/events", "sessions|a b+c|events"),
            ("/sessions/%E4%B8%AD%25", "sessions|中%"),
            ("/sessions/../x/%2e%2E", "sessions|..|x|.."),
        ] {
            assert_eq!(segments(path).as_deref(), Some(parts), "{path}");
        }
        for path in [
            "", "ui", "/a%2Fb", "/a%2fb", "/%00", "/%FF", "/%E4%B8", "/%", "/%4", "/%zz",
        ] {
            assert_eq!(segments(path), None, "{path}");
        }
    }

    #[test]
    fn the_first_header_and_the_last_parameter_count() {
        let pairs = || {
            let pairs = [("a", "1"), ("b", "2"), ("a", "3")];
            pairs
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .to_vec()
        };
        let request = Request {
            method: "GET".to_owned(),
            target: "/".to_owned(),
            path: "/".to_owned(),
            query: pairs(),
            headers: pairs(),
            body: Vec::new(),
        };
        assert_eq!(
            (request.header("a"), request.header("A")),
            (Some("1"), None)
        );
        assert_eq!((request.query("a"), request.query("c")), (Some("3"), None));
    }
}
