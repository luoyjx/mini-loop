//! Paths: where symbolic links lead, and opening files without following any.
//!
//! A path is checked first and used afterwards, and a command that is still running can put
//! a symbolic link into it in between. So the check replaces every link by what it points
//! to, and the use goes down from the root directory name by name and follows none.
//!
//! What this does not cover: a directory that is moved away while a file in it is being
//! opened or written, and a file that has a second name (a hard link) somewhere else.

use std::collections::HashMap;
use std::ffi::{CString, OsStr, OsString, c_int, c_uint};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write as _};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use ml_protocol::ids::random_hex;
use ml_protocol::text::quoted;

/// Opens a directory only to look up names in it, for which nobody needs the permission to
/// list it.
#[cfg(target_os = "macos")]
const LOOK_UP: c_int = libc::O_SEARCH | libc::O_NOFOLLOW;
#[cfg(target_os = "linux")]
const LOOK_UP: c_int = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;

/// What the system says about an error, without the number of the error.
pub(crate) fn message(error: &io::Error) -> String {
    let text = error.to_string();
    let end = text.rfind(" (os error ").unwrap_or(text.len());
    text[..end].to_owned()
}

/// A failed system call as Python words it, without a path.
pub(crate) fn reason(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(number) => format!("[Errno {number}] {}", message(error)),
        None => error.to_string(),
    }
}

/// A failed system call as Python words it, with the path that it was about.
pub(crate) fn os_error(error: &io::Error, path: &Path) -> String {
    format!("{}: {}", reason(error), quoted(&path.to_string_lossy()))
}

/// What remains to be done to resolve a path.
enum Step {
    Name(OsString),
    /// The names that this link points to have been walked.
    End(PathBuf),
}

/// The names in `path`, the last one first.
fn steps(path: &Path) -> impl Iterator<Item = Step> {
    path.components().rev().filter_map(|part| match part {
        Component::Normal(name) => Some(Step::Name(name.to_owned())),
        Component::ParentDir => Some(Step::Name("..".into())),
        Component::CurDir | Component::RootDir | Component::Prefix(_) => None,
    })
}

/// The absolute `path` with every symbolic link replaced by what it points to. What does not
/// exist stays as it is. A link that leads back to itself is an error.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err("embedded null byte".into());
    }
    let mut resolved = PathBuf::from("/");
    let mut left: Vec<Step> = steps(path).collect();
    // Where each link leads, or `None` while the names that it points to are being walked.
    let mut links: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    while let Some(step) = left.pop() {
        match step {
            Step::Name(name) if name == ".." => {
                resolved.pop();
            }
            Step::Name(name) => {
                resolved.push(name);
                match links.get(&resolved) {
                    Some(Some(target)) => resolved.clone_from(target),
                    Some(None) => return Err(loop_error(resolved, left)),
                    None => {
                        let Ok(target) = fs::read_link(&resolved) else {
                            continue;
                        };
                        links.insert(resolved.clone(), None);
                        left.push(Step::End(resolved.clone()));
                        left.extend(steps(&target));
                        if target.is_absolute() {
                            resolved = PathBuf::from("/");
                        } else {
                            resolved.pop();
                        }
                    }
                }
            }
            Step::End(link) => {
                links.insert(link, Some(resolved.clone()));
            }
        }
    }
    Ok(resolved)
}

/// The names after the loop are not looked at, and could be links to anywhere. So the path is
/// refused even if they lead out of the loop again, as in `loop/../file`.
fn loop_error(link: PathBuf, left: Vec<Step>) -> String {
    let rest = left.into_iter().rev().filter_map(|step| match step {
        Step::Name(name) => Some(name),
        Step::End(_) => None,
    });
    let path = normalized(&rest.fold(link, |path, name| path.join(name)));
    format!("Symlink loop from {}", quoted(&path.to_string_lossy()))
}

/// The absolute `path` without `..`, each of which removes the name before it, whether or not
/// that is a symbolic link.
pub(crate) fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    out
}

/// Opens a file to read it. `path` must be [resolved](resolve): a symbolic link in it has
/// been put there since, and is an error.
pub(crate) fn open(path: &Path) -> io::Result<File> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    };
    let mut directory = OwnedFd::from(File::open("/")?);
    for name in parent.iter().skip(1) {
        directory = open_at(directory.as_fd(), name, LOOK_UP, 0)?;
    }
    // Without `O_NONBLOCK`, opening a named pipe waits until somebody writes to it.
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let file = File::from(open_at(directory.as_fd(), name, flags, 0)?);
    let kind = file.metadata()?.file_type();
    if kind.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    if !kind.is_file() {
        return Err(io::Error::other("Not a regular file"));
    }
    Ok(file)
}

