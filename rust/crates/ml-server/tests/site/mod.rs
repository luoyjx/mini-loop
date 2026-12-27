//! A server with real sessions behind it, and a client that talks to it over a socket.

// Every test file has its own copy of this module and uses a part of it.
#![allow(dead_code)]

#[path = "../../../ml-runtime/tests/support/mod.rs"]
pub mod support;

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ml_protocol::{CancelToken, Json, Style};
use ml_runtime::Runtime;
use ml_server::auth::Auth;
use ml_server::http::{Limits, Server};
use ml_server::routes::Api;

use support::LONG;

/// Those of the program.
pub const LIMITS: Limits = Limits {
    connections: 100,
    body: 10 * 1024 * 1024,
    patience: Duration::from_secs(30),
};

/// The callers of the recorded runs.
pub fn alice_and_bob() -> Auth {
    Auth::from_settings(Some("alice:token-a,bob:token-b"), None).unwrap()
}

/// A server that is running. It is stopped, and its sessions are, when this is dropped.
pub struct Site {
    pub runtime: Arc<Runtime>,
    pub address: SocketAddr,
    stop: CancelToken,
    thread: Option<JoinHandle<io::Result<()>>>,
}

impl Site {
    pub fn new(runtime: Runtime, auth: Auth) -> Site {
        Site::with(runtime, auth, LIMITS)
    }

    pub fn with(runtime: Runtime, auth: Auth, limits: Limits) -> Site {
        let runtime = Arc::new(runtime);
        let server = Server::bind("127.0.0.1:0".parse().unwrap(), limits).unwrap();
        let address = server.address();
        let api = Arc::new(Api::new(runtime.clone(), auth, address));
        let stop = CancelToken::new();
        let token = stop.clone();
        Site {
            runtime,
            address,
            stop,
            thread: Some(thread::spawn(move || server.run(api, &token, LONG))),
        }
    }

    /// Everybody is the same caller here.
    pub fn open(runtime: Runtime) -> Site {
        Site::new(runtime, Auth::default())
    }

    /// A connection that is used for nothing yet.
    pub fn connect(&self) -> Client {
        let socket = TcpStream::connect(self.address).unwrap();
        socket.set_nodelay(true).unwrap();
        socket.set_read_timeout(Some(LONG)).unwrap();
        socket.set_write_timeout(Some(LONG)).unwrap();
        Client(BufReader::new(socket))
    }

    /// Asks on a connection of its own.
    pub fn ask(&self, ask: Ask) -> Reply {
        let mut client = self.connect();
        client.send(&ask);
        client.reply(&ask.method)
    }

    /// Asks for a stream and returns it once its first lines are there.
    pub fn stream(&self, ask: Ask) -> Events {
        let mut client = self.connect();
        client.send(&ask);
        client.events()
    }

    /// Creates a session and returns its id.
    pub fn session(&self, token: &str, body: &str) -> String {
        let reply = self.ask(post("/sessions", body).token(token));
        assert_eq!(reply.status, 200, "{}", reply.text());
        reply.json().get("id").unwrap().as_str().unwrap().to_owned()
    }

