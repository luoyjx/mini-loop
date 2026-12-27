//! One client: its requests are read and answered one after the other.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ml_protocol::cancel::OnCancel;
use ml_protocol::{CancelToken, clock};

use crate::date;
use crate::http::{Body, Handler, Limits, Request, Response, Sink, Stream};
use crate::input::{End, Input, Terms};

/// How much of a response a client has to take within its patience.
const PIECE: usize = 64 * 1024;

/// How often the server looks whether the clients of its streams are still there.
const WATCH: Duration = Duration::from_millis(250);

/// What the threads of all connections share.
#[derive(Clone)]
pub(crate) struct Shared {
    pub handler: Arc<dyn Handler>,
    pub limits: Limits,
    /// Cancelled when the server stops.
    pub stop: CancelToken,
    /// Cancelled when the time to finish is over.
    pub cut: CancelToken,
    /// Takes the streams whose clients [`watch`] has to look after.
    pub streams: Sender<Watched>,
}

impl Shared {
    /// Answers a client until it leaves or has to leave. If it has no place, all it gets to
    /// know is that.
    pub(crate) fn serve(&self, socket: TcpStream, has_place: bool) {
        let socket = &Arc::new(socket);
        let patience = self.limits.patience;
        let same = socket.clone();
        let _cut = self.cut.on_cancel(move || cut(&same));
        // Events are small, and must not wait until there are more of them.
        let _ = socket.set_nodelay(true);
        let mut input = Input::new(TimedSocket::new(socket, patience));
        loop {
            let request = if has_place {
                self.next(socket, &mut input)
            } else {
                Err(End::Refused(503))
            };
            let (response, mut terms) = match request {
                Ok((request, terms)) => (self.answer(&request), terms),
                Err(End::Gone) => return,
                Err(End::Refused(status)) => (refusal(status), Terms::REFUSED),
            };
            terms.last |= self.stop.is_cancelled();
            if self.respond(socket, response, terms).is_err() || terms.last {
                break;
            }
        }
        self.finish(socket);
    }

    /// Waits for the next request and reads it.
    fn next<'a>(
        &self,
        socket: &'a Arc<TcpStream>,
        input: &mut Input<TimedSocket<'a>>,
    ) -> Result<(Request, Terms), End> {
        let Limits { body, patience, .. } = self.limits;
        let idle = self.while_idle(socket);
        input.source = TimedSocket::new(socket, patience);
        if !input.begins() {
            return Err(End::Gone);
        }
        drop(idle);
        input.source = TimedSocket::new(socket, patience);
        let mut head = input.head(body)?;
        if head.waits {
            send(socket, b"HTTP/1.1 100 Continue\r\n\r\n", patience)?;
        }
        head.request.body = input.body(head.length, body)?;
        Ok((head.request, head.terms))
    }

    /// Until the result is dropped, nobody waits for this client once the server stops: it
    /// has not asked for anything, or has got its answer.
    fn while_idle(&self, socket: &Arc<TcpStream>) -> OnCancel {
        let same = socket.clone();
        self.stop
            .on_cancel(move || drop(same.shutdown(Shutdown::Read)))
    }

    fn answer(&self, request: &Request) -> Response {
        let answer = || self.handler.handle(request);
        panic::catch_unwind(AssertUnwindSafe(answer)).unwrap_or_else(|_| refusal(500))
    }

    /// Sends a response. After an error the client has not received all of it.
    fn respond(&self, socket: &Arc<TcpStream>, response: Response, terms: Terms) -> io::Result<()> {
        let Some(head) = head(&response, terms) else {
            return self.respond(socket, refusal(500), terms);
        };
        send(socket, head.as_bytes(), self.limits.patience)?;
        match response.body {
            _ if terms.headers_only => Ok(()),
            Body::Bytes(bytes) => send(socket, &bytes, self.limits.patience),
            Body::Stream(stream) => self.stream(socket, stream, terms.chunks),
        }
    }

    /// Runs a stream and sends what it produces.
    fn stream(&self, socket: &Arc<TcpStream>, stream: Stream, chunks: bool) -> io::Result<()> {
        let token = self.stop.child();
        let watched = Arc::new(Mutex::new(Some((socket.clone(), token.clone()))));
        let _ = self.streams.send(watched.clone());
        let mut pieces = Pieces {
            socket,
            patience: self.limits.patience,
            chunks,
            token: &token,
        };
        let stream = || stream(&mut pieces, &token);
        let result = panic::catch_unwind(AssertUnwindSafe(stream));
        *lock(&watched) = None;
        result.unwrap_or_else(|_| Err(io::Error::other("the stream panicked")))?;
        if chunks {
            send(socket, b"0\r\n\r\n", self.limits.patience)?;
        }
        Ok(())
    }

    /// Ends a connection in such a way that the client can read the last answer.
    ///
    /// To close a socket that has unread data resets the connection, and then the client loses
    /// what it has not read yet. So this reads until the client has closed its side as well.
    fn finish(&self, socket: &Arc<TcpStream>) {
        if socket.shutdown(Shutdown::Write).is_err() {
            return;
        }
        let _idle = self.while_idle(socket);
        let mut client = TimedSocket::new(socket, self.limits.patience);
        let mut rest = [0; 16 * 1024];
        while matches!(client.read(&mut rest), Ok(1..)) {}
    }
}

/// What the server says itself, without asking the handler.
fn refusal(status: u16) -> Response {
    match status {
        413 => {
            let detail = r#"{"detail": "request body too large"}"#;
            Response::new(status, "application/json", detail)
        }
        _ => {
            let text = match status {
                400 => "Invalid HTTP request received.",
                _ => reason(status),
            };
            Response::new(status, "text/plain; charset=utf-8", text)
        }
    }
}

