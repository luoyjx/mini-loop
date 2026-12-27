//! The database that the Python, Go and Rust runtimes share: SQLite, schema version 7.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::{fmt, io};

use ml_protocol::json::{JsonError, JsonErrorKind, Style};
use ml_protocol::{ApprovalId, Json, Masked, Object, RowOrdinal, SessionId, clock};

pub use crate::inspect::{Findings, inspect};
use crate::schema;
use crate::sqlite::{self, Connection, Row, Value};

/// The version of the schema that this program reads and writes. It does not migrate: the
/// other runtimes do that when they open an older database.
pub const SCHEMA_VERSION: i64 = 7;

/// Why the database did not do what it was asked.
#[derive(Debug)]
pub enum StoreError {
    /// The file is no database, or one with another schema. The text says what to do.
    Unusable(String),
    /// SQLite could not do it, for example because the disk is full or the file is locked.
    Sqlite(String),
    /// A row holds JSON that this program refuses to read. It was left as it is.
    Refused {
        /// The table.
        table: &'static str,
        /// The row within its session; in the table `sessions`, the row within the table.
        row: RowOrdinal,
        /// Why.
        error: JsonError,
    },
}

impl StoreError {
    /// The same, with the file that it is about.
    pub(crate) fn about(self, file: &Path) -> StoreError {
        let file = file.display();
        match self {
            StoreError::Unusable(reason) => StoreError::Unusable(format!("{file}: {reason}")),
            StoreError::Sqlite(reason) => StoreError::Sqlite(format!("{file}: {reason}")),
            refused @ StoreError::Refused { .. } => refused,
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Unusable(reason) => write!(f, "cannot use the state database: {reason}"),
            StoreError::Sqlite(reason) => write!(f, "the state database failed: {reason}"),
            StoreError::Refused { table, row, error } => {
                write!(f, "cannot read row {} of the table {table}: {error}", row.0)
            }
        }
    }
}

impl std::error::Error for StoreError {}

impl From<sqlite::Error> for StoreError {
    fn from(error: sqlite::Error) -> StoreError {
        if error.is_unreadable() {
            StoreError::Unusable(format!(
                "{error}. The file is damaged, or it was never a database. Move it away to \
                 start with an empty one, or restore a copy"
            ))
        } else {
            StoreError::Sqlite(error.to_string())
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> StoreError {
        StoreError::Sqlite(error.to_string())
    }
}

/// What is stored about a session besides its transcript and its events. `T` is the type
/// of its content: [`Masked<Json>`] on the way in, [`Json`] on the way out.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow<T> {
    /// The session.
    pub id: SessionId,
    /// Its directory.
    pub workspace: String,
    /// Whether that directory existed before the session and must outlive it.
    pub workspace_bound: bool,
    /// The system prompt it was created with, if it has one of its own.
    pub system: Option<String>,
    /// When it was created. Never changes.
    pub created_at: f64,
    /// How many turns it had.
    pub run_count: u64,
    /// What it is doing.
    pub status: String,
    /// Whose it is.
    pub owner: String,
    /// The plan: a list.
    pub todos: T,
    /// Instructions that wait for the next round: a list of strings.
    pub steering: T,
}

/// A question to a human. `T` is the type of its content, as in [`SessionRow`].
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalRow<T> {
    /// The question.
    pub id: ApprovalId,
    /// The session that asks.
    pub session: SessionId,
    /// The tool call that waits for the answer.
    pub tool_use_id: Option<String>,
    /// Its tool.
    pub tool_name: String,
    /// The rule that objected.
    pub rule: String,
    /// What the human is told.
    pub message: T,
    /// The beginning of the arguments.
    pub input_preview: T,
    /// Where it stands: `pending`, `allowed`, `denied` and so on.
    pub status: String,
    /// When it was asked.
    pub created_at: f64,
    /// When it was answered.
    pub resolved_at: Option<f64>,
    /// `approval`, or `question` if the answer is text.
    pub kind: String,
    /// The answer to a question.
    pub answer: Option<T>,
}

/// Events in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredEvents {
    /// The events.
    pub events: Vec<Object>,
    /// Rows that were left out because this program refuses to read them.
    pub refused: usize,
}

/// The database. Clones share one connection, which one thread uses at a time.
#[derive(Clone, Debug)]
pub struct Store(Arc<Mutex<Connection>>);

