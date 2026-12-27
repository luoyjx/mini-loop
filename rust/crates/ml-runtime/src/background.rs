//! Background commands are process-local. Only a gate-admitted bash call
//! can create a job. A second worker lease covers its actual execution.
use crate::{
    Outcome, Session, Tool, ToolContext,
    extensions::{Command, Extension},
};
use ml_policy::{Admitted, Risk};
use ml_protocol::{CancelToken, Cancelled, Event, Json, Object, ids, object, text};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

pub(crate) struct Background;
#[derive(Default)]
pub(crate) struct Jobs(Mutex<VecDeque<Job>>);
struct Job {
    id: String,
    token: CancelToken,
    result: Option<Object>,
    announced: bool,
    thread: Option<thread::JoinHandle<()>>,
}
impl Jobs {
    fn lock(&self) -> MutexGuard<'_, VecDeque<Job>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn lookup(&self, id: &str, cancel: bool) -> Result<Object, String> {
        let queue = self.lock();
        let job = queue
            .iter()
            .find(|j| j.id == id)
            .ok_or("unknown background job")?;
        if cancel && job.result.is_none() {
            job.token.cancel();
        }
        let mut data = job.result.clone().unwrap_or_default();
        data.insert("id", id);
        data.insert("status", job.status());
        Ok(data)
    }
    fn list(&self) -> Object {
        object! {"jobs"=>self.lock().iter().map(|job|object!{"id"=>job.id.as_str(),"status"=>job.status()}).collect::<Json>()}
    }
}
impl Job {
    fn status(&self) -> &str {
        self.result
            .as_ref()
            .and_then(|r| r.str("status"))
            .unwrap_or(if self.token.is_cancelled() {
                "cancelling"
            } else {
                "running"
            })
    }
}

// Never copy commands, stdout, stderr or launch errors into a suggestion.
fn failure_notice(id: &str, data: &Object) -> Option<String> {
    if data.str("status") != Some("failed") {
        return None;
    }
    let reason = if data.get("timed_out").and_then(Json::as_bool) == Some(true) {
        "timed out".to_owned()
    } else if data.get("overflowed").and_then(Json::as_bool) == Some(true) {
        "exceeded its output limit".to_owned()
    } else if let Some(code) = data.get("exit_code").and_then(Json::as_i64) {
        format!("exited with code {code}")
    } else {
        "failed".to_owned()
    };
    Some(format!("Background job {id} {reason}."))
}

pub(crate) fn launch(call: &Admitted, ctx: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
    let session = &ctx.scope.session;
    if !session.shared.settings.features.all || ctx.scope.role.is_some() {
        return Ok(Outcome::Failed(
            "Background jobs require MINILOOP_FEATURES=all and the root agent".into(),
        ));
    }
    ctx.cancel.check()?;
    let prepared = match ctx.workspace.prepare_bash(call) {
        Ok(job) => job,
        Err(reason) => return Ok(Outcome::Failed(reason)),
    };
    let mut jobs = session.jobs.lock();
    if !session.is_accepting() || jobs.iter().filter(|j| j.result.is_none()).count() >= 8 {
        return Ok(Outcome::Failed(
            "Session closed or background job limit reached".into(),
        ));
    }
    if jobs.len() >= 64
        && let Some(at) = jobs.iter().position(|j| j.result.is_some())
    {
        jobs.remove(at);
    }
    let id = ids::random_hex(16);
    let key = id.clone();
    let token = CancelToken::new();
    let stopping = token.clone();
    let slots = session.shared.tool_slots.clone();
    let live = Arc::downgrade(session);
    let work = move || {
        let answer = slots.acquire(&stopping).and_then(|_lease| {
            stopping.check()?;
            let session = live.upgrade().ok_or(Cancelled)?;
            if !session.is_accepting()
                || session.mode() == ml_policy::Mode::ReadOnly
                || session.record().verify_lease(&session).is_err()
            {
                return Err(Cancelled);
            }
            prepared.run(&stopping)
        });
        let Some(session) = live.upgrade() else {
            return;
        };
        let data = match answer {
            Ok(r) => {
                let success = r.exit_code == Some(0) && !r.timed_out && !r.overflowed;
                let output = session.shared.secrets.mask(&r.render());
                object! {
                    "status" => if success {"completed"} else {"failed"},
                    "output" => text::head(&output,16000),
                    "exit_code" => r.exit_code.map(i64::from),
                    "timed_out" => r.timed_out, "overflowed" => r.overflowed,
                }
            }
            Err(_) => object! {"status"=>"cancelled"},
        };
        let status = data.str("status").unwrap_or_default().to_owned();
        if let Some(job) = session.jobs.lock().iter_mut().find(|j| j.id == key) {
            job.result = Some(session.shared.secrets.mask_object(&data).into_inner());
        }
        if session.is_accepting() {
            let fields = object! {"id"=>&key,"status"=>status};
            session.emit(None, Event::new("background_done", fields));
            if let Some(text) = failure_notice(&key, &data) {
                crate::proactive::observe(&session, "background.failed", &key, &text);
            }
        }
    };
    let worker = thread::Builder::new().name("background".into()).spawn(work);
    match worker {
        Err(e) => Ok(Outcome::Failed(e.to_string())),
        Ok(worker) => {
            let result =
                object! {"id"=>id.as_str(),"status"=>"started"}.write(ml_protocol::Style::COMPACT);
            jobs.push_back(Job {
                id,
                token,
                result: None,
                announced: false,
                thread: Some(worker),
            });
            Ok(Outcome::Done(result))
        }
    }
}

