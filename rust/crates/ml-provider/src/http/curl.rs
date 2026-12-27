//! HTTPS through curl.
//!
//! Every request starts a curl of its own. The API key goes to it through a pipe, because
//! other users of the computer can see a command line, and it is not in its environment
//! either.

use std::io::{self, BufReader, PipeReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ml_protocol::CancelToken;
use ml_protocol::cancel::OnCancel;

use super::{CONNECT_TIMEOUT, Head, IDLE_TIMEOUT, Response, Transport};

const CURL: &str = "/usr/bin/curl";
/// What curl gets to see of the environment: how to reach the outside, and whom to trust.
/// Everything else stays here, since the API key usually comes from there.
const ENVIRONMENT: [&str; 9] = [
    "ALL_PROXY",
    "all_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "NO_PROXY",
    "no_proxy",
    "CURL_CA_BUNDLE",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
];

pub(super) struct Curl {
    pub(super) url: String,
    /// The protocols that curl may use: only `https`, except in tests.
    pub(super) protocol: &'static str,
    pub(super) connect_timeout: Duration,
    pub(super) idle_timeout: Duration,
}

impl Transport for Curl {
    fn post(
        &self,
        header: &[(&str, &str)],
        body: &[u8],
        cancel: &CancelToken,
    ) -> io::Result<Response> {
        let (body_out, mut body_in) = io::pipe()?;
        let config = self.config(header, &format!("/dev/fd/{}", body_out.as_raw_fd()));
        let (process, mut config_in) = Process::start(&body_out, cancel)?;
        // Only curl may hold this end now. Otherwise nobody would notice that it is gone.
        drop(body_out);
        cancel.check().map_err(io::Error::other)?;
        // If curl ends early, what it says about that explains more than a failed write.
        let _ = config_in.write_all(config.as_bytes());
        drop(config_in);
        let _ = body_in.write_all(body);
        drop(body_in);
        let mut source = BufReader::new(process);
        let head = Head::read(&mut source)?;
        Ok(Response {
            head,
            body: Box::new(source),
        })
    }
}

impl Curl {
    pub(super) fn new(url: String) -> Curl {
        Curl {
            url,
            protocol: "=https",
            connect_timeout: CONNECT_TIMEOUT,
            idle_timeout: IDLE_TIMEOUT,
        }
    }

    fn config(&self, header: &[(&str, &str)], body: &str) -> String {
        let mut config = format!(
            "url = {}\n\
             proto = {}\n\
             globoff\n\
             path-as-is\n\
             http1.1\n\
             include\n\
             suppress-connect-headers\n\
             no-buffer\n\
             silent\n\
             show-error\n\
             connect-timeout = {}\n\
             speed-limit = 1\n\
             speed-time = {}\n\
             header = \"expect:\"\n",
            quoted(&self.url),
            quoted(self.protocol),
            self.connect_timeout.as_secs(),
            self.idle_timeout.as_secs(),
        );
        for (name, value) in header {
            let field = quoted(&format!("{name}: {value}"));
            config.push_str(&format!("header = {field}\n"));
        }
        // Curl may start reading the body while parsing this option. Send every
        // header first so a long configuration cannot fill the other pipe.
        config.push_str(&format!("data-binary = {}\n", quoted(&format!("@{body}"))));
        config
    }
}

/// A value for curl's configuration. Neither URL nor header hold control characters.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A curl that is running. Reading gives what it writes, and it is gone when this is
/// dropped.
struct Process {
    child: Arc<Mutex<Child>>,
    output: PipeReader,
    complaints: PipeReader,
    _on_cancel: OnCancel,
}

fn lock(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Process {
    /// Starts curl, which then waits for its configuration on the pipe that is returned.
    /// It inherits `body` under the same number.
    fn start(body: &PipeReader, cancel: &CancelToken) -> io::Result<(Process, io::PipeWriter)> {
        let (config_out, config_in) = io::pipe()?;
        let (output, output_in) = io::pipe()?;
        let (complaints, complaints_in) = io::pipe()?;
        let environment = ENVIRONMENT.iter().filter_map(|name| {
            let value = std::env::var_os(name)?;
            Some((name, value))
        });
        let mut command = Command::new(CURL);
        command
            // First, or curl reads the configuration of the user as well.
            .arg("-q")
            .args(["--config", "-"])
            .env_clear()
            .envs(environment)
            .stdin(config_out)
            .stdout(output_in)
            .stderr(complaints_in);
        keep_open(&mut command, body);
        let child = command.spawn().map_err(|error| {
            io::Error::new(error.kind(), format!("{CURL} does not start: {error}"))
        })?;
        // It holds the ends of the pipes that belong to curl.
        drop(command);
        let child = Arc::new(Mutex::new(child));
        let same = child.clone();
        let on_cancel = cancel.on_cancel(move || {
            // It fails if curl has ended by itself.
            let _ = lock(&same).kill();
        });
        let process = Process {
            child,
            output,
            complaints,
            _on_cancel: on_cancel,
        };
        Ok((process, config_in))
    }
}

impl Read for Process {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.output.read(buffer)?;
        if count > 0 || buffer.is_empty() {
            return Ok(count);
        }
        // Curl has ended. Whether the response has ended as well is only known to it.
        let mut complaints = Vec::new();
        self.complaints.read_to_end(&mut complaints)?;
        let status = lock(&self.child).wait()?;
        if status.success() {
            return Ok(0);
        }
        let kind = match status.code() {
            // It is too old for an option, or was built without what is asked of it.
            Some(1..=4) => io::ErrorKind::Unsupported,
            _ => io::ErrorKind::Other,
        };
        let complaints = String::from_utf8_lossy(&complaints);
        let message = match complaints.trim() {
            "" => format!("curl: {status}"),
            complaints => complaints.to_owned(),
        };
        Err(io::Error::new(kind, message))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let mut child = lock(&self.child);
        // Both fail if it has ended and was waited for, which is what they are for.
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Lets the command that is started inherit `pipe`. All other descriptors of this program
/// are closed when the command begins.
#[allow(unsafe_code)]
fn keep_open(command: &mut Command, pipe: &PipeReader) {
    let pipe = pipe.as_raw_fd();
    let inherit = move || {
        // SAFETY: `fcntl` with `F_SETFD` only changes a flag of a number in the table of
        // this process. It touches no memory, and a number that is not open is an error.
        match unsafe { libc::fcntl(pipe, libc::F_SETFD, 0) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    };
    // SAFETY: between `fork` and `exec` only functions that are safe in a signal handler may
    // run, because another thread may have held any lock. `fcntl` is one, reading `errno`
    // is no call, and nothing here allocates.
    unsafe {
        command.pre_exec(inherit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_is_what_curl_is_told() {
        let curl = Curl::new("https://a.b/x\\y/v1/messages".to_owned());
        let header = [("accept", "application/json"), ("x-api-key", "a\"b\\c")];
        assert_eq!(
            curl.config(&header, "/dev/fd/9"),
            "url = \"https://a.b/x\\\\y/v1/messages\"\n\
             proto = \"=https\"\n\
             globoff\n\
             path-as-is\n\
             http1.1\n\
             include\n\
             suppress-connect-headers\n\
             no-buffer\n\
             silent\n\
             show-error\n\
             connect-timeout = 10\n\
             speed-limit = 1\n\
             speed-time = 600\n\
             header = \"expect:\"\n\
             header = \"accept: application/json\"\n\
             header = \"x-api-key: a\\\"b\\\\c\"\n\
             data-binary = \"@/dev/fd/9\"\n"
        );
    }

    /// What everybody on this computer can see of a process, or nothing if there is none.
    fn visible(id: u32) -> String {
        let ps = Command::new("/bin/ps")
            .args(["-ww", "-o", "args=", "-p", &id.to_string()])
            .output()
            .unwrap();
        String::from_utf8(ps.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn curl_can_be_seen_but_not_what_it_is_told_and_it_never_stays() {
        let cancel = CancelToken::new();
        for stops in [false, true] {
            let (body, _body_in) = io::pipe().unwrap();
            let (process, _config) = Process::start(&body, &cancel).unwrap();
            let id = lock(&process.child).id();
            assert_eq!(visible(id), "/usr/bin/curl -q --config -");
            if stops {
                cancel.cancel();
                let mut process = process;
                assert!(process.read(&mut [0; 10]).is_err(), "it was killed");
            } else {
                drop(process);
            }
            // It would be there without its name if nobody had waited for it.
            assert_eq!(visible(id), "");
        }
    }
}
