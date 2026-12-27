//! Directories and files that only this user can read.
//!
//! Somebody who may write to a directory of ours can put a symbolic link there to redirect
//! what we write, so nothing in it is created or opened through one. The directory itself may
//! be behind a link, because the operator has named it.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// What a directory of ours allows.
pub(crate) const PRIVATE_DIRECTORY: u32 = 0o700;
/// What a file of ours allows.
pub(crate) const PRIVATE_FILE: u32 = 0o600;

/// Opens a directory, and creates it if there is none. What is missing above it is created
/// too, and is not private. Also returns its path without symbolic links.
pub(crate) fn create_root(path: &Path) -> io::Result<(PathBuf, File)> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    create_directory(path)?;
    let path = path.canonicalize()?;
    let directory = open_directory(&path)?;
    Ok((path, directory))
}

/// Creates a directory in one that exists, unless there is something of this name.
pub(crate) fn create_directory(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(PRIVATE_DIRECTORY).create(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

/// Opens a directory.
pub(crate) fn open_directory(path: &Path) -> io::Result<File> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    OpenOptions::new().read(true).custom_flags(flags).open(path)
}
