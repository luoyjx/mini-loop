//! The history of a session: numbering what happens, storing it together with the
//! conversation, and passing it on to whoever is watching.
//!
//! One lock orders all of that, so that clients, the log and the recording of a turn see
//! the same events in the same order. An event is stored before anybody sees it: after a
//! crash it can be read again, and a duplicate does less harm than a gap.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use ml_protocol::{Event, EventSeq, Json, Masked, MessageId, Object, RowOrdinal, clock, object};
use ml_store::trajectory::{End, Start};
use ml_store::{Store, StoreError, TrajectoryId};

use crate::session::Session;

/// Events that are kept in memory for clients that connect later.
const BACKLOG: usize = 200;
/// Events that wait for a client that does not keep up.
const QUEUE: usize = 2000;
/// Stored events that a client can catch up on.
const CATCH_UP: u64 = 2000;
/// How long a claim on a session holds without being renewed.
const LEASE: Duration = Duration::from_secs(120);

/// An event as clients get it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Its number.
    pub seq: EventSeq,
    /// Whether it only shows progress and is not kept.
    pub ephemeral: bool,
    /// Its fields.
    pub event: Arc<Object>,
}

impl Frame {
    fn new(seq: u64, ephemeral: bool, event: Masked<Object>) -> Frame {
        Frame {
            seq: EventSeq(seq),
            ephemeral,
            event: Arc::new(event.into_inner()),
        }
    }

    /// What happened.
    pub fn kind(&self) -> &str {
        self.event.str("type").unwrap_or("")
    }
}

/// The events of a session as they happen, for one client. Ends when it is dropped.
#[derive(Debug)]
pub struct Watcher(Arc<Queue>);

#[derive(Debug, Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    arrived: Condvar,
}

#[derive(Debug, Default)]
struct Waiting {
    frames: VecDeque<Frame>,
    shed: u64,
}

impl Watcher {
    /// The next event, or `None` if there is none within `time`.
    pub fn next(&self, time: Duration) -> Option<Frame> {
        let waiting = self
            .0
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.0
            .arrived
            .wait_timeout_while(waiting, time, |waiting| waiting.frames.is_empty())
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .frames
            .pop_front()
    }

    /// The number of the last event that this client missed, because it did not keep up or
    /// because another process drove the session; 0 if there is none.
    pub fn shed(&self) -> EventSeq {
        let waiting = self
            .0
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        EventSeq(waiting.shed)
    }
}

impl Queue {
    fn push(&self, frame: Frame) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        // The newest progress is what a live view needs. What had to go is reported, and
        // the client can ask for it again.
        if waiting.frames.len() == QUEUE
            && let Some(oldest) = waiting.frames.pop_front()
        {
            waiting.shed = waiting.shed.max(oldest.seq.0);
        }
        waiting.frames.push_back(frame);
        self.arrived.notify_one();
    }

    fn skip_to(&self, seq: u64) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.shed = waiting.shed.max(seq);
        self.arrived.notify_one();
    }
}

/// Which agent something happens in, and in which turn.
#[derive(Clone, Debug)]
pub(crate) struct Origin {
    pub label: String,
    pub depth: usize,
    pub message: MessageId,
    pub parent: Option<MessageId>,
}

/// Another process has the session. The text says which.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LeaseLost(pub String);

/// Why the conversation could not be stored.
enum Trouble {
    Lost(LeaseLost),
    Store(StoreError),
}

impl From<StoreError> for Trouble {
    fn from(error: StoreError) -> Trouble {
        Trouble::Store(error)
    }
}

/// Where this process stands with the claim on a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Claim {
    /// It has never had it.
    None,
    /// It has it, as far as it knows.
    Held,
    /// It had it, and somebody else took it.
    Lost,
}

/// The stored part of a session.
struct Log {
    store: Store,
    /// This process, as it is named in claims.
    holder: String,
    claim: Claim,
    /// Whether the session has to be read again before it goes on.
    stale: bool,
    /// The rows of events that this process knows of.
    events: u64,
}

