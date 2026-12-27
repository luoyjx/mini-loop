//! Owner-scoped subscriptions. Keep the queue, decisions and local drafts in
//! one feature transaction. There is no second writer, tool or delivery path.
mod review;
mod scheduler;

use crate::{
    Session,
    assistant::{self, INBOX},
    extensions::Extension,
};
use ml_protocol::{CancelToken, Event, Json, Object, Slots, clock, ids, object, sha256};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

pub(crate) const KEY: &str = "_proactive_v1";
const DAY: u64 = 86_400;
const CAPACITY: usize = 128;
const MAX_BYTES: u64 = 1_000_000_000_000;

pub(crate) struct Proactive {
    slots: Slots,
}
impl Proactive {
    pub(crate) fn new() -> Self {
        Self {
            slots: Slots::new(2),
        }
    }
}

#[derive(Default)]
pub(crate) struct Jobs(Mutex<Option<Worker>>);
struct Worker {
    id: String,
    cancel: CancelToken,
    thread: JoinHandle<()>,
}

fn update<T>(
    s: &Session,
    f: impl FnOnce(&mut Object, &mut Object) -> Result<T, String>,
) -> Result<T, String> {
    if s.shared.secrets.mask(KEY).into_inner() != KEY {
        return Err("proactive namespace conflicts with secret masking".into());
    }
    s.update_feature(INBOX, |inbox| {
        let mut state = match inbox.remove(KEY) {
            None => Object::new(),
            Some(Json::Object(v)) => v,
            _ => return Err("invalid proactive state".into()),
        };
        // A malformed row must fail this transaction, never the shared ticker.
        for key in [
            "signals",
            "ledger",
            "cards",
            "watches",
            "reservations",
            "seen",
        ] {
            if state.get(key).is_some_and(|j| j.as_array().is_none()) {
                return Err(format!("invalid proactive array {key}"));
            }
        }
        if rows(&state, "signals").len() > CAPACITY
            || records(&state, "watches")
                .any(|w| w.get("observed").is_some_and(|j| j.as_array().is_none()))
        {
            return Err("invalid proactive queue or watch".into());
        }
        let value = f(&mut state, inbox)?;
        inbox.insert(KEY, state);
        Ok(value)
    })
}
fn rows<'a>(v: &'a Object, k: &str) -> &'a [Json] {
    v.get(k).and_then(Json::as_array).unwrap_or_default()
}
fn items<'a>(v: &'a mut Object, k: &str) -> &'a mut Vec<Json> {
    if !v.contains_key(k) {
        v.insert(k, Json::Array(Vec::new()));
    }
    let Some(Json::Array(list)) = v.get_mut(k) else {
        unreachable!("internally managed array")
    };
    list
}
fn records<'a>(v: &'a Object, k: &str) -> impl Iterator<Item = &'a Object> {
    rows(v, k).iter().filter_map(Json::as_object)
}
fn records_mut<'a>(v: &'a mut Object, k: &str) -> impl Iterator<Item = &'a mut Object> {
    items(v, k).iter_mut().filter_map(|v| match v {
        Json::Object(o) => Some(o),
        _ => None,
    })
}
fn num(o: &Object, k: &str) -> u64 {
    o.get(k).and_then(Json::as_u64).unwrap_or_default()
}
fn flag(o: &Object, k: &str) -> bool {
    o.get(k).and_then(Json::as_bool) == Some(true)
}
fn log(v: &mut Object, at: u64, action: &str, topic: &str, count: u64) {
    let ledger = items(v, "ledger");
    ledger.insert(
        0,
        object! {"at"=>at,"action"=>action,"topic"=>topic,"count"=>count}.into(),
    );
    ledger.truncate(100);
}
fn policy(v: &Object) -> Object {
    v.get("policy").and_then(Json::as_object).cloned().unwrap_or_else(||object!{
        "paused"=>false,"daily_limit"=>6,"cooldown_seconds"=>900,"quiet_start"=>Json::Null,"quiet_end"=>Json::Null})
}
fn used(v: &Object, now: u64) -> usize {
    rows(v, "reservations")
        .iter()
        .filter_map(Json::as_u64)
        .filter(|t| t.saturating_add(DAY) > now)
        .count()
}
fn fields(input: &Object, names: &[&str]) -> Result<(), String> {
    if input.iter().all(|(k, _)| names.contains(&k)) {
        Ok(())
    } else {
        Err("unknown field".into())
    }
}
fn required<'a>(input: &'a Object, key: &str, max: usize) -> Result<&'a str, String> {
    input
        .str(key)
        .filter(|t| !t.trim().is_empty() && t.len() <= max)
        .ok_or_else(|| format!("expected non-empty {key} up to {max} bytes"))
}
fn range(input: &Object, key: &str, start: u64, end: u64) -> Result<u64, String> {
    input
        .get(key)
        .and_then(Json::as_u64)
        .filter(|n| (start..=end).contains(n))
        .ok_or_else(|| format!("{key} must be {start}..{end}"))
}
fn configure(state: &mut Object, b: &Object, now: u64) -> Result<Object, String> {
    fields(
        b,
        &[
            "paused",
            "daily_limit",
            "cooldown_seconds",
            "quiet_start",
            "quiet_end",
        ],
    )?;
    let mut p = policy(state);
    let paused = flag(&p, "paused");
    for (k, x) in b.iter() {
        p.insert(k, x);
    }
    if p.get("paused").and_then(Json::as_bool).is_none() {
        return Err("paused must be boolean".into());
    }
    range(&p, "daily_limit", 1, 24)?;
    range(&p, "cooldown_seconds", 0, DAY)?;
    if !(matches!(p.get("quiet_start"), Some(Json::Null))
        && matches!(p.get("quiet_end"), Some(Json::Null)))
        && range(&p, "quiet_start", 0, 23)? == range(&p, "quiet_end", 0, 23)?
    {
        return Err("quiet hours must differ".into());
    }
    let action = match (paused, flag(&p, "paused")) {
        (false, true) => "paused",
        (true, false) => "resumed",
        _ => "policy_updated",
    };
    state.insert("policy", p.clone());
    log(state, now, action, "", 0);
    Ok(p)
}
fn external(topic: &str) -> bool {
    topic.strip_prefix("external.").is_some_and(|key| {
        let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        key.bytes().next().is_some_and(valid)
            && key.bytes().all(|b| valid(b) || b"._-".contains(&b))
    })
}
fn add_watch(v: &mut Object, input: &Object, now: u64) -> Result<Object, String> {
    let topic = required(input, "topic", 64)?;
    if !external(topic)
        && !matches!(
            topic,
            "workflow.failed" | "task.ready" | "background.failed" | "draft.waiting"
        )
    {
        return Err("unknown topic".into());
    }
    if rows(v, "watches").len() >= 16
        || records(v, "watches").any(|w| w.str("topic") == Some(topic))
    {
        return Err("duplicate topic or watch limit reached".into());
    }
    let mut w = object! {"id"=>ids::random_hex(16),"topic"=>topic,"instruction"=>required(input,"instruction",1024)?,"enabled"=>true};
    if input.contains_key("due_at") && external(topic) {
        fields(
            input,
            &[
                "topic",
                "instruction",
                "due_at",
                "grace_seconds",
                "min_bytes",
            ],
        )?;
        w.insert("due_at", range(input, "due_at", now + 1, 253402300799)?);
        for (k, low, high) in [("min_bytes", 1, MAX_BYTES), ("grace_seconds", 0, DAY)] {
            w.insert(
                k,
                if input.contains_key(k) {
                    range(input, k, low, high)?
                } else {
                    low
                },
            );
        }
        w.insert("condition", "pending");
    } else {
        fields(input, &["topic", "instruction"])?;
    }
    items(v, "watches").insert(0, w.clone().into());
    log(v, now, "watch_added", topic, 1);
    Ok(w)
}
fn edit_watch(v: &mut Object, id: &str, enabled: Option<bool>, now: u64) -> Result<Object, String> {
    let w = records_mut(v, "watches")
        .find(|w| w.str("id") == Some(id))
        .ok_or("unknown watch")?;
    let topic = w.str("topic").unwrap_or_default().to_owned();
    let action = match enabled {
        Some(true) => "watch_enabled",
        Some(false) => "watch_disabled",
        None => "watch_deleted",
    };
    w.insert("enabled", enabled == Some(true));
    let result = w.clone();
    if enabled.is_none() {
        items(v, "watches").retain(|j| j.as_object().and_then(|w| w.str("id")) != Some(id));
    }
    let signals = items(v, "signals");
    let before = signals.len();
    if enabled != Some(true) {
        signals.retain(|j| j.as_object().and_then(|s| s.str("topic")) != Some(&topic));
    }
    let dropped = before - signals.len();
    log(v, now, action, &topic, dropped as u64);
    Ok(result)
}
fn watch<'a>(v: &'a Object, topic: &str) -> Option<&'a Object> {
    records(v, "watches").find(|w| flag(w, "enabled") && w.str("topic") == Some(topic))
}
fn deadline(w: &Object) -> u64 {
    num(w, "due_at").saturating_add(num(w, "grace_seconds"))
}

