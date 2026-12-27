//! Only checkouts created for this session by the configured repository are eligible.
//! A stored task name, a path, or a .git file alone is never authority to remove a tree.
use super::{Session, ToolContext, flag, lock, optional, required, safe_name, spec, tasks};
use ml_exec::Workspace;
use ml_policy::{Risk, ToolSpec};
use ml_protocol::{CancelToken, Event, Json, Object, object};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(super) fn tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "create_worktree",
            "Create an isolated git worktree and optionally bind a task.",
            Risk::Exec,
            &["name"],
            &["task_id"],
        ),
        spec(
            "list_worktrees",
            "List this session's git worktrees.",
            Risk::Read,
            &[],
            &[],
        ),
        spec(
            "enter_worktree",
            "Switch this agent's file tools into a worktree.",
            Risk::Write,
            &["name"],
            &[],
        ),
        spec(
            "leave_worktree",
            "Return to the original session workspace.",
            Risk::Write,
            &[],
            &[],
        ),
        spec(
            "keep_worktree",
            "Keep a worktree and record it for review.",
            Risk::Write,
            &["name"],
            &[],
        ),
        spec(
            "remove_worktree",
            "Remove a clean worktree after checking that its commits are merged.",
            Risk::Exec,
            &["name"],
            &["discard_changes"],
        ),
    ]
}

pub(super) struct Trees {
    repository: Option<PathBuf>,
    active: Mutex<HashMap<String, Arc<Workspace>>>,
    changes: Mutex<()>,
}

fn git(root: &Path, args: &[&str], cancel: &CancelToken) -> Result<String, String> {
    let mut cmd = Command::new("/usr/bin/git");
    cmd.current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "--no-pager",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "submodule.recurse=false",
        ])
        .args(args);
    ml_exec::run_program(cmd, Duration::from_secs(30), 100_000, cancel)
        .map(|s| s.trim_end_matches('\n').to_owned())
}

fn plain(path: &Path) -> bool {
    path.is_dir() && fs::canonicalize(path).is_ok_and(|actual| actual == path)
}

fn checked_repo(repo: &Path, cancel: &CancelToken) -> Result<(), String> {
    if !plain(repo) || !plain(&repo.join(".git")) {
        return Err("expected a repository with a local .git directory".into());
    }
    let metadata = repo.join(".git");
    for name in ["objects", "refs", "worktrees"] {
        let directory = metadata.join(name);
        if fs::symlink_metadata(&directory).is_ok() && !plain(&directory) {
            return Err("redirected Git administration directory".into());
        }
    }
    if fs::symlink_metadata(metadata.join("commondir")).is_ok()
        || !fs::symlink_metadata(metadata.join("config")).is_ok_and(|m| m.is_file())
    {
        return Err("redirected Git administration files".into());
    }
    let names = git(
        repo,
        &[
            "config",
            "--local",
            "--no-includes",
            "--name-only",
            "--list",
        ],
        cancel,
    )?;
    // In particular, a smudge/clean filter is a host command during checkout or status.
    for name in names.lines() {
        let key = name.to_ascii_lowercase();
        if [
            "filter.",
            "include.",
            "includeif.",
            "diff.",
            "merge.",
            "submodule.",
            "url.",
            "alias.",
        ]
        .iter()
        .any(|prefix| key.starts_with(prefix))
            || matches!(
                key.as_str(),
                "core.worktree"
                    | "core.alternaterefscommand"
                    | "extensions.worktreeconfig"
                    | "core.sshcommand"
            )
        {
            return Err("worktree operation refused for a repository with external helpers or redirected configuration".into());
        }
    }
    if Path::new(&git(repo, &["rev-parse", "--show-toplevel"], cancel)?) != repo {
        return Err("repository root changed".into());
    }
    Ok(())
}

