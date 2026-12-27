//! A child process together with everything that it starts.

use std::ffi::c_int;
use std::fs::{self, File};
use std::io::{self, ErrorKind, PipeReader, PipeWriter, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ml_protocol::{CancelToken, text};

use crate::decode::Decoder;

/// How long to wait for a process to die that has been sent SIGKILL. Only one that hangs
/// inside a system call takes any time.
const DYING: Duration = Duration::from_secs(5);
/// How long to go on reading after the process group has been ended, at most and while
/// nothing arrives. Whoever still has a pipe open then has left the group.
const LAST_WORDS: Duration = Duration::from_millis(500);
const SILENCE: Duration = Duration::from_millis(20);

/// Held while a child is started. macOS cannot create a pipe that children do not inherit in
/// one step, so a child that another thread starts at that moment would get it, and would
/// keep it open for as long as it runs.
static STARTING: Mutex<()> = Mutex::new(());

/// What a process wrote and how it ended.
#[derive(Debug, PartialEq)]
pub(crate) struct Finished {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    /// The exit status, negative for a signal. `None` if the process did not die although it
    /// was sent SIGKILL.
    pub(crate) exit_code: Option<i32>,
    pub(crate) timed_out: bool,
    pub(crate) overflowed: bool,
}

/// Runs `command` until it has ended and its output is closed.
///
/// If that takes longer than `timeout`, or if standard output and standard error together
/// have more than `limit` characters, it is ended with its whole process group. So it is
/// when `cancel` says so, and then there is no result.
pub(crate) fn run(
    command: Command,
    timeout: Duration,
    limit: usize,
    cancel: &CancelToken,
) -> io::Result<Option<Finished>> {
    if cancel.check().is_err() {
        return Ok(None);
    }
    let (mut leader, mut output, stopped, stop) = start(command, limit)?;
    // Closing its end of this pipe wakes up the thread that waits below.
    let _guard = cancel.on_cancel(move || drop(stop));
    // A time too far away to be written down never comes.
    let deadline = Instant::now().checked_add(timeout);
    let mut nap = Duration::from_millis(1);
    let mut timed_out = false;
    loop {
        if !output.is_open() && leader.reap()? {
            break;
        }
        if cancel.check().is_err() {
            return Ok(None);
        }
        timed_out = deadline.is_some_and(|deadline| deadline <= Instant::now());
        if timed_out || output.overflowed {
            leader.end();
            output.drain()?;
            break;
        }
        let mut until = deadline;
        if !output.is_open() {
            // Nothing announces the end of a process that has closed its output.
            let soon = Instant::now() + nap;
            until = Some(until.map_or(soon, |until| until.min(soon)));
            nap = (nap * 2).min(Duration::from_millis(50));
        }
        output.read(Some(stopped.as_fd()), until)?;
    }
    let code = |status: ExitStatus| status.code().or(status.signal().map(|signal| -signal));
    let [stdout, stderr] = output.texts;
    Ok(Some(Finished {
        stdout,
        stderr,
        exit_code: leader.status.and_then(code),
        timed_out,
        overflowed: output.overflowed,
    }))
}

fn start(
    mut command: Command,
    limit: usize,
) -> io::Result<(Leader, Output, PipeReader, PipeWriter)> {
    let _alone = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
    let (stopped, stop) = io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    lead_a_session(&mut command);
    let mut child = command.spawn()?;
    let stdout = child.stdout.take().map(OwnedFd::from);
    let stderr = child.stderr.take().map(OwnedFd::from);
    let leader = Leader {
        child: Some(child),
        status: None,
    };
    Ok((leader, Output::new([stdout, stderr], limit), stopped, stop))
}

/// Makes the child the leader of a new session, and so of a new process group, and leaves it
/// no descriptor of this process but the standard ones.
///
/// In a new session it has no terminal. It cannot take what the user types or put
/// keystrokes in, and a program that wants to ask for a password fails instead of waiting.
#[allow(unsafe_code)]
fn lead_a_session(command: &mut Command) {
    let numbers = fs::read_dir("/dev/fd").into_iter().flatten().flatten();
    let numbers = numbers.filter_map(|entry| entry.file_name().to_str()?.parse::<c_int>().ok());
    let highest = numbers.max().unwrap_or(1023);
    let prepare = move || {
        // SAFETY: the call takes nothing and touches no memory of this process.
        if unsafe { libc::setsid() } == -1 {
            return Err(io::Error::last_os_error());
        }
        for descriptor in 3..=highest {
            // Closed when the program starts, not now: one of them tells the parent if that
            // fails. A number that is not in use is an error without consequence.
            //
            // SAFETY: the call takes only numbers, and changes a flag that nobody else sees,
            // since the child has its own table of descriptors.
            unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        Ok(())
    };
    // SAFETY: between fork and exec only what a signal handler may do is allowed. The
    // closure makes two kinds of system calls and reads the error number. It does not
    // allocate, take a lock or panic.
    unsafe { command.pre_exec(prepare) };
}

/// A child process that leads a process group.
///
/// Its number is also that of the group. As long as the process has not been reaped the
/// number belongs to it, dead or alive, and signals reach only its group. Nothing is sent
/// afterwards. Dropping this ends the group unless the process has been reaped.
struct Leader {
    /// `None` once it has been reaped, or given to a thread that does it.
    child: Option<Child>,
    status: Option<ExitStatus>,
}

impl Leader {
    /// Reaps the process if it has ended, and returns whether it has been reaped.
    fn reap(&mut self) -> io::Result<bool> {
        let Some(child) = &mut self.child else {
            return Ok(true);
        };
        let status = child.try_wait();
        if !matches!(status, Ok(None)) {
            // Also after an error, which means that somebody else has reaped it.
            self.child = None;
        }
        self.status = status?;
        Ok(self.status.is_some())
    }

    /// Ends every process of the group and reaps the leader.
    fn end(&mut self) {
        let Some(child) = &self.child else {
            return;
        };
        // On macOS a process that is being created while the signal goes round does not get
        // it, so there is more than one round.
        for _ in 0..10 {
            if !kill_group(child) {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let until = Instant::now() + DYING;
        while Instant::now() < until {
            if self.reap().unwrap_or(true) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        if let Some(mut child) = self.child.take() {
            // Without the thread it stays a zombie, which does no harm but take a number.
            let _ = thread::Builder::new().spawn(move || child.wait());
        }
    }
}

impl Drop for Leader {
    fn drop(&mut self) {
        self.end();
    }
}

/// Sends SIGKILL to the group that `leader`, which has not been reaped, is the leader of.
/// Returns whether anybody was there to get it.
#[allow(unsafe_code)]
fn kill_group(leader: &Child) -> bool {
    libc::pid_t::try_from(leader.id()).is_ok_and(|group| {
        // SAFETY: the call takes only numbers. That the group is not our own follows from
        // `setsid`: a child for which it failed was never started.
        unsafe { libc::kill(-group, libc::SIGKILL) == 0 }
    })
}

/// Both output streams of a process, kept up to a limit that they share.
struct Output {
    /// `None` once a stream has ended.
    pipes: [Option<File>; 2],
    decoders: [Decoder; 2],
    texts: [String; 2],
    /// How many characters may still be added to the texts.
    room: usize,
    overflowed: bool,
    buffer: Vec<u8>,
}

impl Output {
    fn new(pipes: [Option<OwnedFd>; 2], limit: usize) -> Output {
        Output {
            pipes: pipes.map(|pipe| pipe.map(File::from)),
            decoders: Default::default(),
            texts: Default::default(),
            room: limit,
            overflowed: false,
            buffer: vec![0; 65_536],
        }
    }

    fn is_open(&self) -> bool {
        self.pipes.iter().any(Option::is_some)
    }

    /// Takes in what the pipes hold. Waits until there is something, until `until`, or until
    /// `other` is closed. Returns whether there was something.
    fn read(&mut self, other: Option<BorrowedFd<'_>>, until: Option<Instant>) -> io::Result<bool> {
        let [stdout, stderr] = &self.pipes;
        let sources = [
            stdout.as_ref().map(AsFd::as_fd),
            stderr.as_ref().map(AsFd::as_fd),
            other,
        ];
        let ready = wait_readable(sources, until)?;
        for (which, _) in ready.iter().enumerate().filter(|(_, ready)| **ready) {
            let Some(Some(pipe)) = self.pipes.get_mut(which) else {
                continue;
            };
            let count = match pipe.read(&mut self.buffer) {
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                other => other?,
            };
            let (decoder, text) = (&mut self.decoders[which], &mut self.texts[which]);
            let before = text.len();
            if count == 0 {
                self.pipes[which] = None;
                decoder.finish(text);
            } else {
                decoder.push(&self.buffer[..count], text);
            }
            let added = &text[before..];
            let length = text::len(added);
            if length > self.room {
                let kept = text::head(added, self.room).len();
                text.truncate(before + kept);
                self.overflowed = true;
            }
            self.room = self.room.saturating_sub(length);
        }
        Ok(ready.contains(&true))
    }

    /// Takes in what is left after the process group has been ended.
    fn drain(&mut self) -> io::Result<()> {
        let end = Instant::now() + LAST_WORDS;
        while self.is_open() && Instant::now() < end {
            if !self.read(None, Some(Instant::now() + SILENCE))? {
                break;
            }
        }
        Ok(())
    }
}

/// Waits until one of `sources` has something to read or has ended, or until `until`.
/// Returns which of them do.
#[allow(unsafe_code)]
fn wait_readable<const N: usize>(
    sources: [Option<BorrowedFd<'_>>; N],
    until: Option<Instant>,
) -> io::Result<[bool; N]> {
    let mut polled = sources.map(|source| libc::pollfd {
        // A negative descriptor is passed over.
        fd: source.map_or(-1, |source| source.as_raw_fd()),
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        let time = until.map_or(-1, |until| {
            let left = until.saturating_duration_since(Instant::now());
            // Rounded up, because a wait of zero for the last part of a millisecond would
            // be a busy loop.
            c_int::try_from(left.as_nanos().div_ceil(1_000_000)).unwrap_or(c_int::MAX)
        });
        // SAFETY: the pointer and the length describe `polled`, which outlives the call,
        // and every bit pattern is valid in the field that the call writes to.
        let count = unsafe { libc::poll(polled.as_mut_ptr(), N as libc::nfds_t, time) };
        if count >= 0 {
            return Ok(polled.map(|entry| entry.revents != 0));
        }
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// A subprocess with caller-supplied streams and a private process group.
/// Dropping it closes the group and reaps its leader.
pub struct ChildGroup {
    leader: Leader,
}

impl ChildGroup {
    /// Start a subprocess in its own session with the same descriptor
    /// isolation and lifetime guarantees as an ordinary shell command.
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        let _alone = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        lead_a_session(&mut command);
        Ok(Self {
            leader: Leader {
                child: Some(command.spawn()?),
                status: None,
            },
        })
    }

    /// Check for exit. Once the leader exits, end any remaining group members
    /// before reaping it, while its process group ID cannot have been reused.
    #[allow(unsafe_code)]
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let Some(child) = &self.leader.child else {
            return Ok(self.leader.status);
        };
        // SAFETY: waitid initializes the supplied siginfo_t. Zero is a valid
        // initial value and leaves si_pid zero when no status is available.
        let ready = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            if libc::waitid(
                libc::P_PID,
                child.id() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            ) == -1
            {
                return Err(io::Error::last_os_error());
            }
            info.si_pid() != 0
        };
        if ready {
            self.leader.end();
        }
        Ok(self.leader.status)
    }
}