    /// Stops it as the program does: the sessions end while the server still answers.
    pub fn stop(&mut self) {
        self.stop.cancel();
        self.runtime.stop();
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap().unwrap();
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.cancel();
        self.runtime.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A request.
#[derive(Clone, Debug)]
pub struct Ask {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

pub fn ask(method: &str, target: &str) -> Ask {
    Ask {
        method: method.to_owned(),
        target: target.to_owned(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

pub fn get(target: &str) -> Ask {
    ask("GET", target)
}

/// A request with this JSON text.
pub fn post(target: &str, body: &str) -> Ask {
    ask("POST", target).body("application/json", body)
}

impl Ask {
    pub fn header(mut self, name: &str, value: &str) -> Ask {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// Without a token, nothing is sent.
    pub fn token(self, token: &str) -> Ask {
        if token.is_empty() {
            self
        } else {
            self.header("Authorization", &format!("Bearer {token}"))
        }
    }

    pub fn body(mut self, content_type: &str, body: impl Into<Vec<u8>>) -> Ask {
        self.body = body.into();
        self.header("Content-Type", content_type)
    }

    /// The bytes on the wire. The host is `localhost` unless a header names another one.
    pub fn bytes(&self) -> Vec<u8> {
        let mut head = format!("{} {} HTTP/1.1\r\n", self.method, self.target);
        let names_host = |(name, _): &(String, String)| name.eq_ignore_ascii_case("host");
        if !self.headers.iter().any(names_host) {
            head.push_str("Host: localhost\r\n");
        }
        for (name, value) in &self.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if !self.body.is_empty() || self.method == "POST" {
            head.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        head.push_str("\r\n");
        [head.as_bytes(), &self.body].concat()
    }
}

/// An answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    /// The value of a header, whose name is given in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(other, _)| other == name);
        let value = found.next().map(|(_, value)| value.as_str());
        assert!(found.next().is_none(), "{name} is there twice");
        value
    }

    pub fn text(&self) -> &str {
        str::from_utf8(&self.body).unwrap()
    }

    pub fn json(&self) -> Json {
        Json::parse_bytes(&self.body).unwrap_or_else(|error| panic!("{error}: {}", self.text()))
    }

    /// What it says about an error.
    pub fn detail(&self) -> String {
        match self.json().get("detail") {
            Some(Json::Str(text)) => text.clone(),
            Some(other) => other.write(Style::PYTHON),
            None => panic!("no detail: {}", self.text()),
        }
    }
}

/// One connection.
pub struct Client(BufReader<TcpStream>);

impl Client {
    pub fn send(&mut self, ask: &Ask) {
        self.send_bytes(&ask.bytes());
    }

    pub fn send_bytes(&mut self, bytes: &[u8]) {
        self.0.get_mut().write_all(bytes).unwrap();
    }

    fn line(&mut self) -> String {
        let mut line = Vec::new();
        self.0.read_until(b'\n', &mut line).unwrap();
        let line = String::from_utf8(line).unwrap();
        let end = line.strip_suffix("\r\n");
        end.unwrap_or_else(|| panic!("the connection ended after {line:?}"))
            .to_owned()
    }

    fn head(&mut self) -> Reply {
        let status = self.line();
        let status = status.strip_prefix("HTTP/1.1 ").unwrap();
        let mut headers = Vec::new();
        loop {
            let line = self.line();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(": ").unwrap();
            headers.push((name.to_owned(), value.to_owned()));
        }
        Reply {
            status: status[..3].parse().unwrap(),
            headers,
            body: Vec::new(),
        }
    }

    /// The next piece of a stream; empty at its proper end, `None` if it was cut off.
    fn chunk(&mut self) -> Option<Vec<u8>> {
        let mut size = Vec::new();
        self.0.read_until(b'\n', &mut size).ok()?;
        let size = str::from_utf8(&size).unwrap().strip_suffix("\r\n")?;
        let size = usize::from_str_radix(size, 16).unwrap();
        let mut chunk = vec![0; size + 2];
        self.0.read_exact(&mut chunk).ok()?;
        assert_eq!(chunk.split_off(size), b"\r\n");
        Some(chunk)
    }

    /// The answer to a request with this method.
    pub fn reply(&mut self, method: &str) -> Reply {
        let mut reply = self.head();
        if method == "HEAD" {
            return reply;
        }
        if reply.header("transfer-encoding") == Some("chunked") {
            loop {
                let chunk = self.chunk().expect("the answer was cut off");
                if chunk.is_empty() {
                    return reply;
                }
                reply.body.extend(chunk);
            }
        }
        let length = reply.header("content-length").unwrap().parse().unwrap();
        reply.body = vec![0; length];
        self.0.read_exact(&mut reply.body).unwrap();
        reply
    }

    /// The answer, which is a stream.
    pub fn events(mut self) -> Events {
        let head = self.head();
        assert_eq!(head.status, 200, "{:?}", self.rest_of(&head));
        Events {
            client: self,
            head,
            pending: Vec::new(),
        }
    }

    fn rest_of(&mut self, head: &Reply) -> String {
        let length = head
            .header("content-length")
            .map_or(0, |length| length.parse().unwrap());
        let mut body = vec![0; length];
        self.0.read_exact(&mut body).unwrap();
        String::from_utf8_lossy(&body).into_owned()
    }

    /// Whether the server ends the connection without another byte.
    pub fn is_closed(&mut self) -> bool {
        let mut rest = Vec::new();
        let result = self.0.read_to_end(&mut rest);
        let is_over = |error: io::Error| error.kind() == io::ErrorKind::ConnectionReset;
        result.map_or_else(is_over, |_| true) && rest.is_empty()
    }

    /// Leaves without a word.
    pub fn leave(self) {
        let _ = self.0.get_ref().shutdown(Shutdown::Both);
    }
}

/// One event of a stream.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub id: Option<u64>,
    pub event: String,
    pub data: Json,
}

impl Event {
    /// What happened, whatever the frame is called.
    pub fn kind(&self) -> &str {
        self.data.get("type").and_then(Json::as_str).unwrap_or("")
    }

    /// Whether it only shows progress.
    pub fn is_progress(&self) -> bool {
        self.data.get("ephemeral") == Some(&Json::Bool(true))
    }
}

/// How a stream goes on.
#[derive(Debug, PartialEq)]
pub enum Next {
    Event(Event),
    /// The server has said everything.
    End,
    /// The connection is gone.
    Cut,
}

/// A stream of events.
pub struct Events {
    client: Client,
    pub head: Reply,
    pending: Vec<u8>,
}

impl Events {
    /// The next event or the end. Comments are skipped.
    pub fn next(&mut self) -> Next {
        loop {
            let end = self.pending.windows(4).position(|it| it == b"\r\n\r\n");
            let Some(end) = end else {
                match self.client.chunk() {
                    Some(chunk) if chunk.is_empty() => return Next::End,
                    Some(chunk) => self.pending.extend(chunk),
                    None => return Next::Cut,
                }
                continue;
            };
            let frame: Vec<u8> = self.pending.drain(..end + 4).collect();
            let frame = String::from_utf8(frame).unwrap();
            if frame.starts_with(':') {
                continue;
            }
            let (mut id, mut event, mut data) = (None, String::new(), Vec::new());
            for line in frame.trim_end().split("\r\n") {
                match line.split_once(": ").unwrap() {
                    ("id", value) => id = Some(value.parse().unwrap()),
                    ("event", value) => value.clone_into(&mut event),
                    ("data", value) => data.push(value.to_owned()),
                    other => panic!("{other:?}"),
                }
            }
            let data = Json::parse(&data.join("\n")).unwrap();
            return Next::Event(Event { id, event, data });
        }
    }

    /// The next event.
    pub fn event(&mut self) -> Event {
        match self.next() {
            Next::Event(event) => event,
            other => panic!("there is no other event: {other:?}"),
        }
    }

    /// Everything up to an event of this kind.
    pub fn until(&mut self, kind: &str) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            events.push(self.event());
            if events.last().unwrap().kind() == kind {
                return events;
            }
        }
    }

    /// Everything up to the proper end.
    pub fn rest(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            match self.next() {
                Next::Event(event) => events.push(event),
                Next::End => return events,
                Next::Cut => panic!("the stream was cut off after {events:?}"),
            }
        }
    }

    /// Leaves in the middle.
    pub fn leave(self) {
        self.client.leave();
    }
}

/// Names for what is another in every run: ids, directories, times and the process.
#[derive(Default)]
pub struct Names(Vec<(String, String)>);

impl Names {
    /// From now on `actual` is called `name`.
    pub fn call(&mut self, actual: &str, name: &str) {
        self.0.push((actual.to_owned(), name.to_owned()));
    }

    /// `text` with the names.
    pub fn in_text(&self, text: &str) -> String {
        self.0.iter().fold(text.to_owned(), |text, (actual, name)| {
            text.replace(actual, name)
        })
    }

    /// `text` with what the names stand for.
    pub fn resolve(&self, text: &str) -> String {
        self.0.iter().fold(text.to_owned(), |text, (actual, name)| {
            text.replace(name, actual)
        })
    }

    /// `value` with the names, and without times.
    pub fn in_json(&self, value: &Json) -> Json {
        match value {
            Json::Str(text) => self.in_text(text).into(),
            Json::Array(items) => items.iter().map(|item| self.in_json(item)).collect(),
            Json::Object(fields) => {
                let fields = fields.iter().map(|(key, value)| {
                    let value = match key {
                        "created_at" | "pid" | "started_at" | "uptime_s" => 0.into(),
                        "build" => "test-build".into(),
                        _ => self.in_json(value),
                    };
                    (key.to_owned(), value)
                });
                Json::Object(fields.collect())
            }
            other => other.clone(),
        }
    }
}
