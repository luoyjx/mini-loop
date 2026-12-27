//! The system calls that the standard library does not offer. All unsafe code of the
//! program is here, behind functions that are safe to call.
//!
//! Mounts are handled through file descriptors, as Linux does since 5.12: a new mount or a
//! copy of one is attached nowhere until [`attach`] puts it in its place.

use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::ptr;

/// The path that stands for "the descriptor itself".
const ITSELF: *const c_char = c"".as_ptr();

// Constants of Landlock, from the kernel's linux/landlock.h.
const CREATE_RULESET_VERSION: c_uint = 1;
const RULE_PATH_BENEATH: c_uint = 1;
const ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
const ACCESS_FS_REFER: u64 = 1 << 13;

/// The value of a system call, or the error that it left behind.
fn checked(result: c_long) -> io::Result<c_long> {
    match result {
        0.. => Ok(result),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Takes over the descriptor that a system call has opened.
///
/// # Safety
/// `result` must come from a call that returns a new descriptor.
#[allow(unsafe_code)]
unsafe fn opened(result: c_long) -> io::Result<OwnedFd> {
    let descriptor = checked(result)? as c_int;
    // SAFETY: the call opened it just now, so nobody else owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

/// Closes every descriptor that the caller left open, apart from the standard streams.
/// To be called before the program opens one itself.
#[allow(unsafe_code)]
pub fn close_inherited() -> io::Result<()> {
    // SAFETY: the program owns no descriptor yet, so it cannot lose one.
    checked(unsafe { libc::syscall(libc::SYS_close_range, 3, c_uint::MAX, 0) })?;
    Ok(())
}

/// Leaves the keys behind that the kernel keeps for the session of the caller.
#[allow(unsafe_code)]
pub fn leave_keyring() -> io::Result<()> {
    // SAFETY: a null pointer asks for a new keyring without a name.
    let joined = checked(unsafe {
        libc::syscall(
            libc::SYS_keyctl,
            libc::KEYCTL_JOIN_SESSION_KEYRING,
            ptr::null::<c_char>(),
        )
    });
    match joined {
        // A kernel without keyrings has nothing to leave behind.
        Err(error) if error.raw_os_error() != Some(libc::ENOSYS) => Err(error),
        _ => Ok(()),
    }
}

/// The user and the group that the program was started by.
#[allow(unsafe_code)]
pub fn identity() -> (u32, u32) {
    // SAFETY: both calls only return a number.
    unsafe { (libc::getuid(), libc::getgid()) }
}

/// Moves the process into new namespaces.
#[allow(unsafe_code)]
pub fn unshare(namespaces: c_int) -> io::Result<()> {
    // SAFETY: the call takes a number and touches no memory of the process.
    checked(unsafe { libc::unshare(namespaces) }.into())?;
    Ok(())
}

/// Lets children report how they ended, also if the caller had switched that off.
#[allow(unsafe_code)]
pub fn expect_children() {
    // SAFETY: the default action runs no code of the program. The call cannot fail for a
    // signal that exists.
    unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) };
}

/// Splits the process in two. Returns the id of the child, or `None` in the child.
#[allow(unsafe_code)]
pub fn fork() -> io::Result<Option<i32>> {
    // SAFETY: the program has a single thread, so the child has everything that its
    // thread needs, and no lock is held by a thread that the child lacks.
    let child = checked(unsafe { libc::fork() }.into())? as i32;
    Ok((child != 0).then_some(child))
}

/// Waits until a child has ended: the given one, or any for -1.
#[allow(unsafe_code)]
pub fn wait(child: i32) -> io::Result<(i32, ExitStatus)> {
    let mut status = 0;
    loop {
        // SAFETY: the pointer is to a local variable that outlives the call.
        match checked(unsafe { libc::waitpid(child, &raw mut status, 0) }.into()) {
            Ok(ended) => return Ok((ended as i32, ExitStatus::from_raw(status))),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Makes the command run in a session of its own, away from the terminal of the caller.
#[allow(unsafe_code)]
pub fn in_new_session(command: &mut Command) {
    let new_session = || {
        // SAFETY: the call takes nothing and touches no memory of the process.
        checked(unsafe { libc::setsid() }.into())?;
        Ok(())
    };
    // SAFETY: the closure makes one system call, which is allowed between fork and exec,
    // and allocates nothing.
    unsafe { command.pre_exec(new_session) };
}

/// Has the kernel kill this process as soon as its parent ends.
#[allow(unsafe_code)]
pub fn die_with_parent() -> io::Result<()> {
    // SAFETY: the option takes the number of a signal.
    checked(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as c_ulong) }.into())?;
    Ok(())
}

/// Keeps other processes of the user from tracing this one and from following the links
/// below its /proc directory.
#[allow(unsafe_code)]
pub fn forbid_tracing() -> io::Result<()> {
    // SAFETY: the option takes a number.
    checked(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0 as c_ulong) }.into())?;
    Ok(())
}

