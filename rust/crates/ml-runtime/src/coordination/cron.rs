//! A persisted schedule is data. Only the process that explicitly armed it may fire it.
use super::schedule::{Minute, Schedule};
use super::{Session, flag, lock, required, spec};
use ml_policy::{Risk, ToolSpec};
use ml_protocol::text::{commas, head, len};
use ml_protocol::{Json, Object, RunContext, ids, object};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub(super) fn tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "schedule_cron",
            "Schedule a prompt to wake this session on a UTC cron schedule.",
            Risk::Write,
            &["cron", "prompt"],
            &["recurring", "durable"],
        ),
        spec(
            "list_crons",
            "List this session's scheduled cron jobs.",
            Risk::Read,
            &[],
            &[],
        ),
        spec(
            "cancel_cron",
            "Cancel a scheduled cron job by id.",
            Risk::Write,
            &["job_id"],
            &[],
        ),
    ]
}

#[derive(Default)]
struct Live {
    armed: HashSet<String>,
    transient: Object,
    checked: Option<u64>,
}

#[derive(Default)]
pub(super) struct Scheduler(Mutex<HashMap<String, Live>>);

fn schedule(input: &Object) -> Result<Object, String> {
    let expression = required(input, "cron")?;
    if len(expression) > 1024 {
        return Err("cron expression is too long".into());
    }
    Schedule::parse(expression)?;
    let prompt = required(input, "prompt")?;
    let size = len(prompt);
    if size > 8000 {
        return Err(format!(
            "prompt is {} characters; the limit is 8,000",
            commas(size as u64)
        ));
    }
    Ok(object! {
        "id"=>ids::random_hex(4), "cron"=>expression, "prompt"=>prompt,
        "recurring"=>flag(input,"recurring",true)?, "durable"=>flag(input,"durable",true)?,
        "last_fired"=>""
    })
}

fn yes(job: &Object, key: &str) -> bool {
    job.get(key).and_then(Json::as_bool) == Some(true)
}

impl Scheduler {
    pub(super) fn forget(&self, session: &Session) {
        lock(&self.0).remove(session.id().as_str());
    }

    pub(super) fn list(&self, session: &Session) -> Result<Vec<Object>, String> {
        let mut all = lock(&self.0);
        let live = all.entry(session.id().as_str().to_owned()).or_default();
        let records = session.feature("cron")?;
        let mut rows = Vec::new();
        for (id, job) in records.iter().chain(live.transient.iter()) {
            let mut row = job.as_object().ok_or("invalid stored schedule")?.clone();
            row.insert("armed", live.armed.contains(id));
            rows.push(row);
        }
        Ok(rows)
    }

    pub(super) fn change(
        &self,
        session: &Session,
        action: &str,
        input: &Object,
    ) -> Result<String, String> {
        let mut all = lock(&self.0);
        let live = all.entry(session.id().as_str().to_owned()).or_default();
        match action {
            "schedule_cron" => {
                let mut job = schedule(input)?;
                let id = required(&job, "id")?.to_owned();
                let expression = required(&job, "cron")?.to_owned();
                let prompt = session.shared.secrets.mask(required(&job, "prompt")?);
                if Some(prompt.as_str()) != job.str("prompt") {
                    session.shared.problems.report(format!(
                        "cron {id}: a secret was masked in the scheduled prompt"
                    ));
                }
                job.insert("prompt", prompt.as_str());
                let check = |jobs: &Object| -> Result<(), String> {
                    if jobs.len() + live.transient.len() >= 200 {
                        return Err("200 scheduled jobs already exist".into());
                    }
                    if jobs.contains_key(&id) || live.transient.contains_key(&id) {
                        return Err("cron id collision".into());
                    }
                    Ok(())
                };
                if yes(&job, "durable") {
                    session.update_feature("cron", |jobs| {
                        check(jobs)?;
                        jobs.insert(&id, job);
                        Ok(())
                    })?;
                } else {
                    check(&session.feature("cron")?)?;
                    live.transient.insert(&id, job);
                }
                live.checked = None;
                live.armed.insert(id.clone());
                Ok(format!(
                    "Scheduled cron {id}: '{expression}' -> {}",
                    head(&prompt, 60)
                ))
            }
            "arm" => {
                let id = required(input, "job_id")?;
                if !live.transient.contains_key(id) && !session.feature("cron")?.contains_key(id) {
                    return Err(format!("no such job {id}"));
                }
                live.armed.insert(id.to_owned());
                live.checked = None;
                Ok(format!("Armed {id}"))
            }
            "cancel_cron" => {
                let id = required(input, "job_id")?;
                if live.transient.remove(id).is_none() {
                    session.update_feature("cron", |jobs| {
                        jobs.remove(id)
                            .map(|_| ())
                            .ok_or_else(|| format!("No cron {id}"))
                    })?;
                }
                live.armed.remove(id);
                Ok(format!("Cancelled cron {id}"))
            }
            _ => Err("unknown cron operation".into()),
        }
    }