pub(crate) struct Record {
    seq: u64,
    /// Which version of the conversation is the current one.
    epoch: u64,
    /// The version of the transcript that was written last, and how much of it.
    written: (u64, usize),
    log: Option<Log>,
    persist_error: Option<String>,
    backlog: VecDeque<Frame>,
    /// Events that no log has. The backlog is the only place to get them from.
    unstored: HashSet<u64>,
    /// The number of the last event that nobody can get any more.
    lost_through: u64,
    watchers: Vec<Weak<Queue>>,
    recording: Option<TrajectoryId>,
    recordings: usize,
    recording_error: Option<String>,
    failed: bool,
    began: Instant,
}

impl Record {
    pub fn new(store: Option<Store>, holder: &str) -> Record {
        Record {
            seq: 0,
            epoch: 1,
            written: (0, 0),
            log: store.map(|store| Log {
                store,
                holder: holder.to_owned(),
                claim: Claim::None,
                stale: false,
                events: 0,
            }),
            persist_error: None,
            backlog: VecDeque::with_capacity(BACKLOG),
            unstored: HashSet::new(),
            lost_through: 0,
            watchers: Vec::new(),
            recording: None,
            recordings: 0,
            recording_error: None,
            failed: false,
            began: Instant::now(),
        }
    }

    // -- events

    /// Numbers an event, stores it, adds it to the recording of the turn and passes it on.
    pub fn take(
        &mut self,
        session: &Session,
        origin: Option<&Origin>,
        event: Event,
    ) -> Result<(), LeaseLost> {
        let ephemeral = event.ephemeral;
        let (event, kept) = self.keep(session, origin, event);
        self.publish(Frame::new(self.seq, ephemeral, event));
        kept
    }

    fn keep(
        &mut self,
        session: &Session,
        origin: Option<&Origin>,
        event: Event,
    ) -> (Masked<Object>, Result<(), LeaseLost>) {
        let secrets = &session.shared.secrets;
        self.seq += 1;
        let mut fields = event.fields;
        fields.insert("type", event.kind);
        if let Some(origin) = origin {
            fields.insert("agent", origin.label.as_str());
            fields.insert("depth", origin.depth);
            if !fields.contains_key("message_id") {
                fields.insert("message_id", origin.message.as_str());
            }
            if let Some(parent) = &origin.parent {
                fields.insert("parent_message_id", parent.as_str());
            }
        }
        fields.insert("seq", self.seq);
        fields.insert("ts", Json::float(clock::now()));
        fields.insert("session", session.id.as_str());
        fields.insert("transcript_epoch", self.epoch);
        if event.ephemeral {
            fields.insert("ephemeral", true);
            return (secrets.mask_object(&fields), Ok(()));
        }
        let mut shown = secrets.mask_object(&fields);
        let kept = self.store(session, &shown);
        if let Some(id) = &self.recording {
            shown = shown.with(secrets.mask_object(&object! {
                "trajectory_id" => id.as_str(), "trace_id" => id.as_str(), "group_id" => session.id.as_str(),
            }));
            self.failed |= event.kind == "error";
            let detail = secrets.mask_object(&event.detail);
            // The particulars may say more about a field than clients are shown, but not
            // rename the event.
            let fixed = [
                "type",
                "seq",
                "ts",
                "session",
                "trajectory_id",
                "trace_id",
                "group_id",
                "agent",
                "depth",
            ];
            let identity = secrets.mask_object(
                &fixed
                    .into_iter()
                    .filter_map(|key| Some((key, shown.get(key)?.clone())))
                    .collect(),
            );
            let recorded = shown.clone().with(detail).with(identity);
            if let Some(trajectories) = &session.shared.trajectories
                && let Err(error) = trajectories.append(id, &recorded)
            {
                self.recording_error = Some(format!("OSError: {error}"));
            }
        }
        (shown, kept)
    }