/// Gives the file `path` a new content, or leaves it exactly as it was. Creates the
/// directories that are missing. `path` must be [resolved](resolve).
pub(crate) fn replace(path: &Path, content: &[u8]) -> Result<(), String> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(os_error(&io::Error::from_raw_os_error(libc::EISDIR), path));
    };
    let directory = create_directory(parent)?;
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".{}.tmp", random_hex(16)));
    let beside = parent.join(&temporary);

    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    let written = match open_at(directory.as_fd(), &temporary, flags, 0o666) {
        Err(error) => return Err(os_error(&error, &beside)),
        Ok(file) => {
            let mut file = File::from(file);
            // Without this the new name could reach the disk before the content does.
            file.write_all(content).and_then(|()| file.sync_all())
        }
    };
    let replaced = written.map_err(|error| reason(&error)).and_then(|()| {
        rename_at(directory.as_fd(), &temporary, name).map_err(|error| {
            let target = quoted(&path.to_string_lossy());
            format!("{} -> {target}", os_error(&error, &beside))
        })
    });
    if replaced.is_err() {
        // The file is as it was, so what went wrong first is what counts.
        let _ = unlink_at(directory.as_fd(), &temporary);
    } else if let Ok(directory) = open_at(directory.as_fd(), OsStr::new("."), libc::O_RDONLY, 0) {
        // The file has its new content. That it also has it after a power failure cannot be
        // promised on every file system.
        let _ = File::from(directory).sync_all();
    }
    replaced
}

/// Opens the directory `path`, and creates what is missing of it.
fn create_directory(path: &Path) -> Result<OwnedFd, String> {
    let root = File::open("/").map_err(|error| os_error(&error, Path::new("/")))?;
    let mut directory = OwnedFd::from(root);
    let mut reached = PathBuf::from("/");
    for name in path.iter().skip(1) {
        reached.push(name);
        let mut next = open_at(directory.as_fd(), name, LOOK_UP, 0);
        if next
            .as_ref()
            .is_err_and(|it| it.kind() == ErrorKind::NotFound)
        {
            match make_directory_at(directory.as_fd(), name) {
                // Somebody else may have been faster.
                Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                    return Err(os_error(&error, &reached));
                }
                _ => next = open_at(directory.as_fd(), name, LOOK_UP, 0),
            }
        }
        directory = next.map_err(|error| match error.raw_os_error() {
            // The model is told that the directory could not be created.
            Some(libc::ENOTDIR) if reached == path => {
                os_error(&io::Error::from_raw_os_error(libc::EEXIST), path)
            }
            _ => os_error(&error, path),
        })?;
    }
    Ok(directory)
}

/// `openat`, repeated when a signal interrupts it.
#[allow(unsafe_code)]
fn open_at(
    directory: BorrowedFd<'_>,
    name: &OsStr,
    flags: c_int,
    mode: c_uint,
) -> io::Result<OwnedFd> {
    let name = CString::new(name.as_bytes())?;
    let descriptor = loop {
        // SAFETY: `name` ends with a zero byte and lives until the call returns, and the
        // mode has the type that the variable argument is read with.
        let result = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_CLOEXEC,
                mode,
            )
        };
        match check(result) {
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            other => break other?,
        }
    };
    // SAFETY: the call has just returned this descriptor, so it is open and nobody else
    // has it.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

fn make_directory_at(directory: BorrowedFd<'_>, name: &OsStr) -> io::Result<()> {
    make_directory_mode(directory, name, 0o777)
}

#[allow(unsafe_code)]
fn make_directory_mode(
    directory: BorrowedFd<'_>,
    name: &OsStr,
    mode: libc::mode_t,
) -> io::Result<()> {
    let name = CString::new(name.as_bytes())?;
    // SAFETY: `name` ends with a zero byte and lives until the call returns.
    check(unsafe { libc::mkdirat(directory.as_raw_fd(), name.as_ptr(), mode) }).map(drop)
}

/// Renames `from` to `to` within `directory`.
#[allow(unsafe_code)]
fn rename_at(directory: BorrowedFd<'_>, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let (from, to) = (CString::new(from.as_bytes())?, CString::new(to.as_bytes())?);
    let directory = directory.as_raw_fd();
    // SAFETY: both names end with a zero byte and live until the call returns.
    check(unsafe { libc::renameat(directory, from.as_ptr(), directory, to.as_ptr()) }).map(drop)
}

