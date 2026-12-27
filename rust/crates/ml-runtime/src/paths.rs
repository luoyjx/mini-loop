//! Paths that need not exist yet.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// Links that are followed before a path is taken for a loop.
const MAX_LINKS: usize = 40;

/// `path` made absolute and without symbolic links. What does not exist is kept as it is,
/// so this also works for something that is still to be created.
pub fn resolve(path: &Path) -> PathBuf {
    let absolute = match std::env::current_dir() {
        Ok(directory) if path.is_relative() => directory.join(path),
        _ => path.to_owned(),
    };
    let mut links = 0;
    let mut resolved = PathBuf::from("/");
    let mut rest: VecDeque<OsString> = parts(&absolute).collect();
    while let Some(part) = rest.pop_front() {
        if part == ".." {
            resolved.pop();
            continue;
        }
        let next = resolved.join(&part);
        match next.read_link() {
            Ok(target) if links < MAX_LINKS => {
                links += 1;
                if target.is_absolute() {
                    resolved = PathBuf::from("/");
                }
                for part in parts(&target).collect::<Vec<_>>().into_iter().rev() {
                    rest.push_front(part);
                }
            }
            _ => resolved = next,
        }
    }
    resolved
}

fn parts(path: &Path) -> impl Iterator<Item = OsString> + '_ {
    path.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_owned()),
        Component::ParentDir => Some("..".into()),
        Component::RootDir | Component::CurDir | Component::Prefix(_) => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn links_are_followed_and_what_is_missing_stays() {
        let root =
            std::env::temp_dir().join(format!("ml-paths-{}", ml_protocol::ids::random_hex(6)));
        std::fs::create_dir_all(root.join("real/inner")).unwrap();
        let root = root.canonicalize().unwrap();
        symlink("real/inner", root.join("relative")).unwrap();
        symlink(root.join("real"), root.join("absolute")).unwrap();
        symlink("loop", root.join("loop")).unwrap();
        for (path, expected) in [
            ("relative/new/file", "real/inner/new/file"),
            ("relative/..", "real"),
            ("absolute/./inner/../x", "real/x"),
            ("missing/../real", "real"),
        ] {
            assert_eq!(resolve(&root.join(path)), root.join(expected), "{path}");
        }
        assert!(resolve(&root.join("loop")).ends_with("loop"));
        assert!(resolve(Path::new("x")).is_absolute());
        std::fs::remove_dir_all(root).unwrap();
    }
}