impl Store {
    /// Opens the database, and creates it if there is none.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Ok(Store(Arc::new(Mutex::new(schema::open(path)?))))
    }

    /// The connection, as soon as no other thread uses it. A thread that panicked while it
    /// had the connection has rolled its transaction back, so there is nothing to fear.
    pub(crate) fn connection(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes a session. Of one that exists, `created_at` stays as it is.
    pub fn upsert_session(&self, row: &SessionRow<Masked<Json>>) -> Result<(), StoreError> {
        let (todos, steering) = (
            row.todos.write(Style::UNICODE),
            row.steering.write(Style::UNICODE),
        );
        self.connection().execute(
            "INSERT INTO sessions (session_id, workspace, system, created_at, run_count, \
             status, todos, owner, pending_steering, workspace_bound) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
             ON CONFLICT (session_id) DO UPDATE SET workspace = excluded.workspace, \
             system = excluded.system, run_count = excluded.run_count, \
             status = excluded.status, todos = excluded.todos, owner = excluded.owner, \
             pending_steering = excluded.pending_steering, \
             workspace_bound = excluded.workspace_bound",
            &[
                row.id.as_str().into(),
                (&row.workspace).into(),
                row.system.as_ref().into(),
                row.created_at.into(),
                stored(row.run_count).into(),
                (&row.status).into(),
                (&todos).into(),
                (&row.owner).into(),
                (&steering).into(),
                i64::from(row.workspace_bound).into(),
            ],
        )?;
        Ok(())
    }

    /// The ids of all sessions, oldest first.
    pub fn session_ids(&self) -> Result<Vec<SessionId>, StoreError> {
        let connection = self.connection();
        let mut rows =
            connection.prepare("SELECT session_id FROM sessions ORDER BY created_at, rowid")?;
        let mut ids = Vec::new();
        while let Some(row) = rows.step()? {
            ids.push(SessionId::new(row.text(0)?));
        }
        Ok(ids)
    }

    #[cfg(test)]
    pub(crate) fn load_sessions(&self) -> Result<Vec<SessionRow<Json>>, StoreError> {
        let ids = self.session_ids()?;
        ids.iter()
            .filter_map(|id| self.load_session(id).transpose())
            .collect()
    }

    /// The row of a session, if there is one.
    pub fn load_session(
        &self,
        session: &SessionId,
    ) -> Result<Option<SessionRow<Json>>, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare(
            "SELECT session_id, workspace, system, created_at, run_count, status, owner, \
             workspace_bound, todos, pending_steering, rowid \
             FROM sessions WHERE session_id = ?1",
        )?;
        rows.bind(&[session.as_str().into()])?;
        let Some(row) = rows.step()? else {
            return Ok(None);
        };
        let list = |column| {
            list(row.bytes(column)).map_err(|error| StoreError::Refused {
                table: "sessions",
                row: RowOrdinal(count(row.integer(10))),
                error,
            })
        };
        Ok(Some(SessionRow {
            id: SessionId::new(row.text(0)?),
            workspace: row.text(1)?,
            // Whatever is not empty or 0 says yes, as it does for the other runtimes.
            workspace_bound: !matches!(row.bytes(7), b"" | b"0"),
            system: row.optional(2, Row::text).transpose()?,
            created_at: row.real(3),
            run_count: count(row.integer(4)),
            status: row.text(5)?,
            owner: row.text(6)?,
            todos: list(8)?,
            steering: list(9)?,
        }))
    }

    /// Removes a session with its messages and events, all or nothing. Its actions and
    /// approvals stay: they say what was done.
    pub fn delete_session(&self, session: &SessionId) -> Result<(), StoreError> {
        let connection = self.connection();
        let transaction = connection.begin()?;
        for table in ["messages", "events", "sessions"] {
            let delete = format!("DELETE FROM {table} WHERE session_id = ?1");
            connection.execute(&delete, &[session.as_str().into()])?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Claims the right to advance a session. False if somebody else has it, or if there
    /// is no such session.
    pub fn acquire_lease(
        &self,
        session: &SessionId,
        owner: &str,
        time: Duration,
    ) -> Result<bool, StoreError> {
        self.acquire_lease_at(session, owner, time, clock::now())
    }

    // One statement both looks and writes. Between two, somebody else could do the same.
    pub(crate) fn acquire_lease_at(
        &self,
        session: &SessionId,
        owner: &str,
        time: Duration,
        now: f64,
    ) -> Result<bool, StoreError> {
        let changed = self.connection().execute(
            "UPDATE sessions SET lease_owner = ?2, lease_until = ?3 WHERE session_id = ?1 \
             AND (lease_owner IS NULL OR lease_owner = ?2 OR lease_until < ?4)",
            &[
                session.as_str().into(),
                owner.into(),
                (now + time.as_secs_f64()).into(),
                now.into(),
            ],
        )?;
        Ok(changed == 1)
    }

    /// Extends a claim. False if it was lost, also if nobody has taken it since.
    pub fn renew_lease(
        &self,
        session: &SessionId,
        owner: &str,
        time: Duration,
    ) -> Result<bool, StoreError> {
        self.renew_lease_at(session, owner, time, clock::now())
    }

    pub(crate) fn renew_lease_at(
        &self,
        session: &SessionId,
        owner: &str,
        time: Duration,
        now: f64,
    ) -> Result<bool, StoreError> {
        let changed = self.connection().execute(
            "UPDATE sessions SET lease_until = ?3 \
             WHERE session_id = ?1 AND lease_owner = ?2 AND lease_until >= ?4",
            &[
                session.as_str().into(),
                owner.into(),
                (now + time.as_secs_f64()).into(),
                now.into(),
            ],
        )?;
        Ok(changed == 1)
    }

    /// Gives up a claim, if it is still held.
    pub fn release_lease(&self, session: &SessionId, owner: &str) -> Result<(), StoreError> {
        self.connection().execute(
            "UPDATE sessions SET lease_owner = NULL, lease_until = 0 \
             WHERE session_id = ?1 AND lease_owner = ?2",
            &[session.as_str().into(), owner.into()],
        )?;
        Ok(())
    }

    /// Who has the claim now.
    pub fn lease_holder(&self, session: &SessionId) -> Result<Option<String>, StoreError> {
        self.lease_holder_at(session, clock::now())
    }

    pub(crate) fn lease_holder_at(
        &self,
        session: &SessionId,
        now: f64,
    ) -> Result<Option<String>, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare(
            "SELECT lease_owner FROM sessions \
             WHERE session_id = ?1 AND lease_owner IS NOT NULL AND lease_until >= ?2",
        )?;
        rows.bind(&[session.as_str().into(), now.into()])?;
        let holder = rows.step()?.map(|row| row.text(0)).transpose()?;
        Ok(holder)
    }

    /// Adds messages to one version of the transcript.
    pub fn append_messages(
        &self,
        session: &SessionId,
        epoch: u64,
        messages: &[Masked<Json>],
    ) -> Result<(), StoreError> {
        if messages.is_empty() {
            return Ok(());
        }
        let payloads: Vec<String> = messages
            .iter()
            .map(|message| message.write(Style::UNICODE))
            .collect();
        self.append("messages", session, &payloads, Some(stored(epoch)))?;
        Ok(())
    }

    /// The messages of one version of the transcript, or of the current one. Fails if this
    /// program refuses to read one of them: a transcript with a hole is not the transcript.
    pub fn load_messages(
        &self,
        session: &SessionId,
        epoch: Option<u64>,
    ) -> Result<Vec<Json>, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare(&format!(
            "SELECT payload, ordinal FROM messages WHERE {IN_EPOCH} ORDER BY ordinal"
        ))?;
        rows.bind(&[session.as_str().into(), epoch.map(stored).into()])?;
        let mut messages = Vec::new();
        while let Some(row) = rows.step()? {
            let message = Json::parse_bytes(row.bytes(0));
            messages.push(message.map_err(|error| StoreError::Refused {
                table: "messages",
                row: RowOrdinal(count(row.integer(1))),
                error,
            })?);
        }
        Ok(messages)
    }

    /// How many messages that are.
    pub fn message_count(
        &self,
        session: &SessionId,
        epoch: Option<u64>,
    ) -> Result<usize, StoreError> {
        let messages = self.connection().number(
            &format!("SELECT COUNT(*) FROM messages WHERE {IN_EPOCH}"),
            &[session.as_str().into(), epoch.map(stored).into()],
        )?;
        Ok(usize::try_from(messages).unwrap_or(0))
    }

    /// The current version of the transcript; 0 if nothing is stored.
    pub fn transcript_epoch(&self, session: &SessionId) -> Result<u64, StoreError> {
        let epoch = "SELECT MAX(epoch) FROM messages WHERE session_id = ?1";
        let epoch = self
            .connection()
            .number(epoch, &[session.as_str().into()])?;
        Ok(count(epoch))
    }

    /// Adds an event and returns its row, which is not the number of the event.
    pub fn append_event(
        &self,
        session: &SessionId,
        event: &Masked<Object>,
    ) -> Result<RowOrdinal, StoreError> {
        self.append("events", session, &[event.write(Style::UNICODE)], None)
    }

    /// Adds rows behind the last one that the session has in `table`, all of them or none.
    /// Returns the new last one. The last one is looked up in the transaction that writes:
    /// another process may have added rows since we wrote ours.
    fn append(
        &self,
        table: &str,
        session: &SessionId,
        payloads: &[String],
        epoch: Option<i64>,
    ) -> Result<RowOrdinal, StoreError> {
        let (column, place) = match epoch {
            Some(_) => (", epoch", ", ?4"),
            None => ("", ""),
        };
        let insert = format!(
            "INSERT INTO {table} (session_id, ordinal, payload{column}) \
             VALUES (?1, ?2, ?3{place})"
        );
        let connection = self.connection();
        let transaction = connection.begin()?;
        let mut last = last_row(&connection, table, session)?;
        let mut insert = connection.prepare(&insert)?;
        for payload in payloads {
            last.0 += 1;
            let mut row = vec![
                Value::from(session.as_str()),
                stored(last.0).into(),
                payload.into(),
            ];
            row.extend(epoch.map(Value::from));
            insert.execute(&row)?;
        }
        transaction.commit()?;
        Ok(last)
    }

    /// The events in the rows after `after`, at most `limit`.
    pub fn load_events(
        &self,
        session: &SessionId,
        after: RowOrdinal,
        limit: Option<usize>,
    ) -> Result<StoredEvents, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare(EVENTS_AFTER)?;
        let everything = -1;
        let limit = limit.map_or(everything, |limit| stored(limit as u64));
        rows.bind(&[
            session.as_str().into(),
            stored(after.0).into(),
            limit.into(),
        ])?;
        let mut found = StoredEvents::default();
        while let Some(row) = rows.step()? {
            match object(row.bytes(0)) {
                Ok(event) => found.events.push(event),
                Err(_) => found.refused += 1,
            }
        }
        Ok(found)
    }

    /// The row of the newest event; 0 if there is none.
    pub fn last_event(&self, session: &SessionId) -> Result<RowOrdinal, StoreError> {
        Ok(last_row(&self.connection(), "events", session)?)
    }

    /// Writes a question, or what became of it.
    pub fn write_approval(&self, row: &ApprovalRow<Masked<String>>) -> Result<(), StoreError> {
        self.connection().execute(
            "INSERT INTO approvals (approval_id, session_id, tool_use_id, tool_name, rule, \
             message, input_preview, status, created_at, resolved_at, kind, answer) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
             ON CONFLICT (approval_id) DO UPDATE SET status = excluded.status, \
             resolved_at = excluded.resolved_at, answer = excluded.answer",
            &[
                row.id.as_str().into(),
                row.session.as_str().into(),
                row.tool_use_id.as_ref().into(),
                (&row.tool_name).into(),
                (&row.rule).into(),
                row.message.as_str().into(),
                row.input_preview.as_str().into(),
                (&row.status).into(),
                row.created_at.into(),
                row.resolved_at.into(),
                (&row.kind).into(),
                row.answer.as_ref().map(|answer| answer.as_str()).into(),
            ],
        )?;
        Ok(())
    }

    /// The questions of a session, oldest first; only those with this status if it is given.
    pub fn read_approvals(
        &self,
        session: &SessionId,
        status: Option<&str>,
    ) -> Result<Vec<ApprovalRow<String>>, StoreError> {
        let connection = self.connection();
        let mut rows = connection.prepare(
            "SELECT approval_id, session_id, tool_use_id, tool_name, rule, message, \
             input_preview, status, created_at, resolved_at, kind, answer FROM approvals \
             WHERE session_id = ?1 AND (?2 IS NULL OR status = ?2) ORDER BY created_at, rowid",
        )?;
        rows.bind(&[session.as_str().into(), status.into()])?;
        let mut approvals = Vec::new();
        while let Some(row) = rows.step()? {
            approvals.push(ApprovalRow {
                id: ApprovalId::new(row.text(0)?),
                session: SessionId::new(row.text(1)?),
                tool_use_id: row.optional(2, Row::text).transpose()?,
                tool_name: row.text(3)?,
                rule: row.text(4)?,
                message: row.text(5)?,
                input_preview: row.text(6)?,
                status: row.text(7)?,
                created_at: row.real(8),
                resolved_at: row.optional(9, Row::real),
                kind: row.text(10)?,
                answer: row.optional(11, Row::text).transpose()?,
            });
        }
        Ok(approvals)
    }

    /// Marks an open question as answered, whoever asked it.
    pub fn resolve_approval(
        &self,
        approval: &ApprovalId,
        status: &str,
        at: f64,
    ) -> Result<(), StoreError> {
        self.connection().execute(
            "UPDATE approvals SET status = ?2, resolved_at = ?3 \
             WHERE approval_id = ?1 AND status = 'pending'",
            &[approval.as_str().into(), status.into(), at.into()],
        )?;
        Ok(())
    }
}

