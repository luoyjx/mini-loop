//! Bounded workspace ignore rules for source snapshots. Read only the static
//! ignore files on the path, never user-wide Git configuration or Git hooks.
use super::{HashMap, Result};
use ml_exec::ResourceDir;
use std::{
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Ignore {
    loaded: HashMap<PathBuf, Vec<Rule>>,
    bytes: usize,
    checks: usize,
}

struct Rule {
    include: bool,
    directory: bool,
    anchored: bool,
    segments: Vec<String>,
}

impl Rule {
    fn parse(raw: &str) -> Result<Option<Self>> {
        let raw = if raw.ends_with("\\ ") {
            raw
        } else {
            raw.trim_end()
        };
        if raw.is_empty() || raw.starts_with('#') || raw == "/" {
            return Ok(None);
        }
        let include = raw.starts_with('!');
        let pattern = raw.strip_prefix('!').unwrap_or(raw);
        if pattern.len() > 2048 || pattern.is_empty() || pattern.ends_with('\\') {
            return Err("invalid ignore rule".into());
        }
        let directory = pattern.ends_with('/');
        let pattern = pattern.trim_end_matches('/');
        let anchored = pattern.contains('/');
        let segments = pattern
            .trim_start_matches('/')
            .split('/')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if segments.len() > 64 {
            return Err("ignore rule too deep".into());
        }
        Ok(Some(Self {
            include,
            directory,
            anchored,
            segments,
        }))
    }

    fn matches(&self, parts: &[&str], directory: bool) -> bool {
        if self.directory && !directory {
            return false;
        }
        if !self.anchored {
            return basename(&self.segments[0], parts.last().copied().unwrap_or(""));
        }
        // Globstar can cross zero or more directories. Use offsets rather than
        // recursion so even repeated globstars have a bounded cost.
        let mut positions = vec![false; parts.len() + 1];
        positions[0] = true;
        for segment in &self.segments {
            if segment == "**" {
                for i in 1..positions.len() {
                    positions[i] |= positions[i - 1];
                }
            } else {
                for i in (1..positions.len()).rev() {
                    positions[i] = positions[i - 1] && basename(segment, parts[i - 1]);
                }
                positions[0] = false;
            }
        }
        positions[parts.len()]
    }
}

impl Ignore {
    fn load(&mut self, root: &Path, dir: &Path) -> Result<()> {
        if self.loaded.contains_key(dir) {
            return Ok(());
        }
        let at =
            ResourceDir::open(&root.join(dir), false).map_err(|_| "unreadable AST directory")?;
        let mut rules = Vec::new();
        for name in [".gitignore", ".ignore"] {
            let file = match at.reader(name.as_ref()) {
                Ok(f) => f,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(_) => return Err("unsafe AST ignore file".into()),
            };
            let mut contents = String::new();
            file.take(65537)
                .read_to_string(&mut contents)
                .map_err(|_| "unreadable AST ignore file")?;
            self.bytes += contents.len();
            if contents.len() > 65536 || self.bytes > 256 * 1024 {
                return Err("AST ignore files too large".into());
            }
            for line in contents.lines() {
                if let Some(rule) = Rule::parse(line)? {
                    rules.push(rule);
                }
                if rules.len() > 2048 {
                    return Err("too many AST ignore patterns".into());
                }
            }
        }
        self.loaded.insert(dir.to_owned(), rules);
        Ok(())
    }

    pub fn blocked(&mut self, root: &Path, path: &Path, is_dir: bool) -> Result<bool> {
        let mut dir = PathBuf::new();
        let parts = path
            .iter()
            .map(|s| s.to_str().ok_or("invalid source name"))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if parts.len() > 64 {
            return Err("source path too deep".into());
        }
        for (i, &part) in parts.iter().enumerate() {
            let directory = i + 1 < parts.len() || is_dir;
            if part.starts_with('.')
                || directory
                    && matches!(
                        part,
                        "target"
                            | "node_modules"
                            | "venv"
                            | "__pycache__"
                            | "vendor"
                            | "build"
                            | "dist"
                    )
            {
                return Ok(true);
            }
            self.load(root, &dir)?;
            let mut scope = PathBuf::new();
            let mut blocked = false;
            for j in 0..=i {
                if let Some(rules) = self.loaded.get(&scope) {
                    self.checks += rules.len();
                    if self.checks > 4_000_000 {
                        return Err("AST ignore matching budget reached".into());
                    }
                    for rule in rules {
                        if rule.matches(&parts[j..=i], directory) {
                            blocked = !rule.include;
                        }
                    }
                }
                scope.push(parts[j]);
            }
            if blocked {
                return Ok(true);
            }
            dir.push(part);
        }
        Ok(false)
    }
}

// One backtracking position for '*' avoids exponential glob expansion.
pub(super) fn basename(pattern: &str, name: &str) -> bool {
    if !pattern.contains(['*', '?', '[', '\\']) {
        return pattern == name;
    }
    let p = pattern.chars().collect::<Vec<_>>();
    let n = name.chars().collect::<Vec<_>>();
    let (mut i, mut j, mut back) = (0, 0, None);
    while j < n.len() {
        if p.get(i) == Some(&'*') {
            i += 1;
            back = Some((i, j));
            continue;
        }
        let (hit, next) = match p.get(i) {
            Some('?') => (true, i + 1),
            Some('\\') => (p.get(i + 1) == n.get(j), i + 2),
            Some('[') => class(&p, i, n[j]),
            other => (other == n.get(j), i + 1),
        };
        if hit {
            i = next;
            j += 1;
        } else if let Some((after, prev)) = back {
            i = after;
            j = prev + 1;
            back = Some((after, j));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

fn class(p: &[char], start: usize, ch: char) -> (bool, usize) {
    let negated = p.get(start + 1) == Some(&'!');
    let first = start + 1 + usize::from(negated);
    let mut at = first;
    let mut hit = false;
    while let Some(&low) = p.get(at) {
        if low == ']' && at > first {
            return (negated != hit, at + 1);
        }
        if p.get(at + 1) == Some(&'-')
            && let Some(&high) = p.get(at + 2)
            && high != ']'
        {
            hit |= low <= ch && ch <= high;
            at += 3;
        } else {
            hit |= low == ch;
            at += 1;
        }
    }
    (ch == '[', start + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_cannot_cross_unrequested_directories() {
        for (pattern, path, hit) in [
            ("src/*.rs", "src/main.rs", true),
            ("src/*.rs", "src/nested/app.rs", false),
            ("src/**/app.rs", "src/app.rs", true),
            ("src/**/app.rs", "src/deep/dir/app.rs", true),
            ("[!a-c]x.py", "cx.py", false),
            ("?.py", "字.py", true),
            ("*.key", "dir/a.key", true),
        ] {
            let rule = Rule::parse(pattern).unwrap().unwrap();
            assert_eq!(
                rule.matches(&path.split('/').collect::<Vec<_>>(), false),
                hit,
                "{pattern}"
            );
        }
    }
}
