//! Opening a database: creating its tables, or refusing it before anything is changed.

use std::ffi::CString;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::time::{Duration, Instant};
use std::{fs, io, thread};

use crate::sqlite::{self, Connection};
use crate::state::{SCHEMA_VERSION, StoreError};

/// How long to wait for somebody else who has the database locked.
pub(crate) const PATIENCE: Duration = Duration::from_secs(5);

/// The tables, in the very words in which the Python runtime creates them.
const TABLES: &str = include_str!("schema.sql");
const INDEXES: [&str; 2] = [
    "CREATE INDEX IF NOT EXISTS messages_epoch ON messages (session_id, epoch, ordinal)",
    "CREATE INDEX IF NOT EXISTS actions_session ON actions (session_id, status)",
];
/// Statements that fail if a column is missing.
const COLUMNS: [&str; 5] = [
    "SELECT session_id, workspace, system, created_at, run_count, status, todos, owner, \
     lease_owner, lease_until, pending_steering, workspace_bound FROM sessions",
    "SELECT session_id, ordinal, epoch, payload FROM messages",
    "SELECT session_id, ordinal, payload FROM events",
    "SELECT action_id, session_id, message_id, tool_use_id, tool_name, input_hash, status, \
     result, workflow_run_id, created_at, completed_at FROM actions",
    "SELECT approval_id, session_id, tool_use_id, tool_name, rule, message, input_preview, \
     status, created_at, resolved_at, kind, answer FROM approvals",
];

/// Opens the database for reading and writing, and creates it if there is none.
pub(crate) fn open(path: &Path) -> Result<Connection, StoreError> {
    let open = || {
        // Some builds of SQLite take a name for a URI, but never an absolute path.
        let file = std::path::absolute(path)?;
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory)?;
        }
        let name = CString::new(file.into_os_string().into_vec()).map_err(io::Error::from)?;
        let connection = Connection::open(&name, sqlite::READ_WRITE, PATIENCE)?;
        if connection.is_read_only() {
            return Err(StoreError::Unusable(
                "it can only be read. Give this user the right to write to it, or choose \
                 another file"
                    .to_owned(),
            ));
        }
        set_up(&connection)?;
        Ok(connection)
    };
    open().map_err(|error: StoreError| error.about(path))
}

fn set_up(connection: &Connection) -> Result<(), StoreError> {
    // Refuses a file that is not ours before anything in it is changed.
    is_set_up(connection)?;
    write_ahead(connection)?;
    connection.execute("PRAGMA synchronous=NORMAL", &[])?;
    connection.execute("PRAGMA foreign_keys=ON", &[])?;
    let transaction = connection.begin()?;
    // Asked again, because another process may be creating the same database.
    if !is_set_up(connection)? {
        for table in TABLES.split_terminator(";\n") {
            connection.execute(table, &[])?;
        }
        let version = "INSERT INTO schema_version (version) VALUES (?1)";
        connection.execute(version, &[SCHEMA_VERSION.into()])?;
        is_set_up(connection)?;
    }
    for index in INDEXES {
        connection.execute(index, &[])?;
    }
    transaction.commit()?;
    Ok(())
}

/// Switches to the write-ahead log, with which readers and a writer do not wait for each
/// other. A new file must be switched while nobody else looks at it, and this is the one
/// step for which SQLite does not wait by itself.
fn write_ahead(connection: &Connection) -> Result<(), sqlite::Error> {
    let start = Instant::now();
    loop {
        match connection.execute("PRAGMA journal_mode=WAL", &[]) {
            Err(error) if error.is_busy() && start.elapsed() < PATIENCE => {
                thread::sleep(Duration::from_millis(5));
            }
            result => return result.map(|_| ()),
        }
    }
}

/// Whether the tables exist. An error if they are not those that this program knows.
fn is_set_up(connection: &Connection) -> Result<bool, StoreError> {
    let Some(version) = version(connection)? else {
        return Ok(false);
    };
    if version != SCHEMA_VERSION {
        return Err(unsupported(version));
    }
    for columns in COLUMNS {
        if let Err(error) = connection.prepare(columns) {
            return Err(StoreError::Unusable(format!(
                "it is marked as schema version {version}, but {error}. Somebody changed it; \
                 restore a copy, or choose another file"
            )));
        }
    }
    Ok(true)
}