fn run(s: &Arc<Session>, name: &str, input: &Object) -> Result<Object, String> {
    if name == "background_list" {
        return Ok(s.jobs.list());
    }
    s.jobs.lookup(
        input.str("id").ok_or("id required")?,
        name == "background_cancel",
    )
}

impl Extension for Background {
    fn tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        vec![
            Command::make(
                "background_list",
                "List this session's background jobs",
                Risk::Read,
                &[],
                run,
            ),
            Command::make(
                "background_check",
                "Read a background command result by id",
                Risk::Read,
                &["id"],
                run,
            ),
            Command::make(
                "background_cancel",
                "Stop a running command and its process group",
                Risk::Write,
                &["id"],
                run,
            ),
        ]
    }
    fn route(
        &self,
        s: &Arc<Session>,
        method: &str,
        path: &[&str],
        _: &Object,
    ) -> Option<Result<Object, String>> {
        Some(match (method, path) {
            ("GET", ["background"]) => Ok(s.jobs.list()),
            ("GET", ["background", id]) => s.jobs.lookup(id, false),
            ("POST", ["background", id, "cancel"]) => s.jobs.lookup(id, true),
            _ => return None,
        })
    }
    fn context(&self, session: &Session) -> Option<String> {
        let mut notices = Vec::new();
        for job in &mut *session.jobs.lock() {
            if job.result.is_some() && !job.announced {
                job.announced = true;
                notices.push(format!(
                    "Background job {} {}. Use background_check for output.",
                    job.id,
                    job.status()
                ));
            }
        }
        (!notices.is_empty()).then(|| notices.join("\n"))
    }
    fn close(&self, session: &Session) {
        let handles: Vec<_> = session
            .jobs
            .lock()
            .iter_mut()
            .filter_map(|j| {
                j.token.cancel();
                j.thread.take()
            })
            .collect();
        for thread in handles {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notices_only_include_failure_metadata() {
        let mut data = object! {"status"=>"failed","exit_code"=>7,"output"=>"private response","error"=>"private detail"};
        assert_eq!(
            failure_notice("j", &data).as_deref(),
            Some("Background job j exited with code 7.")
        );
        data.insert("timed_out", true);
        assert_eq!(
            failure_notice("j", &data).as_deref(),
            Some("Background job j timed out.")
        );
        for status in ["completed", "cancelled"] {
            data.insert("status", status);
            assert!(failure_notice("j", &data).is_none());
        }
    }
}
