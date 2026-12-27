//! A worker may edit ordinary files. Only the independent operator-supplied
//! command, run under confinement, can advance the initially pending checkpoint.
use super::{
    Json, Object, Result, Style, number, progress, string,
    worker::{Worker, passed},
};
use ml_exec::{ResourceDir, Workspace};
use ml_protocol::{
    Event, MessageId, object, sha256,
    text::{head, tail},
};
use std::{
    fs,
    io::{self, Read},
    os::unix::fs::DirBuilderExt,
    path::{Component, Path, PathBuf},
};

pub(super) struct Task {
    objective: String,
    command: String,
    rounds: usize,
    proposal: bool,
    parent: Option<String>,
}

fn instrument(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.contains("tools/verify_")
        || path.contains(".github/")
        || path.contains("conftest.py")
        || path.split('/').any(|part| {
            matches!(part, "test" | "tests" | "__tests__")
                || part.starts_with("test_")
                || part.ends_with("_test.go")
                || part.ends_with("_test.py")
        })
}

pub(super) fn allow_change(root: &Path, relative: &Path) -> Result<()> {
    let path = relative.to_str().ok_or("invalid path")?;
    if instrument(path) || relative.as_os_str().is_empty() {
        return Err("protected verification path".into());
    }
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err("expected a simple relative path".into());
        };
        if name.as_encoded_bytes().starts_with(b".") {
            return Err("worker cannot change hidden files".into());
        }
        current.push(name);
        match current.symlink_metadata() {
            Ok(m) if m.file_type().is_symlink() => return Err("worker cannot follow links".into()),
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err("cannot check worker path".into());
            }
            _ => (),
        }
    }
    Ok(())
}

fn digest(root: &Path) -> Result<String> {
    // Include file names, file contents and absence. Neither symlinks nor inaccessible
    // instruments count as an empty baseline.
    let mut paths = vec![
        PathBuf::from("conftest.py"),
        PathBuf::from("tests/conftest.py"),
    ];
    for sub in ["tools", ".github/workflows"] {
        let dir = root.join(sub);
        match ResourceDir::open(&dir, false) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err("cannot inspect verification directory".into()),
            Ok(_) => (),
        }
        for (i, entry) in fs::read_dir(&dir)
            .map_err(|_| "unreadable verification directory")?
            .enumerate()
        {
            if i >= 4096 {
                return Err("too many verification files".into());
            }
            let name = entry
                .map_err(|_| "unreadable verification directory")?
                .file_name();
            if sub == "tools" && !name.as_encoded_bytes().starts_with(b"verify_") {
                continue;
            }
            paths.push(Path::new(sub).join(name));
        }
    }
    paths.sort();
    let mut overall = Vec::new();
    let mut left = 16 * 1024 * 1024u64;
    for path in paths {
        let full = root.join(&path);
        let file = ResourceDir::open(full.parent().ok_or("invalid verification path")?, false)
            .and_then(|d| d.reader(full.file_name().ok_or(io::ErrorKind::InvalidInput)?));
        let file = match file {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err("expected a readable regular verification file".into()),
        };
        let mut data = Vec::new();
        file.take(left + 1)
            .read_to_end(&mut data)
            .map_err(|_| "cannot fingerprint verifier")?;
        left = left
            .checked_sub(data.len() as u64)
            .ok_or("verification instruments exceed 16 MiB")?;
        overall.extend_from_slice(path.as_os_str().as_encoded_bytes());
        overall.push(0);
        overall.extend_from_slice(&sha256::digest(&data));
    }
    Ok(sha256::hex(overall))
}

struct Receipt {
    contract: String,
    round: usize,
    passed: bool,
    clean: bool,
    exit: Option<i32>,
}

impl Receipt {
    fn json(&self, command: &str) -> Object {
        let exit = self
            .exit
            .map_or_else(|| "None".into(), |value| value.to_string());
        object! {"contract_hash"=>&self.contract,"round_id"=>format!("round-{}",self.round),
        "round"=>self.round,"exit_code"=>self.exit,"integrity"=>if self.clean{"clean"}else{"suspect"},
        "verdict"=>if self.passed{"complete"}else{"incomplete"},
        "coverage"=>["acceptance"].into_iter().collect::<Json>(),
        "verifier_ids"=>["command"].into_iter().collect::<Json>(),
        "evidence_refs"=>[format!("exit:{exit}"),format!("command:{}",head(command,120))].into_iter().collect::<Json>()}
    }
}

#[derive(Default)]
struct Checkpoint {
    revision: usize,
}

impl Checkpoint {
    fn apply(&mut self, base: usize, contract: &str, receipt: &Receipt) -> Result<()> {
        if self.revision != base
            || base != 0
            || !receipt.passed
            || !receipt.clean
            || receipt.exit != Some(0)
            || receipt.contract != contract
        {
            return Err("checkpoint revision or evidence mismatch".into());
        }
        self.revision = 1;
        Ok(())
    }
    fn json(&self) -> Object {
        object! {"contract_revision"=>1,"state_revision"=>self.revision,
        "requirements"=>[object!{"id"=>"acceptance","status"=>if self.revision==1{"verified"}else{"pending"}}].into_iter().collect::<Json>()}
    }
}

