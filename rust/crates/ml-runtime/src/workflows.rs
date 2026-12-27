//! Optional declarative workflows and model policies. Persist bounded masked rows per
//! session. Running workers and their cancellation tokens belong only to this process.
use crate::{
    Outcome, Session, Settings, Tool, ToolContext,
    extensions::{Extension, Options},
};
use ml_policy::{Admitted, Mode, Risk, ToolSpec};
use ml_protocol::{
    Authority, CancelToken, Cancelled, Event, Json, MessageId, Object, Style, clock, ids, object,
    sha256,
};
use ml_provider::Budget;
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::Duration,
};

mod ast;
mod dag;
mod decision;
mod efficiency;
mod ignore;
mod schema;
mod verify;
mod worker;

type Result<T> = std::result::Result<T, String>;
const RUNS: &str = "workflow_runs";
const RETIRED: &str = "_retired_actions";

struct Job {
    owner: String,
    cancel: CancelToken,
    writing: bool,
    workspace: std::path::PathBuf,
    finished: Option<mpsc::Receiver<()>>,
}

#[derive(Default)]
struct Active {
    jobs: HashMap<String, Job>,
    stopped: bool,
}

pub(crate) struct Workflows {
    options: Options,
    active: Arc<Mutex<Active>>,
}

fn required<'a>(data: &'a Object, key: &str) -> Result<&'a Object> {
    data.get(key)
        .and_then(Json::as_object)
        .ok_or_else(|| format!("{key} must be an object"))
}
fn optional(data: &Object, key: &str) -> Result<Option<Object>> {
    data.get(key)
        .map(|_| required(data, key).cloned())
        .transpose()
}
fn only(data: &Object, accepted: &[&str]) -> Result<()> {
    if let Some((key, _)) = data.iter().find(|(k, _)| !accepted.contains(k)) {
        return Err(format!("unexpected field {key}"));
    }
    Ok(())
}
fn string<'a>(data: &'a Object, key: &str) -> Result<&'a str> {
    data.str(key)
        .filter(|s| !ml_protocol::text::strip(s).is_empty())
        .ok_or_else(|| format!("{key} must be nonempty text"))
}
fn strings(data: &Object, key: &str) -> Result<Vec<String>> {
    let a = data
        .get(key)
        .and_then(Json::as_array)
        .ok_or_else(|| format!("{key} must be a string array"))?;
    a.iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{key} must be a string array"))
        })
        .collect()
}
fn number(data: &Object, key: &str, default: usize, limit: usize) -> Result<usize> {
    let Some(v) = data.get(key) else {
        return Ok(default);
    };
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n >= 1 && *n <= limit)
        .ok_or_else(|| format!("{key} must be in 1..={limit}"))
}

fn row<'a>(runs: &'a Object, id: &str, kind: &str) -> Result<&'a Object> {
    runs.get(id)
        .and_then(Json::as_object)
        .filter(|r| r.str("kind") == Some(kind))
        .ok_or_else(|| format!("no {kind} run '{id}'"))
}

fn progress(session: &Session, id: &str, updates: Object) -> Result<()> {
    session.update_feature(RUNS, |runs| {
        let Some(Json::Object(row)) = runs.get_mut(id) else {
            return Err("unknown run".into());
        };
        if row.str("status") != Some("RUNNING") {
            return Err("run already ended".into());
        }
        for (key, value) in updates {
            row.insert(key, value);
        }
        Ok(())
    })
}

fn run_label(kind: &str) -> &'static str {
    match kind {
        "verify" => "Verification",
        "improvements" => "Improvement",
        _ => "Workflow",
    }
}

// An acceptance check can finish normally without proving the objective.
// This is useful to surface without changing the run status or exposing
// model output, command results, the objective, or internal error details.
fn failure_notice(label: &str, id: &str, state: &str, fields: &Object) -> Option<String> {
    let reason = match state {
        "FAILED" => "failed",
        "COMPLETED" if fields.get("verified").and_then(Json::as_bool) == Some(false) => {
            "finished without verification"
        }
        _ => return None,
    };
    Some(format!("{label} run {id} {reason}."))
}

fn finish(
    session: &Session,
    label: &str,
    id: &str,
    cancel: &CancelToken,
    result: Result<Object>,
) -> Option<String> {
    let (state, mut fields) = match result {
        _ if cancel.is_cancelled() => ("CANCELLED", object! {}),
        Ok(data) => ("COMPLETED", data),
        Err(e) => (
            "FAILED",
            object! {"error"=>ml_protocol::text::head(&e,2048)},
        ),
    };
    let notice = failure_notice(label, id, state, &fields);
    fields.insert("status", state);
    fields.insert("finished_at", clock::now());
    if progress(session, id, fields).is_ok() {
        session.emit(
            None,
            Event::new("workflow_finished", object! {"run_id"=>id,"status"=>state}),
        );
        return notice;
    }
    None
}