    fn store(&mut self, session: &Session, event: &Masked<Object>) -> Result<(), LeaseLost> {
        self.unstored.insert(self.seq);
        // A model or a tool can outlast the lease. Discover that before writing
        // even one event behind what the next owner recorded.
        if self.is_lost() {
            return Ok(());
        }
        if let Err(trouble) = self.renew(session) {
            match trouble {
                Trouble::Lost(lost) => return Err(lost),
                Trouble::Store(error) => self.persist_error = Some(describe(&error)),
            }
            return Ok(());
        }
        if let Some(log) = &mut self.log {
            if let Err(error) = log.store.append_event(&session.id, event) {
                self.persist_error = Some(describe(&error));
                return Ok(());
            }
            log.events += 1;
            self.unstored.remove(&self.seq);
        }
        self.write_or_note(session)
    }

    fn publish(&mut self, frame: Frame) {
        if !frame.ephemeral {
            if self.backlog.len() == BACKLOG
                && let Some(evicted) = self.backlog.pop_front()
                && self.unstored.remove(&evicted.seq.0)
            {
                self.lost_through = evicted.seq.0;
            }
            self.backlog.push_back(frame.clone());
        }
        self.watchers.retain(|watcher| match watcher.upgrade() {
            Some(queue) => {
                queue.push(frame.clone());
                true
            }
            None => false,
        });
    }

    // -- the stored conversation

    /// Writes what was added to the conversation since the last time. A conversation that
    /// was replaced becomes a new version; the old one stays as the record of what the
    /// model saw.
    fn write(&mut self, session: &Session) -> Result<(), Trouble> {
        let (version, count) = self.written;
        let (now, total, added) = session.transcript.read(|now, messages| {
            let from = if now == version { count } else { 0 };
            (
                now,
                messages.len(),
                messages[from.min(messages.len())..].to_vec(),
            )
        });
        let replaced = count > 0 && now != version;
        if total == 0 || added.is_empty() {
            return Ok(());
        }
        // Before the write: what is added to a session that another process has moved on
        // would land behind what that process wrote.
        self.renew(session)?;
        if replaced {
            self.epoch += 1;
            self.written = (now, 0);
        }
        if let Some(log) = &self.log {
            let secrets = &session.shared.secrets;
            let rows: Vec<_> = added
                .iter()
                .map(|message| secrets.mask_json(&message.to_json()))
                .collect();
            log.store.append_messages(&session.id, self.epoch, &rows)?;
        }
        self.written = (now, total);
        self.write_row(session)?;
        Ok(())
    }

    /// The same, for whoever goes on even if the database fails. That is reported, and
    /// never stops a turn.
    fn write_or_note(&mut self, session: &Session) -> Result<(), LeaseLost> {
        match self.write(session) {
            Ok(()) => Ok(()),
            Err(Trouble::Lost(lost)) => Err(lost),
            Err(Trouble::Store(error)) => {
                self.persist_error = Some(describe(&error));
                Ok(())
            }
        }
    }

    fn write_row(&self, session: &Session) -> Result<(), StoreError> {
        match &self.log {
            Some(log) => log.store.upsert_session(&session.row()),
            None => Ok(()),
        }
    }

    /// Writes the conversation and the state of a session that no turn advances.
    pub fn save(&mut self, session: &Session) {
        // Without the claim nothing is written, and the owner of the claim knows better.
        let _ = self.write_or_note(session);
    }

    /// Writes the state of the session besides its conversation.
    pub fn save_row(&mut self, session: &Session) {
        if self.is_lost() {
            return;
        }
        if let Err(error) = self.write_row(session) {
            self.persist_error = Some(describe(&error));
        }
    }

