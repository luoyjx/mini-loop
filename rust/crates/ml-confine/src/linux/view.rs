//! The file system as the command sees it.

use std::env;
use std::ffi::CStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, symlink};
use std::path::Path;

use super::{Step, sys};
use crate::Refusal;
use crate::policy::{self, Plan};

/// Holds for all mounts but those of devices. A read-only mount does not keep anybody from
/// writing to a device, and one that the user may use can be in any directory.
const PLAIN: u64 = libc::MOUNT_ATTR_NOSUID | libc::MOUNT_ATTR_NODEV;
const READ_ONLY: u64 = PLAIN | libc::MOUNT_ATTR_RDONLY;
const NO_PROGRAMS: u64 = libc::MOUNT_ATTR_NOEXEC;

/// The devices that shells and common programs need.
const DEVICES: [&str; 6] = [
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
];
/// The symbolic links that belong into /dev.
const LINKS: [(&str, &str); 5] = [
    ("/dev/ptmx", "pts/ptmx"),
    ("/dev/fd", "/proc/self/fd"),
    ("/dev/stdin", "/proc/self/fd/0"),
    ("/dev/stdout", "/proc/self/fd/1"),
    ("/dev/stderr", "/proc/self/fd/2"),
];

/// Shared memory stays in memory for as long as the command runs, whoever made it. So it
/// has a limit: enough for a few processes that work together, and not a burden for the
/// machine.
const SHARED_MEMORY: [(&CStr, &CStr); 3] = [
    (c"mode", c"1777"),
    (c"size", c"256m"),
    (c"nr_inodes", c"64k"),
];

const CONTAINER: &str = "a container may forbid the call";

/// Turns the mounts of this namespace into what the command may see and enters the
/// directory of the plan again. The old one belongs to a mount that lies under a new one.
///
/// Returns the mounts that the command can write to.
pub fn build(plan: &Plan) -> Result<Vec<OwnedFd>, Refusal> {
    let root = sys::open(Path::new("/")).step("the root directory", CONTAINER)?;
    sys::isolate(&root).step("isolating the mounts", CONTAINER)?;

    // Copies of what stays as it is, taken before the originals become read-only.
    let mut copies = vec![];
    for path in &plan.writable {
        let copy = sys::open(path)
            .and_then(|place| sys::copy(&place))
            .and_then(|copy| sys::restrict(&copy, PLAIN).map(|()| copy))
            .step(
                format!("copying the mount of the writable root {path:?}"),
                CONTAINER,
            )?;
        copies.push(copy);
    }
    let mut devices = vec![];
    for path in DEVICES {
        let device = device(Path::new(path)).step(
            format!("copying the mount of {path}"),
            "it is missing in a small container",
        )?;
        devices.push((path, device));
    }
    sys::restrict(&root, READ_ONLY).step("making the mounts read-only", CONTAINER)?;

    for (path, copy) in plan.writable.iter().zip(&copies) {
        sys::open(path)
            .and_then(|place| sys::attach(copy, &place))
            .step(format!("mounting the writable root {path:?}"), CONTAINER)?;
    }
    for path in &plan.pinned {
        sys::open(path)
            .and_then(|place| sys::attach(&sys::copy(&place)?, &place))
            .step(format!("holding {path:?} in its place"), CONTAINER)?;
    }
    proc().step(
        "mounting a new /proc",
        "a container that hides parts of /proc forbids it",
    )?;
    let (dev, covers) = dev(&devices).step("making a new /dev", CONTAINER)?;
    copies.push(dev);
    for path in &plan.unreadable {
        covers
            .put_over(path)
            .step(format!("covering the unreadable root {path:?}"), CONTAINER)?;
    }

    let entered = env::set_current_dir(&plan.directory)
        .and_then(|()| policy::identity(Path::new(".")))
        .step("entering the current directory again", CONTAINER)?;
    if entered != plan.identity {
        return Err(Refusal::unavailable(
            "another directory is mounted over the current one",
        ));
    }
    Ok(copies)
}

/// A copy of the mount of one device.
fn device(path: &Path) -> io::Result<OwnedFd> {
    let place = sys::open(path)?;
    // Whatever it is, everybody will be able to write to it.
    if !place.metadata()?.file_type().is_char_device() {
        return Err(io::Error::other("it is not a device"));
    }
    sys::copy(&place)
}

/// Nothing below /proc has to be writable for ordinary programs, and as root the command
/// could change settings of the whole machine there.
fn proc() -> io::Result<()> {
    let proc = sys::create(c"proc", &[], READ_ONLY | NO_PROGRAMS)?;
    sys::attach(&proc, &sys::open(Path::new("/proc"))?)
}

/// A new /dev with little in it. Only shared memory and terminals can be made there.
fn dev(devices: &[(&str, OwnedFd)]) -> io::Result<(OwnedFd, Covers)> {
    let dev = sys::create(c"tmpfs", &[(c"mode", c"755")], PLAIN | NO_PROGRAMS)?;
    sys::attach(&dev, &sys::open(Path::new("/dev"))?)?;
    for (path, device) in devices {
        File::create(path)?;
        sys::attach(device, &sys::open(Path::new(path))?)?;
    }
    for (link, target) in LINKS {
        symlink(target, link)?;
    }
    fs::create_dir("/dev/pts")?;
    fs::create_dir("/dev/shm")?;
    let covers = Covers::new()?;
    sys::restrict(&dev, libc::MOUNT_ATTR_RDONLY)?;

    let memory = sys::create(c"tmpfs", &SHARED_MEMORY, PLAIN)?;
    sys::attach(&memory, &sys::open(Path::new("/dev/shm"))?)?;
    let options = [(c"mode", c"620"), (c"ptmxmode", c"666")];
    let terminals = sys::create(c"devpts", &options, libc::MOUNT_ATTR_NOSUID | NO_PROGRAMS)?;
    sys::attach(&terminals, &sys::open(Path::new("/dev/pts"))?)?;
    Ok((dev, covers))
}

/// What is put over unreadable roots: a directory and a file that nobody may open. They are
/// in the new /dev, at a place that no path leads to once shared memory is mounted over it.
struct Covers {
    directory: File,
    file: File,
}

impl Covers {
    fn new() -> io::Result<Covers> {
        let (directory, file) = (Path::new("/dev/shm/directory"), Path::new("/dev/shm/file"));
        DirBuilder::new().mode(0o000).create(directory)?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o000)
            .open(file)?;
        Ok(Covers {
            directory: sys::open(directory)?,
            file: sys::open(file)?,
        })
    }

    fn put_over(&self, path: &Path) -> io::Result<()> {
        let place = match sys::open(path) {
            // The new /dev and /proc do not have everything that the old ones had.
            Err(error) if error.kind() == ErrorKind::NotFound && policy::is_replaced(path) => {
                return Ok(());
            }
            place => place?,
        };
        let kind = place.metadata()?.file_type();
        if kind.is_symlink() {
            return Err(io::Error::other("it has become a symbolic link"));
        }
        let cover = if kind.is_dir() {
            &self.directory
        } else {
            &self.file
        };
        sys::attach(&sys::copy(cover)?, &place)
    }
}