/// The events of the session `?1` in the rows after `?2`, at most `?3`.
const EVENTS_AFTER: &str = "SELECT payload FROM events \
     WHERE session_id = ?1 AND ordinal > ?2 ORDER BY ordinal LIMIT ?3";
/// The messages of the session `?1` in the version `?2` of its transcript, or in the current
/// one. Versions are counted from 1.
const IN_EPOCH: &str = "session_id = ?1 AND epoch > 0 AND epoch = \
     COALESCE(?2, (SELECT MAX(epoch) FROM messages WHERE session_id = ?1))";

fn last_row(
    connection: &Connection,
    table: &str,
    session: &SessionId,
) -> Result<RowOrdinal, sqlite::Error> {
    let last = format!("SELECT MAX(ordinal) FROM {table} WHERE session_id = ?1");
    let last = connection.number(&last, &[session.as_str().into()])?;
    Ok(RowOrdinal(count(last)))
}

/// A count as SQLite stores it. None that is stored comes near the limit.
fn stored(count: u64) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// A count that was stored. Nobody stores negative ones.
fn count(stored: i64) -> u64 {
    u64::try_from(stored).unwrap_or(0)
}

/// Reads the list in a session row. No text is an empty list.
pub(crate) fn list(text: &[u8]) -> Result<Json, JsonError> {
    if text.is_empty() {
        return Ok(Json::Array(Vec::new()));
    }
    match Json::parse_bytes(text)? {
        list @ Json::Array(_) => Ok(list),
        _ => Err(unexpected("not a list")),
    }
}

