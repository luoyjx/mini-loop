//! Per-session goals and local assistant.
use crate::{
    Session, Tool, Turn,
    extensions::{Command, Extension},
};
use ml_policy::Risk;
use ml_protocol::{Event, Json, Object, RunContext, clock, ids, object, text};
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

pub(crate) struct Planner {
    enabled: bool,
}
#[derive(Default)]
pub(crate) struct State {
    plan: AtomicBool,
    tasks: Mutex<Scheduler>,
}
#[derive(Default)]
struct Scheduler {
    steps: u64,
    next: u64,
    active: Option<(String, Turn)>,
}
impl State {
    pub(crate) fn restricted(&self) -> bool {
        self.plan.load(Ordering::Acquire)
    }
}
impl Planner {
    pub(crate) fn new(enabled: bool) -> Self {
        Self { enabled }
    }
}

const PLAN: &str = "planner";
pub(crate) const INBOX: &str = "assistant";

fn lock(session: &Session) -> std::sync::MutexGuard<'_, Scheduler> {
    session
        .planner
        .tasks
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn required<'a>(input: &'a Object, key: &str) -> Result<&'a str, String> {
    input
        .str(key)
        .filter(|v| !v.trim().is_empty() && v.len() <= 8192)
        .ok_or_else(|| format!("{key} must contain 1 to 8192 bytes"))
}
fn number(input: &Object, key: &str, default: u64) -> Result<u64, String> {
    input.get(key).map_or(Ok(default), |n| {
        n.as_u64()
            .ok_or_else(|| format!("{key} must be an unsigned integer"))
    })
}
fn snapshot(s: &Session) -> Result<Object, String> {
    let state = lock(s);
    let mut data = s.feature(PLAN)?;
    data.insert("session", s.id().as_str());
    data.insert("goal_armed", state.steps != 0);
    data.insert("remaining", state.steps);
    data.insert("plan_mode", s.planner.restricted());
    let active = state.active.as_ref().is_some_and(|(id, _)| id.is_empty());
    if let Some(objective) = data.str("goal").map(str::to_owned) {
        let round = number(&data, "rounds_started", 0)?;
        let max = number(&data, "max_rounds", 0)?;
        let status = if active {
            "running"
        } else if state.steps > 0 {
            "armed"
        } else if max > 0 && round >= max {
            "exhausted"
        } else {
            "paused"
        };
        data.insert("goal",object!{"objective"=>objective,"phase"=>status,"rounds_started"=>round,"max_rounds"=>max});
    } else {
        data.insert("goal", Json::Null);
    }
    Ok(data)
}
fn plan(s: &Session, enabled: bool, proposal: Option<&str>) -> Result<Object, String> {
    let mut state = lock(s);
    if proposal.is_some() && !s.planner.restricted() {
        return Err("Enter plan mode before proposing a plan".into());
    }
    s.update_feature(PLAN, |v| {
        v.insert("plan_mode", enabled);
        v.insert("proposal", proposal);
        Ok(())
    })?;
    s.planner.plan.store(enabled, Ordering::Release);
    if enabled {
        state.steps = 0;
    }
    Ok(object! {"plan_mode"=>enabled,"proposal"=>proposal,"review_required"=>proposal.is_some()})
}
fn goal(s: &Session, objective: Option<&str>, steps: u64) -> Result<Object, String> {
    if steps > 20 {
        return Err("max_steps must be 0..20".into());
    }
    let mut state = lock(s);
    if s.planner.restricted() && steps > 0 {
        return Err("Exit plan mode before arming a goal".into());
    }
    s.update_feature(PLAN, |v| {
        v.insert("goal", objective);
        v.insert("rounds_started", 0u64);
        v.insert("max_rounds", steps);
        Ok(())
    })?;
    state.steps = steps;
    state.next = 0;
    Ok(object! {"goal"=>objective,"goal_armed"=>steps>0,"remaining"=>steps})
}
fn run(s: &Arc<Session>, name: &str, input: &Object) -> Result<Object, String> {
    match name {
        "enter_plan_mode" => plan(s, true, None),
        "exit_plan_mode" => plan(s, true, Some(required(input, "plan")?)),
        "set_goal" => goal(s, Some(required(input, "objective")?), 0),
        "get_goal" => snapshot(s),
        "complete_goal" => goal(s, None, 0),
        "assistant_propose" => enqueue(s, input, true),
        _ => Err("unknown command".into()),
    }
}
fn enqueue(s: &Session, input: &Object, draft: bool) -> Result<Object, String> {
    s.update_feature(INBOX, |inbox| append(inbox, input, draft))
}