/// The words that follow a status. The Web UI shows them.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Request Entity Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "",
    }
}

/// The first line and the headers of a response, or `None` if it has a header that it must
/// not have.
fn head(response: &Response, terms: Terms) -> Option<String> {
    let status = response.status;
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    let mut add = |name: &str, value: &str| head.push_str(&format!("{name}: {value}\r\n"));
    add("date", &date::header(clock::now()));
    for (name, value) in &response.headers {
        let is_ours = ["connection", "content-length", "date", "transfer-encoding"]
            .iter()
            .any(|ours| name.eq_ignore_ascii_case(ours));
        // A line end in a value would let whoever chose the value add headers, or a whole
        // response of their own.
        if is_ours || value.contains(char::is_control) {
            return None;
        }
        add(name, value);
    }
    match &response.body {
        Body::Bytes(bytes) => add("content-length", &bytes.len().to_string()),
        Body::Stream(_) if terms.chunks => add("transfer-encoding", "chunked"),
        // The end of the connection is the end of the body.
        Body::Stream(_) => {}
    }
    add(
        "connection",
        if terms.last { "close" } else { "keep-alive" },
    );
    head.push_str("\r\n");
    Some(head)
}

/// Sends the pieces of a stream to a client.
struct Pieces<'a> {
    socket: &'a TcpStream,
    patience: Duration,
    /// Whether each piece is sent as a chunk.
    chunks: bool,
    /// Cancelled when the client is gone.
    token: &'a CancelToken,
}

impl Sink for Pieces<'_> {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        // A chunk without bytes would be the end of the stream.
        let sent = if self.chunks && !bytes.is_empty() {
            let size = format!("{:x}\r\n", bytes.len());
            let chunk = [size.as_bytes(), bytes, b"\r\n"].concat();
            send(self.socket, &chunk, self.patience)
        } else {
            send(self.socket, bytes, self.patience)
        };
        if sent.is_err() {
            self.token.cancel();
        }
        sent
    }
}

/// The client of a stream and the token of the stream, until the stream has ended.
pub(crate) type Watched = Arc<Mutex<Option<(Arc<TcpStream>, CancelToken)>>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Cancels the token of every stream whose client has left, until there can be no more
/// streams. A stream that has nothing to send would notice it only much later.
pub(crate) fn watch(streams: &Receiver<Watched>) {
    let mut watched = Vec::new();
    loop {
        let time = if watched.is_empty() {
            Duration::MAX
        } else {
            WATCH
        };
        match streams.recv_timeout(time) {
            Ok(stream) => watched.push(stream),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        watched.retain(has_client);
    }
}

/// Whether a stream is running and still has a client. If the client has left, the stream
/// is told.
fn has_client(watched: &Watched) -> bool {
    let mut stream = lock(watched);
    let Some((socket, _)) = &*stream else {
        return false;
    };
    // The thread of the connection does not read while it runs a stream. So this may look at
    // what has arrived, without taking it and as briefly as possible.
    let looked = socket
        .set_read_timeout(Some(Duration::from_micros(1)))
        .and_then(|()| socket.peek(&mut [0]));
    let is_there = match looked {
        Ok(count) => count > 0,
        Err(error) => is_passing(&error),
    };
    if is_there {
        return true;
    }
    let left = stream.take();
    // The hooks of the token may wait for the stream, and the stream for this lock.
    drop(stream);
    if let Some((socket, token)) = left {
        cut(&socket);
        token.cancel();
    }
    false
}

/// A socket that is given up at some time.
pub(crate) struct TimedSocket<'a> {
    socket: &'a TcpStream,
    /// `None` is a time too far away to be written down.
    until: Option<Instant>,
}

impl<'a> TimedSocket<'a> {
    fn new(socket: &'a TcpStream, time: Duration) -> TimedSocket<'a> {
        let until = Instant::now().checked_add(time);
        TimedSocket { socket, until }
    }

    /// The time that is left, or an error if it is over.
    fn left(&self) -> io::Result<Option<Duration>> {
        let now = Instant::now();
        let left = self.until.map(|until| until.saturating_duration_since(now));
        if left == Some(Duration::ZERO) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(left)
    }
}

impl Read for TimedSocket<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        loop {
            self.socket.set_read_timeout(self.left()?)?;
            match self.socket.read(into) {
                Err(error) if is_passing(&error) => {}
                result => return result,
            }
        }
    }
}

impl Write for TimedSocket<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            self.socket.set_write_timeout(self.left()?)?;
            match self.socket.write(bytes) {
                Err(error) if is_passing(&error) => {}
                result => return result,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Whether an operation on a socket was only interrupted or took too long. `TimedOut` is
/// something else: the system has given up a client that does not answer any more.
fn is_passing(error: &io::Error) -> bool {
    use io::ErrorKind::{Interrupted, WouldBlock};
    matches!(error.kind(), Interrupted | WouldBlock)
}

/// Sends `bytes`, of which the client has to take each piece within `patience`.
fn send(socket: &TcpStream, bytes: &[u8], patience: Duration) -> io::Result<()> {
    let mut pieces = bytes.chunks(PIECE);
    let sent = pieces.try_for_each(|piece| TimedSocket::new(socket, patience).write_all(piece));
    if sent.is_err() {
        // The client may have got a part of the bytes, so nothing can follow them.
        cut(socket);
    }
    sent
}

/// Ends a connection, whatever is still under way in either direction.
///
/// macOS refuses to end both in one call if the client has ended one of them, and then
/// leaves the other one open.
fn cut(socket: &TcpStream) {
    let _ = socket.shutdown(Shutdown::Read);
    let _ = socket.shutdown(Shutdown::Write);
}