fn child(parent: &Path, name: &str, create: bool) -> Result<PathBuf, String> {
    if !safe_name(name, 64) {
        return Err("worktree name must match [A-Za-z0-9._-]{1,64}".into());
    }
    let path = parent.join(name);
    if create
        && let Err(error) = fs::create_dir(&path)
        && error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(error.to_string());
    }
    if !plain(&path) {
        return Err(format!("missing or redirected worktree directory {name}"));
    }
    Ok(path)
}

fn marker(path: &Path) -> Result<String, String> {
    let stat = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !stat.is_file() || stat.len() > 8192 {
        return Err("invalid Git registration".into());
    }
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let line = text.trim_end_matches(['\n', '\r']);
    if line.is_empty() || line.contains(['\n', '\r']) {
        return Err("invalid Git registration".into());
    }
    Ok(line.to_owned())
}

fn identity(root: &Path) -> Result<String, String> {
    let file = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !file.is_dir() || !plain(root) {
        return Err("checkout was redirected".into());
    }
    Ok(format!("{}:{}", file.dev(), file.ino()))
}

struct Tree<'a> {
    repo: &'a Path,
    name: &'a str,
    path: PathBuf,
    branch: String,
}

impl Tree<'_> {
    fn registration(&self, session: &Session) -> Result<(), String> {
        let rows = session.feature("worktrees")?;
        if rows
            .get(self.name)
            .and_then(|row| row.get("identity"))
            .and_then(Json::as_str)
            != Some(identity(&self.path)?.as_str())
        {
            return Err(format!("no managed worktree {}", self.name));
        }
        let link = self.path.join(".git");
        let content = marker(&link)?;
        let directory = Path::new(
            content
                .strip_prefix("gitdir: ")
                .ok_or("invalid Git registration")?,
        );
        if !plain(directory)
            || directory.parent() != Some(self.repo.join(".git/worktrees").as_path())
            || Path::new(&marker(&directory.join("gitdir"))?) != link
            || marker(&directory.join("commondir"))? != "../.."
        {
            return Err("worktree registration could not be verified".into());
        }
        Ok(())
    }

    fn verify(&self, session: &Session, cancel: &CancelToken) -> Result<(), String> {
        self.registration(session)?;
        if git(&self.path, &["symbolic-ref", "HEAD"], cancel)?
            != format!("refs/heads/{}", self.branch)
            || Path::new(&git(&self.path, &["rev-parse", "--show-toplevel"], cancel)?) != self.path
        {
            return Err("worktree identity could not be verified".into());
        }
        Ok(())
    }

    fn remove(&self, session: &Session, cancel: &CancelToken) -> Result<String, String> {
        // Git status can deliberately hide modified tracked files when their index
        // entries are marked assume-unchanged or skip-worktree.
        let index = git(&self.path, &["ls-files", "-v", "-z"], cancel)?;
        if index
            .split_terminator('\0')
            .any(|entry| !entry.starts_with("H "))
        {
            return Err("Refusing: worktree contains unchecked or unmerged index entries".into());
        }
        let status = git(
            &self.path,
            &[
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ],
            cancel,
        )?;
        let base = git(self.repo, &["rev-parse", "HEAD"], cancel)?;
        let ahead = git(
            &self.path,
            &["rev-list", "--count", &format!("{base}..HEAD")],
            cancel,
        )?;
        if !status.is_empty() || ahead != "0" {
            return Err(format!(
                "Refusing: worktree {} has {} changed file(s) and {ahead} commit(s); keep it for review",
                self.name,
                status.lines().count()
            ));
        }
        self.verify(session, cancel)?;
        git(
            self.repo,
            &[
                "worktree",
                "remove",
                "--",
                self.path.to_str().ok_or("invalid checkout path")?,
            ],
            cancel,
        )?;
        session.update_feature("worktrees", |trees| {
            trees.remove(self.name);
            Ok(())
        })?;
        if let Err(e) = git(self.repo, &["branch", "-d", "--", &self.branch], cancel) {
            session
                .shared
                .problems
                .report(format!("branch {} was retained: {e}", self.branch));
        }
        Ok(format!("Removed worktree {}", self.name))
    }
}