impl Task {
    pub fn parse(body: &Object, proposal: bool) -> Result<Self> {
        let objective = string(body, "objective")?.to_owned();
        let command = string(body, "acceptance_command")?.to_owned();
        if objective.len() > 16_384 || command.len() > 4096 || command.contains('\0') {
            return Err("invalid objective or acceptance command".into());
        }
        let parent = body.str("parent_id").map(str::to_owned);
        Ok(Self {
            objective,
            command,
            proposal,
            parent,
            rounds: number(body, "max_rounds", 3, 10)?,
        })
    }

    pub fn run(&self, worker: &Worker<'_>, run: &str) -> Result<Object> {
        if !self.proposal {
            return self.verify(worker, run);
        }
        self.propose(worker, run)
    }

    fn verify(&self, worker: &Worker<'_>, run: &str) -> Result<Object> {
        let root = worker.workspace.root();
        let baseline = digest(root)?;
        let contract = object! {"run_id"=>run,"revision"=>1,"objective"=>&self.objective,"acceptance"=>&self.command};
        let hash = sha256::hex(contract.write(Style::CANONICAL))[..16].to_owned();
        let mut checkpoint = Checkpoint::default();
        let mut receipts = Vec::new();
        let mut summary = String::new();
        let mut feedback = String::new();
        let mut suspect = false;
        progress(
            worker.session,
            run,
            object! {"checkpoint"=>checkpoint.json(),"contract_hash"=>&hash},
        )?;
        for round in 1..=self.rounds {
            worker.check()?;
            let mut task = self.objective.clone();
            if !feedback.is_empty() {
                task.push_str("\n\nPrevious round's verification failed. Evidence:\n");
                task.push_str(&feedback);
            }
            worker.session.emit(
                None,
                Event::new(
                    "verified_round",
                    object! {"run_id"=>run,"round"=>round,"objective"=>head(&task,2000)},
                ),
            );
            summary = worker.repair(&task)?;
            // Stage only the worker's candidate, before testing. The acceptance
            // command may create ignored build output but must not silently
            // replace the tree or introduce files in the review commit.
            let tree = if self.proposal {
                git(worker, "add -A")?;
                Some(git(worker, "write-tree")?)
            } else {
                None
            };
            let before = digest(root)?;
            let result = worker.shell(&self.command)?;
            if let Some(candidate) = &tree {
                if git(worker, "write-tree")? != *candidate
                    || !git(worker, "ls-files --others --exclude-standard")?.is_empty()
                {
                    return Err("acceptance changed the proposal tree".into());
                }
                git(worker, "diff --quiet --no-ext-diff --")?;
            }
            let clean = before == baseline
                && digest(root)? == baseline
                && result.error.is_none()
                && !result.timed_out
                && !result.overflowed;
            suspect |= !clean;
            let receipt = Receipt {
                contract: hash.clone(),
                round,
                passed: clean && passed(&result),
                clean,
                exit: result.exit_code,
            };
            let mut fields = receipt.json(&self.command);
            fields.insert("workspace_diff_digest", tree);
            fields.insert("run_id", run);
            worker
                .session
                .emit(None, Event::new("verified_receipt", fields.clone()));
            receipts.push(Json::from(fields));
            progress(
                worker.session,
                run,
                object! {"rounds"=>round,"receipts"=>receipts.clone()},
            )?;
            if receipt.passed {
                checkpoint.apply(0, &hash, &receipt)?;
                break;
            }
            feedback = tail(&result.render(), 2000).to_owned();
            if !clean {
                feedback.push_str("\nVerification integrity is suspect.");
            }
        }
        let verified = checkpoint.revision == 1;
        let status = if verified { "complete" } else { "unverified" };
        worker.session.emit(
            None,
            Event::new(
                "verified_checkpoint",
                object! {"run_id"=>run,"status"=>status,"state_revision"=>checkpoint.revision},
            ),
        );
        if !verified {
            summary = format!(
                "[stopped after {} rounds without verification]\nLast evidence:\n{feedback}",
                self.rounds
            );
        }
        Ok(
            object! {"verification_status"=>status,"verified"=>verified,"summary"=>summary,"rounds"=>receipts.len(),
            "receipts"=>receipts,"checkpoint"=>checkpoint.json(),"integrity"=>if suspect && !verified{"suspect"}else{"clean"}},
        )
    }

