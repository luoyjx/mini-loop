//! Which tool calls were started, and what became of them.
//!
//! A call that is recorded as done is never run again; its recorded result is the answer.
//! A call that was under way when a process died is `unknown`, never `failed`: that would
//! be an invitation to repeat something that may have happened.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use ml_protocol::{ActionId, Masked, MessageId, SessionId, clock, text};

use crate::sqlite::{self, Connection, Row};
use crate::state::{Store, StoreError};

/// The most characters of a result that are recorded, with the note that it was cut.
const RESULT_LIMIT: usize = 4_000;
/// How many results are kept in memory. Because each is short, this bounds their size too.
const RESULTS_IN_MEMORY: usize = 512;
/// Stands where a result was that is no longer kept in memory.
const RELEASED: &str = "[result released; the action completed and was not re-run]";
/// From how many actions on the operator hears that the journal in memory keeps growing.
const MANY_ACTIONS: usize = 50_000;

/// Where an action stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// It was started.
    Started,
    /// It ended with a result.
    Completed,
    /// It ended with an error.
    Failed,
    /// It was not allowed.
    Denied,
    /// It was stopped.
    Cancelled,
    /// It was started by a process that is gone.
    Unknown,
}

impl Status {
    const ALL: [Status; 6] = [
        Status::Started,
        Status::Completed,
        Status::Failed,
        Status::Denied,
        Status::Cancelled,
        Status::Unknown,
    ];

    /// The name under which it is stored.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Started => "started",
            Status::Completed => "completed",
            Status::Failed => "failed",
            Status::Denied => "denied",
            Status::Cancelled => "cancelled",
            Status::Unknown => "unknown",
        }
    }
}

/// One action as it is recorded.
#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// The key by which a replay is recognized.
    pub id: ActionId,
    /// The session.
    pub session: SessionId,
    /// The input that started its turn.
    pub message: MessageId,
    /// The call.
    pub tool_use_id: String,
    /// The tool.
    pub tool_name: String,
    /// The hash of the arguments.
    pub input_hash: String,
    /// Where it stands.
    pub status: Status,
    /// What the model was told.
    pub result: Option<String>,
    /// When it was started.
    pub created_at: f64,
    /// When it ended.
    pub completed_at: Option<f64>,
}

impl Action {
    fn started(call: Call<'_>) -> Action {
        Action {
            id: call.id.clone(),
            session: call.session.clone(),
            message: call.message.clone(),
            tool_use_id: call.tool_use_id.to_owned(),
            tool_name: call.tool_name.to_owned(),
            input_hash: call.input_hash.to_owned(),
            status: Status::Started,
            result: None,
            created_at: clock::now(),
            completed_at: None,
        }
    }

    /// The record itself, if it is one of this very call.
    fn of(self, call: Call<'_>) -> Result<Action, JournalError> {
        let same = self.session == *call.session
            && self.message == *call.message
            && self.tool_use_id == call.tool_use_id
            && self.tool_name == call.tool_name
            && self.input_hash == call.input_hash;
        if same {
            Ok(self)
        } else {
            Err(JournalError::Conflict(self.id))
        }
    }
}

/// Why the journal refused.
#[derive(Debug)]
pub enum JournalError {
    /// The same action with another payload. It must not run.
    Conflict(ActionId),
    /// The action was never started.
    NotStarted(ActionId),
    /// The database failed.
    Store(StoreError),
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JournalError::Conflict(id) => {
                write!(f, "action {id} was replayed with a different payload")
            }
            JournalError::NotStarted(id) => write!(f, "action {id} was not started"),
            JournalError::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for JournalError {}

impl From<StoreError> for JournalError {
    fn from(error: StoreError) -> JournalError {
        JournalError::Store(error)
    }
}

impl From<sqlite::Error> for JournalError {
    fn from(error: sqlite::Error) -> JournalError {
        JournalError::Store(error.into())
    }
}

/// The call that is about to run.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    /// The key of the action, as `ml_policy::fingerprint::action_id` makes it.
    pub id: &'a ActionId,
    /// The session.
    pub session: &'a SessionId,
    /// The input that started the turn.
    pub message: &'a MessageId,
    /// The id that the model gave the call.
    pub tool_use_id: &'a str,
    /// The tool.
    pub tool_name: &'a str,
    /// The hash of the arguments.
    pub input_hash: &'a str,
}