/// What to say about a database with another version of the schema.
pub(crate) fn unsupported(version: i64) -> StoreError {
    let advice = if version < SCHEMA_VERSION {
        "Open it once with the Python or the Go runtime, which convert it"
    } else {
        "A newer runtime has written it; use that one"
    };
    StoreError::Unusable(format!(
        "it has schema version {version}, and this program works only with version \
         {SCHEMA_VERSION}. {advice}, or choose another file"
    ))
}

/// The version of the schema. `None` if the file is empty, or if whoever began to create
/// the tables did not get as far as the version. An error if it belongs to another program.
pub(crate) fn version(connection: &Connection) -> Result<Option<i64>, StoreError> {
    if connection.number("SELECT COUNT(*) FROM sqlite_master", &[])? == 0 {
        return Ok(None);
    }
    let table = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'schema_version'";
    if connection.number(table, &[])? == 0 {
        return Err(StoreError::Unusable(
            "it is a database of another program, without a schema version. Choose another file"
                .to_owned(),
        ));
    }
    let mut versions = connection.prepare("SELECT version FROM schema_version")?;
    let Some(row) = versions.step()? else {
        return Ok(None);
    };
    let text = row.text(0)?;
    text.parse().map(Some).map_err(|_| {
        StoreError::Unusable(format!(
            "its schema version is {text:?}, which no runtime writes. Choose another file"
        ))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;
    use crate::support::Scratch;

    fn refusal(path: &Path) -> String {
        match open(path) {
            Err(StoreError::Unusable(reason)) => reason,
            other => panic!("{other:?}"),
        }
    }

    /// The tables of a complete database with some rows, in one file and without a log.
    fn filled(path: &Path) -> Vec<u8> {
        let connection = open(path).unwrap();
        let many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400)";
        for insert in [
            "INSERT INTO messages SELECT 's', i, 1, '{\"content\": \"' || hex(zeroblob(90)) || '\"}' FROM n",
            "INSERT INTO events SELECT 's', i, '{\"seq\": ' || i || '}' FROM n",
            "INSERT INTO sessions (session_id, workspace, created_at) SELECT 's' || i, '/ws', i FROM n",
        ] {
            connection
                .execute(&format!("{many} {insert}"), &[])
                .unwrap();
        }
        drop(connection);
        // Apple's build of the library leaves the log there, but nothing in it.
        let log = fs::metadata(path.with_extension("db-wal")).ok();
        assert!(log.is_none_or(|log| log.len() == 0));
        fs::read(path).unwrap()
    }

    #[test]
    fn a_file_of_somebody_else_is_refused_and_not_changed() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let foreign = Connection::open(
            &CString::new(path.to_str().unwrap()).unwrap(),
            sqlite::READ_WRITE,
            PATIENCE,
        );
        foreign
            .unwrap()
            .execute("CREATE TABLE sessions (name TEXT)", &[])
            .unwrap();
        for (content, advice) in [
            (fs::read(&path).unwrap(), "Choose another file"),
            (
                b"not a database, but a text that somebody has put here".to_vec(),
                "Move it away",
            ),
            (vec![0; 5_000], "Move it away"),
        ] {
            fs::write(&path, &content).unwrap();
            let reason = refusal(&path);
            assert!(reason.starts_with(path.to_str().unwrap()), "{reason}");
            assert!(reason.contains(advice), "{reason}");
            assert_eq!(fs::read(&path).unwrap(), content);
            assert_eq!(fs::read_dir(&*scratch).unwrap().count(), 1);
        }
    }

    #[test]
    fn a_damaged_file_is_an_error_and_never_worse() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let whole = filled(&path);
        let page = 4_096;
        assert!(whole.len() > 20 * page);
        let read_all = |path: &Path| -> Result<usize, StoreError> {
            let store = crate::Store::open(path)?;
            let session = ml_protocol::SessionId::new("s");
            let events = store.load_events(&session, ml_protocol::RowOrdinal(0), None)?;
            let messages = store.load_messages(&session, None)?.len();
            Ok(events.events.len() + messages + store.load_sessions()?.len())
        };
        assert_eq!(read_all(&path).unwrap(), 1_200);
        let mut failures = 0;
        let pages = whole.len() / page;
        for at in 0..pages {
            for damaged in [
                // The file ends there; a page is empty; a page is another one.
                whole[..at * page + 1].to_vec(),
                [
                    &whole[..at * page],
                    &vec![0; page],
                    &whole[(at + 1) * page..],
                ]
                .concat(),
                [
                    &whole[..at * page],
                    &whole[(pages - 1) * page..],
                    &whole[(at + 1) * page..],
                ]
                .concat(),
            ] {
                for log in ["db-wal", "db-shm"] {
                    let _ = fs::remove_file(path.with_extension(log));
                }
                fs::write(&path, &damaged).unwrap();
                let looked = crate::state::inspect(&path);
                assert!(!matches!(looked, Err(StoreError::Sqlite(_))), "{looked:?}");
                assert!(fs::read(&path).unwrap() == damaged);
                match read_all(&path) {
                    Ok(count) => assert!(count <= 1_200),
                    Err(error) => {
                        assert!(
                            !matches!(error, StoreError::Sqlite(_)),
                            "damage is not a passing trouble: {error}"
                        );
                        failures += 1;
                    }
                }
            }
        }
        assert!(failures > pages, "{failures} of {}", 3 * pages);
    }

    #[test]
    fn what_a_dying_process_began_to_create_is_completed() {
        let scratch = Scratch::new();
        let tables = TABLES.split_terminator(";\n").count();
        assert_eq!(tables, 6);
        for created in 0..=tables {
            let path = scratch.join(format!("{created}.db"));
            let name = CString::new(path.to_str().unwrap()).unwrap();
            let begun = Connection::open(&name, sqlite::READ_WRITE, PATIENCE).unwrap();
            // Python creates one table after the other, and only then stores the version.
            for table in TABLES.split_terminator(";\n").take(created) {
                begun.execute(table, &[]).unwrap();
            }
            drop(begun);
            let connection = open(&path).unwrap();
            assert!(is_set_up(&connection).unwrap());
            let count = "SELECT COUNT(*) FROM schema_version";
            assert_eq!(connection.number(count, &[]).unwrap(), 1);
        }
    }

    #[test]
    fn a_database_that_lost_a_column_is_refused() {
        let scratch = Scratch::new();
        for (table, column) in [
            ("sessions", "lease_until"),
            ("messages", "payload"),
            ("actions", "workflow_run_id"),
            ("approvals", "answer"),
        ] {
            let path = scratch.join(format!("{table}.db"));
            let connection = open(&path).unwrap();
            let drop_it = format!("ALTER TABLE {table} DROP COLUMN {column}");
            connection.execute(&drop_it, &[]).unwrap();
            drop(connection);
            let reason = refusal(&path);
            assert!(
                reason.contains(&format!("no such column: {column}")),
                "{reason}"
            );
        }
    }

    #[test]
    fn many_can_create_the_same_database_at_once() {
        let scratch = Scratch::new();
        for round in 0..20 {
            let path = scratch.join(format!("new/{round}/state.db"));
            let start = Barrier::new(4);
            thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        start.wait();
                        let connection = open(&path).unwrap();
                        let count = "SELECT COUNT(*) FROM schema_version";
                        assert_eq!(connection.number(count, &[]).unwrap(), 1);
                    });
                }
            });
        }
    }

    #[test]
    fn a_path_is_a_path_whatever_it_looks_like() {
        let scratch = Scratch::new();
        for name in ["file:state.db?mode=memory", ":memory:", "a b/ü%20#?.db"] {
            let path = scratch.join(name);
            drop(open(&path).unwrap());
            assert!(path.is_file(), "{name}");
        }
        for (path, reason) in [
            (scratch.join(""), "unable to open database file"),
            (scratch.join(":memory:/state.db"), "File exists"),
            (scratch.join("nul\0.db"), "nul byte"),
        ] {
            let failure = open(&path).unwrap_err();
            assert!(matches!(failure, StoreError::Sqlite(_)));
            assert!(failure.to_string().contains(reason), "{failure}");
        }
    }

    #[test]
    fn a_file_that_may_not_be_written_is_refused_when_it_is_opened() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let whole = filled(&path);
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();
        // The superuser may write to it all the same.
        if fs::OpenOptions::new().append(true).open(&path).is_err() {
            assert!(refusal(&path).contains("it can only be read"));
            assert_eq!(fs::read(&path).unwrap(), whole);
        }
    }
}