/// Reads an event.
pub(crate) fn object(text: &[u8]) -> Result<Object, JsonError> {
    match Json::parse_bytes(text)? {
        Json::Object(object) => Ok(object),
        _ => Err(unexpected("not an object")),
    }
}

fn unexpected(what: &'static str) -> JsonError {
    JsonError {
        kind: JsonErrorKind::Syntax(what),
        offset: 0,
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Barrier;
    use std::thread;

    use ml_protocol::{Secrets, object};

    use super::*;
    use crate::support::Scratch;

    fn session(id: &str) -> SessionId {
        SessionId::new(id)
    }

    fn text(text: &str) -> Masked<String> {
        Secrets::default().mask(text)
    }

    fn list(text: &str) -> Masked<Json> {
        Secrets::default().mask_json(&Json::parse(text).unwrap())
    }

    fn message(content: &str) -> Masked<Json> {
        Secrets::default().mask_json(&object! {"role" => "user", "content" => content}.into())
    }

    fn event(seq: u64) -> Masked<Object> {
        Secrets::default().mask_object(&object! {"type" => "status", "seq" => seq})
    }

    fn row(id: &str) -> SessionRow<Masked<Json>> {
        SessionRow {
            id: session(id),
            workspace: "/ws".to_owned(),
            workspace_bound: false,
            system: None,
            created_at: 1.0,
            run_count: 0,
            status: "idle".to_owned(),
            owner: "anonymous".to_owned(),
            todos: list("[]"),
            steering: list("[]"),
        }
    }

    fn approval(id: &str, at: f64) -> ApprovalRow<Masked<String>> {
        ApprovalRow {
            id: ApprovalId::new(id),
            session: session("s"),
            tool_use_id: None,
            tool_name: "bash".to_owned(),
            rule: "exec".to_owned(),
            message: text("allow?"),
            input_preview: text("{}"),
            status: "pending".to_owned(),
            created_at: at,
            resolved_at: None,
            kind: "approval".to_owned(),
            answer: None,
        }
    }

    fn run(store: &Store, statement: &str) {
        store.connection().execute(statement, &[]).unwrap();
    }

    #[test]
    fn text_with_nul_bytes_and_any_character_survives() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        for odd in ["\0", "a\0b\0", "汉字😀\u{2028}\u{7f}\u{1b}[31m", ""] {
            let stored = SessionRow {
                workspace: odd.to_owned(),
                system: Some(odd.to_owned()),
                status: odd.to_owned(),
                owner: odd.to_owned(),
                todos: Secrets::default().mask_json(&Json::from_iter([odd])),
                ..row("s")
            };
            store.upsert_session(&stored).unwrap();
            let loaded = store.load_sessions().unwrap().remove(0);
            assert_eq!(loaded.system.as_deref(), Some(odd));
            assert_eq!([&loaded.workspace, &loaded.status, &loaded.owner], [odd; 3]);
            assert_eq!(loaded.todos, *stored.todos);

            let asked = ApprovalRow {
                session: session(odd),
                message: text(odd),
                answer: Some(text(odd)),
                ..approval(odd, 1.0)
            };
            store.write_approval(&asked).unwrap();
            let read = store.read_approvals(&session(odd), None).unwrap().remove(0);
            assert_eq!((read.id.as_str(), read.message.as_str()), (odd, odd));
            assert_eq!(read.answer.as_deref(), Some(odd));

            let id = session(&format!("messages {odd}"));
            store.append_messages(&id, 1, &[message(odd)]).unwrap();
            let read = store.load_messages(&id, None).unwrap();
            assert_eq!(read[0].get("content").and_then(Json::as_str), Some(odd));
        }
    }

    #[test]
    fn a_thread_that_panics_takes_only_its_own_changes_with_it() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        store
            .append_messages(&session("s"), 1, &[message("kept")])
            .unwrap();
        let panic = catch_unwind(AssertUnwindSafe(|| {
            let connection = store.connection();
            let _transaction = connection.begin().unwrap();
            connection.execute("DELETE FROM messages", &[]).unwrap();
            panic!("in the middle of a transaction");
        }));
        assert!(panic.is_err());
        let clone = store.clone();
        let count = thread::spawn(move || clone.message_count(&session("s"), None));
        assert_eq!(count.join().unwrap().unwrap(), 1);
        store
            .append_messages(&session("s"), 1, &[message("more")])
            .unwrap();
        assert_eq!(store.message_count(&session("s"), None).unwrap(), 2);
    }

    #[test]
    fn what_this_program_refuses_to_read_is_named_and_stays() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        run(
            &store,
            r#"INSERT INTO events VALUES ('s', 1, '{"seq": 1}'), ('s', 2, '{"seq": NaN}'),
               ('s', 3, '[1]'), ('s', 4, '{"x": "\ud800"}'), ('s', 5, ''), ('s', 6, '{"seq": 6}'),
               ('s', 7, CAST(x'7b22ff227d' AS TEXT))"#,
        );
        let events = store
            .load_events(&session("s"), RowOrdinal(0), None)
            .unwrap();
        assert_eq!(events.events, [object! {"seq" => 1}, object! {"seq" => 6}]);
        assert_eq!(events.refused, 5);
        // The limit counts rows, so a page can be shorter than it.
        let page = store
            .load_events(&session("s"), RowOrdinal(1), Some(5))
            .unwrap();
        assert_eq!((page.events.len(), page.refused), (1, 4));

        run(
            &store,
            "INSERT INTO messages VALUES ('s', 1, 1, '{}'), ('s', 9, 1, '[Infinity]')",
        );
        let refused = store.load_messages(&session("s"), None).unwrap_err();
        let StoreError::Refused { table, row, error } = refused else {
            panic!("{refused}");
        };
        assert_eq!((table, row), ("messages", RowOrdinal(9)));
        assert_eq!(error.kind, JsonErrorKind::NonFinite);
        assert_eq!(store.message_count(&session("s"), None).unwrap(), 2);

        store.upsert_session(&self::row("good")).unwrap();
        for (todos, kind) in [
            ("[1e999]", JsonErrorKind::NonFinite),
            ("{}", JsonErrorKind::Syntax("not a list")),
            ("null", JsonErrorKind::Syntax("not a list")),
        ] {
            store.upsert_session(&self::row("bad")).unwrap();
            run(
                &store,
                &format!("UPDATE sessions SET todos = '{todos}' WHERE session_id = 'bad'"),
            );
            let refused = store.load_sessions().unwrap_err();
            let shown = "cannot read row 2 of the table sessions: invalid JSON at byte ";
            assert!(refused.to_string().starts_with(shown), "{refused}");
            assert!(matches!(refused, StoreError::Refused { error, .. } if error.kind == kind));
        }
    }

    #[test]
    fn the_newest_of_many_events_are_found_without_reading_the_others() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        let (many, count) = (session("many"), 300_000);
        run(
            &store,
            &format!(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count}) \
                 INSERT INTO events SELECT 'many', i, \
                 '{{\"type\": \"status\", \"seq\": ' || (i + 7) || '}}' FROM n"
            ),
        );
        let last = store.last_event(&many).unwrap();
        assert_eq!(last, RowOrdinal(count));
        let newest = RowOrdinal(last.0 - 200);
        let events = store.load_events(&many, newest, Some(200)).unwrap().events;
        assert_eq!(events.len(), 200);
        // The number of an event is not the number of its row.
        assert_eq!(events[0].get("seq"), Some(&Json::from(count - 200 + 8)));
        assert_eq!(
            store.append_event(&many, &event(1)).unwrap(),
            RowOrdinal(count + 1)
        );

        // SQLite says itself how it looks for the rows.
        for query in [
            EVENTS_AFTER.to_owned(),
            "SELECT MAX(ordinal) FROM events WHERE session_id = ?1".to_owned(),
            "SELECT MAX(ordinal) FROM messages WHERE session_id = ?1".to_owned(),
            "SELECT MAX(epoch) FROM messages WHERE session_id = ?1".to_owned(),
            format!("SELECT payload, ordinal FROM messages WHERE {IN_EPOCH} ORDER BY ordinal"),
            format!("SELECT COUNT(*) FROM messages WHERE {IN_EPOCH}"),
        ] {
            let connection = store.connection();
            let mut plan = connection
                .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
                .unwrap();
            while let Some(step) = plan.step().unwrap() {
                let step = step.text(3).unwrap();
                assert!(
                    !step.contains("SCAN") && !step.contains("TEMP B-TREE"),
                    "{query}: {step}"
                );
            }
        }
    }

    #[test]
    fn numbers_beyond_all_rows_find_nothing_and_break_nothing() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        let s = session("s");
        store.append_event(&s, &event(1)).unwrap();
        store.append_messages(&s, 1, &[message("one")]).unwrap();
        for after in [1, i64::MAX as u64, u64::MAX] {
            let events = store.load_events(&s, RowOrdinal(after), None).unwrap();
            assert_eq!(events, StoredEvents::default());
        }
        let all = store
            .load_events(&s, RowOrdinal(0), Some(usize::MAX))
            .unwrap();
        assert_eq!(all.events.len(), 1);
        for epoch in [0, 2, u64::MAX] {
            assert!(store.load_messages(&s, Some(epoch)).unwrap().is_empty());
            assert_eq!(store.message_count(&s, Some(epoch)).unwrap(), 0);
        }
        // Versions of the transcript count from 1. What is written as 0 is never read.
        store
            .append_messages(&session("zero"), 0, &[message("lost")])
            .unwrap();
        assert!(
            store
                .load_messages(&session("zero"), None)
                .unwrap()
                .is_empty()
        );
        // Somebody has used up the numbers.
        run(
            &store,
            "INSERT INTO events VALUES ('s', 9223372036854775807, '{}')",
        );
        assert!(matches!(
            store.append_event(&s, &event(2)),
            Err(StoreError::Sqlite(_))
        ));
        assert_eq!(store.last_event(&s).unwrap(), RowOrdinal(i64::MAX as u64));
    }

    #[test]
    fn a_full_disk_loses_the_batch_and_nothing_else() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let store = Store::open(&path).unwrap();
        let s = session("s");
        let batch = ["a", "b", "c"].map(|c| message(&c.repeat(3_000)));
        let pages = store.connection().number("PRAGMA page_count", &[]).unwrap();
        run(&store, &format!("PRAGMA max_page_count = {}", pages + 20));
        let mut batches = 0;
        let failure = loop {
            match store.append_messages(&s, 1, &batch) {
                Ok(()) => batches += 1,
                Err(error) => break error,
            }
        };
        assert!(batches > 0);
        let StoreError::Sqlite(reason) = failure else {
            panic!("{failure}");
        };
        assert_eq!(reason, "database or disk is full");
        assert!(
            store.append_messages(&s, 1, &batch).is_err(),
            "it stays full"
        );
        assert_eq!(store.message_count(&s, None).unwrap(), batches * 3);
        // Another process sees the same, and there is no lock left that would stop it.
        let other = Store::open(&path).unwrap();
        other.append_messages(&s, 1, &batch).unwrap();
        run(&store, "PRAGMA max_page_count = 1000000");
        store.append_messages(&s, 1, &batch).unwrap();
        let messages = store.load_messages(&s, None).unwrap();
        assert_eq!(messages.len(), (batches + 2) * 3);
        let last = store
            .connection()
            .number("SELECT MAX(ordinal) FROM messages", &[]);
        assert_eq!(
            last.unwrap() as usize,
            messages.len(),
            "no number is missing"
        );
    }

    #[test]
    fn a_locked_database_is_waited_for_but_not_forever() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let (store, other) = (Store::open(&path).unwrap(), Store::open(&path).unwrap());
        let s = session("s");
        store.upsert_session(&row("s")).unwrap();
        {
            let connection = other.connection();
            let _lock = connection.begin().unwrap();
            store
                .connection()
                .wait_for_locks(Duration::from_millis(20))
                .unwrap();
            let locked = store.append_event(&s, &event(1)).unwrap_err();
            assert!(
                matches!(&locked, StoreError::Sqlite(reason) if reason == "database is locked")
            );
            assert!(
                store
                    .acquire_lease(&s, "me", Duration::from_secs(9))
                    .is_err()
            );
            assert!(store.upsert_session(&row("s")).is_err());
            // Reading does not wait for whoever writes.
            assert_eq!(store.load_sessions().unwrap().len(), 1);
        }
        store
            .connection()
            .wait_for_locks(Duration::from_secs(5))
            .unwrap();
        let about_to_write = Barrier::new(2);
        thread::scope(|scope| {
            let connection = other.connection();
            let lock = connection.begin().unwrap();
            let writer = scope.spawn(|| {
                about_to_write.wait();
                store.append_event(&s, &event(1))
            });
            about_to_write.wait();
            lock.commit().unwrap();
            assert_eq!(writer.join().unwrap().unwrap(), RowOrdinal(1));
        });
    }

    #[test]
    fn only_one_of_many_gets_a_lease() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let s = session("s");
        Store::open(&path)
            .unwrap()
            .upsert_session(&row("s"))
            .unwrap();
        for _ in 0..5 {
            let start = Barrier::new(6);
            let winners: Vec<String> = thread::scope(|scope| {
                let threads: Vec<_> = (0..6)
                    .map(|number| {
                        let (path, start, s) = (&path, &start, &s);
                        scope.spawn(move || {
                            let store = Store::open(path).unwrap();
                            let owner = format!("process-{number}");
                            start.wait();
                            let time = Duration::from_secs(60);
                            let won = store.acquire_lease(s, &owner, time).unwrap();
                            won.then_some(owner)
                        })
                    })
                    .collect();
                threads
                    .into_iter()
                    .filter_map(|t| t.join().unwrap())
                    .collect()
            });
            let [winner] = &winners[..] else {
                panic!("{winners:?}");
            };
            let store = Store::open(&path).unwrap();
            assert_eq!(store.lease_holder(&s).unwrap().as_ref(), Some(winner));
            store.release_lease(&s, winner).unwrap();
            assert_eq!(store.lease_holder(&s).unwrap(), None);
        }
    }

    #[test]
    fn only_an_open_question_is_answered() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        // The second was asked first, and the last two at the same time.
        for (id, at) in [("b", 2.0), ("a", 1.0), ("d", 3.0), ("c", 3.0)] {
            store.write_approval(&approval(id, at)).unwrap();
        }
        store
            .resolve_approval(&ApprovalId::new("a"), "expired", 5.0)
            .unwrap();
        store
            .resolve_approval(&ApprovalId::new("a"), "allowed", 6.0)
            .unwrap();
        store
            .resolve_approval(&ApprovalId::new("nobody"), "allowed", 6.0)
            .unwrap();
        let ids = |status| {
            let rows = store.read_approvals(&session("s"), status).unwrap();
            let ids = rows
                .iter()
                .map(|row| (row.id.as_str().to_owned(), row.resolved_at));
            ids.collect::<Vec<_>>()
        };
        let open = |id: &str| (id.to_owned(), None);
        assert_eq!(ids(Some("pending")), [open("b"), open("d"), open("c")]);
        assert_eq!(ids(Some("expired")), [("a".to_owned(), Some(5.0))]);
        assert_eq!(ids(None).len(), 4);
        assert_eq!(ids(None)[0].0, "a");
        assert!(ids(Some("allowed")).is_empty());
    }
}