enum Work {
    Plan(dag::Plan),
    Verification(verify::Task),
}

impl Workflows {
    pub(crate) fn new(settings: &Settings) -> Result<Self> {
        let mut options = settings.features.clone();
        ast::pin(settings, &mut options)?;
        if !matches!(
            options.efficiency.as_str(),
            "" | "off" | "shadow" | "enforce"
        ) {
            return Err("efficiency must be off, shadow or enforce".into());
        }
        if !matches!(options.decisions.as_str(), "" | "off" | "llm" | "jev") {
            return Err("decisions must be off, llm or jev".into());
        }
        if options.decisions == "jev"
            && options
                .typesafe_key
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
        {
            return Err("Jev decisions require TYPESAFE_API_KEY".into());
        }
        Ok(Self {
            options,
            active: Arc::default(),
        })
    }

    fn enabled(&self, kind: &str) -> bool {
        match kind {
            "workflows" => self.options.workflows,
            "verify" => self.options.verify,
            "improvements" => self.options.improve,
            _ => false,
        }
    }

    fn launch(
        &self,
        session: &Arc<Session>,
        kind: &str,
        body: &Object,
        budget: Option<Arc<Budget>>,
    ) -> Result<Object> {
        if self.options.inspect {
            return Err("inspection only".into());
        }
        if !self.enabled(kind) {
            return Err(format!("{kind} disabled"));
        }
        session.record().verify_lease(session)?;
        if body.write(Style::COMPACT).len() > 128 * 1024 {
            return Err("request exceeds 128 KiB".into());
        }
        let writing = kind != "workflows";
        let selected = session
            .shared
            .harness
            .modules
            .iter()
            .find_map(|m| m.workspace(session));
        let workspace = selected.as_deref().unwrap_or(&session.workspace);
        let (work, name, timeout) = if writing {
            if session.mode() != Mode::Auto || !workspace.sandbox().confined() {
                return Err("verification requires auto mode and active confinement".into());
            }
            if kind == "improvements"
                && let Some(parent) = body.str("parent_id")
            {
                row(&session.feature(RUNS)?, parent, kind)?;
            }
            (
                Work::Verification(verify::Task::parse(body, kind == "improvements")?),
                kind.to_owned(),
                Duration::from_secs(900),
            )
        } else {
            let plan = dag::Plan::parse(
                required(body, "definition")?,
                optional(body, "args")?.unwrap_or_default(),
            )?;
            let name = plan.name.clone();
            let timeout = plan.timeout;
            (Work::Plan(plan), name, timeout)
        };
        let action = match body.get("action_id") {
            Some(_) => string(body, "action_id")?.to_owned(),
            None => format!("act_{}", ids::random_hex(16)),
        };
        if action.len() > 256 || *session.shared.secrets.mask(&action) != action {
            return Err("invalid action_id".into());
        }
        let id = format!("wf_{}", ids::random_hex(16));
        let mut arguments = body.clone();
        arguments.remove("action_id");
        let payload = sha256::hex(
            object! {"payload"=>arguments,"workspace"=>workspace.root().to_string_lossy().as_ref()}
                .write(Style::CANONICAL),
        );
        let revision = format!(
            "wfdef_{}",
            &sha256::hex(
                body.get("definition")
                    .unwrap_or(&Json::Null)
                    .write(Style::CANONICAL)
            )[..16]
        );
        let owner = session.id().as_str().to_owned();
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if active.stopped {
            return Err("host stopped".into());
        }
        // Keep the normal turn slot for the whole mutation, including the final
        // check. No user turn can slip in between checking idle and writing.
        let reservation = if writing {
            session.gate.try_acquire()
        } else {
            None
        };
        let busy = active.jobs.len() >= 8
            || active.jobs.values().filter(|j| j.owner == owner).count() >= 4
            || writing && reservation.is_none()
            || active
                .jobs
                .values()
                .any(|j| (j.writing || writing) && j.workspace == workspace.root());
        let new = object! {"run_id"=>&id,"action_id"=>&action,"kind"=>kind,"input_hash"=>&payload,
        "workflow_name"=>name,"definition_revision"=>revision,"status"=>"RUNNING","created_at"=>clock::now(),"attempts_used"=>0};
        let reused = session.update_feature(RUNS, |runs| {
            for (_, v) in runs.iter() {
                if let Some(record) = v.as_object()
                    && record.str("action_id") == Some(action.as_str())
                {
                    if record.str("input_hash") != Some(payload.as_str())
                        || record.str("kind") != Some(kind)
                    {
                        return Err("action_id replayed with a different payload".into());
                    }
                    return Ok(Some(record.clone()));
                }
            }
            let retired = runs
                .get(RETIRED)
                .and_then(Json::as_array)
                .unwrap_or_default();
            if retired.contains(&Json::from(sha256::hex(&action))) {
                return Err("action has already run; detailed results expired".into());
            }
            if busy {
                return Err("workflow capacity reached or session busy".into());
            }
            if runs.len() - usize::from(runs.contains_key(RETIRED)) >= 16 {
                let oldest = runs
                    .iter()
                    .filter(|(key, v)| {
                        *key != RETIRED && v.get("status").and_then(Json::as_str) != Some("RUNNING")
                    })
                    .min_by(|a, b| {
                        let time = |v: &Json| {
                            v.get("created_at")
                                .and_then(Json::as_f64)
                                .unwrap_or_default()
                        };
                        time(a.1).total_cmp(&time(b.1))
                    })
                    .map(|(k, _)| k.to_owned())
                    .ok_or("too many active jobs")?;
                let mut markers = retired.to_vec();
                if let Some(v) = runs.remove(&oldest)
                    && let Some(action) = v.get("action_id").and_then(Json::as_str)
                {
                    // Keep bounded replay protection without retaining old results.
                    if markers.len() >= 4096 {
                        markers.remove(0);
                    }
                    markers.push(Json::from(sha256::hex(action)));
                    runs.insert(RETIRED, markers);
                }
            }
            runs.insert(&id, new.clone());
            Ok(None)
        })?;
        if let Some(mut replay) = reused {
            replay.insert("reused", true);
            return Ok(replay);
        }
        let cancel = CancelToken::new();
        let (terminated, finished) = mpsc::channel();
        active.jobs.insert(
            id.clone(),
            Job {
                owner,
                cancel: cancel.clone(),
                writing,
                workspace: workspace.root().to_owned(),
                finished: Some(finished),
            },
        );
        drop(active);
        let label = run_label(kind);
        session.emit(
            None,
            Event::new("workflow_started", object! {"run_id"=>&id,"kind"=>kind}),
        );
        let started = {
            let active = self.active.clone();
            let session = session.clone();
            let cancel = cancel.clone();
            let id = id.clone();
            let budget = budget.unwrap_or_else(|| {
                Arc::new(Budget::new(session.shared.settings.turn_token_budget))
            });
            thread::Builder::new()
                .name("workflow".into())
                .stack_size(crate::call::STACK)
                .spawn(move || {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        let (done, wait) = mpsc::channel::<()>();
                        let alarm = cancel.clone();
                        let timer = thread::Builder::new()
                            .name("workflow-deadline".into())
                            .spawn(move || {
                                if matches!(
                                    wait.recv_timeout(timeout),
                                    Err(mpsc::RecvTimeoutError::Timeout)
                                ) {
                                    alarm.cancel();
                                }
                            })
                            .map_err(|_| "cannot start deadline")?;
                        let worker = worker::Worker {
                            session: &session,
                            workspace: selected.as_deref().unwrap_or(&session.workspace),
                            cancel: &cancel,
                            budget: &budget,
                            message: MessageId::random(),
                        };
                        let outcome = match work {
                            Work::Plan(plan) => plan.run(&worker, &id),
                            Work::Verification(task) => task.run(&worker, &id),
                        };
                        drop(done);
                        let _ = timer.join();
                        outcome
                    }))
                    .unwrap_or_else(|_| Err("workflow worker panicked".into()));
                    let notice = finish(&session, label, &id, &cancel, result);
                    active
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .jobs
                        .remove(&id);
                    drop(reservation);
                    if let Some(text) = notice {
                        crate::proactive::observe(&session, "workflow.failed", &id, &text);
                    }
                    drop(terminated);
                })
        };
        if let Err(e) = started {
            self.active
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .jobs
                .remove(&id);
            if let Some(text) = finish(session, label, &id, &cancel, Err(e.to_string())) {
                crate::proactive::observe(session, "workflow.failed", &id, &text);
            }
            return Err("cannot start worker".into());
        }
        let mut result = new;
        result.insert("reused", false);
        result.insert("status", "async_launched");
        Ok(result)
    }

    fn cancel(&self, session: &Session, kind: &str, id: &str) -> Result<Object> {
        if self.options.inspect {
            return Err("inspection only".into());
        }
        session.record().verify_lease(session)?;
        let status = session.update_feature(RUNS, |runs| {
            let previous = string(row(runs, id, kind)?, "status")?;
            if previous != "RUNNING" {
                return Ok(previous.to_owned());
            }
            if let Some(Json::Object(r)) = runs.get_mut(id) {
                r.insert("status", "CANCELLED");
                r.insert("finished_at", clock::now());
            }
            Ok("CANCELLED".to_owned())
        })?;
        let token = self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .jobs
            .get(id)
            .filter(|j| j.owner == session.id().as_str())
            .map(|j| j.cancel.clone());
        if status == "CANCELLED"
            && let Some(token) = token
        {
            token.cancel();
            session.emit(
                None,
                Event::new(
                    "workflow_finished",
                    object! {"run_id"=>id,"status"=>&status},
                ),
            );
        }
        Ok(object! {"run_id"=>id,"status"=>status})
    }

    fn halt(&self, owner: Option<&str>) {
        let tokens = {
            let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
            if owner.is_none() {
                active.stopped = true;
            }
            active
                .jobs
                .values_mut()
                .filter(|j| owner.is_none_or(|s| s == j.owner))
                .map(|j| (j.cancel.clone(), j.finished.take()))
                .collect::<Vec<_>>()
        };
        for (t, _) in &tokens {
            t.cancel();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        for (_, done) in tokens {
            if let Some(done) = done {
                let _ = done
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()));
            }
        }
    }
}