fn queue(v: &mut Object, topic: &str, text: &str, now: u64) -> Result<(), String> {
    let q = items(v, "signals");
    if q.len() >= CAPACITY {
        return Err("signal queue full".into());
    }
    q.push(object! {"topic"=>topic,"text"=>text,"at"=>now}.into());
    log(v, now, "received", topic, 1);
    Ok(())
}
fn receive(
    v: &mut Object,
    topic: &str,
    id: &str,
    text: &str,
    bytes: Option<u64>,
    now: u64,
) -> Result<Object, String> {
    let w = watch(v, topic).ok_or("no enabled watch")?;
    let wid = w.str("id").ok_or("missing watch id")?.to_owned();
    let key = sha256::hex(format!("{wid}/{topic}/{id}"));
    let fingerprint = sha256::hex(format!("{bytes:?}/{text}"));
    if let Some(prev) = records(v, "seen").find(|r| r.str("key") == Some(&key)) {
        if prev.str("fingerprint") != Some(&fingerprint) {
            return Err("event id reused with different content".into());
        }
        return Ok(object! {"duplicate"=>true});
    }
    if let Some(condition) = w.str("condition") {
        let size = bytes.ok_or("missing evidence bytes")?;
        if condition != "pending" || now >= deadline(w) {
            return Err("evidence window closed".into());
        }
        let enough = size >= num(w, "min_bytes");
        let row = records_mut(v, "watches")
            .find(|w| w.str("id") == Some(&wid))
            .ok_or("unknown watch")?;
        row.insert("observed_bytes", size);
        if enough {
            row.insert("condition", "satisfied");
        }
        log(
            v,
            now,
            if enough { "satisfied" } else { "undersized" },
            topic,
            1,
        );
    } else {
        if bytes.is_some() {
            return Err("bytes requires a deadline".into());
        }
        queue(v, topic, text, now)?;
    }
    let seen = items(v, "seen");
    seen.insert(0, object! {"key"=>key,"fingerprint"=>fingerprint}.into());
    seen.truncate(512);
    Ok(object! {"duplicate"=>false})
}
fn ingress(v: &mut Object, b: &Object, now: u64) -> Result<Object, String> {
    fields(b, &["topic", "event_id", "text", "bytes"])?;
    let topic = required(b, "topic", 64)?;
    let id = required(b, "event_id", 128)?;
    if !external(topic)
        || !id
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"_.:-".contains(&x))
    {
        return Err("expected external topic and valid event_id".into());
    }
    let bytes = b
        .contains_key("bytes")
        .then(|| range(b, "bytes", 0, MAX_BYTES))
        .transpose()?;
    receive(v, topic, id, required(b, "text", 2048)?, bytes, now)
}
fn diagnostic(s: &Session, err: String) {
    if !err.starts_with("LeaseLost:") {
        s.shared.problems.report(format!(
            "proactive: {}",
            s.shared.secrets.mask(&err).into_inner()
        ));
    }
}
/// Post-commit, best effort. A failed observation cannot roll back or
/// propagate a panic to the workflow/task which produced it.
pub(crate) fn observe(s: &Session, topic: &str, event_id: &str, text: &str) {
    observe_batch(s, topic, &[(event_id.to_owned(), text.to_owned())]);
}

