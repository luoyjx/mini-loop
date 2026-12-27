//! The processes around a confined command.
//!
//! ```text
//! caller ── ml-confine ──┬── first process ── command ── whatever it starts
//!              waits     │   builds the view, gives up all rights, reaps
//!                        └ user, mount, PID, IPC, UTS and perhaps network namespace
//! ```
//!
//! When the first process of a PID namespace ends, the kernel kills all others in it, even
//! those that have left their session. So nothing survives the command, and because the
//! first process dies with ml-confine, nothing survives that either.

mod filter;
mod sys;
mod view;

use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::process::{self, Command, ExitStatus, Stdio};
use std::{env, path::Path};

use seccompiler::{BpfProgram, TargetArch, apply_filter};

use crate::Refusal;
use crate::policy::Plan;

/// Names the step that failed and what usually makes it fail.
trait Step<T> {
    fn step(self, step: impl Display, usual_cause: &str) -> Result<T, Refusal>;
}

impl<T> Step<T> for io::Result<T> {
    fn step(self, step: impl Display, usual_cause: &str) -> Result<T, Refusal> {
        self.map_err(|error| {
            let cause = match error.raw_os_error() {
                Some(libc::ENOSYS) => "a required system call is unavailable",
                _ => usual_cause,
            };
            Refusal::unavailable(format!("{step}: {error}; {cause}"))
        })
    }
}

/// Runs a command as the plan allows and returns its exit code. Everything that it started
/// has ended by then.
pub fn run(plan: &Plan, command: Command) -> Result<u8, Refusal> {
    let few_resources = "the system is short of processes, descriptors or memory";
    let filter = TargetArch::try_from(env::consts::ARCH)
        .and_then(|arch| filter::program(arch, plan.allow_network))
        .map_err(|error| Refusal::unavailable(format!("the filter for system calls: {error}")))?;
    check_streams()?;
    sys::close_inherited().step("closing descriptors", few_resources)?;
    sys::expect_children();
    enter_namespaces(plan.allow_network)?;
    // Holds for the first process as well: the command could act through it otherwise,
    // and get at the mounts outside, where this program was started from.
    sys::forbid_tracing().step("protecting the first process", few_resources)?;
    let (here, there) = UnixStream::pair().step("making a socket pair", few_resources)?;
    match sys::fork().step("starting the first process", few_resources)? {
        Some(first) => {
            drop(there);
            let (_, status) = sys::wait(first).step("waiting", few_resources)?;
            drop(here);
            Ok(code(status))
        }
        None => {
            drop(here);
            let ended = first_process(there, plan, filter, command);
            process::exit(ended.unwrap_or_else(|refusal| refusal.report()).into())
        }
    }
}

/// The status that a shell reports for a command that ended like this.
fn code(status: ExitStatus) -> u8 {
    let code = status.code().or(status.signal().map(|signal| 128 + signal));
    code.and_then(|code| u8::try_from(code).ok())
        .unwrap_or(u8::MAX)
}

/// The caller may supply pipes, terminals, /dev/null and a file as input. Even a
/// read-only file descriptor can expose its original mount via /proc/self/fd.
/// Refuse sockets as well, since they can transfer file descriptors.
fn check_streams() -> Result<(), Refusal> {
    let (input, output, error) = (io::stdin(), io::stdout(), io::stderr());
    for (index, stream) in [input.as_fd(), output.as_fd(), error.as_fd()]
        .into_iter()
        .enumerate()
    {
        let stream = file(stream).map_err(Refusal::unavailable)?;
        let metadata = stream.metadata().map_err(Refusal::unavailable)?;
        let kind = metadata.file_type();
        if kind.is_dir() {
            return Err(Refusal::wrong("a standard stream is a directory"));
        }
        if kind.is_fifo() || (index == 0 && kind.is_file()) {
            continue;
        }
        if kind.is_char_device() {
            use std::io::IsTerminal;
            let null = fs::metadata(Path::new("/dev/null")).map_err(Refusal::unavailable)?;
            if stream.is_terminal() || metadata.rdev() == null.rdev() {
                continue;
            }
        }
        return Err(Refusal::wrong(format!(
            "unsafe standard stream {index}: use a pipe"
        )));
    }
    Ok(())
}

fn file(stream: BorrowedFd<'_>) -> io::Result<File> {
    Ok(stream.try_clone_to_owned()?.into())
}

