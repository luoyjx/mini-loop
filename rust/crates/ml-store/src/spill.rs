//! Keeping output that is too long for the model, so that it can be read in parts.

use std::ffi::CString;
use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use ml_protocol::{Masked, ids, sha256, text};

use crate::files::{self, PRIVATE_DIRECTORY, PRIVATE_FILE};

/// The most that is kept of one output, in bytes.
pub const MAX_BYTES: usize = 8_000_000;
/// The most characters that a hint adds to the name of a file.
const MAX_HINT: usize = 80;

/// Where output is kept: one private directory for each session.
#[derive(Clone, Debug)]
pub struct Spill {
    root: PathBuf,
}

/// Output that was kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spilled {
    /// Where it is.
    pub path: PathBuf,
    /// Its size.
    pub bytes: usize,
}

impl Spill {
    /// Keeps output below `root`, which is created when it is needed.
    pub fn new(root: PathBuf) -> Spill {
        Spill { root }
    }

    /// Keeps `text`. `session` separates sessions, and `name` is a hint for the file name.
    pub fn save(&self, session: &str, name: &str, text: &Masked<String>) -> io::Result<Spilled> {
        self.save_as(session, &ids::random_hex(8), name, text)
    }

    /// `token` makes the name of the file one that nobody can foresee.
    pub(crate) fn save_as(
        &self,
        session: &str,
        token: &str,
        name: &str,
        text: &Masked<String>,
    ) -> io::Result<Spilled> {
        let bytes = text.len();
        if bytes > MAX_BYTES {
            let [size, limit] = [bytes, MAX_BYTES].map(|bytes| text::commas(bytes as u64));
            let reason = format!("spill artifact is {size} bytes; limit {limit}");
            return Err(io::Error::new(io::ErrorKind::FileTooLarge, reason));
        }
        let (root, handle) = files::create_root(&self.root)?;
        // Whoever created it may have let others in.
        handle.set_permissions(Permissions::from_mode(PRIVATE_DIRECTORY))?;
        let session = &sha256::hex(session.as_bytes())[..16];
        let directory = root.join(format!("session-{session}"));
        files::create_directory(&directory)?;
        let name = format!("{token}-{}", safe_name(name));
        let mut file = create_in(&files::open_directory(&directory)?, &name)?;
        let path = directory.join(name);
        let written = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_all());
        if let Err(error) = written {
            // Nobody could tell a part of the output from the whole.
            let _ = fs::remove_file(&path);
            return Err(error);
        }
        Ok(Spilled { path, bytes })
    }
}

impl Spilled {
    /// What the model is told about it, to be added to the shortened output.
    pub fn note(&self) -> String {
        let path = self.path.display();
        let bytes = text::commas(self.bytes as u64);
        format!(
            "\n[full output preserved: {path} ({bytes} bytes); outside the workspace; read it \
             with bash, e.g. sed -n '1,200p' {path} or grep <pattern> {path}]"
        )
    }
}

/// Creates a file in an open directory. A directory that is only named could be exchanged
/// for a symbolic link before the file is created. It is an error if the name is taken.
#[allow(unsafe_code)]
fn create_in(directory: &File, name: &str) -> io::Result<File> {
    let name = CString::new(name)?;
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
    // SAFETY: the directory is open, `name` ends with a NUL byte, and the flags ask for the
    // one further argument that there is.
    let file = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, PRIVATE_FILE) };
    if file < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the descriptor was opened by the call before, so nobody else will close it.
    Ok(unsafe { File::from_raw_fd(file) })
}