/// Keeps this process and its children from gaining rights by starting a program.
#[allow(unsafe_code)]
pub fn forbid_new_privileges() -> io::Result<()> {
    // SAFETY: the option takes a number, and three more that have to be zero.
    let result = unsafe {
        let zero: c_ulong = 0;
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as c_ulong, zero, zero, zero)
    };
    checked(result.into())?;
    Ok(())
}

/// Gives up all capabilities, for every program that this process starts as well.
#[allow(unsafe_code)]
pub fn drop_capabilities() -> io::Result<()> {
    for capability in 0.. {
        // SAFETY: the option takes the number of a capability.
        let dropped =
            checked(unsafe { libc::prctl(libc::PR_CAPBSET_DROP, capability as c_ulong) }.into());
        match dropped {
            Ok(_) => {}
            // This kernel knows no more of them.
            Err(error)
                if error.raw_os_error() == Some(libc::EINVAL)
                    && capability > libc::CAP_CHECKPOINT_RESTORE =>
            {
                break;
            }
            Err(error) => return Err(error),
        }
    }
    let header = libc::__user_cap_header_struct {
        version: libc::_LINUX_CAPABILITY_VERSION_3,
        pid: 0,
    };
    let none = libc::__user_cap_data_struct {
        effective: 0,
        permitted: 0,
        inheritable: 0,
    };
    let sets = [none; libc::_LINUX_CAPABILITY_U32S_3];
    // SAFETY: the third version of the call reads one header and two sets, and both
    // outlive it.
    checked(unsafe { libc::syscall(libc::SYS_capset, &raw const header, sets.as_ptr()) })?;
    Ok(())
}

/// Lets this process and all that it starts open files for writing only in the given
/// places. The mounts have the same effect, except on a named pipe: everybody can write into
/// one that is on a read-only mount.
///
/// Refuses to run without Landlock ABI 2 or newer.
#[allow(unsafe_code)]
pub fn write_only_in(places: &[OwnedFd]) -> io::Result<()> {
    // `struct landlock_path_beneath_attr`.
    #[repr(C, packed)]
    struct Rule {
        allowed: u64,
        place: c_int,
    }

    // SAFETY: with this flag the call reads nothing and returns a number.
    let version = checked(unsafe {
        let nothing = ptr::null::<c_char>();
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            nothing,
            0,
            CREATE_RULESET_VERSION,
        )
    });
    // The first version would also keep files from being moved to another directory.
    if version? < 2 {
        return Err(io::Error::other("Landlock ABI is too old"));
    }
    // The start of `struct landlock_ruleset_attr`. The kernel takes the rest as zero.
    let limited = ACCESS_FS_WRITE_FILE | ACCESS_FS_REFER;
    // SAFETY: the size is that of `limited`, which outlives the call, and the call opens a
    // new descriptor.
    let rules = unsafe {
        let size = size_of_val(&limited);
        opened(libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const limited,
            size,
            0,
        ))
    }?;
    let allow = |allowed, place: BorrowedFd| {
        let rule = Rule {
            allowed,
            place: place.as_raw_fd(),
        };
        let rules = rules.as_raw_fd();
        // SAFETY: a rule of this kind is a `Rule`, and it outlives the call.
        checked(unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                rules,
                RULE_PATH_BENEATH,
                &raw const rule,
                0,
            )
        })
    };
    // Where files can be moved to is up to the mounts.
    allow(ACCESS_FS_REFER, open(Path::new("/"))?.as_fd())?;
    for place in places {
        allow(ACCESS_FS_WRITE_FILE, place.as_fd())?;
    }
    // SAFETY: the call takes two numbers.
    checked(unsafe { libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0) })?;
    Ok(())
}