/// The journal of a database, or of this process if there is none.
#[derive(Debug)]
pub struct Journal(Backing);

#[derive(Debug)]
enum Backing {
    Memory(Mutex<Memory>),
    Database(Store),
}

#[derive(Debug, Default)]
struct Memory {
    actions: HashMap<ActionId, Action>,
    /// The actions that ended and whose results are kept, oldest first.
    ended: VecDeque<ActionId>,
    released: usize,
}

impl Journal {
    /// Keeps the journal in memory. It ends with the process.
    pub fn in_memory() -> Journal {
        Journal(Backing::Memory(Mutex::default()))
    }

    /// Keeps the journal in the database.
    pub fn durable(store: Store) -> Journal {
        Journal(Backing::Database(store))
    }

    /// Records that a call is about to run. `None` if nothing was known about it: the caller
    /// has started it and may run it. Otherwise returns what is on record, and the caller
    /// must not simply run it. That holds for [`Status::Started`] too: whoever started the
    /// call may still be at it, or may have died after it took effect.
    pub fn begin(&self, call: Call<'_>) -> Result<Option<Action>, JournalError> {
        match &self.0 {
            Backing::Memory(memory) => {
                let mut memory = lock(memory);
                if let Some(known) = memory.actions.get(call.id) {
                    return known.clone().of(call).map(Some);
                }
                memory
                    .actions
                    .insert(call.id.clone(), Action::started(call));
            }
            Backing::Database(store) => {
                let connection = store.connection();
                // Looks and writes in one transaction. Between two, somebody else could
                // start the same call.
                let transaction = connection.begin()?;
                if let Some(known) = read(&connection, call.id)? {
                    return known.of(call).map(Some);
                }
                connection.execute(
                    "INSERT INTO actions (action_id, session_id, message_id, tool_use_id, \
                     tool_name, input_hash, status, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    &[
                        call.id.as_str().into(),
                        call.session.as_str().into(),
                        call.message.as_str().into(),
                        call.tool_use_id.into(),
                        call.tool_name.into(),
                        call.input_hash.into(),
                        Status::Started.as_str().into(),
                        clock::now().into(),
                    ],
                )?;
                transaction.commit()?;
            }
        }
        Ok(None)
    }

    /// Records how a started action ended. One that has ended stays as it is, and
    /// [`Status::Started`] is no end: it changes nothing.
    pub fn finish(
        &self,
        id: &ActionId,
        status: Status,
        result: Option<&Masked<String>>,
    ) -> Result<Action, JournalError> {
        self.settle(id, Status::Started, status, result)
    }

    /// Records what was found out about an `unknown` action. Any other stays as it is, and
    /// neither [`Status::Unknown`] nor [`Status::Started`] is a finding: they change nothing.
    pub fn reconcile(
        &self,
        id: &ActionId,
        status: Status,
        result: &Masked<String>,
    ) -> Result<Action, JournalError> {
        self.settle(id, Status::Unknown, status, Some(result))
    }

    /// Moves an action out of the status `from`, if it has it, and never back to the start.
    fn settle(
        &self,
        id: &ActionId,
        from: Status,
        to: Status,
        result: Option<&Masked<String>>,
    ) -> Result<Action, JournalError> {
        let stays = |action: &Action| action.status != from || to == from || to == Status::Started;
        let settled = |action: Action| Action {
            status: to,
            result: result.map(|result| shortened(result)),
            completed_at: Some(clock::now()),
            ..action
        };
        let not_started = || JournalError::NotStarted(id.clone());
        match &self.0 {
            Backing::Memory(memory) => {
                let mut memory = lock(memory);
                let known = memory.actions.get(id).ok_or_else(not_started)?.clone();
                if stays(&known) {
                    return Ok(known);
                }
                let action = settled(known);
                memory.keep(action.clone());
                Ok(action)
            }
            Backing::Database(store) => {
                let connection = store.connection();
                let transaction = connection.begin()?;
                let known = read(&connection, id)?.ok_or_else(not_started)?;
                if stays(&known) {
                    return Ok(known);
                }
                let action = settled(known);
                connection.execute(
                    "UPDATE actions SET status = ?2, result = ?3, completed_at = ?4 \
                     WHERE action_id = ?1",
                    &[
                        id.as_str().into(),
                        action.status.as_str().into(),
                        action.result.as_ref().into(),
                        action.completed_at.into(),
                    ],
                )?;
                transaction.commit()?;
                Ok(action)
            }
        }
    }

    /// Marks the calls of a session that were started and never ended as unknown, and
    /// returns them. Only for whoever has just claimed the session, only for this one, and
    /// before it runs a call there: whoever started these is then gone or has lost the
    /// session. At any other time, a call that is still running looks the same.
    ///
    /// A journal in memory has no calls of another process, so nothing changes there.
    pub fn mark_unknown(&self, session: &SessionId) -> Result<Vec<ActionId>, JournalError> {
        let mut ids = Vec::new();
        let Backing::Database(store) = &self.0 else {
            return Ok(ids);
        };
        let connection = store.connection();
        let transaction = connection.begin()?;
        let started = "session_id = ?1 AND status = 'started'";
        let mut rows = connection.prepare(&format!(
            "SELECT action_id FROM actions WHERE {started} ORDER BY rowid"
        ))?;
        rows.bind(&[session.as_str().into()])?;
        while let Some(row) = rows.step()? {
            ids.push(ActionId::new(row.text(0)?));
        }
        connection.execute(
            &format!("UPDATE actions SET status = 'unknown' WHERE {started}"),
            &[session.as_str().into()],
        )?;
        transaction.commit()?;
        Ok(ids)
    }

    /// The record of an action.
    pub fn get(&self, id: &ActionId) -> Result<Option<Action>, JournalError> {
        match &self.0 {
            Backing::Memory(memory) => Ok(lock(memory).actions.get(id).cloned()),
            Backing::Database(store) => Ok(read(&store.connection(), id)?),
        }
    }

    /// What the operator should know about the size of the journal. Always empty for a
    /// database.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Backing::Memory(memory) = &self.0 {
            let memory = lock(memory);
            if memory.released > 0 {
                problems.push(format!(
                    "the action journal released {} results to keep at most \
                     {RESULTS_IN_MEMORY}; it still knows that the actions ran",
                    memory.released
                ));
            }
            if memory.actions.len() > MANY_ACTIONS {
                problems.push(format!(
                    "the action journal holds {} actions in memory. None is dropped, because \
                     an action that it does not know runs again",
                    text::commas(memory.actions.len() as u64)
                ));
            }
        }
        problems
    }
}

