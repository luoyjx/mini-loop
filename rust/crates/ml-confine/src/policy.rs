//! What a command may do: as the caller writes it down, and in terms of the places that
//! this means on this machine.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{self, ErrorKind};
use std::ops::Bound;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::{env, fs};

use serde_json::Value;

use crate::Refusal;
use crate::mounts::Mounts;

/// The only version of the policy so far.
const VERSION: u64 = 1;

/// Directories that the command gets new ones for.
const REPLACED: [&str; 2] = ["/dev", "/proc"];

/// As many symbolic links as Linux follows in one path.
const MAX_LINKS: usize = 40;

/// What the caller wrote.
#[derive(Debug, Default, PartialEq)]
pub struct Policy {
    /// Existing directories. The command can write to what is in them and to nothing else.
    writable_roots: Vec<PathBuf>,
    /// Files and directories that the command cannot open, wherever they are. Those that do
    /// not exist are left out, because a mount can only cover what is there. For the same
    /// reason the command can read what somebody else creates or exchanges at such a path
    /// while it runs. Only a directory covers whatever will be in it.
    unreadable_roots: Vec<PathBuf>,
    /// Whether the command can use the network of the caller and connect to Unix sockets.
    allow_network: bool,
}

impl Policy {
    /// Reads a policy. It must have every field and no other one: a field that this
    /// version does not know could be a limit that it does not enforce.
    pub fn parse(text: &str) -> Result<Policy, String> {
        let policy = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let Value::Object(mut fields) = policy else {
            return Err("it is not an object".into());
        };
        // A valid policy is a flat object. Value keeps only the last value for a
        // repeated key. Count the separators outside strings before trusting it.
        let (mut quoted, mut escaped, mut keys) = (false, false, 0);
        for byte in text.bytes() {
            match byte {
                _ if escaped => escaped = false,
                b'\\' if quoted => escaped = true,
                b'"' => quoted = !quoted,
                b':' if !quoted => keys += 1,
                _ => {}
            }
        }
        if fields.len() != keys {
            return Err("repeated or nested policy field".into());
        }
        let mut take = |name: &str| fields.remove(name).ok_or(format!("{name} is missing"));
        if take("version")?.as_u64() != Some(VERSION) {
            return Err(format!("version is not {VERSION}"));
        }
        let policy = Policy {
            writable_roots: roots("writable_roots", take("writable_roots")?)?,
            unreadable_roots: roots("unreadable_roots", take("unreadable_roots")?)?,
            allow_network: take("allow_network")?
                .as_bool()
                .ok_or("allow_network is not true or false")?,
        };
        match fields.keys().next() {
            Some(name) => Err(format!("the field {name:?} is unknown")),
            None => Ok(policy),
        }
    }

    /// Finds out which places the policy means now, while they can still be seen.
    pub fn plan(&self) -> Result<Plan, Refusal> {
        let mounts = Mounts::read()
            .map_err(|error| Refusal::unavailable(format!("reading the mounts: {error}")))?;
        self.locate(&mounts).map_err(Refusal::wrong)
    }