    // Clone only into a fresh, private directory. No checkout, index, refs, or untracked
    // files in the source are written by this service. Publishing is a separate human act.
    fn propose(&self, source: &Worker<'_>, run: &str) -> Result<Object> {
        let session = source.session;
        let shared = &session.shared;
        let root = source.workspace.root();
        if !root.join(".git").exists() || !git(source, "status --porcelain -uall")?.is_empty() {
            return Err("an improvement requires a clean Git checkout".into());
        }
        let base = git(source, "rev-parse --verify HEAD")?;
        if !matches!(base.len(), 40 | 64) || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid Git baseline".into());
        }
        let storage = crate::paths::resolve(&shared.settings.workspace_root);
        if storage.starts_with(root) {
            return Err("proposal storage must be outside the source repository".into());
        }
        ResourceDir::open(&storage, true).map_err(|_| "invalid workspace root")?;
        let directory = storage.join(format!("proposal-{run}"));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(|_| "cannot create private proposal directory")?;
        let workspace = Workspace::open(
            &directory,
            shared.settings.bash_timeout,
            shared.secrets.clone(),
            &*shared.sandbox,
        )
        .map_err(|_| "proposal confinement unavailable")?;
        let isolated = Worker {
            session,
            workspace: &workspace,
            cancel: source.cancel,
            budget: source.budget,
            message: MessageId::random(),
        };
        let result = (|| {
            let local = root
                .to_str()
                .ok_or("invalid source path")?
                .replace('\'', "'\"'\"'");
            git(
                &isolated,
                &format!(
                    "-c protocol.allow=never -c protocol.file.allow=always clone --no-local --no-hardlinks --no-tags --single-branch --depth=1 -- '{local}' ."
                ),
            )?;
            if git(&isolated, "rev-parse --verify HEAD")? != base {
                return Err("source changed during clone".into());
            }
            git(&isolated, "remote remove origin")?;
            let branch = format!("proposal-{run}");
            git(&isolated, &format!("checkout -b {branch}"))?;
            let mut outcome = self.verify(&isolated, run)?;
            if git(&isolated, "rev-parse --verify HEAD")? != base
                || git(&isolated, "branch --show-current")? != branch
            {
                return Err("verification moved the proposal baseline".into());
            }
            let approved = outcome
                .get("receipts")
                .and_then(Json::as_array)
                .and_then(|rows| rows.last())
                .and_then(|v| v.get("workspace_diff_digest"))
                .and_then(Json::as_str)
                .ok_or("missing proposal tree")?;
            let status = git(&isolated, "status --porcelain -uall")?;
            let mut commit = None;
            let mut diff = "(no changes)".to_owned();
            if !status.is_empty() {
                git(
                    &isolated,
                    "-c user.name=mini-loop -c user.email=mini-loop@localhost -c commit.gpgsign=false commit -m 'self-improvement proposal'",
                )?;
                commit = Some(git(&isolated, "rev-parse --verify HEAD")?);
                if git(&isolated, "rev-parse --verify 'HEAD^{tree}'")? != approved {
                    return Err("commit does not contain the reviewed tree".into());
                }
                diff = git(&isolated, "diff --stat HEAD~1 HEAD")?;
            }
            outcome.insert("objective", &self.objective);
            outcome.insert("parent_id", self.parent.as_deref());
            outcome.insert("branch", branch);
            outcome.insert("baseline", base);
            outcome.insert("commit", commit);
            outcome.insert("diff_stat", head(&diff, 6000));
            outcome.insert("workspace", directory.to_string_lossy().as_ref());
            outcome.insert("review_required", true);
            outcome.insert("published", false);
            session.emit(
                None,
                Event::new(
                    "improvement_proposed",
                    object! {"run_id"=>run,"verified"=>outcome.get("verified")},
                ),
            );
            Ok(outcome)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&directory);
        }
        result
    }
}

fn git(worker: &Worker<'_>, arguments: &str) -> Result<String> {
    let command = format!(
        "GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 git -c core.hooksPath=/dev/null -c core.fsmonitor=false {arguments}"
    );
    let result = worker.shell(&command)?;
    if !passed(&result) {
        return Err(format!(
            "proposal Git operation failed: {}",
            head(&result.render(), 500)
        ));
    }
    Ok(result.stdout.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_requires_same_contract_clean_exit_and_exact_revision() {
        let mut checkpoint = Checkpoint::default();
        let mut receipt = Receipt {
            contract: "task".into(),
            round: 1,
            passed: true,
            clean: false,
            exit: Some(0),
        };
        assert!(checkpoint.apply(0, "task", &receipt).is_err());
        receipt.clean = true;
        assert!(checkpoint.apply(0, "foreign", &receipt).is_err());
        receipt.exit = None;
        assert!(checkpoint.apply(0, "task", &receipt).is_err());
        receipt.exit = Some(0);
        checkpoint.apply(0, "task", &receipt).unwrap();
        assert!(checkpoint.apply(0, "task", &receipt).is_err());
        assert_eq!(checkpoint.revision, 1);
    }

    #[test]
    fn worker_may_not_touch_protected_paths() {
        for path in [
            "../escape",
            "/tmp/escape",
            ".git/config",
            "tools/verify_guards.py",
            "tests/golden.rs",
            "conftest.py",
        ] {
            assert!(
                allow_change(Path::new("/"), Path::new(path)).is_err(),
                "{path}"
            );
        }
    }
}