    /// Makes sure that the log holds the conversation as the model is about to see it.
    pub fn cover(&mut self, session: &Session) -> Result<(), String> {
        // A session that is being deleted is removed from the log on purpose.
        if self.persist_error.is_some() || !session.is_accepting() || self.log.is_none() {
            return Ok(());
        }
        self.write_or_note(session)
            .map_err(|LeaseLost(text)| format!("LeaseLost: {text}"))?;
        let (Some(log), None) = (&self.log, &self.persist_error) else {
            return Ok(());
        };
        let stored = log
            .store
            .message_count(&session.id, None)
            .map_err(|error| describe(&error))?;
        let shown = session.transcript.len();
        if stored == shown {
            return Ok(());
        }
        Err(format!(
            "InvariantError: model request carries {shown} messages but the durable epoch holds {stored}; a \
             model-visible input bypassed the log"
        ))
    }

    /// Writes what is left of a turn before its end is told. If another process has taken
    /// the session, this is where it shows, and not in the middle of the ending.
    pub fn settle(&mut self, session: &Session) -> Result<(), LeaseLost> {
        if let Err(trouble) = self.renew(session) {
            match trouble {
                Trouble::Lost(lost) => return Err(lost),
                Trouble::Store(error) => self.persist_error = Some(describe(&error)),
            }
        }
        self.write_or_note(session)
    }

    // -- the claim

    /// Before deleting a session, also when a turn is running. Do not reload on top
    /// of an active turn.
    pub fn check_owner(&mut self, session: &Session) -> Result<(), String> {
        let Some(log) = &mut self.log else {
            return Ok(());
        };
        let taken = log
            .store
            .acquire_lease(&session.id, &log.holder, LEASE)
            .map_err(|error| describe(&error))?;
        if !taken {
            return Err(format!(
                "LeaseLost: session {} is held by {}; this process ('{}') will not advance it",
                session.id.as_str(),
                holder(log, session),
                log.holder
            ));
        }
        log.claim = Claim::Held;
        Ok(())
    }

    /// Claims the session for this process, and reads it again if another one has moved it
    /// on in the meantime.
    pub fn claim(&mut self, session: &Session) -> Result<(), String> {
        self.check_owner(session)?;
        if self.log.as_ref().is_some_and(|log| log.stale) || self.is_behind(session, true) {
            self.reload(session)?;
        }
        Ok(())
    }

    /// Claims a session that was just created or found in the database. That this fails
    /// matters only once somebody wants to advance it.
    pub fn claim_quietly(&mut self, session: &Session) {
        let Some(log) = &mut self.log else {
            return;
        };
        let taken = log.store.acquire_lease(&session.id, &log.holder, LEASE);
        if matches!(taken, Ok(true)) {
            log.claim = Claim::Held;
        } else {
            log.stale = true;
        }
    }

    /// Whether this process has the claim, so that it may repair what it finds.
    fn may_repair(&self) -> bool {
        self.log.as_ref().is_none_or(|log| log.claim == Claim::Held)
    }

    /// A delayed approval must not allow a former owner to execute a tool or
    /// append an instruction after another process took over.
    pub fn verify_lease(&mut self, session: &Session) -> Result<(), String> {
        self.renew(session).map_err(|error| match error {
            Trouble::Lost(LeaseLost(lost)) => format!("LeaseLost: {lost}"),
            Trouble::Store(error) => describe(&error),
        })
    }

    fn renew(&mut self, session: &Session) -> Result<(), Trouble> {
        let Some(log) = &mut self.log else {
            return Ok(());
        };
        if log.claim != Claim::Held {
            return Err(Trouble::Lost(LeaseLost(format!(
                "session {} has no active claim",
                session.id.as_str()
            ))));
        }
        if log.store.renew_lease(&session.id, &log.holder, LEASE)? {
            return Ok(());
        }
        // It ran out, for example while a human thought about an approval. That is no loss
        // as long as nobody else has moved the session on.
        if log.store.acquire_lease(&session.id, &log.holder, LEASE)? {
            if !self.is_behind(session, false) {
                return Ok(());
            }
            self.release(session);
        }
        let Some(log) = &mut self.log else {
            return Ok(());
        };
        log.claim = Claim::Lost;
        log.stale = true;
        Err(Trouble::Lost(LeaseLost(format!(
            "session {} lease lost to {} mid-turn; this process ('{}') will stop advancing it",
            session.id.as_str(),
            holder(log, session),
            log.holder
        ))))
    }