pub(crate) fn append(inbox: &mut Object, input: &Object, draft: bool) -> Result<Object, String> {
    let message = required(input, "message")?;
    let now = clock::now() as u64;
    let due = number(input, "due_at", now)?;
    let interval = number(input, "interval_seconds", 0)?;
    if interval != 0 && !(60..=31_536_000).contains(&interval) {
        return Err("interval_seconds must be 0 or 60..31536000".into());
    }
    let key = if input.contains_key("key") {
        Some(required(input, "key")?)
    } else {
        None
    };
    if key.is_some_and(|k| k.len() > 128) {
        return Err("key too long".into());
    }
    let kind = if draft { "draft" } else { "reminder" };
    if let Some(key) = key {
        for (_, item) in inbox.iter() {
            if let Some(row) = item.as_object()
                && row.str("key") == Some(key)
                && row.str("kind") == Some(kind)
            {
                if row.str("message") != Some(message)
                    || (input.contains_key("due_at") && number(row, "due_at", 0)? != due)
                    || number(row, "interval_seconds", 0)? != interval
                {
                    return Err("key already used for another request".into());
                }
                return Ok(row.clone());
            }
        }
    }
    if inbox.len() >= 128 + usize::from(inbox.contains_key(crate::proactive::KEY)) {
        return Err("inbox full, delete a finished item first".into());
    }
    let id = ids::random_hex(16);
    let record = object! {"id"=>id.as_str(),"kind"=>kind,"key"=>key,"message"=>message,"due_at"=>due,
    "interval_seconds"=>interval,"created_at"=>now,"status"=>if draft{"pending_review"}else{"queued"}};
    inbox.insert(id, record.clone());
    Ok(record)
}
fn change<T>(
    s: &Session,
    id: &str,
    edit: impl FnOnce(&mut Object) -> Result<T, String>,
) -> Result<T, String> {
    s.update_feature(INBOX, |items| {
        if id == crate::proactive::KEY {
            return Err("unknown item".into());
        }
        let Some(Json::Object(item)) = items.get_mut(id) else {
            return Err("unknown item".into());
        };
        edit(item)
    })
}
fn review(s: &Session, id: &str, accept: bool) -> Result<Object, String> {
    change(s, id, |row| {
        if row.str("status") != Some("pending_review") {
            return Err("item is not pending review".into());
        }
        // Approval only publishes in the owner's local outbox.
        row.insert("status", if accept { "approved" } else { "rejected" });
        row.insert("reviewed_at", clock::now() as u64);
        Ok(row.clone())
    })
}
fn list(s: &Session, approved: bool) -> Result<Object, String> {
    let inbox = s.feature(INBOX)?;
    let rows = inbox
        .iter()
        .filter(|(id, v)| {
            v.as_object().is_some_and(|row| {
                row.str("id") == Some(*id)
                    && matches!(row.str("kind"), Some("reminder" | "draft"))
                    && (!approved || row.str("status") == Some("approved"))
            })
        })
        .map(|(_, v)| v.clone())
        .collect::<Json>();
    Ok(object! {"session"=>s.id().as_str(),"items"=>rows,"delivery"=>"local"})
}
fn remove(s: &Session, id: &str) -> Result<Object, String> {
    s.update_feature(INBOX, |v| {
        if id == crate::proactive::KEY {
            return Err("unknown item".into());
        }
        let row = v.get(id).and_then(Json::as_object).ok_or("unknown item")?;
        if row.str("status") == Some("running") {
            return Err("cancel the running turn first".into());
        }
        v.remove(id);
        Ok(object! {"deleted"=>id})
    })
}
fn route(s: &Session, method: &str, path: &[&str], body: &Object) -> Result<Object, String> {
    match (method, path) {
        ("GET", ["plan" | "goal"]) => snapshot(s),
        ("POST", ["plan"]) => plan(
            s,
            body.get("enabled")
                .and_then(Json::as_bool)
                .ok_or("enabled must be a boolean")?,
            None,
        ),
        ("POST", ["goal"]) => goal(
            s,
            Some(required(body, "objective")?),
            number(body, "max_steps", 0)?,
        ),
        ("DELETE", ["goal"]) => goal(s, None, 0),
        ("GET", ["assistant"]) => list(s, false),
        ("GET", ["assistant", "outbox"]) => list(s, true),
        ("POST", ["assistant", "reminders"]) | ("POST", ["assistant"]) => enqueue(s, body, false),
        ("POST", ["assistant", "drafts"]) => enqueue(s, body, true),
        ("POST", ["assistant", id, action @ ("approve" | "reject")]) => {
            review(s, id, *action == "approve")
        }
        ("DELETE", ["assistant", id]) => remove(s, id),
        _ => Err("unknown planner operation".into()),
    }
}