/// The hint as a part of a file name: no path, not hidden, without `..`, and not too long.
fn safe_name(hint: &str) -> String {
    let mut name = String::new();
    let mut replaced = false;
    for character in hint.chars() {
        let allowed = character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-');
        let dot_too_many = character == '.' && (name.is_empty() || name.ends_with('.'));
        if allowed && !dot_too_many {
            name.push(character);
        } else if !allowed && !replaced {
            name.push('_');
        }
        replaced = !allowed;
    }
    name.truncate(MAX_HINT);
    if name.is_empty() {
        name.push_str("spill.txt");
    }
    name
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::Path;
    use std::thread;

    use ml_protocol::Secrets;

    use super::*;
    use crate::support::Scratch;

    fn masked(text: &str) -> Masked<String> {
        Secrets::default().mask(text)
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn names_are_safe_whatever_the_hint_is() {
        for (hint, name) in [
            ("bash.txt", "bash.txt"),
            ("", "spill.txt"),
            ("....", "spill.txt"),
            (". .a", "_.a"),
            ("../../etc/passwd", "_._etc_passwd"),
            ("a__b", "a__b"),
            ("a/_\\b", "a___b"),
            ("..a...b.", "a.b."),
            ("\0\n汉字", "_"),
            ("-rf", "-rf"),
        ] {
            assert_eq!(safe_name(hint), name, "{hint:?}");
        }
        for length in [79, 80, 81] {
            assert_eq!(safe_name(&"x".repeat(length)).len(), length.min(80));
        }
    }

    #[test]
    fn the_limit_counts_bytes() {
        let scratch = Scratch::new();
        let spill = Spill::new(scratch.join("spill"));
        // Two bytes for each character.
        let full = "é".repeat(MAX_BYTES / 2);
        let kept = spill.save("s", "x", &masked(&full)).unwrap();
        assert_eq!(kept.bytes, MAX_BYTES);
        assert_eq!(fs::metadata(&kept.path).unwrap().len(), MAX_BYTES as u64);
        assert!(kept.note().contains(" (8,000,000 bytes); "));
        let failure = spill.save("s", "x", &masked(&(full + "x"))).unwrap_err();
        assert_eq!(
            failure.to_string(),
            "spill artifact is 8,000,001 bytes; limit 8,000,000"
        );
    }

    #[test]
    fn a_planted_link_does_not_lead_the_output_away() {
        let scratch = Scratch::new();
        let (root, elsewhere) = (scratch.join("spill"), scratch.join("elsewhere"));
        fs::create_dir(&elsewhere).unwrap();
        let spill = Spill::new(root.clone());
        let kept = spill.save("s", "x", &masked("first")).unwrap();
        let directory = kept.path.parent().unwrap();
        fs::remove_dir_all(directory).unwrap();
        for target in [elsewhere.clone(), scratch.join("nothing")] {
            symlink(&target, directory).unwrap();
            assert!(spill.save("s", "x", &masked("second")).is_err());
            assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
            assert!(!scratch.join("nothing").exists());
            fs::remove_file(directory).unwrap();
        }
        assert!(spill.save("s", "x", &masked("third")).is_ok());

        // The operator may use a link for the whole directory. The model gets the real path.
        let link = scratch.join("link");
        symlink(&root, &link).unwrap();
        let kept = Spill::new(link).save("s", "x", &masked("fourth")).unwrap();
        assert!(kept.path.starts_with(&root));
    }

    #[test]
    fn a_directory_that_others_can_enter_is_closed() {
        let scratch = Scratch::new();
        let root = scratch.join("a/b/spill");
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, Permissions::from_mode(0o755)).unwrap();
        let kept = Spill::new(root.clone())
            .save("s", "x", &masked("text"))
            .unwrap();
        assert_eq!((mode(&root), mode(&kept.path)), (0o700, 0o600));
        assert_eq!(mode(kept.path.parent().unwrap()), 0o700);
    }

    #[test]
    fn nobody_overwrites_the_output_of_another() {
        let scratch = Scratch::new();
        let spill = Spill::new(scratch.join("spill"));
        let kept = thread::scope(|scope| {
            let threads = [(); 8].map(|()| {
                let spill = spill.clone();
                scope.spawn(move || {
                    let name = format!("{:?}", thread::current().id());
                    let save = |_| (name.clone(), spill.save("s", "x", &masked(&name)).unwrap());
                    (0..10).map(save).collect::<Vec<_>>()
                })
            });
            threads.map(|thread| thread.join().unwrap()).concat()
        });
        assert_eq!(kept.len(), 80);
        for (text, kept) in kept {
            assert_eq!(fs::read_to_string(kept.path).unwrap(), text);
        }
    }
}