#[allow(unsafe_code)]
fn unlink_at(directory: BorrowedFd<'_>, name: &OsStr) -> io::Result<()> {
    let name = CString::new(name.as_bytes())?;
    // SAFETY: `name` ends with a zero byte and lives until the call returns.
    check(unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) }).map(drop)
}

fn check(result: c_int) -> io::Result<c_int> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// An open directory for one principal's resources. Every operation below it uses
/// a single component relative to this descriptor and refuses symbolic links.
#[derive(Debug)]
pub struct ResourceDir(File);

impl ResourceDir {
    /// Open a resolved absolute directory. Missing directories, if requested,
    /// are created private to this user. Never follow a symlink on the way.
    pub fn open(path: &Path, create: bool) -> io::Result<Self> {
        let mut parts = path.components();
        if parts.next() != Some(Component::RootDir) {
            return Err(io::Error::other("expected an absolute resource directory"));
        }
        let mut current = Self(File::open("/")?);
        for part in parts {
            let Component::Normal(name) = part else {
                return Err(io::Error::other("invalid resource directory"));
            };
            current = current.child(name, create)?;
        }
        Ok(current)
    }

    fn check_name(name: &OsStr) -> io::Result<()> {
        if Path::new(name).file_name() != Some(name) {
            return Err(io::Error::other("expected one resource name"));
        }
        Ok(())
    }

    /// Open one subdirectory, creating it if requested.
    pub fn child(&self, name: &OsStr, create: bool) -> io::Result<Self> {
        Self::check_name(name)?;
        let fd = self.0.as_fd();
        let open_child = || {
            open_at(
                fd,
                name,
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
                0,
            )
        };
        let file = match open_child() {
            Err(error) if create && error.kind() == ErrorKind::NotFound => {
                match make_directory_mode(fd, name, 0o700) {
                    Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(error),
                    _ => open_child()?,
                }
            }
            other => other?,
        };
        Ok(Self(File::from(file)))
    }

    /// Open a regular file for reading without waiting on pipes or accepting
    /// hard links across directories.
    pub fn reader(&self, name: &OsStr) -> io::Result<File> {
        use std::os::unix::fs::MetadataExt;
        Self::check_name(name)?;
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let file = File::from(open_at(self.0.as_fd(), name, flags, 0)?);
        let info = file.metadata()?;
        if !info.is_file() || info.nlink() != 1 {
            return Err(io::Error::other("expected a private regular file"));
        }
        Ok(file)
    }

    /// Atomically install fully written private data. With create_only, an
    /// existing destination (even a dangling link) is never replaced.
    pub fn write(&self, name: &OsStr, content: &[u8], create_only: bool) -> io::Result<()> {
        Self::check_name(name)?;
        let fd = self.0.as_fd();
        let temporary = OsString::from(format!(".{}.tmp", random_hex(16)));
        let flags = libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_CREAT | libc::O_EXCL;
        let mut file = File::from(open_at(fd, &temporary, flags, 0o600)?);
        let result = file
            .write_all(content)
            .and_then(|()| file.sync_all())
            .and_then(|()| {
                if create_only {
                    link_at(fd, &temporary, name)
                } else {
                    rename_at(fd, &temporary, name)
                }
            });
        if create_only || result.is_err() {
            let _ = unlink_at(fd, &temporary);
        }
        result?;
        // Some Unix filesystems do not support directory fsync. The rename
        // or unlink has already committed even if this sync is unsupported.
        let _ = self.0.sync_all();
        Ok(())
    }

    /// Remove the entry without following it.
    pub fn remove(&self, name: &OsStr) -> io::Result<()> {
        Self::check_name(name)?;
        unlink_at(self.0.as_fd(), name)?;
        // Some Unix filesystems do not support directory fsync. The rename
        // or unlink has already committed even if this sync is unsupported.
        let _ = self.0.sync_all();
        Ok(())
    }
}

#[allow(unsafe_code)]
fn link_at(directory: BorrowedFd<'_>, from: &OsStr, to: &OsStr) -> io::Result<()> {
    let (from, to) = (CString::new(from.as_bytes())?, CString::new(to.as_bytes())?);
    let fd = directory.as_raw_fd();
    // SAFETY: the borrowed descriptor remains open and the NUL-terminated
    // strings live through this call. Neither argument is a multi-part path.
    check(unsafe { libc::linkat(fd, from.as_ptr(), fd, to.as_ptr(), 0) }).map(drop)
}