fn finish(
    s: &Session,
    id: &str,
    now: u64,
    result: &Result<String, crate::TurnError>,
) -> Result<(), String> {
    let status = if result.is_ok() {
        "completed"
    } else {
        "failed"
    };
    if !id.is_empty() {
        change(s, id, |row| {
            let interval = number(row, "interval_seconds", 0)?;
            let answer = match result {
                Ok(answer) => answer.clone(),
                Err(e) => e.to_string(),
            };
            row.insert("answer", text::head(&s.shared.secrets.mask(&answer), 4096));
            row.insert("finished_at", now);
            row.insert("last_result", status);
            if interval > 0 && result.is_ok() {
                row.insert("due_at", now.saturating_add(interval));
                row.insert("status", "queued");
            } else {
                row.insert("status", status);
            }
            Ok(())
        })?;
    }
    s.emit(
        None,
        Event::new(
            if id.is_empty() {
                "goal_step"
            } else {
                "assistant_result"
            },
            object! {"id"=>id,"status"=>status},
        ),
    );
    Ok(())
}

fn due(s: &Session, now: u64) -> Result<Option<(String, String)>, String> {
    let inbox = s.feature(INBOX)?;
    let item = inbox
        .iter()
        .filter_map(|(id, v)| {
            let row = v.as_object()?;
            let due = row.get("due_at")?.as_u64()?;
            (row.str("status") == Some("queued") && due <= now).then_some((due, id))
        })
        .min();
    let Some((_, id)) = item else { return Ok(None) };
    change(s, id, |row| {
        if row.str("status") != Some("queued") || number(row, "due_at", 0)? > now {
            return Ok(None);
        }
        row.insert("status", "running");
        row.insert("started_at", now);
        Ok(Some((id.to_owned(), required(row, "message")?.to_owned())))
    })
}