    pub(super) fn render(&self, session: &Session) -> Result<String, String> {
        let mut lines = Vec::new();
        for job in self.list(session)? {
            let kind = if yes(&job, "recurring") {
                "recurring"
            } else {
                "one-shot"
            };
            let durable = if yes(&job, "durable") {
                ", durable"
            } else {
                ""
            };
            let armed = if yes(&job, "armed") {
                ""
            } else {
                ", DISARMED (restored; needs operator arm)"
            };
            lines.push(format!(
                "{}: '{}' [{kind}{durable}{armed}] -> {}",
                required(&job, "id")?,
                required(&job, "cron")?,
                head(required(&job, "prompt")?, 50)
            ));
        }
        if lines.is_empty() {
            return Ok("No scheduled jobs.".into());
        }
        Ok(lines.join("\n"))
    }

    // Consume the exact occurrence under the store's transaction, including
    // one-shot deletion, before the corresponding turn is submitted.
    fn claim(&self, session: &Session, now: u64) -> Result<Vec<String>, String> {
        let mut all = lock(&self.0);
        let Some(live) = all.get_mut(session.id().as_str()) else {
            return Ok(Vec::new());
        };
        if live.armed.is_empty() || live.checked == Some(now / 60) {
            return Ok(Vec::new());
        }
        let time = Minute::at(now).ok_or("cron time is out of range")?;
        live.checked = Some(now / 60);
        if let Err(error) = session.record().verify_lease(session) {
            live.armed.clear();
            return Err(format!("cron disarmed after a lease failure: {error}"));
        }
        let mut prompts = Vec::new();
        let armed = &live.armed;
        let due = |jobs: &Object| -> Result<Vec<String>, String> {
            let mut ids = Vec::new();
            for (id, value) in jobs.iter().filter(|(id, _)| armed.contains(*id)) {
                let row = value.as_object().ok_or("invalid stored schedule")?;
                // If the wall clock jumps back, do not replay a consumed minute.
                if required(row, "last_fired")? < time.mark.as_str()
                    && Schedule::parse(required(row, "cron")?)?.matches(&time)
                {
                    ids.push(id.to_owned());
                }
            }
            Ok(ids)
        };
        let take = |jobs: &mut Object| -> Result<Vec<(String, bool, String)>, String> {
            let mut rows = Vec::new();
            for id in due(jobs)? {
                let Some(Json::Object(row)) = jobs.get_mut(&id) else {
                    return Err("invalid stored schedule".into());
                };
                let prompt = format!("[Scheduled cron {id}] {}", required(row, "prompt")?);
                let recurring = yes(row, "recurring");
                if recurring {
                    row.insert("last_fired", &time.mark);
                } else {
                    jobs.remove(&id);
                }
                rows.push((id, recurring, prompt));
            }
            Ok(rows)
        };
        // The first read keeps an idle scheduler read-only. The transaction
        // rechecks every mark and claims the whole due set in one write.
        let mut rows = Vec::new();
        if armed.iter().any(|id| !live.transient.contains_key(id))
            && !due(&session.feature("cron")?)?.is_empty()
        {
            match session.update_feature("cron", take) {
                Ok(claimed) => rows.extend(claimed),
                Err(error) => session
                    .shared
                    .problems
                    .report(format!("durable cron jobs were not dispatched: {error}")),
            }
        }
        rows.extend(take(&mut live.transient)?);
        for (id, recurring, prompt) in rows {
            if !recurring {
                live.armed.remove(&id);
            }
            prompts.push(prompt);
        }
        Ok(prompts)
    }

    pub(super) fn tick(&self, session: &Arc<Session>, now: u64) {
        let prompts = match self.claim(session, now) {
            Ok(prompts) => prompts,
            Err(e) => {
                session.shared.problems.report(e);
                return;
            }
        };
        for prompt in prompts {
            if let Err(e) = session.submit(&prompt, RunContext::untrusted()) {
                session
                    .shared
                    .problems
                    .report(format!("scheduled turn refused: {e}"));
            }
        }
    }
}
