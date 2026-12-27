//! HTTP/1.1 over a plain connection: for endpoints on this computer, and for tests.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use ml_protocol::CancelToken;
use ml_protocol::cancel::OnCancel;

use super::{Address, CONNECT_TIMEOUT, Head, Response, Transport, broken, head_line};

/// The system call that connects cannot be interrupted. It gets this much time at once, and
/// the work can be stopped in between.
const ATTEMPT: Duration = Duration::from_secs(1);

pub(super) struct Plain {
    pub(super) address: Address,
    pub(super) idle_timeout: Duration,
}

impl Transport for Plain {
    fn post(
        &self,
        header: &[(&str, &str)],
        body: &[u8],
        cancel: &CancelToken,
    ) -> io::Result<Response> {
        let mut connection = self.connect(cancel)?;
        cancel.check().map_err(io::Error::other)?;
        let Address {
            path, authority, ..
        } = &self.address;
        let mut request = format!("POST {path} HTTP/1.1\r\nhost: {authority}\r\n");
        for (name, value) in header {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        let length = body.len();
        request.push_str(&format!(
            "content-length: {length}\r\nconnection: close\r\n\r\n"
        ));
        let mut request = request.into_bytes();
        request.extend_from_slice(body);
        let written = connection.stream.write_all(&request);
        let mut source = BufReader::new(connection);
        // A server may refuse a request before it has read all of it. What it answers says
        // more than that it stopped reading.
        let head = Head::read(&mut source).map_err(|error| written.err().unwrap_or(error))?;
        let chunked = head.get("transfer-encoding");
        let body: Box<dyn Read> = if chunked.is_some_and(|it| it.eq_ignore_ascii_case("chunked")) {
            Box::new(Chunked::new(source))
        } else if let Some(length) = head.get("content-length") {
            let length = length.parse().map_err(|_| broken("no valid length"))?;
            Box::new(source.take(length))
        } else {
            Box::new(source)
        };
        Ok(Response { head, body })
    }
}

impl Plain {
    fn connect(&self, cancel: &CancelToken) -> io::Result<Connection> {
        let mut failure = broken("the host has no address");
        for address in (self.address.host.as_str(), self.address.port).to_socket_addrs()? {
            match connect(address, cancel) {
                Ok(stream) => {
                    stream.set_read_timeout(Some(self.idle_timeout))?;
                    stream.set_write_timeout(Some(self.idle_timeout))?;
                    let same = stream.try_clone()?;
                    let on_cancel = cancel.on_cancel(move || {
                        // It fails if the connection has ended by itself.
                        let _ = same.shutdown(Shutdown::Both);
                    });
                    return Ok(Connection {
                        stream,
                        _on_cancel: on_cancel,
                    });
                }
                Err(error) => failure = error,
            }
        }
        Err(failure)
    }
}

fn connect(address: SocketAddr, cancel: &CancelToken) -> io::Result<TcpStream> {
    let started = Instant::now();
    loop {
        cancel.check().map_err(io::Error::other)?;
        match TcpStream::connect_timeout(&address, ATTEMPT) {
            Err(error)
                if error.kind() == io::ErrorKind::TimedOut
                    && started.elapsed() < CONNECT_TIMEOUT => {}
            result => return result,
        }
    }
}

/// A connection that ends when the work is told to stop, and when it is dropped.
struct Connection {
    stream: TcpStream,
    _on_cancel: OnCancel,
}

impl Read for Connection {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.stream.read(buffer).map_err(|error| {
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) {
                io::Error::new(io::ErrorKind::TimedOut, "the server stopped answering")
            } else {
                error
            }
        })
    }
}

/// A body that comes in pieces, each after a line with its length.
pub(super) struct Chunked<R> {
    source: R,
    /// How much of the current piece is still to come.
    left: u64,
    ended: bool,
}

impl<R> Chunked<R> {
    pub(super) fn new(source: R) -> Chunked<R> {
        Chunked {
            source,
            left: 0,
            ended: false,
        }
    }
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 && !self.ended {
            let mut line = head_line(&mut self.source)?;
            if line.is_empty() {
                // The end of the piece before.
                line = head_line(&mut self.source)?;
            }
            let length = line.split(';').next().unwrap_or("").trim();
            self.left = u64::from_str_radix(length, 16).map_err(|_| broken("no valid piece"))?;
            self.ended = self.left == 0;
        }
        let count = (&mut self.source).take(self.left).read(buffer)?;
        self.left -= count as u64;
        if count == 0 && self.left > 0 && !buffer.is_empty() {
            return Err(broken("the connection ended inside the answer"));
        }
        Ok(count)
    }
}