fn advance(s: &Arc<Session>, now: u64, assistant: bool) -> Result<(), String> {
    let mut state = lock(s);
    if let Some((id, turn)) = &state.active {
        let Some(result) = turn.wait_for(Duration::ZERO) else {
            return Ok(());
        };
        finish(s, id, now, &result)?;
        if result.is_err() {
            state.steps = 0;
        }
        state.active = None;
    }
    if s.is_busy() || s.planner.restricted() || now < state.next {
        return Ok(());
    }
    let reminder = if assistant { due(s, now)? } else { None };
    let (id, prompt) = if let Some((id, msg)) = reminder {
        (
            id,
            format!("Scheduled reminder. Respond in this session only.\n{msg}"),
        )
    } else if state.steps > 0 {
        let data = s.feature(PLAN)?;
        let objective = required(&data, "goal")?;
        s.update_feature(PLAN, |data| {
            let round = number(data, "rounds_started", 0)?;
            data.insert("rounds_started", round.saturating_add(1));
            Ok(())
        })?;
        state.steps -= 1;
        (
            String::new(),
            format!("Take one read-only step toward this goal and report progress.\n{objective}"),
        )
    } else {
        return Ok(());
    };
    state.next = now.saturating_add(10);
    match s.submit(&prompt, RunContext::from_client(s.owner(), "assistant")) {
        Ok(turn) => state.active = Some((id, turn)),
        Err(e) => {
            state.steps = 0;
            finish(s, &id, now, &Err(e))?;
        }
    }
    Ok(())
}
impl Extension for Planner {
    fn tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        let mut tools = vec![
            Command::make(
                "enter_plan_mode",
                "Restrict the session to planning and read-only tools.",
                Risk::Write,
                &[],
                run,
            ),
            Command::make(
                "exit_plan_mode",
                "Submit a plan for owner review. Tools remain read-only until the owner exits plan mode.",
                Risk::Read,
                &["plan"],
                run,
            ),
            Command::make(
                "set_goal",
                "Set a goal without scheduling future turns.",
                Risk::Write,
                &["objective"],
                run,
            ),
            Command::make(
                "get_goal",
                "Read this session's goal and planning state.",
                Risk::Read,
                &[],
                run,
            ),
            Command::make(
                "complete_goal",
                "Complete and disarm the current goal.",
                Risk::Write,
                &[],
                run,
            ),
        ];
        if self.enabled {
            tools.push(Command::make(
                "assistant_propose",
                "Draft a local outbox message for owner review. No delivery.",
                Risk::Write,
                &["message"],
                run,
            ));
        }
        tools
    }
    fn route(
        &self,
        s: &Arc<Session>,
        method: &str,
        path: &[&str],
        body: &Object,
    ) -> Option<Result<Object, String>> {
        match path.first().copied()? {
            "assistant" if self.enabled => {}
            "plan" | "goal" => {}
            _ => return None,
        }
        Some(route(s, method, path, body))
    }
    fn opened(&self, s: &Session) {
        let restricted = s.feature(PLAN).map_or(true, |p| {
            p.get("plan_mode").and_then(Json::as_bool) == Some(true)
        });
        s.planner.plan.store(restricted, Ordering::Release);
        // Never retry an action whose result was lost at shutdown.
        if self.enabled
            && let Ok(rows) = s.feature(INBOX)
        {
            for (id, row) in rows.iter() {
                if row.as_object().and_then(|r| r.str("status")) == Some("running") {
                    let _ = change(s, id, |row| {
                        row.insert("status", "interrupted");
                        Ok(())
                    });
                }
            }
        }
    }
    fn tick(&self, s: &Arc<Session>, now: u64) {
        if let Err(e) = advance(s, now, self.enabled)
            && !e.starts_with("LeaseLost:")
        {
            s.emit(None, Event::new("scheduler_error", object! {"reason"=>e}));
        }
    }
    fn context(&self, s: &Session) -> Option<String> {
        let state = s.feature(PLAN).ok()?;
        let mut message = String::new();
        if s.planner.restricted() {
            message
                .push_str("Planning only. Submit a plan for owner review using exit_plan_mode.\n");
        }
        if let Some(goal) = state.str("goal") {
            message.push_str(&format!("Goal: {goal}"));
        }
        (!message.is_empty()).then_some(message)
    }
}