impl Trees {
    pub(super) fn new(root: Option<&Path>) -> Result<Self, String> {
        let repository = root
            .map(fs::canonicalize)
            .transpose()
            .map_err(|e| format!("invalid repository root: {e}"))?;
        Ok(Self {
            repository,
            active: Mutex::default(),
            changes: Mutex::default(),
        })
    }

    pub(super) fn current(&self, session: &Session) -> Option<Arc<Workspace>> {
        lock(&self.active).get(session.id().as_str()).cloned()
    }

    pub(super) fn guard(&self, session: &Session) -> Result<(), String> {
        let Some(active) = self.current(session) else {
            return Ok(());
        };
        let path = active.root();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid checkout")?;
        let repo = self.repository.as_deref().ok_or("missing repository")?;
        let tree = Tree {
            repo,
            name,
            path: path.to_owned(),
            branch: format!("wt/{}/{name}", session.id().as_str()),
        };
        tree.registration(session)
    }

    pub(super) fn view(session: &Session) -> Result<Object, String> {
        let rows = session
            .feature("worktrees")?
            .into_iter()
            .filter_map(|(key, value)| {
                let Json::Object(mut row) = value else {
                    return None;
                };
                row.remove("identity");
                Some((key, row))
            })
            .collect::<Object>();
        Ok(object! {"session"=>session.id().as_str(),"worktrees"=>rows})
    }

    pub(super) fn leave(&self, session: &Session) {
        lock(&self.active).remove(session.id().as_str());
    }