/// Refers to what is at `path`, which must not lead through a symbolic link: the command
/// could not have changed the path since it was looked up. A link at its end is meant itself.
#[allow(unsafe_code)]
pub fn open(path: &Path) -> io::Result<File> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // `struct open_how`: flags, mode, resolve.
    let how = [flags as u64, 0, libc::RESOLVE_NO_SYMLINKS];
    // SAFETY: the path ends with a zero, the size is that of `how`, and both outlive the
    // call, which opens a new descriptor.
    let file = unsafe {
        opened(libc::syscall(
            libc::SYS_openat2,
            libc::AT_FDCWD,
            path.as_ptr(),
            how.as_ptr(),
            size_of_val(&how),
        ))
    };
    Ok(file?.into())
}

/// A copy of the mount at `place` and of all mounts below it.
#[allow(unsafe_code)]
pub fn copy(place: &impl AsFd) -> io::Result<OwnedFd> {
    let flags = libc::OPEN_TREE_CLONE
        | libc::OPEN_TREE_CLOEXEC
        | libc::AT_RECURSIVE as c_uint
        | libc::AT_EMPTY_PATH as c_uint;
    let place = place.as_fd().as_raw_fd();
    // SAFETY: the path is a constant, and the call opens a new descriptor.
    unsafe { opened(libc::syscall(libc::SYS_open_tree, place, ITSELF, flags)) }
}

/// A mount of a new file system.
#[allow(unsafe_code)]
pub fn create(kind: &CStr, options: &[(&CStr, &CStr)], attributes: u64) -> io::Result<OwnedFd> {
    // SAFETY: the name ends with a zero, and the call opens a new descriptor.
    let context = unsafe {
        opened(libc::syscall(
            libc::SYS_fsopen,
            kind.as_ptr(),
            libc::FSOPEN_CLOEXEC,
        ))
    }?;
    let configure = |command: c_uint, name: *const c_char, value: *const c_char| {
        let context = context.as_raw_fd();
        // SAFETY: only used below, where each command gets the name and the value that it
        // reads, or null pointers if it reads none.
        checked(unsafe { libc::syscall(libc::SYS_fsconfig, context, command, name, value, 0) })
    };
    for (name, value) in options {
        configure(libc::FSCONFIG_SET_STRING, name.as_ptr(), value.as_ptr())?;
    }
    configure(libc::FSCONFIG_CMD_CREATE, ptr::null(), ptr::null())?;
    // SAFETY: the call takes numbers and opens a new descriptor.
    unsafe {
        opened(libc::syscall(
            libc::SYS_fsmount,
            context.as_raw_fd(),
            libc::FSMOUNT_CLOEXEC,
            attributes as c_uint,
        ))
    }
}

/// Puts a mount on top of what is at `place`.
#[allow(unsafe_code)]
pub fn attach(mount: &OwnedFd, place: &File) -> io::Result<()> {
    let flags = libc::MOVE_MOUNT_F_EMPTY_PATH | libc::MOVE_MOUNT_T_EMPTY_PATH;
    let (mount, place) = (mount.as_raw_fd(), place.as_raw_fd());
    // SAFETY: both paths are constants.
    checked(unsafe { libc::syscall(libc::SYS_move_mount, mount, ITSELF, place, ITSELF, flags) })?;
    Ok(())
}

/// Adds attributes to a mount and to all mounts below it.
pub fn restrict(mount: &impl AsFd, attributes: u64) -> io::Result<()> {
    change(mount, attributes, 0)
}

/// Cuts the mount and all mounts below it off from the namespace that they come from, so
/// that what is mounted there later does not appear here.
pub fn isolate(mount: &impl AsFd) -> io::Result<()> {
    change(mount, 0, libc::MS_PRIVATE)
}

#[allow(unsafe_code)]
fn change(mount: &impl AsFd, attributes: u64, propagation: u64) -> io::Result<()> {
    let change = libc::mount_attr {
        attr_set: attributes,
        attr_clr: 0,
        propagation,
        userns_fd: 0,
    };
    // SAFETY: the path is a constant, the size is that of `change`, and that outlives the
    // call.
    checked(unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            mount.as_fd().as_raw_fd(),
            ITSELF,
            libc::AT_EMPTY_PATH | libc::AT_RECURSIVE,
            &raw const change,
            size_of_val(&change),
        )
    })?;
    Ok(())
}