    /// Gives the session back, so that another process need not wait for the claim to end.
    pub fn release(&mut self, session: &Session) {
        if let Some(log) = &self.log {
            // If this fails the claim runs out by itself.
            let _ = log.store.release_lease(&session.id, &log.holder);
        }
    }

    /// Events count at a new claim. A lapsed lease may resume mid-turn only
    /// when the transcript has not advanced in another process.
    fn is_behind(&self, session: &Session, events_count: bool) -> bool {
        let Some(log) = &self.log else {
            return false;
        };
        let look = || -> Result<bool, StoreError> {
            let epoch = log.store.transcript_epoch(&session.id)?;
            if epoch != self.epoch {
                return Ok(epoch > self.epoch);
            }
            Ok(log.store.message_count(&session.id, None)? > self.written.1
                || events_count && log.store.last_event(&session.id)?.0 > log.events)
        };
        // A failed check must not be mistaken for evidence that it is safe to write.
        look().unwrap_or(true)
    }

    fn reload(&mut self, session: &Session) -> Result<(), String> {
        let seen = self.seq;
        let known = self.log.as_ref().map_or(0, |log| log.events);
        if let Some(log) = &mut self.log {
            log.stale = true;
        }
        if let Err(error) = self.restore(session).and_then(|found| {
            found
                .then_some(())
                .ok_or_else(|| "session deleted during restore".to_owned())
        }) {
            if let Some(log) = &mut self.log {
                log.claim = Claim::None;
            }
            self.release(session);
            return Err(error);
        }
        let Some(log) = &mut self.log else {
            return Ok(());
        };
        log.stale = false;
        if self.seq > seen || log.events > known {
            // What the other process stored never went through these queues, and the next
            // event would carry their clients past it. The numbers do not show that by
            // themselves: this process may have used more of them, for progress.
            self.seq = self.seq.max(seen + 1);
            for watcher in self.watchers.iter().filter_map(Weak::upgrade) {
                watcher.skip_to(self.seq);
            }
        }
        Ok(())
    }

    /// Takes the session over as it is stored, and closes what a process that is gone has
    /// left open. Only with the claim: to anybody else, a call that is still running looks
    /// like one that never ended. False if the database does not have the session.
    pub fn restore(&mut self, session: &Session) -> Result<bool, String> {
        let text = |error: StoreError| describe(&error);
        let Some(log) = &mut self.log else {
            return Ok(false);
        };
        let store = log.store.clone();
        let Some(row) = store.load_session(&session.id).map_err(text)? else {
            return Ok(false);
        };
        let messages = store.load_messages(&session.id, None).map_err(text)?;
        let head = store.last_event(&session.id).map_err(text)?.0;
        let window = RowOrdinal(head.saturating_sub(CATCH_UP + 1));
        let recent = store.load_events(&session.id, window, None).map_err(text)?;
        let epoch = store.transcript_epoch(&session.id).map_err(text)?;
        let count = session.adopt(&row, messages)?;
        log.events = head;
        self.epoch = epoch.max(1);
        self.written = (session.transcript.read(|version, _| version), count);
        // Progress uses up numbers and is not stored, so they run ahead of the rows.
        // Starting again from the rows would give out numbers that clients have seen.
        let newest = recent.events.iter().filter_map(number).max().unwrap_or(0);
        self.seq = self.seq.max(head).max(newest);
        if self.may_repair() {
            if let Err(error) = session.shared.journal.mark_unknown(&session.id) {
                session.shared.problems.report(format!(
                    "started actions were not marked as unknown: {error}"
                ));
            }
            let parked = session.expire_approvals(&store).map_err(text)?;
            if session.close_open_turn(&parked)
                && let Err(trouble) = self.write(session)
            {
                return Err(match trouble {
                    Trouble::Lost(LeaseLost(lost)) => format!("LeaseLost: {lost}"),
                    Trouble::Store(error) => text(error),
                });
            }
        }
        Ok(true)
    }