    fn tree<'a>(
        &'a self,
        session: &Session,
        name: &'a str,
        create: bool,
        cancel: &CancelToken,
    ) -> Result<Tree<'a>, String> {
        if !safe_name(name, 64)
            || name.starts_with('.')
            || name.ends_with('.')
            || name.ends_with(".lock")
            || name.contains("..")
        {
            return Err("invalid worktree name".into());
        }
        let repo = self
            .repository
            .as_deref()
            .ok_or("worktree repository is not configured")?;
        checked_repo(repo, cancel)?;
        let id = session.id().as_str();
        let base = child(repo, ".worktrees", create)?;
        let parent = child(&base, id, create)?;
        let path = parent.join(name);
        let settings = &session.shared.settings;
        for private in [
            Some(settings.workspace_root.clone()),
            settings.state_db.clone(),
            settings.recordings(),
            settings.spill_dir.clone(),
            settings.features.skills_dir.clone(),
            settings.features.memory_root.clone(),
            settings.features.user_resources_root.clone(),
        ]
        .into_iter()
        .flatten()
        {
            let reserved = crate::paths::resolve(&private);
            if reserved.starts_with(&path) || path.starts_with(reserved) {
                return Err("checkout overlaps service data".into());
            }
        }
        let tree = Tree {
            repo,
            name,
            path,
            branch: format!("wt/{id}/{name}"),
        };
        if !create {
            tree.verify(session, cancel)?;
        }
        Ok(tree)
    }

    fn open(&self, session: &Session, tree: &Tree<'_>) -> Result<Arc<Workspace>, String> {
        let shared = &session.shared;
        let workspace = Workspace::open(
            &tree.path,
            shared.settings.bash_timeout,
            shared.secrets.clone(),
            &*shared.sandbox,
        )
        .map_err(|e| e.to_string())?;
        if workspace.root() != tree.path {
            return Err("checkout was redirected".into());
        }
        Ok(Arc::new(workspace))
    }

    // Worktree selection is local to the parent session. Assignment temporarily
    // borrows it only while its agent is waiting for this delegated tool call.
    pub(super) fn select<'a>(
        &'a self,
        session: &'a Session,
        name: &str,
        cancel: &CancelToken,
    ) -> Result<Selection<'a>, String> {
        let tree = self.tree(session, name, false, cancel)?;
        let current = self.open(session, &tree)?;
        let previous = lock(&self.active).insert(session.id().as_str().to_owned(), current);
        Ok(Selection {
            trees: self,
            session,
            previous,
        })
    }

    pub(super) fn run(
        &self,
        context: &ToolContext<'_>,
        action: &str,
        input: &Object,
    ) -> Result<String, String> {
        let session = &context.scope.session;
        let cancel = context.cancel;
        let _change = lock(&self.changes);
        if action == "leave_worktree" {
            self.leave(session);
            return Ok(format!("Returned to {}", session.directory().display()));
        }
        if action == "list_worktrees" {
            let rows = session.feature("worktrees")?;
            let entries = rows
                .iter()
                .map(|(name, row)| {
                    let status = row
                        .get("status")
                        .and_then(Json::as_str)
                        .unwrap_or("unknown");
                    format!("{name}: {status}")
                })
                .collect::<Vec<_>>();
            return Ok(if entries.is_empty() {
                "No worktrees.".into()
            } else {
                entries.join("\n")
            });
        }
        let name = required(input, "name")?;
        let tree = self.tree(session, name, action == "create_worktree", cancel)?;
        let result = match action {
            "create_worktree" => {
                let task = optional(input, "task_id")?.filter(|id| !id.is_empty());
                if let Some(id) = task {
                    tasks::find(session, id)?;
                }
                if fs::symlink_metadata(&tree.path).is_ok()
                    || session.feature("worktrees")?.contains_key(name)
                {
                    return Err(format!("worktree {name} already exists"));
                }
                git(
                    tree.repo,
                    &[
                        "worktree",
                        "add",
                        "-b",
                        &tree.branch,
                        "--",
                        tree.path.to_str().ok_or("invalid checkout path")?,
                        "HEAD",
                    ],
                    cancel,
                )?;
                let row =
                    object! {"status"=>"created","task_id"=>task,"identity"=>identity(&tree.path)?};
                session.update_feature("worktrees", |trees| {
                    trees.insert(name, row);
                    Ok(())
                })?;
                tree.verify(session, cancel)?;
                if let Some(id) = task {
                    tasks::bind(session, id, name)?;
                }
                format!("Worktree '{name}' created at {}", tree.path.display())
            }
            "keep_worktree" => {
                session.update_feature("worktrees", |trees| {
                    let Some(Json::Object(row)) = trees.get_mut(name) else {
                        return Err("unknown worktree".into());
                    };
                    row.insert("status", "kept");
                    Ok(())
                })?;
                format!(
                    "Worktree '{name}' kept for review (branch: {})",
                    tree.branch
                )
            }
            "enter_worktree" => {
                let selected = self.open(session, &tree)?;
                lock(&self.active).insert(session.id().as_str().to_owned(), selected);
                format!("Entered worktree '{name}' at {}", tree.path.display())
            }
            "remove_worktree" => {
                if flag(input, "discard_changes", false)? {
                    return Err("discarding changes requires an operator outside the agent".into());
                }
                if self.current(session).is_some_and(|w| w.root() == tree.path) {
                    return Err("leave the active worktree before removal".into());
                }
                tree.remove(session, cancel)?
            }
            _ => return Err("unknown worktree operation".into()),
        };
        context.emit(Event::new(
            "worktree",
            object! {"action"=>action,"worktree"=>name},
        ));
        Ok(result)
    }
}

pub(super) struct Selection<'a> {
    trees: &'a Trees,
    session: &'a Session,
    previous: Option<Arc<Workspace>>,
}
impl Drop for Selection<'_> {
    fn drop(&mut self) {
        let mut active = lock(&self.trees.active);
        let id = self.session.id().as_str();
        if let Some(previous) = self.previous.take() {
            active.insert(id.to_owned(), previous);
        } else {
            active.remove(id);
        }
    }
}