    fn locate(&self, mounts: &Mounts) -> Result<Plan, String> {
        let here = |error| format!("the current directory: {error}");
        let directory = env::current_dir().map_err(here)?;
        let identity = identity(Path::new(".")).map_err(here)?;
        // Without /proc its path is unknown, and the command cannot be confined anyway.
        let program =
            env::current_exe().map_err(|error| format!("the current program: {error}"))?;
        let program = mounts.places(&program);

        let mut passed = BTreeSet::new();
        let mut writable = BTreeSet::new();
        for root in &self.writable_roots {
            let wrong = |reason: &str| format!("the writable root {root:?} {reason}");
            let route =
                follow(root).map_err(|error| wrong(&format!("cannot be found: {error}")))?;
            let route = route.ok_or_else(|| wrong("does not exist"))?;
            if !route.end.is_dir() {
                return Err(wrong("is not a directory"));
            }
            if is_replaced(&route.end) {
                return Err(wrong("is in /dev or /proc, which the command gets anew"));
            }
            if program.iter().any(|path| path.starts_with(&route.end)) {
                return Err(wrong("holds this program, which the command could replace"));
            }
            passed.extend(route.passed);
            writable.insert(route.end);
        }
        // The command gets a /proc of its own. Another one would show it all processes.
        let processes = mounts.of_kind("proc").filter(|place| !is_replaced(place));
        let mut unreadable: BTreeSet<_> = processes.map(Path::to_owned).collect();
        for root in &self.unreadable_roots {
            // If it cannot be looked up, it may still be there: a command can take away the
            // permission in a writable directory and give it back to the next command.
            let route = follow(root).map_err(|error| {
                format!("the unreadable root {root:?} cannot be found: {error}")
            })?;
            if let Some(route) = route {
                passed.extend(route.passed);
                unreadable.extend(mounts.places(&route.end));
            }
        }

        let (writable, unreadable) = (outermost(writable), outermost(unreadable));
        if unreadable.contains(&directory) || lies_in(&directory, &unreadable) {
            return Err("the current directory is in an unreadable root".into());
        }
        if is_replaced(&directory) {
            return Err(
                "the current directory is in /dev or /proc, which the command gets anew".into(),
            );
        }
        let places = passed.iter().flat_map(|place| mounts.places(place));
        Ok(Plan {
            pinned: places.filter(|place| lies_in(place, &writable)).collect(),
            writable,
            unreadable,
            allow_network: self.allow_network,
            directory,
            identity,
        })
    }
}

/// The places that a policy means. All paths are absolute and lead through no symbolic
/// link. Sets of paths are ordered so that a directory comes before what is in it.
#[derive(Debug)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct Plan {
    /// Directories that the command may write to. None lies in another one.
    pub writable: BTreeSet<PathBuf>,
    /// Directories and symbolic links in the writable directories that lead to a root of
    /// the policy. The command must not be able to move them: otherwise the same policy
    /// would mean other places next time.
    pub pinned: BTreeSet<PathBuf>,
    /// What the command may not open, even if it is in a writable directory. None lies in
    /// another one.
    pub unreadable: BTreeSet<PathBuf>,
    /// Whether the command has access to the network.
    pub allow_network: bool,
    /// Where the command starts.
    pub directory: PathBuf,
    /// The device and the inode of that directory.
    pub identity: (u64, u64),
}

/// The device and the inode of a file.
pub fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let file = fs::metadata(path)?;
    Ok((file.dev(), file.ino()))
}

/// Whether `place` is in one of the directories that the command gets anew.
pub fn is_replaced(place: &Path) -> bool {
    REPLACED
        .iter()
        .any(|directory| place.starts_with(directory))
}

fn roots(name: &str, value: Value) -> Result<Vec<PathBuf>, String> {
    let Value::Array(values) = value else {
        return Err(format!("{name} is not an array"));
    };
    let root = |value| match value {
        Value::String(path) if path.starts_with('/') => Ok(PathBuf::from(path)),
        other => Err(format!("{name} has {other}, which is not an absolute path")),
    };
    values.into_iter().map(root).collect()
}

/// Leaves out what lies in another one of the places.
fn outermost(places: BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    let mut kept = BTreeSet::new();
    for place in places {
        if !lies_in(&place, &kept) {
            kept.insert(place);
        }
    }
    kept
}

/// Whether `place` lies in one of the directories and is not that directory itself. None
/// of them may lie in another one: then only the last one before `place` can hold it.
fn lies_in(place: &Path, directories: &BTreeSet<PathBuf>) -> bool {
    let before = (Bound::Unbounded, Bound::Excluded(place));
    let last = directories.range::<Path, _>(before).next_back();
    last.is_some_and(|directory| place.starts_with(directory))
}

