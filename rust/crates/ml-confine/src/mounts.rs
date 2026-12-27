//! The names of a file that have nothing to do with links: a file system can be mounted in
//! several places. WSL and Toolbox, for example, show the whole system once more below
//! another directory, with everybody's credentials and processes in it.

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// All mounts that this process sees.
#[derive(Debug)]
pub struct Mounts(Vec<Mount>);

/// A directory or a file of a file system, and the place where it is mounted.
#[derive(Debug, PartialEq)]
struct Mount {
    device: Vec<u8>,
    root: PathBuf,
    place: PathBuf,
    /// The type of the file system.
    kind: Vec<u8>,
}

impl Mounts {
    /// Asks the kernel.
    pub fn read() -> io::Result<Mounts> {
        match fs::read("/proc/self/mountinfo") {
            Err(error) if !cfg!(target_os = "linux") && error.kind() == ErrorKind::NotFound => {
                Ok(Mounts(vec![]))
            }
            table => {
                let table = table?;
                let mounts = Mounts::parse(&table);
                let count = table
                    .split(|byte| *byte == b'\n')
                    .filter(|line| !line.is_empty())
                    .count();
                if count == 0 || count != mounts.0.len() {
                    return Err(io::Error::other("incomplete mount table"));
                }
                Ok(mounts)
            }
        }
    }

    fn parse(table: &[u8]) -> Mounts {
        let mount = |line: &[u8]| {
            // The numbers of the mount and of its parent come first.
            let mut fields = line.split(|byte| *byte == b' ').skip(2);
            Some(Mount {
                device: fields.next()?.to_vec(),
                root: unescape(fields.next()?),
                place: unescape(fields.next()?),
                // It comes after a varying number of other fields and a dash.
                kind: fields.skip_while(|field| *field != b"-").nth(1)?.to_vec(),
            })
        };
        Mounts(
            table
                .split(|byte| *byte == b'\n')
                .filter_map(mount)
                .collect(),
        )
    }

    /// All places where one can find what is at `path`, or a part of it. `path` is the first
    /// of them. It must not lead through a symbolic link.
    pub fn places(&self, path: &Path) -> Vec<PathBuf> {
        let mut places = vec![path.to_owned()];
        for mount in &self.0 {
            let Ok(below) = path.strip_prefix(&mount.place) else {
                continue;
            };
            let inside = join(&mount.root, below);
            for other in self.0.iter().filter(|other| other.device == mount.device) {
                let (place, original) = if let Ok(below) = inside.strip_prefix(&other.root) {
                    (join(&other.place, below), path.to_owned())
                } else if let Ok(below) = other.root.strip_prefix(&inside) {
                    (other.place.clone(), join(path, below))
                } else {
                    continue;
                };
                // If one of the two mounts is hidden below another one, there is some other
                // file or none.
                let file = identity(&place);
                if file.is_some() && file == identity(&original) && !places.contains(&place) {
                    places.push(place);
                }
            }
        }
        places
    }

    /// Where file systems of a type can be seen.
    pub fn of_kind(&self, kind: &str) -> impl Iterator<Item = &Path> {
        let mounts = self
            .0
            .iter()
            .filter(move |mount| mount.kind == kind.as_bytes());
        mounts
            .map(|mount| mount.place.as_path())
            .filter(|place| identity(place).is_some())
    }
}

/// The device and the inode, without following a link.
fn identity(path: &Path) -> Option<(u64, u64)> {
    let file = fs::symlink_metadata(path).ok()?;
    Some((file.dev(), file.ino()))
}

/// `Path::join` ends with a slash if there is nothing to add, and then a file is not found.
fn join(start: &Path, end: &Path) -> PathBuf {
    start.components().chain(end.components()).collect()
}