impl Extension for Workflows {
    fn opened(&self, session: &Session) {
        if self.options.inspect
            || !(self.options.workflows || self.options.verify || self.options.improve)
        {
            return;
        }
        // A crash cannot be used to repeat a command or fabricate a successful result.
        if session.feature(RUNS).is_ok_and(|data| !data.is_empty())
            && session.record().verify_lease(session).is_ok()
        {
            let interrupted = session.update_feature(RUNS, |data| {
                let keys: Vec<_> = data.iter().map(|(k, _)| k.to_owned()).collect();
                let mut notices = Vec::new();
                for key in keys {
                    if let Some(Json::Object(row)) = data.get_mut(&key)
                        && row.str("status") == Some("RUNNING")
                    {
                        row.insert("status", "FAILED");
                        row.insert("error", "interrupted before completion");
                        let label = run_label(row.str("kind").unwrap_or_default());
                        if let Some(text) = failure_notice(label, &key, "FAILED", row) {
                            notices.push((key, text));
                        }
                    }
                }
                Ok(notices)
            });
            if let Ok(events) = interrupted
                && !events.is_empty()
            {
                crate::proactive::observe_batch(session, "workflow.failed", &events);
            }
        }
    }

    fn tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        let mut specs = Vec::new();
        if self.options.ast_binary.is_some() {
            specs.extend(ast::specs());
        }
        if matches!(self.options.decisions.as_str(), "llm" | "jev") {
            specs.push(decision::spec());
        }
        if self.options.workflows {
            let object = || object! {"type"=>"object"};
            let query = || {
                object! {"type"=>"object","properties"=>object!{"run_id"=>object!{"type"=>"string"}},
                "required"=>["run_id"].into_iter().collect::<Json>(),"additionalProperties"=>false}
            };
            specs.push(ToolSpec::new("Workflow","Launch a bounded read-only workflow with explicit human authority.",object!{
                "type"=>"object","properties"=>object!{"definition"=>object(),"args"=>object()},
                "required"=>["definition","args"].into_iter().collect::<Json>(),"additionalProperties"=>false
            }).risk(Risk::External).capability("workflow.launch"));
            specs.push(
                ToolSpec::new(
                    "WorkflowStatus",
                    "Inspect a workflow in this session.",
                    query(),
                )
                .risk(Risk::Read),
            );
            specs.push(
                ToolSpec::new(
                    "WorkflowCancel",
                    "Cancel a workflow in this session.",
                    query(),
                )
                .risk(Risk::Write),
            );
        }
        specs
            .into_iter()
            .map(|spec| {
                Arc::new(ServiceTool {
                    spec,
                    service: self.clone(),
                }) as Arc<dyn Tool>
            })
            .collect()
    }

    fn prepare(&self, session: &Session, request: &mut ml_provider::Request) {
        if !self.options.inspect {
            efficiency::apply(&self.options.efficiency, session, request);
        }
    }

    fn route(
        &self,
        session: &Arc<Session>,
        method: &str,
        path: &[&str],
        body: &Object,
    ) -> Option<Result<Object>> {
        if method == "GET" && path == ["efficiency"] {
            return Some(session.feature("efficiency").map(|mut stats| {
                stats.insert("mode", &self.options.efficiency);
                stats
            }));
        }
        let &kind = path.first()?;
        if !matches!(kind, "workflows" | "verify" | "improvements") {
            return None;
        }
        if !self.enabled(kind) {
            return Some(if method == "GET" && path.len() == 1 {
                Ok(object! {"enabled"=>false,"runs"=>Json::Array(vec![])})
            } else {
                Err(format!("{kind} disabled"))
            });
        }
        Some(match (method, path) {
            ("POST", [_]) | ("POST", ["improvements", "propose"]) => {
                self.launch(session, kind, body, None)
            }
            ("GET", [_]) => session.feature(RUNS).map(|data| {
                let mut rows = Vec::new();
                for (_, v) in data.iter() {
                    if let Some(row) = v.as_object()
                        && row.str("kind") == Some(kind)
                    {
                        let brief: Object = row
                            .iter()
                            .filter(|(k, _)| {
                                matches!(
                                    *k,
                                    "run_id"
                                        | "workflow_name"
                                        | "status"
                                        | "attempts_used"
                                        | "verified"
                                        | "branch"
                                        | "commit"
                                        | "parent_id"
                                        | "rounds"
                                )
                            })
                            .collect();
                        rows.push(Json::from(brief));
                    }
                }
                object! {"enabled"=>true,"runs"=>rows}
            }),
            ("GET", [_, id]) => session
                .feature(RUNS)
                .and_then(|data| row(&data, id, kind).cloned()),
            ("POST", [_, id, "cancel"]) => self.cancel(session, kind, id),
            _ => return None,
        })
    }

    fn close(&self, session: &Session) {
        self.halt(Some(session.id().as_str()));
    }
    fn stop(&self) {
        self.halt(None);
    }
}

