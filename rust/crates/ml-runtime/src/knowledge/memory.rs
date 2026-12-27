//! Compatible Markdown records. Names never supply a path or a principal.
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ml_exec::ResourceDir;
use ml_protocol::{Json, Object, Secrets, object, sha256, text};

use super::{check_fields, lock, owner_root, read_text, required};

pub(super) const TYPES: [&str; 4] = ["user", "feedback", "project", "reference"];
const MAX_BODY: usize = 32_000;

pub(super) struct Memory {
    root: PathBuf,
    per_owner: bool,
    // Memoize the small prompt, never bodies. A write invalidates it immediately.
    index: Mutex<HashMap<String, (Instant, String)>>,
    change: Mutex<()>,
}

struct Record {
    leaf: String,
    name: String,
    kind: String,
    description: String,
    origin: String,
    body: String,
}

fn header(value: &str) -> String {
    text::lines(value).join(" ").trim().to_string()
}

fn filename(owner: &str, name: &str) -> String {
    let mut slug = String::new();
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    if slug.ends_with('-') {
        slug.pop();
    }
    slug.truncate(80);
    if slug.is_empty() || slug == "memory" {
        slug = format!("memory-{}", &sha256::hex(name)[..8]);
    }
    if owner == "anonymous" {
        return format!("{slug}.md");
    }
    let mut bytes = Vec::new();
    for value in [owner, name] {
        bytes.extend((value.len() as u64).to_be_bytes());
        bytes.extend(value.as_bytes());
    }
    format!("u-{}-{slug}.md", sha256::hex(&bytes))
}

impl Record {
    fn parse(leaf: &str, source: &str, owner: &str, secrets: &Secrets) -> Option<Self> {
        let (front, body) = source.strip_prefix("---\n")?.split_once("\n---\n")?;
        let get = |name: &str| {
            front
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find_map(|(key, value)| (key.trim() == name).then(|| value.trim()))
        };
        // Reject ambiguous legacy headers rather than interpreting an owner
        // differently from another reader of the same file.
        for field in ["owner", "owner_key", "name"] {
            if front
                .lines()
                .filter_map(|line| line.split_once(':'))
                .filter(|(k, _)| k.trim() == field)
                .count()
                > 1
            {
                return None;
            }
        }
        let name = get("name")?;
        // New records never fall through to the legacy, display-name-only check.
        let matches = match get("owner_key") {
            Some(digest) => digest == sha256::hex(owner),
            None => get("owner").unwrap_or("anonymous") == owner,
        };
        if !matches || name.is_empty() {
            return None;
        }
        let kind = get("type")
            .filter(|s| TYPES.contains(s))
            .unwrap_or("project");
        let origin = get("origin")
            .filter(|v| matches!(*v, "explicit" | "auto_extracted" | "consolidated"))
            .unwrap_or("imported");
        let masked = |s: &str| secrets.mask(s).into_inner();
        Some(Self {
            leaf: leaf.into(),
            name: masked(name),
            kind: kind.into(),
            origin: origin.into(),
            description: masked(get("description").unwrap_or("")),
            body: text::head(&masked(body.trim()), MAX_BODY + 19).to_owned(),
        })
    }

    fn summary(&self) -> Object {
        object! {"name"=>&self.name, "type"=>&self.kind, "description"=>&self.description, "origin"=>&self.origin}
    }

    fn block(&self) -> String {
        let escaped = self
            .name
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#x27;");
        format!(
            "<memory scope=\"user\" origin=\"{}\" name=\"{escaped}\" type=\"{}\">\n{}\n</memory>",
            self.origin, self.kind, self.body
        )
    }
}

impl Memory {
    pub(super) fn new(root: PathBuf, per_owner: bool) -> Self {
        Self {
            root,
            per_owner,
            index: Mutex::default(),
            change: Mutex::default(),
        }
    }

    fn location(&self, owner: &str) -> PathBuf {
        if self.per_owner {
            owner_root(&self.root, owner).join("memory")
        } else {
            self.root.clone()
        }
    }