/// The kernel writes some characters of a path as a backslash and three octal digits.
fn unescape(field: &[u8]) -> PathBuf {
    let mut bytes = vec![];
    let mut rest = field;
    while let Some((&byte, after)) = rest.split_first() {
        let digits = after.get(..3).filter(|_| byte == b'\\');
        let escaped = digits
            .and_then(|digits| str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        bytes.push(escaped.unwrap_or(byte));
        rest = if escaped.is_some() {
            &after[3..]
        } else {
            after
        };
    }
    OsString::from_vec(bytes).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_of_the_kernel_is_read() {
        let table = b"\
36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue
37 35 0:5 / /with\\040space\\011and\\134and\\012 rw - tmpfs tmpfs rw
38 35 0:5 / /\\04 rw shared:1 master:2 propagate_from:3 - proc - rw
39 35 0:5 / /\xff\\ rw - fuse.x-y tmpfs rw

40 35 0:5 / /cut rw -
41 35 0:5";
        let mount = |device: &str, root: &str, place: &[u8], kind: &str| Mount {
            device: device.into(),
            root: root.into(),
            place: OsString::from_vec(place.to_vec()).into(),
            kind: kind.into(),
        };
        let expected = [
            mount("98:0", "/mnt1", b"/mnt2", "ext3"),
            mount("0:5", "/", b"/with space\tand\\and\n", "tmpfs"),
            mount("0:5", "/", b"/\\04", "proc"),
            mount("0:5", "/", b"/\xff\\", "fuse.x-y"),
        ];
        assert_eq!(Mounts::parse(table).0, expected);
    }

    #[test]
    fn a_file_is_found_in_each_mount_that_shows_it() {
        let scratch =
            std::env::temp_dir().join(format!("ml-confine-{}-places", std::process::id()));
        fs::create_dir(&scratch).unwrap();
        for directory in ["home/u", "host/u", "u", "elsewhere"] {
            fs::create_dir_all(scratch.join(directory)).unwrap();
        }
        // A second link to the same file stands for a second mount of the file system.
        let secret = scratch.join("home/u/secret");
        fs::write(&secret, "").unwrap();
        for name in ["host/u/secret", "u/secret", "elsewhere/secret", "file"] {
            fs::hard_link(&secret, scratch.join(name)).unwrap();
        }
        // Another file is in the way here.
        fs::write(scratch.join("elsewhere/hidden"), "").unwrap();
        fs::write(scratch.join("home/u/hidden"), "").unwrap();

        let at = |path: &str| scratch.join(path).to_str().unwrap().to_owned();
        let table = [
            format!("1 0 8:1 / {} rw - ext4 x rw", at("home")),
            format!("2 0 8:1 / {} rw - ext4 x rw", at("host")),
            format!("3 0 8:1 /u {} rw - ext4 x rw", at("u")),
            format!("4 0 8:1 /u/secret {} rw - ext4 x rw", at("file")),
            format!("5 0 8:2 /u {} rw - ext4 x rw", at("elsewhere")),
            format!("6 0 8:1 /u/sec {} rw - ext4 x rw", at("elsewhere")),
            format!(
                "7 0 8:1 /u/hidden {} rw - ext4 x rw",
                at("elsewhere/hidden")
            ),
            format!("8 0 8:1 /u/none {} rw - proc x rw", at("none")),
            format!("9 0 0:7 / {} rw - proc x rw", at("elsewhere/hidden")),
        ];
        let mounts = Mounts::parse(table.join("\n").as_bytes());
        let places = |path: &str| {
            let places = mounts.places(&scratch.join(path)).into_iter();
            places
                .map(|place| place.to_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let all = ["file", "home/u/secret", "host/u/secret", "u/secret"].map(at);
        for name in ["file", "home/u/secret", "host/u/secret", "u/secret"] {
            let mut found = places(name);
            assert_eq!(found[0], at(name));
            found.sort();
            assert_eq!(found, all);
        }
        assert_eq!(places("home/u/hidden"), [at("home/u/hidden")]);
        assert_eq!(places("home/u/none"), [at("home/u/none")]);

        // The two directories are not the same one, and only the file is a part of both.
        assert_eq!(places("home/u"), [at("home/u"), at("file")]);
        assert_eq!(places("home"), [at("home"), at("file")]);

        assert_eq!(
            mounts.of_kind("proc").collect::<Vec<_>>(),
            [scratch.join("elsewhere/hidden")]
        );
        fs::remove_dir_all(&scratch).unwrap();
    }
}