impl Memory {
    /// Keeps an action that ended, and releases the oldest result if there are too many.
    fn keep(&mut self, action: Action) {
        // One that was unknown has ended before.
        self.ended.retain(|id| *id != action.id);
        self.ended.push_back(action.id.clone());
        self.actions.insert(action.id.clone(), action);
        if self.ended.len() <= RESULTS_IN_MEMORY {
            return;
        }
        let oldest = self.ended.pop_front();
        let oldest = oldest.and_then(|id| self.actions.get_mut(&id));
        if let Some(result) = oldest.and_then(|action| action.result.as_mut()) {
            RELEASED.clone_into(result);
            self.released += 1;
        }
    }
}

fn lock(memory: &Mutex<Memory>) -> MutexGuard<'_, Memory> {
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

fn read(connection: &Connection, id: &ActionId) -> Result<Option<Action>, StoreError> {
    let mut rows = connection.prepare(
        "SELECT session_id, message_id, tool_use_id, tool_name, input_hash, status, result, \
         created_at, completed_at FROM actions WHERE action_id = ?1",
    )?;
    rows.bind(&[id.as_str().into()])?;
    let Some(row) = rows.step()? else {
        return Ok(None);
    };
    let status = row.text(5)?;
    let known = Status::ALL
        .into_iter()
        .find(|known| known.as_str() == status);
    let status = known.ok_or_else(|| {
        // Whether it may run is written in the status, so guessing is out of the question.
        StoreError::Unusable(format!(
            "action {id} has the status {status:?}, which this program does not know"
        ))
    })?;
    Ok(Some(Action {
        id: id.clone(),
        session: SessionId::new(row.text(0)?),
        message: MessageId::new(row.text(1)?),
        tool_use_id: row.text(2)?,
        tool_name: row.text(3)?,
        input_hash: row.text(4)?,
        status,
        result: row.optional(6, Row::text).transpose()?,
        created_at: row.real(7),
        completed_at: row.optional(8, Row::real),
    }))
}