/// Where a path leads.
#[derive(Debug, PartialEq)]
struct Route {
    /// The path of the same place without symbolic links.
    end: PathBuf,
    /// Every directory and every symbolic link on the way, and the end.
    passed: Vec<PathBuf>,
}

/// Follows an absolute path like the kernel does. Returns `None` if nothing is there.
fn follow(path: &Path) -> io::Result<Option<Route>> {
    let mut end = PathBuf::from("/");
    let mut passed = vec![];
    let mut links = 0;
    let mut ahead = names_backwards(path);
    while let Some(name) = ahead.pop() {
        if name == ".." {
            end.pop();
            continue;
        }
        end.push(name);
        let kind = match fs::symlink_metadata(&end) {
            Ok(file) => file.file_type(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        passed.push(end.clone());
        if kind.is_symlink() {
            links += 1;
            if links > MAX_LINKS {
                return Err(io::Error::other("too many symbolic links"));
            }
            let target = fs::read_link(&end)?;
            end.pop();
            if target.is_absolute() {
                end = PathBuf::from("/");
            }
            ahead.extend(names_backwards(&target));
        } else if !kind.is_dir() && !ahead.is_empty() {
            return Ok(None);
        }
    }
    Ok(Some(Route { end, passed }))
}

/// The names in a path, the last one first.
fn names_backwards(path: &Path) -> Vec<OsString> {
    let name = |component| match component {
        Component::Normal(name) => Some(name.to_owned()),
        Component::ParentDir => Some("..".into()),
        _ => None,
    };
    path.components().rev().filter_map(name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A directory of its own for a test, without links in its path.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let name = format!("ml-confine-{}-{name}", std::process::id());
            let path = env::temp_dir().canonicalize().unwrap().join(name);
            fs::create_dir(&path).unwrap();
            Scratch(path)
        }

        fn directory(&self, path: &str) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(&path).unwrap();
            path
        }

        fn file(&self, path: &str) -> PathBuf {
            let path = self.0.join(path);
            fs::write(&path, "").unwrap();
            path
        }

        fn link(&self, target: impl AsRef<Path>, path: &str) -> PathBuf {
            let path = self.0.join(path);
            symlink(target, &path).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn plan(writable: &[&Path], unreadable: &[&Path]) -> Result<Plan, Refusal> {
        let paths = |roots: &[&Path]| roots.iter().map(|root| root.to_path_buf()).collect();
        let policy = Policy {
            writable_roots: paths(writable),
            unreadable_roots: paths(unreadable),
            allow_network: false,
        };
        policy.plan()
    }

    fn reason(plan: Result<Plan, Refusal>) -> String {
        let refusal = plan.unwrap_err();
        assert_eq!(refusal.code, 64);
        refusal.reason
    }

    fn set(paths: &[&Path]) -> BTreeSet<PathBuf> {
        paths.iter().map(|path| path.to_path_buf()).collect()
    }

    #[test]
    fn a_policy_has_four_fields() {
        let policy = Policy::parse(
            r#"{"version": 1, "writable_roots": ["/w", "/ü \"\n"], "unreadable_roots": [],
                "allow_network": true}"#,
        );
        let expected = Policy {
            writable_roots: vec!["/w".into(), "/ü \"\n".into()],
            unreadable_roots: vec![],
            allow_network: true,
        };
        assert_eq!(policy, Ok(expected));
    }

    #[test]
    fn everything_else_is_refused() {
        let right = r#"{"version":1,"writable_roots":["/w"],"unreadable_roots":["/s"],"allow_network":false}"#;
        assert!(Policy::parse(right).is_ok());
        for (old, new) in [
            ("\"version\":1", "\"version\":2"),
            ("\"version\":1", "\"version\":2,\"version\":1"),
            (
                "\"allow_network\":false",
                "\"allow_network\":false,\"allow_network\":true",
            ),
            (
                "\"allow_network\":false",
                "\"allow_network\":false,\"allow_\\u006eetwork\":true",
            ),
            ("\"version\":1", "\"version\":1.0"),
            ("\"version\":1", "\"version\":\"1\""),
            ("\"version\":1", "\"version\":null"),
            ("\"version\":1,", ""),
            ("\"writable_roots\":[\"/w\"],", ""),
            ("\"unreadable_roots\":[\"/s\"],", ""),
            (",\"allow_network\":false", ""),
            ("\"allow_network\":false", "\"allow_network\":0"),
            ("\"allow_network\":false", "\"allow_network\":null"),
            ("\"allow_network\":false", "\"allow_network\":\"false\""),
            (
                "\"allow_network\":false",
                "\"allow_network\":false,\"readable_roots\":[]",
            ),
            ("[\"/w\"]", "\"/w\""),
            ("[\"/w\"]", "null"),
            ("[\"/w\"]", "[\"w\"]"),
            ("[\"/w\"]", "[\"\"]"),
            ("[\"/w\"]", "[\"~/w\"]"),
            ("[\"/w\"]", "[1]"),
            ("[\"/w\"]", "[null]"),
            ("[\"/w\"]", "[[\"/w\"]]"),
            ("[\"/s\"]", "[\"../s\"]"),
            ("[\"/s\"]", "{}"),
            // Half a character, which Python writes for a path that is not UTF-8.
            ("\"/s\"", "\"/\\udcff\""),
            ("false}", "false"),
            ("false}", "false}}"),
            ("false}", "false}{}"),
            ("false}", "false,}"),
        ] {
            let wrong = right.replace(old, new);
            assert_ne!(wrong, right);
            assert!(Policy::parse(&wrong).is_err(), "{wrong}");
        }
        for wrong in ["", "null", "[]", "1", "\"\"", "{}", "\u{feff}{}"] {
            assert!(Policy::parse(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_policy_cut_short_is_refused() {
        let right =
            r#"{"version":1,"writable_roots":["/ü"],"unreadable_roots":[],"allow_network":false}"#;
        for (end, _) in right.char_indices() {
            assert!(Policy::parse(&right[..end]).is_err(), "{}", &right[..end]);
        }
    }

    #[test]
    fn a_writable_root_is_a_directory_that_exists() {
        let scratch = Scratch::new("writable");
        let file = scratch.file("file");
        let work = scratch.directory("work");
        assert_eq!(plan(&[&work], &[]).unwrap().writable, set(&[&work]));
        assert!(reason(plan(&[&file], &[])).contains("not a directory"));
        assert!(reason(plan(&[&file.join("below")], &[])).contains("does not exist"));
        assert!(reason(plan(&[&work, &work.join("none")], &[])).contains("does not exist"));
        assert!(reason(plan(&[Path::new("/w\0")], &[])).contains("cannot be found"));
        assert!(reason(plan(&[Path::new("/dev")], &[])).contains("anew"));
    }

    #[test]
    fn an_unreadable_root_may_be_missing() {
        let scratch = Scratch::new("missing");
        let file = scratch.file("file");
        let dangling = scratch.link("nowhere", "dangling");
        let missing = [&scratch.0.join("none"), &file.join("below"), &dangling];
        for path in missing {
            assert_eq!(plan(&[], &[path]).unwrap().unreadable, set(&[]));
        }
        assert_eq!(plan(&[], &[&file]).unwrap().unreadable, set(&[&file]));
        // What cannot be looked up may exist.
        let (one, two) = (scratch.link("two", "one"), scratch.link("one", "two"));
        for path in [&one, &two, Path::new("/s\0")] {
            assert!(reason(plan(&[], &[path])).contains("cannot be found"));
        }
    }

    #[test]
    fn the_command_starts_where_it_can_be() {
        let here = env::current_dir().unwrap();
        for root in here.ancestors() {
            assert!(reason(plan(&[], &[root])).contains("current directory"));
        }
        // The start of a name is not a directory above.
        let mut other = here.into_os_string();
        other.push("-other");
        assert!(plan(&[], &[Path::new(&other)]).is_ok());
    }

    #[test]
    fn the_program_cannot_be_replaced() {
        let program = env::current_exe().unwrap();
        for root in [program.parent().unwrap(), Path::new("/")] {
            assert!(reason(plan(&[root], &[])).contains("holds this program"));
        }
    }

    #[test]
    fn what_leads_to_a_root_stays_in_place() {
        let scratch = Scratch::new("pinned");
        let work = scratch.directory("work");
        let deep = scratch.directory("work/a/b");
        let secret = scratch.file("work/a/secret");
        let away = scratch.directory("away");
        let link = scratch.link("../away", "work/link");
        let absolute = scratch.link(&deep, "absolute");
        let a = work.join("a");

        let plan = plan(
            &[&deep, &work, &absolute],
            &[&secret, &link.join(".."), &a.join("none/secret")],
        );
        let plan = plan.unwrap();
        assert_eq!(plan.writable, set(&[&work]));
        assert_eq!(plan.pinned, set(&[&a, &deep, &secret, &link]));
        assert_eq!(plan.unreadable, set(&[&scratch.0]));
        assert!(away.starts_with(&scratch.0));
    }

    #[test]
    fn a_path_is_followed_like_the_system_does() {
        let scratch = Scratch::new("follow");
        let deep = scratch.directory("a/b/c");
        scratch.file("a/file");
        scratch.link("b/c", "a/relative");
        scratch.link(&deep, "a/absolute");
        scratch.link("../..", "a/b/up");
        scratch.link("a//b/./up/a/relative", "winding");
        scratch.link("/", "root");
        scratch.link("a/file", "to file");
        for path in [
            "a",
            "a/",
            "a/./b//c",
            "a/relative",
            "a/absolute/..",
            "a/relative/../..",
            "a/b/up/a",
            "winding",
            "winding/../../file",
            "root",
            "root/../../..",
            "to file",
            "to file/x",
            "none",
            "none/..",
            "a/none/../b",
            "a/b/up/a/b/up/a/b",
        ] {
            let path = scratch.0.join(path);
            let expected = path.canonicalize().ok();
            let route = follow(&path).unwrap();
            assert_eq!(route.map(|route| route.end), expected, "{path:?}");
        }
        // macOS would find the directory of the file here.
        assert_eq!(follow(&scratch.0.join("a/file/..")).unwrap(), None);
    }

    #[test]
    fn a_path_has_at_most_forty_links() {
        let scratch = Scratch::new("links");
        scratch.directory("0");
        for link in 1..=MAX_LINKS + 1 {
            scratch.link((link - 1).to_string(), &link.to_string());
        }
        let end = |links: usize| follow(&scratch.0.join(links.to_string()));
        assert_eq!(end(MAX_LINKS).unwrap().unwrap().end, scratch.0.join("0"));
        assert!(end(MAX_LINKS + 1).is_err());
    }

    #[test]
    fn nested_places_are_found_by_order() {
        // Neither the order of bytes nor the start of a name says what lies in what.
        let names = [
            "/a", "/a/b", "/a-b", "/a-b/c", "/a.b", "/a/b/c", "/b/a", "/", "/a/bc",
        ];
        let paths: Vec<&Path> = names.iter().map(Path::new).collect();
        for chosen in 0_u32..1 << paths.len() {
            let member = |at: &usize| chosen & (1 << at) != 0;
            let places = set(&(0..paths.len())
                .filter(member)
                .map(|at| paths[at])
                .collect::<Vec<_>>());
            let inside = |place: &Path, places: &BTreeSet<PathBuf>| {
                places
                    .iter()
                    .any(|other| place != other && place.starts_with(other))
            };
            let expected = places
                .iter()
                .filter(|place| !inside(place, &places))
                .cloned();
            let kept = outermost(places.clone());
            assert_eq!(kept, expected.collect());
            for path in &paths {
                assert_eq!(
                    lies_in(path, &kept),
                    inside(path, &kept),
                    "{path:?} in {kept:?}"
                );
            }
        }
    }
}