    fn entries(&self, owner: &str, secrets: &Secrets) -> Result<Vec<Record>, String> {
        let path = self.location(owner);
        let dir = match ResourceDir::open(&path, false) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            result => result.map_err(|_| "Cannot open the memory directory")?,
        };
        // Directory entries provide candidate leaf names only. The original
        // descriptor and an exact owner check decide what can actually be read.
        let files = fs::read_dir(&path).map_err(|_| "Cannot list memory")?;
        let mut leaves = Vec::new();
        for file in files.flatten() {
            let Ok(name) = file.file_name().into_string() else {
                continue;
            };
            if !name.ends_with(".md") || name == "MEMORY.md" {
                continue;
            }
            if leaves.len() >= 32_768 {
                return Err("Memory directory exceeds the file limit".into());
            }
            leaves.push(name);
        }
        leaves.sort();
        let mut out = Vec::new();
        let mut bytes = 0;
        for leaf in leaves {
            if let Ok(raw) = read_text(&dir, OsStr::new(&leaf), 256 * 1024)
                && let Some(item) = Record::parse(&leaf, &raw, owner, secrets)
            {
                bytes += raw.len();
                if bytes > 32 * 1024 * 1024 {
                    return Err("Owner memory exceeds the read limit".into());
                }
                out.push(item);
            }
        }
        Ok(out)
    }

    pub(super) fn write(
        &self,
        owner: &str,
        secrets: &Secrets,
        input: &Object,
    ) -> Result<String, String> {
        check_fields(input, &["name", "type", "content", "body", "description"])?;
        let name = header(required(input, "name")?);
        if name.is_empty() || name.len() > 1024 || name.contains('\0') {
            return Err("Invalid memory name".into());
        }
        let kind = input
            .str("type")
            .filter(|s| TYPES.contains(s))
            .unwrap_or("project");
        let description = header(
            input
                .str("description")
                .filter(|v| !v.is_empty())
                .unwrap_or(&name),
        );
        if description.len() > 8192 {
            return Err("Memory description too long".into());
        }
        let raw = input
            .str("content")
            .or_else(|| input.str("body"))
            .ok_or("Missing memory content")?;
        let body = secrets.mask(raw);
        let clipped = text::head(&body, MAX_BODY);
        let tail = if clipped.len() < body.len() {
            "\n[memory truncated]"
        } else {
            ""
        };
        let name = secrets.mask(&name).into_inner();
        let description = secrets.mask(&description).into_inner();
        let key = sha256::hex(owner);
        let display = secrets.mask(&header(owner)).into_inner();
        let content = format!(
            "---\nname: {name}\ndescription: {description}\ntype: {kind}\nscope: user\nowner_key: {key}\nowner: {display}\norigin: explicit\n---\n\n{clipped}{tail}\n"
        );
        let _guard = lock(&self.change);
        let path = self.location(owner);
        let dir = ResourceDir::open(&path, true).map_err(|_| "Cannot create memory directory")?;
        let leaf = filename(owner, &name);
        // Anonymous legacy names can collide. Never silently destroy another
        // owner's record or a different name with the same slug.
        let create_only = match dir.reader(OsStr::new(&leaf)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => return Err("Cannot access existing memory".into()),
            Ok(_) => {
                let old = read_text(&dir, OsStr::new(&leaf), 256 * 1024)?;
                if !Record::parse(&leaf, &old, owner, secrets).is_some_and(|old| old.name == name) {
                    return Err("Memory filename conflict".into());
                }
                false
            }
        };
        dir.write(OsStr::new(&leaf), content.as_bytes(), create_only)
            .map_err(|_| "Cannot save memory")?;
        // Migrate only a legacy record with this exact owner and name.
        let legacy = filename("anonymous", &name);
        for prior in [legacy.as_str(), "memory.md"] {
            if prior != leaf
                && (prior != "memory.md" || legacy.starts_with("memory-"))
                && let Ok(old) = read_text(&dir, OsStr::new(prior), 256 * 1024)
                && Record::parse(prior, &old, owner, secrets).is_some_and(|r| r.name == name)
            {
                let _ = dir.remove(OsStr::new(prior));
            }
        }
        lock(&self.index).remove(owner);
        Ok(format!("Remembered '{name}' ({kind})"))
    }

    pub(super) fn remove(
        &self,
        owner: &str,
        secrets: &Secrets,
        name: &str,
    ) -> Result<String, String> {
        let _guard = lock(&self.change);
        let items = self.entries(owner, secrets)?;
        let hits: Vec<_> = items.iter().filter(|m| m.name == name).collect();
        if hits.is_empty() {
            return Err("No such memory".into());
        }
        let dir =
            ResourceDir::open(&self.location(owner), false).map_err(|_| "Cannot open memory")?;
        for record in hits {
            dir.remove(OsStr::new(&record.leaf))
                .map_err(|_| "Cannot delete memory")?;
        }
        lock(&self.index).remove(owner);
        Ok(format!("Forgot '{name}'"))
    }

    fn search(&self, owner: &str, secrets: &Secrets, query: &str) -> Result<Vec<Record>, String> {
        let items = self.entries(owner, secrets)?;
        if query.is_empty() {
            return Ok(items);
        }
        let query = query.to_lowercase();
        let terms: BTreeSet<_> = query
            .split(|ch: char| !ch.is_alphanumeric() && ch != '_' && ch != '-')
            .filter(|word| text::len(word) >= 2)
            .take(64)
            .collect();
        let mut hits: Vec<_> = items
            .into_iter()
            .filter_map(|item| {
                let haystack =
                    format!("{} {} {}", item.name, item.description, item.body).to_lowercase();
                let score: usize = terms
                    .iter()
                    .map(|term| haystack.matches(term).count())
                    .sum();
                (score > 0).then_some((score, item))
            })
            .collect();
        hits.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        Ok(hits.into_iter().map(|(_, m)| m).collect())
    }

    pub(super) fn recall(
        &self,
        owner: &str,
        secrets: &Secrets,
        query: &str,
    ) -> Result<String, String> {
        let hits = self.search(owner, secrets, query)?;
        if hits.is_empty() {
            return Ok("(no matching memories)".into());
        }
        Ok(hits
            .iter()
            .take(5)
            .map(Record::block)
            .collect::<Vec<_>>()
            .join("\n\n"))
    }

    pub(super) fn index(&self, owner: &str, secrets: &Secrets) -> Result<String, String> {
        let _guard = lock(&self.change);
        if let Some((time, text)) = lock(&self.index).get(owner)
            && time.elapsed() < Duration::from_secs(15)
        {
            return Ok(text.clone());
        }
        let mut out = String::new();
        for item in self.entries(owner, secrets)? {
            let line = format!("  - {} [{}]: {}\n", item.name, item.kind, item.description);
            if text::len(&out) + text::len(&line) > 7900 {
                out.push_str("  ... index truncated. Use recall to search.\n");
                break;
            }
            out.push_str(&line);
        }
        let mut cache = lock(&self.index);
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(owner.into(), (Instant::now(), out.clone()));
        Ok(out)
    }

    pub(super) fn route(
        &self,
        session: &crate::Session,
        method: &str,
        path: &[&str],
        input: &Object,
    ) -> Result<Object, String> {
        let owner = session.owner();
        let secrets = &session.shared.secrets;
        let mut result = object! {"session"=>session.id().as_str()};
        match (method, path) {
            ("GET", []) | ("POST", ["search"]) => {
                check_fields(input, &["query"])?;
                let items = self.search(owner, secrets, input.str("query").unwrap_or(""))?;
                result.insert(
                    "memories",
                    items.iter().map(Record::summary).collect::<Json>(),
                );
            }
            ("GET", [name]) => {
                let item = self
                    .entries(owner, secrets)?
                    .into_iter()
                    .find(|item| item.name == *name)
                    .ok_or("No such memory")?;
                result.insert("name", item.name);
                result.insert("type", item.kind);
                result.insert("description", item.description);
                result.insert("body", item.body);
            }
            ("POST", []) | ("DELETE", [_]) if session.mode() == ml_policy::Mode::ReadOnly => {
                return Err("Session is read-only".into());
            }
            ("POST", []) => {
                result.insert("result", self.write(owner, secrets, input)?);
            }
            ("DELETE", [name]) => {
                result.insert("result", self.remove(owner, secrets, name)?);
            }
            _ => return Err("Unknown memory operation".into()),
        }
        Ok(result)
    }
}