/// The result as it is recorded: whole, or its beginning with a note about its length.
fn shortened(result: &str) -> String {
    let length = text::len(result);
    if length <= RESULT_LIMIT {
        return result.to_owned();
    }
    let note = format!("\n[action result truncated; original_chars={length}]");
    text::head(result, RESULT_LIMIT - note.len()).to_owned() + &note
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::thread;
    use std::time::Duration;

    use ml_protocol::Secrets;

    use super::*;
    use crate::support::Scratch;

    fn masked(text: &str) -> Masked<String> {
        Secrets::default().mask(text)
    }

    fn id(name: &str) -> ActionId {
        ActionId::new(name)
    }

    fn begin(
        journal: &Journal,
        name: &str,
        session: &str,
        input: &str,
    ) -> Result<Option<Action>, JournalError> {
        journal.begin(Call {
            id: &id(name),
            session: &SessionId::new(session),
            message: &MessageId::new("m"),
            tool_use_id: "u",
            tool_name: "bash",
            input_hash: input,
        })
    }

    /// Starts a call that nobody has started before, and returns its record.
    fn start(journal: &Journal, name: &str) -> Action {
        assert_eq!(begin(journal, name, "s", "hash").unwrap(), None, "{name}");
        journal.get(&id(name)).unwrap().unwrap()
    }

    /// Runs a test with both backings, which have the same rules.
    fn with_both(test: impl Fn(Journal)) {
        test(Journal::in_memory());
        let scratch = Scratch::new();
        test(Journal::durable(
            Store::open(&scratch.join("state.db")).unwrap(),
        ));
    }

    #[test]
    fn a_result_is_recorded_whole_up_to_the_limit() {
        with_both(|journal| {
            for (length, extra) in [(0, 0), (3_999, 0), (4_000, 0), (4_001, 1), (123_456, 1)] {
                let name = format!("a{length}");
                start(&journal, &name);
                let text = "é😀x\0".chars().cycle().take(length).collect::<String>();
                let result = masked(&text);
                let ended = journal.finish(&id(&name), Status::Failed, Some(&result));
                let recorded = ended.unwrap().result.unwrap();
                assert_eq!(text::len(&recorded), length.min(4_000));
                let note = format!("\n[action result truncated; original_chars={length}]");
                let kept = recorded.strip_suffix(&note);
                assert_eq!(kept.is_some(), extra == 1);
                assert!(text.starts_with(kept.unwrap_or(&recorded)));
                let read = journal.get(&id(&name)).unwrap().unwrap();
                assert_eq!(read.result, Some(recorded));
            }
        });
    }

    #[test]
    fn only_what_was_started_can_end_and_only_the_unknown_can_be_cleared_up() {
        let ends = [
            Status::Completed,
            Status::Failed,
            Status::Denied,
            Status::Cancelled,
            Status::Unknown,
        ];
        with_both(|journal| {
            for before in Status::ALL {
                for after in Status::ALL {
                    let name = format!("{before:?} {after:?}");
                    let action = id(&name);
                    let [first, second] = ["first", "second"].map(masked);
                    let not_started = journal.finish(&action, after, None);
                    assert!(
                        matches!(not_started, Err(JournalError::NotStarted(of)) if of == action)
                    );
                    let not_started = journal.reconcile(&action, after, &second);
                    assert!(matches!(not_started, Err(JournalError::NotStarted(_))));

                    let started = start(&journal, &name);
                    assert_eq!((started.status, &started.result), (Status::Started, &None));
                    let known = if before == Status::Started {
                        started
                    } else {
                        journal.finish(&action, before, Some(&first)).unwrap()
                    };
                    assert_eq!(known.status, before);

                    let cleared = journal.reconcile(&action, after, &second).unwrap();
                    let moves =
                        before == Status::Unknown && after != before && ends.contains(&after);
                    if moves {
                        assert_eq!(cleared.status, after);
                        assert_eq!(cleared.result.as_deref(), Some("second"));
                        assert!(cleared.completed_at >= known.completed_at);
                    } else {
                        assert_eq!(cleared, known, "{name}");
                    }
                    let ended = journal.finish(&action, after, Some(&second)).unwrap();
                    if before == Status::Started && ends.contains(&after) {
                        assert_eq!(ended.status, after);
                        assert_eq!(ended.created_at, known.created_at);
                    } else {
                        assert_eq!(ended, cleared, "{name}");
                    }
                    assert_eq!(journal.get(&action).unwrap(), Some(ended));
                }
            }
        });
    }

    #[test]
    fn every_part_of_a_call_binds_the_record() {
        with_both(|journal| {
            let (a, s, m) = (id("a"), SessionId::new("s"), MessageId::new("m"));
            let call = Call {
                id: &a,
                session: &s,
                message: &m,
                tool_use_id: "u",
                tool_name: "bash",
                input_hash: "hash",
            };
            assert_eq!(journal.begin(call).unwrap(), None);
            let first = journal.get(&a).unwrap();
            assert_eq!(first.as_ref().unwrap().status, Status::Started);
            assert_eq!(
                journal.begin(call).unwrap(),
                first,
                "whoever asks again is told that it was started"
            );
            for other in [
                Call {
                    session: &SessionId::new("x"),
                    ..call
                },
                Call {
                    message: &MessageId::new("x"),
                    ..call
                },
                Call {
                    tool_use_id: "x",
                    ..call
                },
                Call {
                    tool_name: "x",
                    ..call
                },
                Call {
                    input_hash: "x",
                    ..call
                },
            ] {
                let refused = journal.begin(other).unwrap_err();
                assert!(matches!(&refused, JournalError::Conflict(of) if *of == a));
            }
            assert_eq!(journal.get(&a).unwrap(), first);
        });
    }

    #[test]
    fn what_a_gone_process_left_is_unknown_and_nothing_else() {
        with_both(|journal| {
            for (name, session) in [("c", "s"), ("b", "s"), ("a", "s"), ("d", "other")] {
                begin(&journal, name, session, "hash").unwrap();
            }
            journal.finish(&id("b"), Status::Completed, None).unwrap();
            let left = journal.mark_unknown(&SessionId::new("s")).unwrap();
            let record = |name| journal.get(&id(name)).unwrap().unwrap();
            let (ids, status) = match journal.0 {
                Backing::Database(_) => (vec![id("c"), id("a")], Status::Unknown),
                // This process started them, and it is not gone.
                Backing::Memory(_) => (Vec::new(), Status::Started),
            };
            assert_eq!(left, ids, "in the order in which they were started");
            assert_eq!([record("a").status, record("c").status], [status; 2]);
            assert_eq!(record("a").completed_at, None);
            assert_eq!(record("b").status, Status::Completed);
            assert_eq!(record("d").status, Status::Started);
            let again = journal.mark_unknown(&SessionId::new("s")).unwrap();
            assert!(again.is_empty());
        });
    }

    #[test]
    fn a_call_that_could_not_be_recorded_was_not_started() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let store = Store::open(&path).unwrap();
        let journal = Journal::durable(store.clone());
        let refused = |reason: &str| {
            let long = "x".repeat(20_000);
            let error = begin(&journal, "a", "s", &long).unwrap_err();
            assert!(matches!(error, JournalError::Store(StoreError::Sqlite(why)) if why == reason));
        };
        let other = Store::open(&path).unwrap();
        {
            let connection = other.connection();
            let _lock = connection.begin().unwrap();
            store.connection().wait_for_locks(Duration::ZERO).unwrap();
            refused("database is locked");
        }
        let pages = store.connection().number("PRAGMA page_count", &[]).unwrap();
        let limit = |pages: i64| {
            let limit = format!("PRAGMA max_page_count = {pages}");
            store.connection().execute(&limit, &[]).unwrap();
        };
        limit(pages + 1);
        refused("database or disk is full");
        limit(1_000_000);
        for known in [&journal, &Journal::durable(other)] {
            assert_eq!(known.get(&id("a")).unwrap(), None);
        }
        start(&journal, "a");
    }

    #[test]
    fn the_oldest_results_make_room_in_memory_and_the_actions_stay() {
        let journal = Journal::in_memory();
        let name = |at: usize| format!("a{at}");
        let result = |at| journal.get(&id(&name(at))).unwrap().unwrap().result;
        let end = |at: usize, status, text: Option<&str>| {
            start(&journal, &name(at));
            let text = text.map(masked);
            journal
                .finish(&id(&name(at)), status, text.as_ref())
                .unwrap()
        };
        start(&journal, "running");
        // One without a result, one that is unknown, and then as many as fit.
        end(0, Status::Cancelled, None);
        end(1, Status::Unknown, Some("lost"));
        for at in 2..512 {
            end(at, Status::Completed, Some("kept"));
        }
        assert_eq!(result(1).as_deref(), Some("lost"));
        assert!(journal.problems().is_empty());

        // The first to go has nothing to release.
        end(512, Status::Completed, Some("kept"));
        assert_eq!((result(0), result(1).as_deref()), (None, Some("lost")));
        assert!(journal.problems().is_empty());

        // What is found out about an action makes it the newest.
        let found = masked("found");
        journal
            .reconcile(&id("a1"), Status::Completed, &found)
            .unwrap();
        for at in 513..1_023 {
            assert_eq!(result(at - 511).as_deref(), Some("kept"), "{at}");
            end(at, Status::Completed, Some("kept"));
            assert_eq!(result(at - 511).as_deref(), Some(RELEASED), "{at}");
        }
        assert_eq!(result(1).as_deref(), Some("found"));
        let running = journal.get(&id("running")).unwrap().unwrap();
        assert_eq!(running.status, Status::Started);
        let [problem] = &journal.problems()[..] else {
            panic!("{:?}", journal.problems());
        };
        assert!(problem.contains("released 510 results"), "{problem}");
        // The record still says that it ran.
        let replayed = begin(&journal, "a2", "s", "hash").unwrap().unwrap();
        assert_eq!(replayed.status, Status::Completed);
    }

    #[test]
    fn a_journal_that_keeps_growing_says_so() {
        let journal = Journal::in_memory();
        for at in 0..MANY_ACTIONS {
            begin(&journal, &at.to_string(), "s", "hash").unwrap();
        }
        assert!(journal.problems().is_empty());
        begin(&journal, "one more", "s", "hash").unwrap();
        let problems = journal.problems();
        assert!(problems[0].contains("holds 50,001 actions"), "{problems:?}");
    }

    #[test]
    fn what_another_runtime_stored_with_an_action_stays() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        let journal = Journal::durable(store.clone());
        start(&journal, "a");
        let change = |change: &str| {
            let update = format!("UPDATE actions SET {change}");
            store.connection().execute(&update, &[]).unwrap();
        };
        change("workflow_run_id = 'run'");
        journal.finish(&id("a"), Status::Completed, None).unwrap();
        let kept = "SELECT COUNT(*) FROM actions WHERE workflow_run_id = 'run'";
        assert_eq!(store.connection().number(kept, &[]).unwrap(), 1);

        change("status = 'paused'");
        for refused in [
            begin(&journal, "a", "s", "hash"),
            journal.finish(&id("a"), Status::Failed, None).map(Some),
            journal
                .reconcile(&id("a"), Status::Failed, &masked(""))
                .map(Some),
            journal.get(&id("a")),
        ] {
            let text = refused.unwrap_err().to_string();
            assert!(
                text.contains("action a has the status \"paused\""),
                "{text}"
            );
        }
        assert!(journal.problems().is_empty());
    }

    #[test]
    fn of_all_who_begin_the_same_call_one_may_run_it() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let shared = Journal::in_memory();
        let own = [(); 4].map(|()| Journal::durable(Store::open(&path).unwrap()));
        for (round, journals) in [own.each_ref(), [&shared; 4]].repeat(20).iter().enumerate() {
            let name = format!("a{round}");
            let together = Barrier::new(journals.len());
            let answers = thread::scope(|scope| {
                let threads = journals.map(|journal| {
                    let (together, name) = (&together, &name);
                    scope.spawn(move || {
                        together.wait();
                        begin(journal, name, "s", "hash").unwrap()
                    })
                });
                threads.map(|thread| thread.join().unwrap())
            });
            let known = answers.iter().flatten();
            assert_eq!(known.clone().count(), journals.len() - 1);
            for known in known {
                assert_eq!(known.status, Status::Started);
            }
        }
    }
}
