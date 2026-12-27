//! Talks to the server over sockets, as good and bad clients do.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::{env, fs, iter};

use ml_contracts::{Expect, fixture};
use ml_protocol::{CancelToken, Json, Style, object, sha256};
use ml_server::auth::Auth;
use ml_server::http::{Body, Handler, Limits, Request, Response, Server, event_frame, ping_frame};
use ml_server::page;

/// Longer than anything here takes. What waits for so long fails instead of hanging.
const LONG: Duration = Duration::from_secs(20);

const LIMITS: Limits = Limits {
    connections: 50,
    body: 1000,
    patience: LONG,
};

/// Short enough to wait for, and long enough for a busy machine to be on time.
const IMPATIENT: Limits = Limits {
    patience: Duration::from_millis(400),
    ..LIMITS
};

struct Answers<F>(F);

impl<F: Fn(&Request) -> Response + Send + Sync> Handler for Answers<F> {
    fn handle(&self, request: &Request) -> Response {
        (self.0)(request)
    }
}

/// A server that is running, and is stopped when this is dropped.
struct Running {
    address: SocketAddr,
    stop: CancelToken,
    thread: Option<JoinHandle<io::Result<()>>>,
}

impl Running {
    fn new(
        limits: Limits,
        handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
    ) -> Running {
        Running::on("127.0.0.1:0", limits, LONG, handler)
    }

    fn on(
        address: &str,
        limits: Limits,
        grace: Duration,
        handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
    ) -> Running {
        let server = Server::bind(address.parse().unwrap(), limits).unwrap();
        let address = server.address();
        let stop = CancelToken::new();
        let token = stop.clone();
        let run = move || server.run(Arc::new(Answers(handler)), &token, grace);
        Running {
            address,
            stop,
            thread: Some(thread::spawn(run)),
        }
    }

    fn connect(&self) -> Client {
        let socket = TcpStream::connect(self.address).unwrap();
        socket.set_nodelay(true).unwrap();
        socket.set_read_timeout(Some(LONG)).unwrap();
        socket.set_write_timeout(Some(LONG)).unwrap();
        Client(BufReader::new(socket))
    }

    /// Sends this on a connection of its own and returns everything that comes back.
    fn talk(&self, bytes: impl AsRef<[u8]>) -> String {
        let mut client = self.connect();
        client.send(bytes);
        client.rest()
    }

    /// Stops the server and returns how long that took.
    fn stop(&mut self) -> Duration {
        let start = Instant::now();
        self.stop.cancel();
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap().unwrap();
        }
        start.elapsed()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Client(BufReader<TcpStream>);

#[derive(Debug, PartialEq)]
struct Answer {
    status: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Answer {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).map_or("", String::as_str)
    }

    fn text(&self) -> &str {
        str::from_utf8(&self.body).unwrap()
    }
}

impl Client {
    fn send(&mut self, bytes: impl AsRef<[u8]>) {
        self.0.get_mut().write_all(bytes.as_ref()).unwrap();
    }

    /// Tells the server that nothing more will come.
    fn end(&mut self) {
        self.0.get_mut().shutdown(Shutdown::Write).unwrap();
    }

    fn line(&mut self) -> String {
        let mut line = Vec::new();
        self.0.read_until(b'\n', &mut line).unwrap();
        let line = String::from_utf8(line).unwrap();
        line.strip_suffix("\r\n").unwrap().to_owned()
    }

    /// The first lines of the next answer.
    fn head(&mut self) -> Answer {
        let status = self.line();
        let lines = iter::from_fn(|| Some(self.line()).filter(|line| !line.is_empty()));
        let headers = lines.map(|line| {
            let (name, value) = line.split_once(": ").unwrap();
            (name.to_owned(), value.to_owned())
        });
        Answer {
            status: status.strip_prefix("HTTP/1.1 ").unwrap().to_owned(),
            headers: headers.collect(),
            body: Vec::new(),
        }
    }

    fn take(&mut self, count: usize) -> Vec<u8> {
        let mut bytes = vec![0; count];
        self.0.read_exact(&mut bytes).unwrap();
        bytes
    }

    /// The next piece of a stream, which is empty at the end.
    fn chunk(&mut self) -> Vec<u8> {
        let size = usize::from_str_radix(&self.line(), 16).unwrap();
        let chunk = self.take(size);
        assert_eq!(self.take(2), b"\r\n");
        chunk
    }

    /// The next answer.
    fn answer(&mut self) -> Answer {
        let mut answer = self.head();
        if answer.header("transfer-encoding") == "chunked" {
            let chunks = iter::from_fn(|| Some(self.chunk()).filter(|chunk| !chunk.is_empty()));
            answer.body = chunks.flatten().collect();
        } else {
            let length = answer.header("content-length").parse().unwrap();
            answer.body = self.take(length);
        }
        answer
    }

    /// Everything until the server ends the connection. A reset is an error.
    fn rest(&mut self) -> String {
        let mut rest = Vec::new();
        self.0.read_to_end(&mut rest).unwrap();
        String::from_utf8(rest).unwrap()
    }

    /// Whether the server ends the connection without another byte.
    fn is_cut(&mut self) -> bool {
        let mut rest = Vec::new();
        let result = self.0.read_to_end(&mut rest);
        let is_over = |error: io::Error| error.kind() == io::ErrorKind::ConnectionReset;
        result.map_or_else(is_over, |_| true) && rest.is_empty()
    }
}

/// Answers with what it was asked.
fn echo(request: &Request) -> Response {
    let Request { method, path, .. } = request;
    let (query, body) = (&request.query, request.body.escape_ascii());
    let text = format!("{method} {path} {query:?} {body}");
    Response::new(200, "text/plain", text)
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n")
}

fn post(headers: &str, body: &str) -> String {
    format!("POST / HTTP/1.1\r\nHost: localhost\r\n{headers}\r\n{body}")
}

/// Numbers that look random and are the same every time.
fn randomness(mut state: u64) -> impl FnMut(usize) -> usize {
    move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % below as u64).unwrap()
    }
}

