//! Read-only preflight, transactional batch reservation, then private review.
//! All completion paths must still own the active run when they publish.
use super::*;
use std::{sync::PoisonError, time::Instant};

const BATCH: usize = 32;
const CARD_LIMIT: usize = 48;
const COALESCE: u64 = 5;

fn quiet(p: &Object, now: u64) -> bool {
    let (Some(start), Some(end)) = (
        p.get("quiet_start").and_then(Json::as_u64),
        p.get("quiet_end").and_then(Json::as_u64),
    ) else {
        return false;
    };
    let hour = now % DAY / 3600;
    if start < end {
        (start..end).contains(&hour)
    } else {
        hour >= start || hour < end
    }
}
fn missing(w: &Object, now: u64) -> bool {
    flag(w, "enabled") && w.str("condition") == Some("pending") && now >= deadline(w)
}
fn waiting<'a>(inbox: &'a Object, w: &'a Object, now: u64) -> impl Iterator<Item = &'a str> {
    inbox.iter().filter_map(move |(id, value)| {
        let item = value.as_object()?;
        (item.str("status") == Some("pending_review")
            && num(item, "created_at").saturating_add(DAY) <= now
            && !rows(w, "observed").iter().any(|x| x.as_str() == Some(id)))
        .then_some(id)
    })
}
fn check_due(v: &Object, inbox: &Object, now: u64) -> bool {
    rows(v, "signals").len() < CAPACITY
        && (records(v, "watches").any(|w| missing(w, now))
            || watch(v, "draft.waiting").is_some_and(|w| waiting(inbox, w, now).next().is_some()))
}
fn collect_due(v: &mut Object, inbox: &Object, now: u64) -> Result<(), String> {
    let available = CAPACITY - rows(v, "signals").len();
    let mut due = Vec::new();
    for w in records_mut(v, "watches")
        .filter(|w| missing(w, now))
        .take(available)
    {
        let topic = w.str("topic").ok_or("missing topic")?.to_owned();
        let text = format!(
            "截至 Unix 时间 {}（含宽限期），没有收到至少 {} 字节的成功证据。请核查上报源和任务状态。",
            deadline(w),
            num(w, "min_bytes")
        );
        w.insert("condition", "failed");
        due.push((topic, text));
    }
    for (topic, text) in due {
        queue(v, &topic, &text, now)?;
        log(v, now, "missing", &topic, 1);
    }
    if rows(v, "signals").len() < CAPACITY
        && let Some(w) = watch(v, "draft.waiting")
    {
        let ids = waiting(inbox, w, now)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if !ids.is_empty() {
            let text = format!("有 {} 份本地草稿已等待人工审阅至少 24 小时。", ids.len());
            queue(v, "draft.waiting", &text, now)?;
            // Keep local references for a freshness check. Never pass these to the model.
            if let Some(Json::Object(signal)) = items(v, "signals").last_mut() {
                signal.insert("draft_ids", ids.iter().cloned().collect::<Json>());
            }
            let w = records_mut(v, "watches")
                .find(|w| w.str("topic") == Some("draft.waiting"))
                .ok_or("missing watch")?;
            let observed = items(w, "observed");
            observed.retain(|x| x.as_str().is_some_and(|id| inbox.contains_key(id)));
            observed.extend(ids.into_iter().map(Json::from));
        }
    }
    Ok(())
}
fn resurface(card: &Object, now: u64) -> bool {
    card.str("status") == Some("snoozed") && num(card, "snooze_until") <= now
}
fn closed(j: &Json) -> bool {
    matches!(
        j.as_object().and_then(|o| o.str("status")),
        Some("dismissed" | "drafted")
    )
}
fn ready(v: &Object, p: &Object, now: u64) -> bool {
    let cards = rows(v, "cards");
    let latest = rows(v, "reservations")
        .iter()
        .filter_map(Json::as_u64)
        .max();
    records(v, "signals")
        .next()
        .is_some_and(|s| num(s, "at").saturating_add(COALESCE) <= now)
        && (cards.len() < CARD_LIMIT || cards.iter().any(closed))
        && used(v, now) < num(p, "daily_limit") as usize
        && latest.is_none_or(|t| now >= t.saturating_add(num(p, "cooldown_seconds")))
}
struct Batch {
    id: String,
    instruction: String,
    signals: Vec<Object>,
}
fn reserve(v: &mut Object, inbox: &Object, now: u64) -> Result<Option<Batch>, String> {
    let p = policy(v);
    if flag(&p, "paused") || v.contains_key("active") {
        return Ok(None);
    }
    if check_due(v, inbox, now) {
        collect_due(v, inbox, now)?
    }
    if quiet(&p, now) {
        return Ok(None);
    }
    let mut topics = Vec::new();
    for card in records_mut(v, "cards").filter(|c| resurface(c, now)) {
        card.insert("status", "open");
        card.remove("snooze_until");
        topics.push(card.str("topic").unwrap_or_default().to_owned());
    }
    for topic in topics {
        log(v, now, "resurfaced", &topic, 1);
    }
    if !ready(v, &p, now) {
        return Ok(None);
    }
    let topic = records(v, "signals")
        .next()
        .and_then(|s| s.str("topic"))
        .ok_or("missing topic")?
        .to_owned();
    let instruction = watch(v, &topic)
        .and_then(|w| w.str("instruction"))
        .ok_or("watch no longer enabled")?
        .to_owned();
    let mut signals = Vec::new();
    items(v, "signals").retain(|j| {
        if signals.len() < BATCH
            && let Some(o) = j.as_object()
            && o.str("topic") == Some(&topic)
        {
            signals.push(o.clone());
            false
        } else {
            true
        }
    });
    if topic == "draft.waiting" {
        // The user can review drafts while quiet hours or a cooldown holds the queue.
        let claimed = signals.len();
        signals.retain_mut(|signal| {
            let pending = rows(signal, "draft_ids")
                .iter()
                .filter_map(Json::as_str)
                .filter(|id| {
                    inbox
                        .get(id)
                        .and_then(Json::as_object)
                        .and_then(|item| item.str("status"))
                        == Some("pending_review")
                })
                .count();
            signal.remove("draft_ids");
            signal.insert(
                "text",
                format!("有 {pending} 份本地草稿已等待人工审阅至少 24 小时。"),
            );
            pending > 0
        });
        if signals.len() < claimed {
            log(v, now, "expired", &topic, (claimed - signals.len()) as u64);
        }
        if signals.is_empty() {
            return Ok(None);
        }
    }
    let times = items(v, "reservations");
    times.retain(|t| t.as_u64().is_some_and(|at| at.saturating_add(DAY) > now));
    times.push(now.into());
    let id = ids::random_hex(16);
    v.insert(
        "active",
        object! {"id"=>id.as_str(),"topic"=>topic.as_str(),"count"=>signals.len(),"at"=>now},
    );
    log(v, now, "reviewing", &topic, signals.len() as u64);
    Ok(Some(Batch {
        id,
        instruction,
        signals,
    }))
}
pub(super) fn retire(v: &mut Object, action: &str, now: u64) {
    if let Some(Json::Object(run)) = v.remove("active") {
        log(
            v,
            now,
            action,
            run.str("topic").unwrap_or_default(),
            num(&run, "count"),
        );
    }
}
fn finish(
    s: &Session,
    id: &str,
    now: u64,
    decision: Result<Option<Object>, String>,
) -> Result<(), String> {
    let restricted = s.planner.restricted();
    let card_id = update(s, |v, _| {
        let Some(run) = v
            .get("active")
            .and_then(Json::as_object)
            .filter(|r| r.str("id") == Some(id))
        else {
            return Ok(None);
        };
        let p = policy(v);
        let mut notify = None;
        let action = match decision {
            _ if restricted || flag(&p, "paused") || quiet(&p, now) => "cancelled",
            Err(_) => "failed",
            Ok(None) => "silent",
            Ok(Some(mut card)) => {
                let topic = run.str("topic").ok_or("missing active topic")?.to_owned();
                card.insert("topic", topic);
                card.insert("id", id);
                card.insert("count", num(run, "count"));
                card.insert("created_at", now);
                card.insert("status", "open");
                let cards = items(v, "cards");
                if cards.len() >= CARD_LIMIT {
                    cards.remove(cards.iter().rposition(closed).ok_or("cards full")?);
                }
                cards.insert(0, card.into());
                notify = Some(id.to_owned());
                "notified"
            }
        };
        retire(v, action, now);
        Ok(notify)
    })?;
    if let Some(id) = card_id {
        s.emit(None, Event::new("proactive_card", object! {"id"=>id}));
    }
    Ok(())
}
/// No live worker exists during restore. Check again on tick in case the
/// previous holder's lease was still valid when this runtime opened.
pub(super) fn recover(s: &Session, now: u64) -> Result<(), String> {
    let inbox = s.feature(INBOX)?;
    if let Some(state) = inbox.get(KEY).and_then(Json::as_object)
        && let Some(id) = state
            .get("active")
            .and_then(Json::as_object)
            .and_then(|r| r.str("id"))
    {
        interrupt(s, id, now)?;
    }
    Ok(())
}
fn interrupt(s: &Session, id: &str, now: u64) -> Result<(), String> {
    update(s, |v, _| {
        if v.get("active")
            .and_then(Json::as_object)
            .and_then(|r| r.str("id"))
            == Some(id)
        {
            retire(v, "interrupted", now);
        }
        Ok(())
    })
}
pub(super) fn advance(service: &Proactive, s: &Arc<Session>, now: u64) -> Result<(), String> {
    if s.is_busy() || s.planner.restricted() {
        return Ok(());
    }
    let mut job = s
        .observations
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if job.as_ref().is_some_and(|j| !j.thread.is_finished()) || !s.is_accepting() {
        return Ok(());
    }
    *job = None;
    let inbox = s.feature(INBOX)?;
    let Some(v) = inbox.get(KEY).and_then(Json::as_object) else {
        return Ok(());
    };
    if let Some(id) = v
        .get("active")
        .and_then(Json::as_object)
        .and_then(|r| r.str("id"))
    {
        return interrupt(s, id, now);
    }
    let p = policy(v);
    if flag(&p, "paused")
        || !(check_due(v, &inbox, now)
            || !quiet(&p, now)
                && (ready(v, &p, now) || records(v, "cards").any(|c| resurface(c, now))))
    {
        return Ok(());
    }
    let Some(slot) = service.slots.try_acquire() else {
        return Ok(());
    };
    let Some(batch) = update(s, |v, inbox| reserve(v, inbox, now))? else {
        return Ok(());
    };
    let id = batch.id.clone();
    let cancel = CancelToken::new();
    let token = cancel.clone();
    let owner = s.clone();
    let thread = std::thread::Builder::new()
        .name("ml-observe".into())
        .spawn(move || {
            let _permit = slot;
            // Wait until our handle is registered. A control request may have
            // cancelled this run while the OS was starting the worker.
            {
                let active = owner
                    .observations
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if active.as_ref().is_none_or(|j| j.id != batch.id)
                    || token.is_cancelled()
                    || !owner.is_accepting()
                {
                    return;
                }
            }
            let start = Instant::now();
            let result = catch_unwind(AssertUnwindSafe(|| {
                review::review(&owner, &batch.instruction, &batch.signals, &token)
            }))
            .unwrap_or_else(|_| Err("review interrupted".into()));
            if owner.is_accepting()
                && let Err(e) = finish(
                    &owner,
                    &batch.id,
                    now.saturating_add(start.elapsed().as_secs()),
                    result,
                )
            {
                diagnostic(&owner, e);
            }
        });
    match thread {
        Ok(thread) => *job = Some(Worker { id, cancel, thread }),
        Err(e) => finish(s, &id, now, Err(e.to_string()))?,
    }
    Ok(())
}
