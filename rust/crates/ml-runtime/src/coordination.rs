//! Session-scoped task boards, scheduled prompts, teammate messages and Git worktrees.

mod cron;
mod schedule;
mod tasks;
mod team;
mod worktrees;

use crate::extensions::Extension;
use crate::{Outcome, Session, Settings, Tool, ToolContext};
use ml_policy::{Admitted, Risk, ToolSpec};
use ml_protocol::{Cancelled, Json, Object, object};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub(crate) struct Coordination {
    scheduler: cron::Scheduler,
    trees: worktrees::Trees,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn safe_name(name: &str, limit: usize) -> bool {
    !matches!(name, "" | "." | "..")
        && name.len() <= limit
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn required<'a>(input: &'a Object, key: &str) -> Result<&'a str, String> {
    input.str(key).ok_or_else(|| format!("{key} must be text"))
}

fn optional<'a>(input: &'a Object, key: &str) -> Result<Option<&'a str>, String> {
    match input.get(key) {
        None | Some(Json::Null) => Ok(None),
        _ => required(input, key).map(Some),
    }
}

fn flag(input: &Object, key: &str, default: bool) -> Result<bool, String> {
    match input.get(key) {
        None => Ok(default),
        Some(Json::Bool(value)) => Ok(*value),
        _ => Err(format!("{key} must be a boolean")),
    }
}

fn spec(name: &str, about: &str, risk: Risk, required: &[&str], optional: &[&str]) -> ToolSpec {
    let properties:Object=required.iter().chain(optional).map(|&field|{
        let definition=match field{
            "blockedBy"=>object!{"type"=>"array","items"=>object!{"type"=>"string"}},
            "cron"=>object!{"type"=>"string","description"=>"5-field cron: minute hour day-of-month month day-of-week"},
            "recurring"|"durable"|"discard_changes"|"approve"=>object!{"type"=>"boolean"},
            "metadata"=>object!{"type"=>"object"},
            _=>object!{"type"=>"string"},
        };
        (field,definition)
    }).collect();
    let mut schema = object! {"type"=>"object","properties"=>properties};
    if !required.is_empty() {
        schema.insert("required", required.iter().copied().collect::<Json>());
    }
    ToolSpec::new(name, about, schema).risk(risk)
}

struct Command {
    service: Arc<Coordination>,
    spec: ToolSpec,
}

impl Tool for Command {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        context.cancel.check()?;
        let session = &context.scope.session;
        let action = call.name.as_str();
        let input = &call.input;
        let result = match action {
            "list_crons" => self.service.scheduler.render(session),
            "schedule_cron" | "cancel_cron" => {
                self.service.scheduler.change(session, action, input)
            }
            "create_task" | "get_task" | "list_tasks" | "claim_task" | "complete_task" => {
                tasks::run(session, action, input, team::actor(context))
            }
            "list_worktrees" | "create_worktree" | "keep_worktree" | "enter_worktree"
            | "leave_worktree" | "remove_worktree" => {
                self.service.trees.run(context, action, input)
            }
            _ => team::run(&self.service.trees, context, action, input),
        };
        context.cancel.check()?;
        Ok(result.map_or_else(Outcome::Failed, Outcome::Done))
    }
}

impl Coordination {
    pub(crate) fn new(settings: &Settings) -> Result<Self, String> {
        Ok(Self {
            scheduler: cron::Scheduler::default(),
            trees: worktrees::Trees::new(settings.features.repo_root.as_deref())?,
        })
    }
}

impl Extension for Coordination {
    fn tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        tasks::tools()
            .into_iter()
            .chain(cron::tools())
            .chain(team::tools())
            .chain(worktrees::tools())
            .map(|spec| {
                Arc::new(Command {
                    service: self.clone(),
                    spec,
                }) as Arc<dyn Tool>
            })
            .collect()
    }

    fn route(
        &self,
        session: &Arc<Session>,
        method: &str,
        path: &[&str],
        body: &Object,
    ) -> Option<Result<Object, String>> {
        let id = session.id().as_str();
        let result = match (method, path) {
            ("GET", ["tasks"]) => return Some(tasks::view(session)),
            ("GET", ["team"]) => return Some(team::view(session)),
            ("GET", ["worktrees"]) => return Some(worktrees::Trees::view(session)),
            ("GET", ["cron"]) => {
                return Some(self.scheduler.list(session).map(
                    |jobs| object! {"session"=>id,"jobs"=>jobs.into_iter().collect::<Json>()},
                ));
            }
            ("POST", ["cron"]) => {
                if body
                    .str("cron")
                    .is_none_or(|v| v.is_empty() || ml_protocol::text::len(v) > 100)
                    || body.str("prompt").is_none_or(str::is_empty)
                {
                    return Some(Err(
                        "cron must have 1–100 characters and prompt must be nonempty".into(),
                    ));
                }
                self.scheduler
                    .change(session, "schedule_cron", body)
                    .map_err(|e| format!("Error: {e}"))
            }
            ("DELETE", ["cron", job]) => {
                self.scheduler
                    .change(session, "cancel_cron", &object! {"job_id"=>*job})
            }
            ("POST", ["cron", job, "arm"]) => {
                return Some(
                    self.scheduler
                        .change(session, "arm", &object! {"job_id"=>*job})
                        .map(|_| object! {"session"=>id,"job"=>*job,"armed"=>true})
                        .map_err(|e| format!("Error: {e}")),
                );
            }
            _ => return None,
        };
        Some(result.map(|result| object! {"session"=>id,"result"=>result}))
    }

    fn tick(&self, session: &Arc<Session>, now: u64) {
        self.scheduler.tick(session, now);
    }
    fn before_tool(&self, session: &Session, call: &ml_protocol::ToolCall) -> Result<(), String> {
        if call.name == "leave_worktree" {
            return Ok(());
        }
        self.trees.guard(session)
    }
    fn workspace(&self, session: &Session) -> Option<Arc<ml_exec::Workspace>> {
        self.trees.current(session)
    }
    fn context(&self, session: &Session) -> Option<String> {
        team::context(session)
    }
    fn close(&self, session: &Session) {
        self.scheduler.forget(session);
        self.trees.leave(session);
    }
}