pub(crate) fn observe_batch(s: &Session, topic: &str, events: &[(String, String)]) {
    if events.is_empty() || !s.shared.settings.features.assistant || !s.is_accepting() {
        return;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
        let inbox = s.feature(INBOX)?;
        let Some(v) = inbox.get(KEY).and_then(Json::as_object) else {
            return Ok(());
        };
        if watch(v, topic).is_none() {
            return Ok(());
        }
        update(s, |v, _| {
            let now = clock::now() as u64;
            for (idx, (event_id, text)) in events.iter().enumerate() {
                if rows(v, "signals").len() >= CAPACITY {
                    log(v, now, "dropped", topic, (events.len() - idx) as u64);
                    break;
                }
                receive(v, topic, event_id, text, None, now)?;
            }
            Ok(())
        })
    }));
    if let Err(e) = result.unwrap_or_else(|_| Err("observation interrupted".into())) {
        diagnostic(s, e)
    }
}

fn feedback(
    v: &mut Object,
    inbox: &mut Object,
    id: &str,
    action: &str,
    b: &Object,
    now: u64,
) -> Result<Object, String> {
    let card = records_mut(v, "cards")
        .find(|c| c.str("id") == Some(id))
        .ok_or("unknown card")?;
    if !matches!(card.str("status"), Some("open" | "snoozed")) {
        return Err("card already closed".into());
    }
    fields(
        b,
        if action == "snooze" {
            &["seconds"]
        } else {
            &[]
        },
    )?;
    let status = match action {
        "dismiss" => "dismissed",
        "snooze" => {
            card.insert("snooze_until", now + range(b, "seconds", 1, 30 * DAY)?);
            "snoozed"
        }
        "draft" => {
            let text = card.str("draft").ok_or("card has no draft")?;
            let draft = assistant::append(inbox, &object! {"message"=>text}, true)?;
            card.insert("draft_id", draft.str("id"));
            "drafted"
        }
        _ => return Err("unknown card action".into()),
    };
    card.insert("status", status);
    let result = card.clone();
    log(v, now, status, result.str("topic").unwrap_or_default(), 1);
    Ok(result)
}
fn snapshot(s: &Session, now: u64) -> Result<Object, String> {
    let inbox = s.feature(INBOX)?;
    let empty = Object::new();
    let v = inbox.get(KEY).and_then(Json::as_object).unwrap_or(&empty);
    let mut result = object! {"policy"=>policy(v),"used_today"=>used(v,now),"pending_count"=>rows(v,"signals").len(),"active"=>v.get("active")};
    for k in ["cards", "ledger", "watches"] {
        result.insert(k, rows(v, k).iter().cloned().collect::<Json>());
    }
    Ok(result)
}
fn route(s: &Session, method: &str, path: &[&str], b: &Object) -> Result<Object, String> {
    let now = clock::now() as u64;
    if method == "GET" && path.is_empty() {
        return snapshot(s, now);
    }
    // Same lock order as tick. Registration and revocation cannot cross.
    let control = s
        .observations
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (result, cancel) = update(s, |v, inbox| {
        let result = match (method, path) {
            ("POST", ["policy"]) => configure(v, b, now),
            ("POST", ["watches"]) => add_watch(v, b, now),
            ("POST", ["watches", id]) => {
                fields(b, &["enabled"])?;
                edit_watch(
                    v,
                    id,
                    Some(
                        b.get("enabled")
                            .and_then(Json::as_bool)
                            .ok_or("enabled must be boolean")?,
                    ),
                    now,
                )
            }
            ("DELETE", ["watches", id]) => edit_watch(v, id, None, now),
            ("POST", ["signals"]) => ingress(v, b, now),
            ("POST", ["cards", id, action]) => feedback(v, inbox, id, action, b, now),
            _ => Err("unknown proactive operation".into()),
        }?;
        // Fence results inside the same commit that revoked permission.
        let cancel = v
            .get("active")
            .and_then(Json::as_object)
            .filter(|a| {
                flag(&policy(v), "paused") || watch(v, a.str("topic").unwrap_or_default()).is_none()
            })
            .and_then(|a| a.str("id"))
            .map(str::to_owned);
        if cancel.is_some() {
            scheduler::retire(v, "cancelled", now);
        }
        Ok((result, cancel))
    })?;
    if let Some(id) = cancel
        && let Some(job) = control.as_ref()
        && job.id == id
    {
        job.cancel.cancel()
    }
    Ok(result)
}

impl Extension for Proactive {
    fn route(
        &self,
        s: &Arc<Session>,
        method: &str,
        path: &[&str],
        b: &Object,
    ) -> Option<Result<Object, String>> {
        let ["proactive", rest @ ..] = path else {
            return None;
        };
        Some(route(s, method, rest, b))
    }
    fn tick(&self, s: &Arc<Session>, now: u64) {
        if let Err(e) = scheduler::advance(self, s, now) {
            diagnostic(s, e)
        }
    }
    fn opened(&self, s: &Session) {
        if let Err(e) = scheduler::recover(s, clock::now() as u64) {
            diagnostic(s, e)
        }
    }
    fn close(&self, s: &Session) {
        if let Some(worker) = s
            .observations
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            worker.cancel.cancel();
        }
    }
}