    /// Cuts the session off from its log, because it is being deleted. A turn that is still
    /// ending would write it anew.
    pub fn detach(&mut self) {
        self.log = None;
    }

    // -- the recording of a turn

    /// Begins the recording of a turn.
    pub fn begin(&mut self, session: &Session, run_index: u64, input: &str, metadata: &Object) {
        self.failed = false;
        self.recording_error = None;
        self.began = Instant::now();
        let Some(trajectories) = &session.shared.trajectories else {
            return;
        };
        let secrets = &session.shared.secrets;
        let started = trajectories.start(Start {
            session: &session.id,
            owner: &session.owner,
            run_index,
            input: &secrets.mask(input),
            metadata: &secrets.mask_object(metadata),
        });
        match started {
            Ok(id) => {
                self.recording = Some(id);
                self.recordings += 1;
            }
            Err(error) => self.recording_error = Some(format!("OSError: {error}")),
        }
    }

    /// Whether the turn is being recorded.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Whether an error was reported during the turn.
    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// Tells how the turn ended, exactly once, and ends its recording. An answer that could
    /// not be stored because another process has the session is told as an error.
    pub fn end(
        &mut self,
        session: &Session,
        mut status: &str,
        mut terminal: Event,
        output: Option<&str>,
        mut error: Option<String>,
    ) -> Result<(), LeaseLost> {
        let secrets = &session.shared.secrets;
        let settled = self.settle(session);
        if let (Err(LeaseLost(lost)), "done") = (&settled, terminal.kind) {
            let text = format!("LeaseLost: {lost}");
            terminal = Event::new("error", object! {"error" => text.as_str()});
            status = "error";
            error = Some(text);
        }
        let Some(id) = self.recording.clone() else {
            let kept = !self.is_lost() && self.persist_error.is_none();
            let terminal = terminal
                .with("trajectory_id", Json::Null)
                .with("trajectory_status", "disabled")
                .with("trajectory_recording_error", self.recording_error.clone())
                .with("state_persisted", kept)
                .with("persist_error", self.persist_error.clone());
            self.take(session, None, terminal)?;
            self.save_row(session);
            return settled;
        };
        let duration_ms = self.began.elapsed().as_secs_f64() * 1000.0;
        let rounded = Json::float(ml_protocol::text::round3(duration_ms));
        let end = object! {"status" => status, "duration_ms" => rounded.clone()};
        let first = self.take(session, None, Event::new("trajectory_end", end));
        let terminal = terminal
            .with("trajectory_id", id.as_str())
            .with("trace_id", id.as_str())
            .with("group_id", session.id.as_str())
            .with("trajectory_status", status)
            .with("duration_ms", rounded);
        let (event, second) = self.keep(session, None, terminal);
        if let Some(trajectories) = &session.shared.trajectories {
            let finished = trajectories.finish(
                &id,
                End {
                    status,
                    output: output.map(|text| secrets.mask(text)).as_ref(),
                    error: error.map(|text| secrets.mask(&text)).as_ref(),
                    duration_ms,
                },
            );
            if let Err(error) = finished {
                self.recording_error = Some(format!("OSError: {error}"));
            }
        }
        self.recording = None;
        let outcome = secrets.mask_object(&object! {
            "trajectory_persisted" => self.recording_error.is_none(),
            "trajectory_recording_error" => self.recording_error.clone(),
        });
        self.publish(Frame::new(self.seq, false, event.with(outcome)));
        self.save_row(session);
        settled.and(first).and(second)
    }

    fn is_lost(&self) -> bool {
        self.log
            .as_ref()
            .is_some_and(|log| log.claim == Claim::Lost)
    }

    // -- clients

