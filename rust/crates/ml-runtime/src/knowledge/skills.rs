//! Session snapshots advertise metadata. Loading reopens and verifies the exact
//! source. Publication is a separate owner-authorized operation, never a tool.
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use super::{check_fields, lock, owner_root, read_text, required};
use crate::Session;
use ml_exec::ResourceDir;
use ml_protocol::{Object, Secrets, clock, ids, object, sha256, text};

const BODY: usize = 50_000;
const MAX_SOURCE: usize = 1024 * 1024;
const MAX_CATALOGUE: usize = 8_000;
const SOURCE: &str = "SKILL.md";

fn valid(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn personal_name(name: &str) -> bool {
    valid(name)
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn normalize(raw: &str) -> String {
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

fn parse(raw: &str) -> (Option<&str>, &str, &str) {
    let Some((header, body)) = raw
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
    else {
        return (None, "-", raw);
    };
    let field = |key: &str| {
        header
            .lines()
            .filter_map(|l| l.split_once(':'))
            .rev()
            .find_map(|(k, v)| (k.trim() == key).then(|| v.trim()))
    };
    (
        field("name"),
        field("description").unwrap_or("-"),
        body.trim(),
    )
}

fn bounded_body(body: &str) -> String {
    let kept = text::head(body, BODY);
    if kept.len() < body.len() {
        format!("{kept}\n[skill truncated]")
    } else {
        kept.into()
    }
}

const BUILTIN: &str = include_str!("code_review/SKILL.md");

struct Skill {
    folder: Option<PathBuf>,
    description: String,
    source_digest: String,
    digest: String,
}

fn source(folder: &Path) -> Result<String, String> {
    let dir = ResourceDir::open(folder, false).map_err(|_| "Cannot open skill directory")?;
    read_text(&dir, OsStr::new(SOURCE), MAX_SOURCE)
}

#[derive(Default)]
struct Catalogue {
    entries: BTreeMap<String, Skill>,
    ignored: usize,
}

impl Catalogue {
    fn builtin() -> Self {
        let mut cat = Self::default();
        let (name, description, body) = parse(BUILTIN);
        cat.entries.insert(
            name.expect("embedded skill must be named").into(),
            Skill {
                folder: None,
                description: description.into(),
                source_digest: sha256::hex(BUILTIN),
                digest: sha256::hex(bounded_body(body)),
            },
        );
        cat
    }

    fn scan(root: &Path) -> Result<Self, String> {
        match ResourceDir::open(root, false) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err("Cannot access skill root".into()),
            Ok(_) => {}
        }
        let mut pending = vec![(root.to_owned(), 0)];
        let mut folders = Vec::new();
        let mut nodes = 0;
        let mut catalogue = Self::default();
        while let Some((folder, depth)) = pending.pop() {
            if depth > 32 || ResourceDir::open(&folder, false).is_err() {
                catalogue.ignored += 1;
                continue;
            }
            let list = fs::read_dir(&folder).map_err(|_| "Cannot list skill directory")?;
            for item in list.flatten() {
                nodes += 1;
                if nodes > 16_384 {
                    return Err("Skill directory exceeds the entry limit".into());
                }
                let Ok(kind) = item.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    pending.push((item.path(), depth + 1));
                } else if item.file_name() == SOURCE {
                    if kind.is_file() {
                        folders.push(folder.clone());
                    } else {
                        catalogue.ignored += 1;
                    }
                }
            }
        }
        folders.sort_by_cached_key(|folder| folder.join(SOURCE));
        let mut total = 0;
        for folder in folders {
            let Ok(raw) = source(&folder) else {
                catalogue.ignored += 1;
                continue;
            };
            total += raw.len();
            if total > 32 * 1024 * 1024 {
                return Err("Skill directory exceeds the read limit".into());
            }
            let normalized = normalize(&raw);
            let (name, description, body) = parse(&normalized);
            let name = name.or_else(|| folder.file_name()?.to_str()).unwrap_or("");
            if !valid(name) || catalogue.entries.contains_key(name) {
                catalogue.ignored += 1;
                continue;
            }
            // The session will mask this metadata before it is truncated.
            // Never retain arbitrarily large frontmatter in a snapshot.
            let brief = if description.len() > 8192 {
                "[oversized description]"
            } else {
                description
            };
            catalogue.entries.insert(
                name.to_owned(),
                Skill {
                    folder: Some(folder),
                    description: brief.to_owned(),
                    source_digest: sha256::hex(&raw),
                    digest: sha256::hex(bounded_body(body)),
                },
            );
        }
        Ok(catalogue)
    }
}

struct Snapshot {
    agent: Arc<Catalogue>,
    user: Option<Catalogue>,
    rendered: OnceLock<String>,
}

impl Snapshot {
    fn descriptions(&self, secrets: &Secrets) -> &str {
        self.rendered
            .get_or_init(|| secrets.mask(&self.render(secrets)).into_inner())
    }

    fn render(&self, secrets: &Secrets) -> String {
        if self.user.is_none() && self.agent.entries.is_empty() {
            return "(no skills available)".into();
        }
        let mut lines = Vec::new();
        let mut used = 0;
        let mut skipped = 0;
        for (label, heading, catalogue) in [
            ("agent", "Agent-provided skills:", Some(self.agent.as_ref())),
            ("user", "User-scoped skills:", self.user.as_ref()),
        ] {
            let Some(catalogue) = catalogue else {
                continue;
            };
            if self.user.is_some() {
                lines.push(heading.into());
                if catalogue.entries.is_empty() {
                    lines.push("  (none)".into());
                }
            }
            for (name, skill) in &catalogue.entries {
                let masked = secrets.mask(&skill.description);
                let cut = text::head(&masked, 200);
                let suffix = if cut.len() < masked.len() { "..." } else { "" };
                let line = if self.user.is_some() {
                    format!(
                        "  - {label}:{name} [digest={}]: {cut}{suffix}",
                        &skill.digest[..16]
                    )
                } else {
                    format!("  - {name}: {cut}{suffix}")
                };
                let cost = text::len(&line) + 1;
                if used + cost > MAX_CATALOGUE - 128 {
                    skipped += 1;
                    continue;
                }
                used += cost;
                lines.push(line);
            }
        }
        if skipped > 0 {
            lines.push(format!(
                "  [{skipped} more skill(s) omitted; catalogue is full]"
            ));
        }
        lines.join("\n")
    }

    fn load(&self, raw: &str, scope: Option<&str>, secrets: &Secrets) -> Result<String, String> {
        let normalized = scope.map(|s| s.trim().to_lowercase());
        let mut scope = normalized.as_deref();
        let mut name = raw;
        if let Some((prefix, short)) = raw.split_once(':')
            && matches!(prefix, "agent" | "user")
        {
            if scope.is_some_and(|s| s != prefix) {
                return Err("Skill name conflicts with requested scope".into());
            }
            scope = Some(prefix);
            name = short;
        }
        if !valid(name) {
            return Err("Skill name must match [A-Za-z0-9][A-Za-z0-9._-]{0,63}".into());
        }
        let agent = self.agent.entries.get(name);
        let user = self.user.as_ref().and_then(|c| c.entries.get(name));
        let (label, selected) = match scope {
            Some("agent") => ("agent", agent),
            Some("user") if self.user.is_none() => {
                return Err("User-scoped skills are unavailable in this session".into());
            }
            Some("user") => ("user", user),
            Some(_) => return Err("Expected skill scope agent or user".into()),
            None if agent.is_some() && user.is_some() => {
                return Err(format!(
                    "Ambiguous skill '{name}'; choose agent:{name} or user:{name} or pass scope='agent'/'user'"
                ));
            }
            None if user.is_some() => ("user", user),
            None => ("agent", agent),
        };
        let skill = selected.ok_or_else(|| {
            format!(
                "Unknown skill '{name}'. Available: {}",
                self.descriptions(secrets)
            )
        })?;
        let raw = match &skill.folder {
            Some(folder) => source(folder)
                .map_err(|_| format!("Skill '{name}' is now missing or unreadable"))?,
            None => BUILTIN.to_owned(),
        };
        if sha256::hex(&raw) != skill.source_digest {
            return Err(format!(
                "Skill '{name}' changed on disk after it was catalogued; restart the session to catalogue the new version."
            ));
        }
        let normalized = normalize(&raw);
        let body = bounded_body(&secrets.mask(parse(&normalized).2));
        let attrs = if self.user.is_some() {
            format!(" source=\"{label}\" digest=\"{}\"", skill.digest)
        } else {
            String::new()
        };
        Ok(format!("<skill name=\"{name}\"{attrs}>\n{body}\n</skill>"))
    }
}

#[derive(Default)]
struct Evidence {
    turns: VecDeque<(String, String)>,
    omitted: usize,
}

struct Draft {
    id: String,
    owner: String,
    session: String,
    name: String,
    canonical: String,
    digest: String,
    expires: f64,
}

#[derive(Default)]
struct Publishing {
    evidence: HashMap<String, Evidence>,
    drafts: VecDeque<Draft>,
}

pub(super) struct Skills {
    agent: Arc<Catalogue>,
    root: Option<PathBuf>,
    active: Mutex<HashMap<String, Arc<Snapshot>>>,
    publishing: Mutex<Publishing>,
}

fn contains_wrapper(text: &str) -> bool {
    text.to_ascii_lowercase().split('<').skip(1).any(|tail| {
        let tail = tail.trim_start();
        let tag = tail.strip_prefix('/').unwrap_or(tail).trim_start();
        tag.strip_prefix("skill").is_some_and(|s| {
            s.starts_with('>') || s.starts_with("/>") || s.starts_with(char::is_whitespace)
        })
    })
}

// Only a direct exchange may become evidence. Never copy injected context
// or a scheduler notification, even if it arrived in a successful turn.
fn evidence_text(text: &str) -> Option<&str> {
    let mut text = text.trim();
    if text.starts_with("<memory_context>") {
        text = text.rsplit_once("</memory_context>")?.1.trim();
    }
    if let Some(inner) = text.strip_prefix("<user_interjection>") {
        text = inner.strip_suffix("</user_interjection>")?.trim();
    }
    let prefix = text::head(text, 64).to_ascii_lowercase();
    if text.is_empty()
        || [
            "<runtime-state",
            "<task_notification",
            "<team_inbox",
            "<workflow",
            "[cron",
            "[scheduled cron",
            "[goal round",
            "[turn interrupted",
            "[error]",
            "[stopped",
            "[context compressed",
            "[snipped",
        ]
        .iter()
        .any(|tag| prefix.starts_with(tag))
    {
        return None;
    }
    Some(text)
}

fn eligible(owner: &str, secrets: &Secrets) -> Result<(), String> {
    if owner.is_empty() || owner == "anonymous" {
        return Err("Authentication required".into());
    }
    if secrets.too_short().next().is_some() {
        return Err("Secret screening unavailable".into());
    }
    Ok(())
}

impl Skills {
    pub(super) fn new(agent: Option<&Path>, root: Option<PathBuf>) -> Result<Self, String> {
        let agent = agent
            .map(Catalogue::scan)
            .transpose()?
            .unwrap_or_else(Catalogue::builtin);
        Ok(Self {
            agent: Arc::new(agent),
            root,
            active: Mutex::default(),
            publishing: Mutex::default(),
        })
    }

    fn user_path(&self, owner: &str) -> Result<PathBuf, String> {
        let base = self.root.as_ref().ok_or("Personal skills are disabled")?;
        if owner.is_empty() || owner == "anonymous" {
            return Err("Authentication required".into());
        }
        Ok(owner_root(base, owner).join("skills"))
    }

    fn snapshot(&self, session: &Session) -> Result<Arc<Snapshot>, String> {
        let mut active = lock(&self.active);
        if !session.is_accepting() {
            return Err("Session closed".into());
        }
        let owner = session.owner();
        let id = session.id().as_str();
        if let Some(snapshot) = active.get(id) {
            return Ok(snapshot.clone());
        }
        let user = if self.root.is_some() && owner != "anonymous" {
            Some(Catalogue::scan(&self.user_path(owner)?)?)
        } else {
            None
        };
        let snapshot = Arc::new(Snapshot {
            agent: self.agent.clone(),
            user,
            rendered: OnceLock::new(),
        });
        active.insert(id.to_owned(), snapshot.clone());
        Ok(snapshot)
    }

    pub(super) fn descriptions(&self, session: &Session) -> Result<String, String> {
        let snap = self.snapshot(session)?;
        Ok(snap.descriptions(&session.shared.secrets).to_owned())
    }

    pub(super) fn load(&self, session: &Session, input: &Object) -> Result<String, String> {
        check_fields(input, &["name", "scope"])?;
        let snap = self.snapshot(session)?;
        let raw = snap.load(
            required(input, "name")?,
            input.str("scope"),
            &session.shared.secrets,
        )?;
        Ok(session.shared.secrets.mask(&raw).into_inner())
    }

    pub(super) fn capture(&self, session: &Session, input: &str, answer: &str) {
        let secrets = &session.shared.secrets;
        if self.root.is_none() || eligible(session.owner(), secrets).is_err() {
            return;
        }
        let (Some(input), Some(answer)) = (evidence_text(input), evidence_text(answer)) else {
            return;
        };
        let mut state = lock(&self.publishing);
        if !session.is_accepting() {
            return;
        }
        let evidence = state
            .evidence
            .entry(session.id().as_str().into())
            .or_default();
        let input = secrets.mask(input).into_inner();
        let answer = secrets.mask(answer).into_inner();
        evidence.turns.push_back((input, answer));
        while evidence.turns.len() > 32
            || evidence
                .turns
                .iter()
                .map(|(q, a)| text::len(q) + text::len(a) + 2)
                .sum::<usize>()
                > 40_000
        {
            evidence.turns.pop_front();
            evidence.omitted += 2;
        }
    }

    // An extractive preview never sends the user's conversation to a second
    // model. Focus selects a turn. The source is only the admitted live ledger.
    fn preview(
        &self,
        owner: &str,
        id: &str,
        secrets: &Secrets,
        input: &Object,
    ) -> Result<Object, String> {
        eligible(owner, secrets)?;
        self.user_path(owner)?;
        check_fields(input, &["name", "focus"])?;
        let name = required(input, "name")?;
        if !personal_name(name) {
            return Err("Skill name must be lowercase kebab-case, at most 64 characters".into());
        }
        let focus = input.str("focus").unwrap_or("").trim().to_lowercase();
        if text::len(&focus) > 2000 {
            return Err("Focus too long".into());
        }
        let mut state = lock(&self.publishing);
        let ledger = state
            .evidence
            .get(id)
            .ok_or("No authenticated turns to preview")?;
        let (at, (question, answer)) = ledger
            .turns
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (q, a))| {
                !a.trim().is_empty()
                    && (focus.is_empty()
                        || q.to_lowercase().contains(&focus)
                        || a.to_lowercase().contains(&focus))
            })
            .ok_or("No authenticated turn matches the requested focus")?;
        let description = text::head(
            &question.split_whitespace().collect::<Vec<_>>().join(" "),
            200,
        )
        .to_owned();
        let body = normalize(answer).trim().to_owned();
        if description.is_empty()
            || text::len(&body) > BODY
            || text::lines(&body).len() > 500
            || [&description, &body]
                .iter()
                .any(|value| value.contains('\0') || contains_wrapper(value))
        {
            return Err("Skill candidate has unsafe or oversized content".into());
        }
        let canonical = format!("---\nname: {name}\ndescription: {description}\n---\n{body}\n");
        if secrets.mask(&canonical).as_str() != canonical {
            return Err("Skill candidate contains registered secrets".into());
        }
        let now = clock::now();
        let draft = Draft {
            id: ids::random_hex(16),
            owner: owner.into(),
            session: id.into(),
            name: name.into(),
            digest: sha256::hex(&canonical),
            canonical,
            expires: now + 900.0,
        };
        let receipt = object! {
            "draft_id"=>&draft.id,"name"=>name,"description"=>description,"body"=>body,
            "evidence_indexes"=>[at*2,at*2+1].into_iter().collect::<ml_protocol::Json>(),"digest"=>&draft.digest,
            "created_at"=>ml_protocol::Json::float(now),"expires_at"=>ml_protocol::Json::float(draft.expires),
            "coverage"=>if ledger.omitted==0{"authenticated_turns"}else{"authenticated_turns_tail"},
            "omitted"=>ledger.omitted as u64,"compacted_history_excluded"=>false,
        };
        state.drafts.retain(|d| d.expires > now);
        for session_only in [true, false] {
            let same = |d: &&Draft| d.owner == owner && (!session_only || d.session == id);
            let cap = if session_only { 4 } else { 16 };
            if state.drafts.iter().filter(same).count() >= cap
                && let Some(at) = state.drafts.iter().position(|d| same(&d))
            {
                state.drafts.remove(at);
            }
        }
        if state.drafts.len() >= 64 {
            return Err("Too many pending skill drafts".into());
        }
        state.drafts.push_back(draft);
        Ok(receipt)
    }

    fn commit(
        &self,
        owner: &str,
        id: &str,
        secrets: &Secrets,
        draft_id: &str,
        input: &Object,
    ) -> Result<Object, String> {
        eligible(owner, secrets)?;
        check_fields(input, &["digest"])?;
        let root = self.user_path(owner)?;
        let mut state = lock(&self.publishing);
        let at = state
            .drafts
            .iter()
            .position(|d| {
                d.owner == owner && d.session == id && d.id == draft_id && d.expires > clock::now()
            })
            .ok_or("Unknown or expired draft")?;
        let draft = &state.drafts[at];
        if required(input, "digest")? != draft.digest {
            return Err("Draft digest mismatch".into());
        }
        if secrets.mask(&draft.canonical).as_str() != draft.canonical {
            return Err("Secret screening failed".into());
        }
        let name = &draft.name;
        let existing = Catalogue::scan(&root)?;
        if let Some(skill) = existing.entries.get(name)
            && (skill.folder.as_ref() != Some(&root.join(name))
                || skill.source_digest != draft.digest)
        {
            return Err("A different skill already has this name".into());
        }
        let target = ResourceDir::open(&root.join(name), true)
            .map_err(|_| "Cannot create personal skill directory")?;
        let leaf = OsStr::new(SOURCE);
        let existed = match target.write(leaf, draft.canonical.as_bytes(), true) {
            Ok(()) => false,
            Err(e)
                if e.kind() == ErrorKind::AlreadyExists
                    && read_text(&target, leaf, MAX_SOURCE).ok().as_ref()
                        == Some(&draft.canonical) =>
            {
                true
            }
            Err(_) => return Err("Personal skill conflict or publication failure".into()),
        };
        let warning = self
            .agent
            .entries
            .contains_key(name)
            .then(|| format!("Use user:{name} to select this skill"));
        let receipt = object! {"name"=>name,"digest"=>&draft.digest,"content_digest"=>sha256::hex(parse(&draft.canonical).2),
        "activation"=>"next_session","collision_warning"=>warning,"idempotent"=>existed};
        state.drafts.remove(at);
        Ok(receipt)
    }

    pub(super) fn route(
        &self,
        session: &Session,
        path: &[&str],
        input: &Object,
    ) -> Result<Object, String> {
        let id = session.id().as_str();
        let owner = session.owner();
        let secrets = &session.shared.secrets;
        self.snapshot(session)?;
        match path {
            ["preview"] => self.preview(owner, id, secrets, input),
            [_, "commit"] if session.mode() == ml_policy::Mode::ReadOnly => {
                Err("Session is read-only".into())
            }
            [draft, "commit"] => self.commit(owner, id, secrets, draft, input),
            _ => Err("Unknown personal skill operation".into()),
        }
    }

    pub(super) fn close(&self, id: &str) {
        lock(&self.active).remove(id);
        let mut state = lock(&self.publishing);
        state.evidence.remove(id);
        state.drafts.retain(|draft| draft.session != id);
    }
}