struct ServiceTool {
    spec: ToolSpec,
    service: Arc<Workflows>,
}

impl Tool for ServiceTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn run(
        &self,
        call: &Admitted,
        context: &ToolContext<'_>,
    ) -> std::result::Result<Outcome, Cancelled> {
        context.cancel.check()?;
        if self.service.options.inspect {
            return Ok(Outcome::Failed("inspection only".into()));
        }
        let session = &context.scope.session;
        let result = (|| -> Result<Object> {
            match call.name.as_str() {
                "decision" => decision::evaluate(&self.service.options, &call.input, context),
                "repo_map" | "file_outline" | "show_symbol" | "symbol_references" => ast::query(
                    &self.service.options,
                    context.workspace.root(),
                    &call.name,
                    &call.input,
                    context.cancel,
                ),
                "Workflow" => {
                    if context.run.authority() != Authority::ExplicitHuman
                        || context.scope.role.is_some()
                    {
                        return Err("workflow requires an explicit human origin".into());
                    }
                    only(&call.input, &["definition", "args"])?;
                    let mut input = call.input.clone();
                    let action = ml_policy::fingerprint::action_id(
                        session.id(),
                        context.run.message_id(),
                        call,
                    );
                    input.insert("action_id", action.as_str());
                    self.service.launch(
                        session,
                        "workflows",
                        &input,
                        Some(context.scope.budget.clone()),
                    )
                }
                "WorkflowStatus" => row(
                    &session.feature(RUNS)?,
                    string(&call.input, "run_id")?,
                    "workflows",
                )
                .cloned(),
                "WorkflowCancel" => {
                    self.service
                        .cancel(session, "workflows", string(&call.input, "run_id")?)
                }
                _ => Err("unknown service tool".into()),
            }
        })();
        context.cancel.check()?;
        Ok(match result {
            Ok(v) => Outcome::Done(context.secrets().mask_object(&v).write(Style::COMPACT)),
            Err(e) => Outcome::Failed(context.secrets().mask(&e).into_inner()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failures_and_unverified_outcomes_share_no_output() {
        let fields = object! {"verified"=>false,"error"=>"private error","summary"=>"private command output"};
        assert_eq!(
            failure_notice("Workflow", "w", "FAILED", &fields).as_deref(),
            Some("Workflow run w failed.")
        );
        for label in ["Improvement", "Verification"] {
            assert_eq!(
                failure_notice(label, "v", "COMPLETED", &fields),
                Some(format!("{label} run v finished without verification."))
            );
        }
        assert!(failure_notice("Workflow", "w", "CANCELLED", &fields).is_none());
        assert!(failure_notice("Workflow", "w", "COMPLETED", &object! {}).is_none());
        assert!(
            failure_notice(
                "Verification",
                "v",
                "COMPLETED",
                &object! {"verified"=>true}
            )
            .is_none()
        );
    }
}