    /// Connects a client. With `replay` it first gets the events of the backlog.
    pub fn watch(&mut self, replay: bool) -> Watcher {
        let queue = Queue::default();
        if replay {
            for frame in &self.backlog {
                queue.push(frame.clone());
            }
        }
        let queue = Arc::new(queue);
        self.watchers.push(Arc::downgrade(&queue));
        Watcher(queue)
    }

    /// Adds what is only in the backlog to the stored events after `cursor`.
    fn complete(&self, cursor: u64, read: Read) -> CaughtUp {
        let Read { mut rows, newest } = read;
        if cursor > self.seq.max(newest) {
            return CaughtUp {
                events: Vec::new(),
                gap: Some("cursor_ahead"),
            };
        }
        let mut expired = self.lost_through > cursor;
        // One row more than the window was read: if even that one is newer than the
        // cursor, there are events that the client is not going to get.
        if rows.len() as u64 > CATCH_UP {
            expired |= rows
                .first()
                .and_then(number)
                .is_some_and(|seq| seq > cursor);
            rows.remove(0);
        }
        let mut events: Vec<Arc<Object>> = rows
            .into_iter()
            .filter(|event| number(event).is_some_and(|seq| seq > cursor))
            .map(Arc::new)
            .collect();
        // An event whose write failed is in the backlog only. The client has it in its
        // queue as well, but the newer rows here would carry it past it.
        let stored: HashSet<u64> = events.iter().filter_map(|event| number(event)).collect();
        let missing = self.backlog.iter().filter(|frame| {
            frame.seq.0 > cursor && frame.seq.0 < newest && !stored.contains(&frame.seq.0)
        });
        events.extend(missing.map(|frame| frame.event.clone()));
        events.sort_by_key(|event| number(event));
        CaughtUp {
            events,
            gap: expired.then_some("cursor_expired"),
        }
    }

    /// The fields of [`Session::info`](crate::Session::info) that are known here.
    pub fn describe(&self) -> Object {
        object! {
            "subscribers" => self.watchers.iter().filter(|watcher| watcher.strong_count() > 0).count(),
            "active_trajectory_id" => self.recording.as_ref().map(TrajectoryId::as_str),
            "trajectory_count" => self.recordings,
            "trajectory_recording_error" => self.recording_error.clone(),
        }
    }

    /// What went wrong with the database, if anything did.
    pub fn persist_error(&self) -> Option<String> {
        self.persist_error.clone()
    }

    /// Which version of the conversation is the current one.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
}

/// What a client that was away gets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaughtUp {
    /// The events after its cursor.
    pub events: Vec<Arc<Object>>,
    /// Why they may not be all, if so. `cursor_ahead`: the client has numbers that nobody
    /// gave out, so it has to start over. `cursor_expired`: some events are gone.
    pub gap: Option<&'static str>,
}

/// The newest rows of the log.
#[derive(Default)]
struct Read {
    rows: Vec<Object>,
    newest: u64,
}

impl Read {
    /// The position in the database counts rows. The cursor in the stream counts
    /// ephemeral events too, and cannot be used as a row number.
    fn window(head: RowOrdinal) -> (RowOrdinal, usize) {
        (
            RowOrdinal(head.0.saturating_sub(CATCH_UP + 1)),
            CATCH_UP as usize + 1,
        )
    }

    fn new(rows: Vec<Object>) -> Self {
        let newest = rows.iter().filter_map(number).max().unwrap_or(0);
        Read { rows, newest }
    }
}

impl Session {
    /// The events after `cursor`. Connect first and then call this, so that nothing falls
    /// between the two; what comes twice has the same number.
    pub fn catch_up(&self, cursor: EventSeq) -> Result<CaughtUp, StoreError> {
        if cursor.0 == 0 {
            return Ok(CaughtUp::default());
        }
        // Without the lock: this can take a while, and the turn should go on.
        let store = self.record().log.as_ref().map(|log| log.store.clone());
        let mut read = Read::default();
        if let Some(store) = store {
            let (after, limit) = Read::window(store.last_event(&self.id)?);
            read = Read::new(store.load_events(&self.id, after, Some(limit))?.events);
        }
        Ok(self.record().complete(cursor.0, read))
    }
}