fn enter_namespaces(allow_network: bool) -> Result<(), Refusal> {
    let (user, group) = sys::identity();
    sys::unshare(libc::CLONE_NEWUSER).step(
        "creating a user namespace",
        "the system does not let ordinary users do this, or a container forbids it",
    )?;
    for (file, text) in [
        // Required of ordinary users before they may map a group.
        ("/proc/self/setgroups", "deny".to_owned()),
        ("/proc/self/uid_map", format!("{user} {user} 1")),
        ("/proc/self/gid_map", format!("{group} {group} 1")),
        // In a namespace of its own the command would have all capabilities again, and
        // with them the parts of the kernel that are hardest to get right.
        ("/proc/sys/user/max_user_namespaces", "0".to_owned()),
    ] {
        fs::write(file, text).step(
            format!("writing {file}"),
            "Ubuntu lets only programs with an AppArmor profile use a user namespace, \
             unless kernel.apparmor_restrict_unprivileged_userns is 0",
        )?;
    }
    let network = if allow_network { 0 } else { libc::CLONE_NEWNET };
    let others = libc::CLONE_NEWNS | libc::CLONE_NEWPID | libc::CLONE_NEWIPC | libc::CLONE_NEWUTS;
    sys::unshare(others | network).step(
        "creating the other namespaces",
        "a limit such as user.max_net_namespaces is reached, or a container forbids it",
    )
}

/// Prepares everything for the command, runs it, and ends when it has ended.
fn first_process(
    parent: UnixStream,
    plan: &Plan,
    filter: BpfProgram,
    mut command: Command,
) -> Result<u8, Refusal> {
    stay_with(parent).step("following ml-confine", "ml-confine was killed")?;
    let writable = view::build(plan)?;
    command.stdin(input().map_err(|error| {
        Refusal::wrong(format!(
            "the command cannot open the file that is its standard input: {error}"
        ))
    })?);
    give_up_rights(filter, &writable)?;
    drop(writable);

    sys::in_new_session(&mut command);
    let child = command.spawn().map_err(|error| Refusal {
        code: if error.kind() == ErrorKind::NotFound {
            127
        } else {
            126
        },
        reason: format!("{:?}: {error}", command.get_program()),
    })?;
    loop {
        // Processes whose parent has ended become children of this one.
        let (ended, status) = sys::wait(-1).step("waiting", "")?;
        if ended.cast_unsigned() == child.id() {
            return Ok(code(status));
        }
    }
}

/// Makes this process end with its parent, which holds the other end of the socket.
fn stay_with(mut parent: UnixStream) -> io::Result<()> {
    sys::die_with_parent()?;
    // The kernel sends no signal if the parent has ended already. Then its end of the
    // socket is closed.
    parent.set_nonblocking(true)?;
    match parent.read(&mut [0]) {
        Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(()),
        _ => Err(ErrorKind::BrokenPipe.into()),
    }
}

/// The standard input for the command. A file is opened again: the descriptor from outside
/// belongs to a mount that may be writable, and with /proc/self/fd/0 the command could
/// open the file for writing there.
fn input() -> io::Result<Stdio> {
    let mut outside = file(io::stdin().as_fd())?;
    let about = outside.metadata()?;
    // What has no name any more, like the text of a here-document, is of no use to others.
    if !about.is_file() || about.nlink() == 0 {
        return Ok(Stdio::inherit());
    }
    let mut inside = File::open(fs::read_link("/proc/self/fd/0")?)?;
    let found = inside.metadata()?;
    if (found.dev(), found.ino()) != (about.dev(), about.ino()) {
        return Err(io::Error::other("another file has taken its place"));
    }
    inside.seek(SeekFrom::Start(outside.stream_position()?))?;
    Ok(inside.into())
}

/// Leaves this process with no more rights than the command gets.
fn give_up_rights(filter: BpfProgram, writable: &[std::os::fd::OwnedFd]) -> Result<(), Refusal> {
    let forbidden = "a container may forbid the call";
    sys::leave_keyring().step("leaving the keyring of the session", forbidden)?;
    sys::drop_capabilities().step("giving up the capabilities", forbidden)?;
    sys::forbid_new_privileges().step("forbidding new privileges", forbidden)?;
    sys::write_only_in(writable).step(
        "limiting file writes",
        "Landlock ABI 2 or newer must be enabled (Linux 5.19+)",
    )?;
    apply_filter(&filter)
        .map_err(|error| Refusal::unavailable(format!("the filter for system calls: {error}")))
}