/// Waits for something that a thread of the server is about to do.
fn eventually(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < LONG, "never: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Requests of every kind, and what [`echo`] answers.
const REQUESTS: [(&str, &str); 4] = [
    (
        "GET /a%20b?limit=1&x=%E4%B8%AD HTTP/1.1\r\nHost: localhost:8000\r\n\r\n",
        r#"GET /a%20b [("limit", "1"), ("x", "中")] "#,
    ),
    (
        "POST /b HTTP/1.1\r\nHost: x\r\nContent-Length: 12\r\n\r\n{\"system\":1}",
        r#"POST /b [] {\"system\":1}"#,
    ),
    (
        "PUT /c HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n\
         5;a=b\r\n0\r\n\r\n\r\nA\r\n0123456789\r\n0\r\nTrailer: x\r\n\r\n",
        r"PUT /c [] 0\r\n\r\n0123456789",
    ),
    (
        "\r\nDELETE / HTTP/1.1\r\nhost:x\r\nX-Empty:\r\nCookie: \t caf\u{e9}=1 \r\n\r\n",
        "DELETE / [] ",
    ),
];

#[test]
fn a_request_gets_its_answer() {
    let server = Running::new(LIMITS, echo);
    let mut client = server.connect();
    for (request, expected) in REQUESTS {
        client.send(request);
        let answer = client.answer();
        assert_eq!(
            (answer.status.as_str(), answer.text()),
            ("200 OK", expected)
        );
        assert_eq!(answer.header("connection"), "keep-alive");
        assert_eq!(answer.header("content-type"), "text/plain");
        let date = answer.header("date");
        assert!(date.len() == 29 && date.ends_with(" GMT"), "{date}");
    }
    // The client decides when it is over.
    client.send("GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    assert_eq!(client.answer().header("connection"), "close");
    assert!(client.is_cut());
}

#[test]
fn it_does_not_matter_where_a_request_is_cut() {
    let server = Running::new(LIMITS, echo);
    let mut client = server.connect();
    for (request, expected) in REQUESTS {
        for cut in 0..=request.len() {
            let (first, rest) = request.as_bytes().split_at(cut);
            client.send(first);
            client.send(rest);
            assert_eq!(client.answer().text(), expected, "cut at {cut}");
        }
    }
}

#[test]
fn a_client_that_leaves_early_has_asked_for_nothing() {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let server = Running::new(LIMITS, move |request| {
        count.fetch_add(1, Ordering::SeqCst);
        echo(request)
    });
    for (request, _) in REQUESTS {
        for cut in 0..request.len() {
            let mut client = server.connect();
            client.send(&request.as_bytes()[..cut]);
            client.end();
            assert_eq!(client.rest(), "", "cut at {cut}");
        }
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    // A client that has said everything may close its side before it gets the answer.
    let mut client = server.connect();
    client.send(get("/"));
    client.end();
    assert_eq!(client.answer().text(), "GET / [] ");
    assert!(client.is_cut());
}

#[test]
fn requests_in_one_packet_are_answered_in_order() {
    let server = Running::new(LIMITS, echo);
    let mut client = server.connect();
    let all = REQUESTS.map(|(request, _)| request).concat().repeat(50);
    client.send(all);
    for (_, expected) in iter::repeat_n(REQUESTS, 50).flatten() {
        assert_eq!(client.answer().text(), expected);
    }
    // Whatever follows something that is not a request is not looked at.
    client.send(format!("{}nonsense\r\n\r\n{0}", get("/a")));
    assert_eq!(client.answer().text(), "GET /a [] ");
    let answer = client.answer();
    assert_eq!(answer.status, "400 Bad Request");
    assert_eq!(answer.header("connection"), "close");
    assert_eq!(answer.header("content-type"), "text/plain; charset=utf-8");
    assert_eq!(answer.text(), "Invalid HTTP request received.");
    assert!(client.is_cut());
}

#[test]
fn requests_that_could_be_read_in_two_ways_are_refused() {
    let server = Running::new(LIMITS, |_| panic!("this must not be answered"));
    for request in [
        "GET / HTTP/1.1\n\n".to_owned(),
        "GET / HTTP/1.1\r\nHost: x\r\n folded\r\n\r\n".to_owned(),
        "GET / HTTP/1.1\r\nHost : x\r\n\r\n".to_owned(),
        "GET / HTTP/1.1\r\nHost: \0\r\n\r\n".to_owned(),
        "GET / HTTP/1.1\r\n\r\n".to_owned(),
        get("/%zz"),
        post(
            "Content-Length: 1\r\nTransfer-Encoding: chunked\r\n",
            "0\r\n\r\n",
        ),
        post("Content-Length: 1\r\nContent-Length: 1\r\n", "1"),
        post("Content-Length: +1\r\n", "1"),
        post("Transfer-Encoding: chunked\r\n", "1\r\nab0\r\n\r\n"),
    ] {
        // Also what follows: it might be a request that somebody has hidden there.
        let answer = server.talk(request.clone() + &get("/hidden"));
        assert!(
            answer.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{request:?}: {answer}"
        );
        assert_eq!(answer.matches("HTTP/1.1").count(), 1, "{answer}");
    }
}

#[test]
fn a_head_that_is_too_long_is_refused() {
    let server = Running::new(LIMITS, echo);
    let request = |length: usize| {
        let start = "GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\nA: ";
        format!("{start}{}\r\n\r\n", "a".repeat(length - start.len() - 4))
    };
    let most = 64 * 1024;
    for (length, status) in [
        (most - 1, "200 OK"),
        (most, "200 OK"),
        (most + 1, "431 Request Header Fields Too Large"),
        (most * 50, "431 Request Header Fields Too Large"),
    ] {
        let answer = server.talk(request(length));
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}\r\n")),
            "{length}: {answer}"
        );
    }
}

#[test]
fn a_body_that_is_too_long_is_refused_before_it_is_read() {
    let server = Running::new(LIMITS, |request| {
        Response::new(200, "text/plain", request.body.len().to_string())
    });
    let whole = |length: usize| {
        let headers = format!("Content-Length: {length}\r\n");
        post(&headers, &"a".repeat(length))
    };
    let chunked = |length: usize| {
        let chunks = format!(
            "{:x}\r\n{}\r\n1\r\na\r\n0\r\n\r\n",
            length - 1,
            "a".repeat(length - 1)
        );
        post("Transfer-Encoding: chunked\r\n", &chunks)
    };
    let mut client = server.connect();
    for length in [LIMITS.body - 1, LIMITS.body] {
        for request in [whole(length), chunked(length)] {
            client.send(request);
            assert_eq!(client.answer().text(), length.to_string());
        }
    }
    let too_long = LIMITS.body + 1;
    let nothing_of_it = post(&format!("Content-Length: {too_long}\r\n"), "");
    let only_the_size = post(
        "Transfer-Encoding: chunked\r\n",
        &format!("{too_long:x}\r\n"),
    );
    let waiting = nothing_of_it.replace("Host:", "Expect: 100-continue\r\nHost:");
    for request in [
        whole(too_long),
        chunked(too_long),
        nothing_of_it,
        only_the_size,
        waiting,
    ] {
        let mut client = server.connect();
        client.send(&request);
        let answer = client.answer();
        assert_eq!(answer.status, "413 Request Entity Too Large", "{request}");
        assert_eq!(answer.header("content-type"), "application/json");
        assert_eq!(answer.text(), r#"{"detail": "request body too large"}"#);
        assert_eq!(answer.header("connection"), "close");
    }
}

#[test]
fn a_client_that_sends_everything_first_sees_the_refusal() {
    let server = Running::new(LIMITS, echo);
    // More than the system keeps for a server that does not read it.
    let much = "a".repeat(20_000_000);
    let chunks = format!("{:x}\r\n{much}\r\n0\r\n\r\n", much.len());
    for request in [
        post(&format!("Content-Length: {}\r\n", much.len()), &much),
        post("Transfer-Encoding: chunked\r\n", &chunks),
    ] {
        let mut client = server.connect();
        client.send(request);
        assert_eq!(client.answer().status, "413 Request Entity Too Large");
        client.end();
        assert_eq!(client.rest(), "");
    }
    // Also if it closes its side before it looks for the answer.
    for request in [
        post("Content-Length: 5000\r\n", &much[..5000]),
        post("Content-Length: x\r\n", &much[..300_000]),
    ] {
        let mut client = server.connect();
        client.send(request);
        client.end();
        let status = client.answer().status;
        assert!(status.starts_with("4"), "{status}");
        assert_eq!(client.rest(), "");
    }
    // If the length is wrong, the rest is the next request, and not a good one.
    let mut client = server.connect();
    client.send(post("Content-Length: 5\r\n", &much));
    assert_eq!(client.answer().text(), "POST / [] aaaaa");
    assert_eq!(
        client.answer().status,
        "431 Request Header Fields Too Large"
    );
}

#[test]
fn a_client_is_told_when_to_send_the_body() {
    let server = Running::new(LIMITS, echo);
    let mut client = server.connect();
    for (headers, body) in [
        ("Content-Length: 3\r\n", "abc"),
        ("Transfer-Encoding: chunked\r\n", "3\r\nabc\r\n0\r\n\r\n"),
    ] {
        client.send(post(&format!("{headers}Expect: 100-continue\r\n"), ""));
        assert_eq!(
            (client.line().as_str(), client.line().as_str()),
            ("HTTP/1.1 100 Continue", "")
        );
        client.send(body);
        assert_eq!(client.answer().text(), "POST / [] abc");
    }
    // Some clients do not wait, and must not be confused by an answer that they do not need.
    client.send(post("Expect: 100-continue\r\nContent-Length: 0\r\n", ""));
    assert_eq!(client.answer().status, "200 OK");
}

#[test]
fn whoever_wants_only_the_headers_gets_no_body() {
    let server = Running::new(LIMITS, |request| match request.path.as_str() {
        "/stream" => Response::events(Box::new(|_, _| panic!("nobody wants this"))),
        _ => echo(request),
    });
    let mut client = server.connect();
    client.send("HEAD / HTTP/1.1\r\nHost: x\r\n\r\nHEAD /stream HTTP/1.1\r\nHost: x\r\n\r\n");
    client.send(get("/next"));
    let head = client.head();
    assert_eq!(
        (head.status.as_str(), head.header("content-length")),
        ("200 OK", "10")
    );
    assert_eq!(client.head().header("transfer-encoding"), "chunked");
    assert_eq!(client.answer().text(), "GET /next [] ");
}

#[test]
fn an_old_client_gets_what_it_understands() {
    let server = Running::new(LIMITS, |request| match request.path.as_str() {
        "/stream" => Response::events(Box::new(|sink, _| {
            sink.send(b"one")?;
            sink.send(b"")?;
            sink.send(b"two")
        })),
        _ => echo(request),
    });
    let answer = server.talk("GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\n");
    assert!(answer.contains("\r\ncontent-length: 9\r\nconnection: close\r\n\r\nGET / [] "));
    let answer = server.talk("GET /stream HTTP/1.0\r\n\r\n");
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    assert!(
        !head.contains("transfer-encoding") && !head.contains("content-length"),
        "{head}"
    );
    assert!(head.ends_with("connection: close"), "{head}");
    assert_eq!(body, "onetwo");
}

#[test]
fn a_stream_arrives_while_it_is_made() {
    let (go_on, wait) = mpsc::channel::<()>();
    let wait = Arc::new(Mutex::new(wait));
    let server = Running::new(LIMITS, move |request| {
        if request.path != "/stream" {
            return echo(request);
        }
        let wait = wait.clone();
        Response::events(Box::new(move |sink, token| {
            for id in 1..=3 {
                sink.send(&event_frame(Some(id), "step", "x"))?;
                sink.send(b"")?;
                wait.lock().unwrap().recv().unwrap();
            }
            assert!(!token.is_cancelled());
            Ok(())
        }))
    });
    let mut client = server.connect();
    client.send(get("/stream"));
    let head = client.head();
    assert_eq!(
        head.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(head.header("cache-control"), "no-store");
    assert_eq!(head.header("x-accel-buffering"), "no");
    for id in 1..=3 {
        // The next one is not made before this one is here.
        assert_eq!(client.chunk(), event_frame(Some(id), "step", "x"));
        go_on.send(()).unwrap();
    }
    assert_eq!(client.chunk(), b"");
    // The connection is as good as new.
    client.send(get("/after"));
    assert_eq!(client.answer().text(), "GET /after [] ");
}

#[test]
fn a_failure_is_an_answer_or_a_cut() {
    let server = Running::new(LIMITS, |request| match request.path.as_str() {
        "/panic" => panic!("a handler fails, as it is meant to in this test"),
        "/stream" => Response::events(Box::new(|sink, _| {
            sink.send(b"one")?;
            panic!("a stream fails, as it is meant to in this test")
        })),
        "/error" => Response::events(Box::new(|sink, _| {
            sink.send(b"one")?;
            Err(io::Error::other("no more"))
        })),
        _ => echo(request),
    });
    let mut client = server.connect();
    client.send(get("/panic") + &get("/after"));
    let answer = client.answer();
    assert_eq!(answer.status, "500 Internal Server Error");
    assert_eq!(answer.text(), "Internal Server Error");
    assert_eq!(client.answer().text(), "GET /after [] ");
    for path in ["/stream", "/error"] {
        let answer = server.talk(get(path) + &get("/after"));
        assert!(
            answer.ends_with("\r\n\r\n3\r\none\r\n"),
            "there is more: {answer}"
        );
    }
}

#[test]
fn a_header_cannot_split_an_answer() {
    let server = Running::new(LIMITS, |request| {
        let value = request.query("value").unwrap_or_default();
        let name = match request.path.as_str() {
            "/length" => "Content-Length",
            "/coding" => "transfer-encoding",
            "/connection" => "Connection",
            "/date" => "date",
            _ => "x-name",
        };
        let stream = request.query("stream").map(|_| -> Response {
            Response::events(Box::new(|_, _| panic!("this must not begin")))
        });
        let response = stream.unwrap_or_else(|| Response::error(200, "fine"));
        response.header(name, value)
    });
    let mut client = server.connect();
    client.send(get("/?value=a%20%22b%22;%E4%B8%AD"));
    assert_eq!(client.answer().header("x-name"), "a \"b\";中");
    for request in [
        "/?value=a%0D%0Ab:%20c",
        "/?value=a%0Ab:%20c",
        "/?value=a%0Db",
        "/?value=%0D%0A%0D%0AHTTP/1.1%20200%20OK",
        "/?value=a%00b",
        "/?value=a%C2%85b",
        "/?stream&value=a%0D%0A",
        "/length?value=5",
        "/coding?value=chunked",
        "/connection?value=close",
        "/date?value=now",
    ] {
        client.send(get(request));
        let answer = client.answer();
        assert_eq!(answer.status, "500 Internal Server Error", "{request}");
        let names: Vec<_> = answer.headers.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            ["connection", "content-length", "content-type", "date"]
        );
    }
}

#[test]
fn a_silent_or_slow_client_is_given_up() {
    let server = Running::new(IMPATIENT, echo);
    let timed = |talk: &dyn Fn(&mut Client) -> String| {
        let mut client = server.connect();
        let start = Instant::now();
        let answer = talk(&mut client);
        let time = start.elapsed();
        assert!(time >= IMPATIENT.patience, "gave up after {time:?}");
        assert!(time < IMPATIENT.patience * 10, "gave up after {time:?}");
        answer
    };
    // Whoever has asked for nothing gets no answer.
    assert_eq!(timed(&|client| client.rest()), "");
    let once_more = timed(&|client| {
        client.send(get("/"));
        client.answer();
        client.rest()
    });
    assert_eq!(once_more, "");
    let late = "HTTP/1.1 408 Request Timeout\r\n";
    for start in [
        "G",
        "\r\n",
        "GET / HTTP/1.1\r\n",
        &post("Content-Length: 2\r\n", "a"),
    ] {
        let answer = timed(&|client| {
            client.send(start);
            client.rest()
        });
        assert!(answer.starts_with(late), "{start:?}: {answer}");
    }
    // To send a little from time to time does not help.
    let answer = timed(&|client| {
        client.send("GET / HTTP/1.1\r\nHost: x\r\nA: ");
        let mut writer = client.0.get_ref().try_clone().unwrap();
        thread::scope(|scope| {
            let trickle = scope.spawn(move || {
                while writer.write_all(b"a").is_ok() {
                    thread::sleep(Duration::from_millis(5));
                }
            });
            let answer = client.answer().status;
            // Reads the end, and then nothing listens to the other thread any more.
            assert!(client.is_cut());
            client.0.get_ref().shutdown(Shutdown::Both).ok();
            trickle.join().unwrap();
            answer
        })
    });
    assert_eq!(answer, "408 Request Timeout");
}

#[test]
fn a_client_that_is_slow_but_in_time_is_served() {
    let server = Running::new(LIMITS, echo);
    let mut client = server.connect();
    let (request, expected) = REQUESTS[1];
    for byte in request.as_bytes().chunks(1) {
        client.send(byte);
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(client.answer().text(), expected);
}

#[test]
fn only_the_client_has_to_hurry() {
    const MUCH: usize = 50_000_000;
    let long = IMPATIENT.patience * 2;
    let server = Running::new(IMPATIENT, move |request| match request.path.as_str() {
        "/stream" => Response::events(Box::new(move |sink, token| {
            sink.send(b"one")?;
            assert!(token.wait(long).is_ok(), "the client is still there");
            sink.send(b"two")
        })),
        "/much" => Response::new(200, "text/plain", vec![b'a'; MUCH]),
        "/slow" => {
            thread::sleep(long);
            echo(request)
        }
        _ => echo(request),
    });
    let mut client = server.connect();
    client.send(get("/slow"));
    assert_eq!(client.answer().text(), "GET /slow [] ");
    client.send(get("/stream"));
    assert_eq!(client.answer().text(), "onetwo");
    // The client may take its time as well, if only it takes something now and then.
    client.send(get("/much"));
    assert_eq!(client.head().status, "200 OK");
    for _ in 0..100 {
        client.take(MUCH / 100);
        thread::sleep(long / 100);
    }
    client.send(get("/after"));
    assert_eq!(client.answer().text(), "GET /after [] ");
}

#[test]
fn a_client_that_stops_reading_is_given_up() {
    let (report, reports) = mpsc::channel();
    let limits = Limits {
        connections: 1,
        ..IMPATIENT
    };
    let server = Running::new(limits, move |request| match request.path.as_str() {
        "/stream" => {
            let report = report.clone();
            Response::events(Box::new(move |sink, token| {
                let piece = vec![b'a'; 1_000_000];
                let error = loop {
                    if let Err(error) = sink.send(&piece) {
                        break error;
                    }
                };
                let again = sink.send(b"a").is_err();
                report
                    .send((error.kind(), again, token.is_cancelled()))
                    .unwrap();
                Err(error)
            }))
        }
        "/much" => Response::new(200, "text/plain", vec![b'a'; 50_000_000]),
        _ => echo(request),
    });
    let mut stalled = server.connect();
    stalled.send(get("/stream"));
    assert_eq!(stalled.head().status, "200 OK");
    let (error, again, is_cancelled) = reports.recv_timeout(LONG).unwrap();
    assert_eq!(error, io::ErrorKind::TimedOut);
    assert!(again && is_cancelled);

    // The only place becomes free again, though these clients never leave.
    let is_served = || {
        server
            .talk("GET / HTTP/1.0\r\n\r\n")
            .contains(" 200 OK\r\n")
    };
    eventually("a place after a stream", is_served);
    let mut lazy = server.connect();
    eventually("a request on the only place", || {
        lazy = server.connect();
        lazy.send(get("/much"));
        lazy.head().status == "200 OK"
    });
    eventually("a place after a long answer", is_served);
}

#[test]
fn whoever_was_told_to_leave_cannot_stay() {
    let limits = Limits {
        connections: 1,
        ..IMPATIENT
    };
    let server = Running::new(limits, echo);
    let mut client = server.connect();
    client.send("GET / HTTP/1.0\r\n\r\n");
    assert_eq!(client.answer().header("connection"), "close");
    thread::scope(|scope| {
        // The server reads on, so that the answer is not lost, but not for ever.
        let (stop, stopped) = mpsc::channel::<()>();
        let mut writer = client.0.get_ref().try_clone().unwrap();
        let pause = Duration::from_millis(5);
        scope.spawn(move || {
            while stopped.recv_timeout(pause) == Err(mpsc::RecvTimeoutError::Timeout) {
                let _ = writer.write_all(b"a");
            }
        });
        eventually("a place", || {
            let answer = server.talk("GET / HTTP/1.0\r\n\r\n");
            answer.contains(" 200 OK\r\n")
        });
        drop(stop);
    });
}

#[test]
fn a_stream_learns_that_its_client_has_left() {
    /// More than a client reads at a time.
    static FIRST: [u8; 20_000] = [b'a'; 20_000];
    let (report, reports) = mpsc::channel();
    let server = Running::new(LIMITS, move |_| {
        let report = report.clone();
        Response::events(Box::new(move |sink, token| {
            let _ = sink.send(&FIRST);
            // There is nothing to send, so only the token can tell.
            let start = Instant::now();
            let is_told = token.wait(LONG).is_err();
            let is_gone = sink.send(&ping_frame()).is_err();
            let in_time = start.elapsed() < LONG / 4;
            report.send((is_told, is_gone, in_time)).unwrap();
            Ok(())
        }))
    });
    let ways: [fn(Client) -> Option<Client>; 3] = [
        |mut client| {
            assert_eq!(client.chunk(), FIRST);
            None
        },
        // This resets the connection, because there is something that was not read.
        |_| None,
        // To the server this looks as if the client had left.
        |mut client| {
            client.end();
            Some(client)
        },
    ];
    for leave in ways {
        let mut client = server.connect();
        client.send(get("/"));
        assert_eq!(client.head().status, "200 OK");
        let _client = leave(client);
        assert_eq!(reports.recv_timeout(LONG), Ok((true, true, true)));
    }

    // Those who stay do not notice, however many leave.
    let mut clients: Vec<Client> = (0..20).map(|_| server.connect()).collect();
    for client in &mut clients {
        client.send(get("/"));
        assert_eq!(
            (client.head().status.as_str(), client.chunk().len()),
            ("200 OK", 20_000)
        );
    }
    let mut last = clients.remove(10);
    drop(clients);
    for _ in 0..19 {
        assert_eq!(reports.recv_timeout(LONG), Ok((true, true, true)));
    }
    let a_while = Some(Duration::from_millis(600));
    last.0.get_ref().set_read_timeout(a_while).unwrap();
    assert!(
        last.0.fill_buf().is_err(),
        "the last stream has ended as well"
    );
}

#[test]
fn there_is_a_limit_to_the_connections() {
    let limits = Limits {
        connections: 3,
        ..LIMITS
    };
    let server = Running::new(limits, echo);
    let mut clients: Vec<Client> = (0..3).map(|_| server.connect()).collect();
    for client in &mut clients {
        client.send(get("/"));
        assert_eq!(client.answer().status, "200 OK");
    }
    // The next 16 are told, whether they ask for something or not, and also stay.
    let mut told: Vec<Client> = (0..16).map(|_| server.connect()).collect();
    for (number, client) in told.iter_mut().enumerate() {
        if number % 2 == 0 {
            client.send(get("/"));
        }
        let answer = client.answer();
        assert_eq!(answer.status, "503 Service Unavailable");
        assert_eq!(answer.text(), "Service Unavailable");
        assert_eq!(answer.header("connection"), "close");
    }
    // There is no thread for more of them.
    assert!(server.connect().is_cut());
    // Those who have a place do not notice.
    for client in &mut clients {
        client.send(get("/"));
        assert_eq!(client.answer().status, "200 OK");
    }
    drop((clients.pop(), told));
    eventually("a free place", || {
        server
            .talk("GET / HTTP/1.0\r\n\r\n")
            .contains(" 200 OK\r\n")
    });
}

#[test]
fn many_clients_one_after_the_other_and_at_once() {
    let server = Running::new(LIMITS, echo);
    for number in 0..500 {
        let answer = server.talk(format!("GET /{number} HTTP/1.0\r\n\r\n"));
        assert!(answer.ends_with(&format!("GET /{number} [] ")), "{answer}");
    }
    thread::scope(|scope| {
        for thread in 0..40 {
            let server = &server;
            scope.spawn(move || {
                let mut client = server.connect();
                for number in 0..50 {
                    client.send(get(&format!("/{thread}/{number}")));
                    let expected = format!("GET /{thread}/{number} [] ");
                    assert_eq!(client.answer().text(), expected);
                }
            });
        }
    });
}

#[test]
fn no_bytes_harm_the_server() {
    let server = Running::new(LIMITS, echo);
    let mut random = randomness(0x2545_f491_4f6c_dd1d);
    for round in 0..1000 {
        let bytes: Vec<u8> = if round % 2 == 0 {
            (0..random(300))
                .map(|_| u8::try_from(random(256)).unwrap())
                .collect()
        } else {
            // Good requests with something wrong in them.
            let requests = REQUESTS.map(|(request, _)| request).concat();
            let mut bytes = requests.into_bytes();
            for _ in 0..1 + random(5) {
                let at = random(bytes.len());
                bytes[at] = b"\r\n\0 :;%09aA\xff,"[random(13)];
            }
            bytes
        };
        let mut client = server.connect();
        client.send(&bytes);
        client.end();
        let answers = client.rest();
        let statuses: Vec<_> = answers
            .split("HTTP/1.1 ")
            .skip(1)
            .map(|it| &it[..3])
            .collect();
        // What is not a request is the last thing that is answered.
        let refused = statuses.iter().position(|status| *status != "200");
        assert!(
            refused.is_none_or(|at| at + 1 == statuses.len()),
            "{statuses:?}"
        );
    }
    assert!(
        server
            .talk("GET / HTTP/1.0\r\n\r\n")
            .contains(" 200 OK\r\n")
    );
}

#[test]
fn stopping_ends_whatever_waits() {
    let (report, reports) = mpsc::channel();
    let mut server = Running::new(LIMITS, move |request| {
        let report = report.clone();
        match request.path.as_str() {
            "/stream" => Response::events(Box::new(move |sink, token| {
                sink.send(b"one")?;
                report.send(()).unwrap();
                assert!(token.wait(LONG).is_err());
                sink.send(b"bye")
            })),
            "/slow" => {
                report.send(()).unwrap();
                thread::sleep(Duration::from_millis(300));
                echo(request)
            }
            _ => echo(request),
        }
    });
    let mut idle = server.connect();
    idle.send(get("/"));
    assert_eq!(idle.answer().status, "200 OK");
    let mut silent = server.connect();
    let mut stream = server.connect();
    stream.send(get("/stream"));
    let mut slow = server.connect();
    slow.send(get("/slow"));
    for _ in 0..2 {
        reports.recv_timeout(LONG).unwrap();
    }
    let clients = thread::spawn(move || {
        assert!(idle.is_cut() && silent.is_cut());
        // The stream ends as it should, and the client can tell.
        assert_eq!(stream.answer().body, b"onebye");
        assert!(stream.is_cut());
        let answer = slow.answer();
        assert_eq!(answer.text(), "GET /slow [] ");
        assert_eq!(answer.header("connection"), "close");
        assert!(slow.is_cut());
    });
    let time = server.stop();
    assert!(time < LONG / 2, "it took {time:?}");
    clients.join().unwrap();
    assert!(TcpStream::connect(server.address).is_err());
}

#[test]
fn stopping_does_not_wait_for_whoever_has_an_answer() {
    let mut server = Running::new(LIMITS, |request| match request.path.as_str() {
        "/stream" => Response::events(Box::new(|sink, _| sink.send(b"one"))),
        _ => echo(request),
    });
    let clients = ["GET /", "GET /stream", "nonsense"].map(|start| {
        let mut client = server.connect();
        client.send(format!("{start} HTTP/1.0\r\n\r\n"));
        assert!(client.rest().starts_with("HTTP/1.1 "));
        client
    });
    let time = server.stop();
    assert!(time < LONG / 2, "it took {time:?}");
    drop(clients);
}

#[test]
fn stopping_does_not_wait_for_ever() {
    const MUCH: usize = 50_000_000;
    let (report, reports) = mpsc::channel();
    let (done, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let grace = Duration::from_millis(200);
    let mut server = Running::on("127.0.0.1:0", LIMITS, grace, move |request| {
        if request.path == "/much" {
            return Response::new(200, "text/plain", vec![b'a'; MUCH]);
        }
        report.send(()).unwrap();
        let _ = wait.lock().unwrap().recv();
        echo(request)
    });
    let mut stuck = server.connect();
    stuck.send(get("/"));
    reports.recv_timeout(LONG).unwrap();
    // Half a request, for which the server would have waited.
    let mut half = server.connect();
    half.send("GET / HTTP/1.1\r\n");
    // Two clients that do not take their answers, one of which has ended its side.
    let mut lazy = [server.connect(), server.connect()];
    for client in &mut lazy {
        client.send(get("/much"));
        assert_eq!(client.head().status, "200 OK");
    }
    lazy[1].end();
    let time = server.stop();
    assert!(time >= grace && time < LONG / 2, "it took {time:?}");
    assert!(stuck.is_cut() && half.is_cut());
    for client in &mut lazy {
        let mut rest = Vec::new();
        let _ = client.0.read_to_end(&mut rest);
        assert!(rest.len() < MUCH, "all of it was sent");
    }
    drop(done);
}

#[test]
fn stopping_works_wherever_the_server_listens() {
    for address in ["0.0.0.0:0", "[::]:0", "[::1]:0", "127.0.0.1:0"] {
        let mut server = Running::on(address, LIMITS, LONG, echo);
        assert!(server.stop() < LONG / 2, "{address}");
    }
    // Also if it was told before it began.
    let server = Server::bind("127.0.0.1:0".parse().unwrap(), LIMITS).unwrap();
    let stop = CancelToken::new();
    stop.cancel();
    server.run(Arc::new(Answers(echo)), &stop, LONG).unwrap();
}

#[test]
fn limits_without_an_end_are_none() {
    let limits = Limits {
        connections: 2,
        body: usize::MAX,
        patience: Duration::MAX,
    };
    let mut server = Running::on("127.0.0.1:0", limits, Duration::MAX, echo);
    let mut client = server.connect();
    client.send(post(
        "Transfer-Encoding: chunked\r\n",
        "3\r\nabc\r\n0\r\n\r\n",
    ));
    assert_eq!(client.answer().text(), "POST / [] abc");
    client.send(post("Content-Length: x\r\n", ""));
    assert_eq!(client.answer().status, "400 Bad Request");
    drop(client);
    server.stop();
}

/// Runs an ignored test of this file in a process of its own, in which nothing else opens
/// sockets or starts threads, and which can have only 100 descriptors.
fn alone(test: &str) {
    let output = Command::new("/bin/sh")
        .args(["-c", "ulimit -n 100 && exec \"$0\" \"$@\""])
        .arg(env::current_exe().unwrap())
        .args(["--exact", test, "--ignored", "--test-threads=1"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{text}"
    );
}

#[test]
fn nothing_is_left_behind() {
    alone("counts_threads_and_descriptors");
}

fn descriptors() -> usize {
    fs::read_dir("/dev/fd").unwrap().count()
}

#[test]
#[ignore = "needs a process of its own, see nothing_is_left_behind"]
fn counts_threads_and_descriptors() {
    let threads = || {
        if let Ok(tasks) = fs::read_dir("/proc/self/task") {
            return tasks.count();
        }
        let process = std::process::id().to_string();
        let output = Command::new("ps").args(["-M", "-p", &process]).output();
        // One line for each thread, below the names of the columns.
        String::from_utf8(output.unwrap().stdout)
            .unwrap()
            .lines()
            .count()
            - 1
    };
    let count = || (threads(), descriptors());
    let before = count();
    assert!(before.0 > 0 && before.1 > 2, "{before:?}");
    let limits = Limits {
        connections: 5,
        patience: Duration::from_millis(100),
        ..LIMITS
    };
    let mut server = Running::new(limits, |request| match request.path.as_str() {
        "/stream" => Response::events(Box::new(|sink, token| {
            sink.send(b"one")?;
            let _ = token.wait(LONG);
            sink.send(b"two")
        })),
        "/much" => Response::new(200, "text/plain", vec![b'a'; 10_000_000]),
        "/panic" => panic!("a handler fails, as it is meant to in this test"),
        _ => echo(request),
    });
    // One that waits for the end, one for connections, and one that watches the streams.
    eventually("the threads of the server", || threads() == before.0 + 3);
    let running = descriptors();
    for round in 0..60 {
        let clients: Vec<Client> = ["/", "/stream", "/much", "/panic", "/", "/stream", "/"]
            .into_iter()
            .map(|path| {
                let mut client = server.connect();
                let _ = client.0.get_mut().write_all(get(path).as_bytes());
                client
            })
            .collect();
        // Some leave at once, and some only after an answer has begun.
        if round % 2 == 0 {
            for client in clients {
                let _ = client.0.into_inner().read(&mut [0; 100]);
            }
        }
    }
    eventually("the end of all connections", || {
        count() == (before.0 + 3, running)
    });
    server.stop();
    eventually("the end of the server", || count() == before);
}

#[test]
fn a_server_without_descriptors_goes_on_and_can_be_stopped() {
    alone("uses_up_the_descriptors");
}

#[test]
#[ignore = "needs a process of its own, see a_server_without_descriptors_goes_on_and_can_be_stopped"]
fn uses_up_the_descriptors() {
    let use_up =
        || -> Vec<fs::File> { iter::from_fn(|| fs::File::open("/dev/null").ok()).collect() };
    let mut server = Running::new(LIMITS, echo);
    let is_served = || {
        let old = "GET / HTTP/1.0\r\n\r\n";
        server.talk(old).contains(" 200 OK\r\n")
    };
    assert!(is_served());
    let before = descriptors();
    let mut client = server.connect();
    let mut files = use_up();
    // Whoever is there does not notice.
    client.send(get("/"));
    assert_eq!(client.answer().status, "200 OK");
    // There is a descriptor for one more client, but none for the server.
    files.pop();
    let unlucky = TcpStream::connect(server.address).unwrap();
    assert!(TcpStream::connect(server.address).is_err());
    drop((files, client, unlucky));
    assert!(is_served());

    // To stop needs a descriptor, and nobody returns one.
    eventually("the end of the connections", || descriptors() <= before);
    let files = use_up();
    let time = server.stop();
    assert!(time < LONG / 2, "it took {time:?}");
    drop(files);
    assert!(TcpStream::connect(server.address).is_err());
}

/// Compares what the path of a request means here with what it meant to Python. The routes
/// have to replay the rest: which methods they allow, where they redirect to, and what they
/// answer.
#[test]
fn paths_are_split_as_in_python() {
    let contract = fixture("http-routing");
    let templates: Vec<Vec<&str>> = contract
        .list("routes")
        .iter()
        .map(|route| route.text("path").split('/').skip(1).collect())
        .collect();
    let is_route = |segments: &[String]| {
        templates.iter().any(|template| {
            let mut pairs = template.iter().zip(segments);
            template.len() == segments.len()
                && pairs.all(|(part, it)| part == it || part.starts_with('{') && !it.is_empty())
        })
    };
    let limits = Limits {
        body: 10 * 1024 * 1024,
        ..LIMITS
    };
    let server = Running::new(limits, |request| {
        let segments = request.segments();
        Response::json(200, &segments.map(Json::from_iter).into())
    });
    let mut client = server.connect();
    let mut seen = BTreeMap::new();
    for case in contract.list("cases") {
        let (name, path, status) = (case.text("name"), case.text("path"), case.number("status"));
        let method = case.text("method");
        *seen.entry(status).or_insert(0) += 1;
        let start = format!("{method} {path} HTTP/1.1\r\nHost: fixture\r\n");
        if case.flag("oversized_body") {
            let length = limits.body + 1;
            let mut client = server.connect();
            client.send(format!(
                "{start}Content-Length: {length}\r\n\r\n{}",
                "a".repeat(length)
            ));
            let answer = client.answer();
            assert_eq!(answer.status, "413 Request Entity Too Large");
            assert_eq!(&Json::parse(answer.text()).unwrap(), case.at("body_json"));
            assert!(case.map("security_headers").is_empty());
            assert!(
                page::SECURITY_HEADERS
                    .iter()
                    .all(|(name, _)| answer.header(name).is_empty())
            );
            continue;
        }
        client.send(start + "\r\n");
        let segments = Json::parse(client.answer().text()).unwrap();
        // An encoded slash, which Python decodes first, leads nowhere in both.
        let segments: Vec<String> = segments.as_array().map_or_else(Vec::new, |parts| {
            parts
                .iter()
                .map(|part| part.as_str().unwrap().to_owned())
                .collect()
        });
        let is_found = is_route(&segments);
        // Python leaves out all slashes at the end, however many there are.
        let named = segments.iter().rposition(|segment| !segment.is_empty());
        let is_near = named.is_some_and(|last| is_route(&segments[..=last]));
        match status {
            405 => assert!(is_found, "{name}: {path}"),
            307 => assert!(!is_found && is_near, "{name}: {path}"),
            404 => assert!(!is_found && !is_near, "{name}: {path}"),
            // Whoever is not known does not learn whether there is such a path.
            401 => assert!(!is_found, "{name}: {path}"),
            _ => panic!("{name}: there is no status {status}"),
        }
    }
    let expected = [(307, 40), (401, 79), (404, 5), (405, 43), (413, 1)];
    assert_eq!(seen, BTreeMap::from(expected));
}

/// Compares what the query of a request means here with what it meant to Python. The routes
/// have to replay the rest: what they answer, and that nothing has changed.
#[test]
fn queries_are_read_as_in_python() {
    let auth = Auth::from_settings(Some("alice:token-a,bob:token-b"), None).unwrap();
    let server = Running::new(LIMITS, move |request| {
        let token = request
            .query("access_token")
            .map(|token| format!("Bearer {token}"));
        let credential = request.header("authorization").or(token.as_deref());
        let principal = auth.authenticate(credential).map(|principal| principal.id);
        let limit = request.query("limit");
        Response::json(
            200,
            &object! {"principal" => principal, "limit" => limit}.into(),
        )
    });
    let mut refused = Vec::new();
    let contract = fixture("http-query-wire");
    for case in contract.list("cases") {
        let (name, status) = (case.text("name"), case.number("status"));
        let digits = case.text("raw_query_hex").as_bytes().chunks(2);
        let query = digits.map(|it| u8::from_str_radix(str::from_utf8(it).unwrap(), 16).unwrap());
        let mut request = b"GET /x?".to_vec();
        request.extend(query);
        request.extend(b" HTTP/1.1\r\nHost: x\r\n");
        if let Some(credential) = case.at("authorization").as_str() {
            request.extend(format!("Authorization: {credential}\r\n").bytes());
        }
        request.extend(b"\r\n");
        let mut client = server.connect();
        client.send(request);
        let answer = client.answer();
        if answer.status != "200 OK" {
            assert_eq!(answer.status, "400 Bad Request");
            refused.push(name);
            continue;
        }
        let seen = Json::parse(answer.text()).unwrap();
        let detail = case.at("body_json").get("detail");
        if status == 422 {
            let input = detail.and_then(Json::as_array).unwrap()[0].text("input");
            assert_eq!(seen.text("limit"), input, "{name}");
        } else if name.starts_with("limit/") {
            assert_eq!((status, seen.text("limit")), (200, "2"), "{name}");
        } else {
            let principal = match status {
                200 => Some("alice"),
                // The session of somebody else.
                404 => Some("bob"),
                401 => None,
                // Python cannot compare this token, and fails.
                500 => None,
                _ => panic!("{name}: there is no status {status}"),
            };
            assert_eq!(seen.at("principal").as_str(), principal, "{name}");
        }
    }
    // The fixture was recorded without the HTTP server of Python, which refuses bytes beyond
    // ASCII in the same way.
    assert_eq!(refused, ["limit/valid-literal-utf8-last"]);
    assert_eq!(contract.list("cases").len(), 24);
}

/// The routes have to replay how these answers come about.
#[test]
fn answers_look_as_in_python() {
    let contract = fixture("http-closure");
    let cases = contract.list("cases").to_vec();
    assert_eq!(cases.len(), 24);
    let recorded = cases.clone();
    let server = Running::new(LIMITS, move |request| {
        if request.path == "/ui" {
            return Response::new(200, "text/html; charset=utf-8", page::ui());
        }
        let number: usize = request.path[1..].parse().unwrap();
        let case = &recorded[number];
        assert_eq!(request.body, case.text("body").as_bytes());
        let status = u16::try_from(case.number("status")).unwrap();
        let response = Response::json(status, case.at("response"));
        page::SECURITY_HEADERS
            .iter()
            .fold(response, |response, (name, value)| {
                response.header(name, *value)
            })
    });
    let mut client = server.connect();
    for (number, case) in cases.iter().enumerate() {
        let (method, body) = (case.text("method"), case.text("body"));
        let length = body.len();
        client.send(format!(
            "{method} /{number} HTTP/1.1\r\nHost: x\r\nContent-Length: {length}\r\n\r\n{body}"
        ));
        let answer = client.answer();
        assert!(
            answer
                .status
                .starts_with(&case.number("status").to_string())
        );
        for (name, value) in case.map("headers").iter() {
            assert_eq!(answer.header(name), value.as_str().unwrap());
        }
        assert_eq!(answer.text(), case.at("response").write(Style::COMPACT));
    }
    client.send(get("/ui"));
    let page = client.answer();
    assert_eq!(sha256::hex(&page.body), fixture("webui").text("ui_sha256"));

    let http = fixture("http");
    for kind in ["anonymous", "authenticated"] {
        let stream = http.map(kind).at("stream");
        let response = Response::events(Box::new(|_, _| Ok(())));
        assert_eq!(usize::from(response.status), stream.number("status"));
        assert!(matches!(response.body, Body::Stream(_)));
        for (name, key) in [
            ("content-type", "content_type"),
            ("cache-control", "cache_control"),
        ] {
            let value = response.headers.iter().find(|(other, _)| *other == name);
            assert_eq!(value.unwrap().1, stream.text(key));
        }
    }
}