#[test]
fn a_reconnecting_stream_meets_the_live_queue_without_a_gap_or_duplicate() {
    use ml_contracts::{Expect, fixture};
    use ml_protocol::Secrets;

    // Keep the rows here so we can publish at the exact point between observing
    // the head and reading the window. The HTTP tests replay the header spellings.
    let contract = fixture("event-catchup");
    let mut checked = 0;
    for case in contract.list("cases") {
        let name = case.text("name");
        if name.starts_with("header-") {
            continue;
        }
        let cursor: u64 = case.text("header").parse().unwrap();
        let mut record = Record::new(None, "replay");
        let mut rows = Vec::new();
        let secrets = Secrets::default();
        let emit = |record: &mut Record, rows: &mut Vec<Object>, ephemeral: bool| {
            record.seq += 1;
            let kind = if ephemeral {
                "assistant_delta"
            } else {
                "status"
            };
            let event = object! {"type" => kind, "seq" => record.seq};
            if !ephemeral {
                if case.flag("null") {
                    record.unstored.insert(record.seq);
                } else {
                    rows.push(event.clone());
                }
            }
            record.publish(Frame::new(
                record.seq,
                ephemeral,
                secrets.mask_object(&event),
            ));
        };
        for _ in 0..case.number("count") {
            for _ in 0..case.number("ephemeral") {
                emit(&mut record, &mut rows, true);
            }
            emit(&mut record, &mut rows, false);
        }
        assert_eq!(rows.len(), case.number("physical_head"), "{name}");
        let watcher = record.watch(true);
        let read = if case.flag("null") {
            assert!(case.list("reads").is_empty(), "{name}");
            Read::default()
        } else {
            let (after, limit) = Read::window(RowOrdinal(rows.len() as u64));
            let expected = &case.list("reads")[0];
            assert_eq!(after.0.to_string(), expected.text("after"), "{name}");
            assert_eq!(limit, expected.number("limit"), "{name}");
            if case.flag("boundary") {
                emit(&mut record, &mut rows, false);
            }
            Read::new(
                rows.into_iter()
                    .skip(after.0 as usize)
                    .take(limit)
                    .collect(),
            )
        };
        let caught = record.complete(cursor, read);
        let resets: Json = caught
            .gap
            .into_iter()
            .map(|reason| {
                Json::from(
                    object! {"type" => "stream_reset", "reason" => reason, "after_events" => 0},
                )
            })
            .collect();
        assert_eq!(&resets, case.at("resets"), "{name}");
        let mut ids: Vec<u64> = caught
            .events
            .iter()
            .map(|event| number(event).unwrap())
            .collect();
        while let Some(frame) = watcher.next(Duration::ZERO) {
            if frame.seq.0 > ids.last().copied().unwrap_or(cursor) {
                ids.push(frame.seq.0);
            }
        }
        drop(watcher);
        let ids: Json = ids.into_iter().map(Json::from).collect();
        assert_eq!(&ids, case.at("ids"), "{name}");
        assert_eq!(record.seq as usize, case.number("live_sequence"), "{name}");
        assert_eq!(
            record.describe().number("subscribers"),
            case.number("subscribers_after"),
            "{name}"
        );
        checked += 1;
    }
    assert_eq!(checked, 5);
}

fn number(event: &Object) -> Option<u64> {
    event.get("seq")?.as_u64()
}

fn holder(log: &Log, session: &Session) -> String {
    match log.store.lease_holder(&session.id) {
        Ok(Some(holder)) => format!("'{holder}'"),
        _ => "None".to_owned(),
    }
}

fn describe(error: &StoreError) -> String {
    format!("StoreError: {error}")
}
