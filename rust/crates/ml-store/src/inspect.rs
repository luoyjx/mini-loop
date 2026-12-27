//! Looking into a database without leaving a trace.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use ml_protocol::Json;
use ml_protocol::json::JsonError;

use crate::schema;
use crate::sqlite::{self, Connection};
use crate::state::{self, SCHEMA_VERSION, StoreError};

/// What a database holds that this program refuses to read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Findings {
    /// The version of its schema; 0 if nothing has been created in it yet.
    pub schema: i64,
    /// For each table and kind of problem, how many rows have it.
    pub refused: Vec<(&'static str, String, u64)>,
    /// For each table with JSON in it, how many rows it has.
    pub rows: Vec<(&'static str, u64)>,
}

/// How long one attempt waits for somebody else who has the database locked.
const PATIENCE: Duration = Duration::from_secs(1);

/// A column with JSON, and how the store reads it.
type Column = (&'static str, fn(&[u8]) -> Result<(), JsonError>);

const TABLES: [(&str, &[Column]); 3] = [
    ("sessions", &[("todos", list), ("pending_steering", list)]),
    (
        "messages",
        &[("payload", |text| Json::parse_bytes(text).map(|_| ()))],
    ),
    (
        "events",
        &[("payload", |text| state::object(text).map(|_| ()))],
    ),
];

fn list(text: &[u8]) -> Result<(), JsonError> {
    state::list(text).map(|_| ())
}

/// Looks through a database without changing it, for whoever wants to know before using it.
pub fn inspect(path: &Path) -> Result<Findings, StoreError> {
    let look = || {
        let file = path.canonicalize()?;
        let mut attempts = 5;
        loop {
            let before = at_rest(&file)?;
            let findings = examine(&file, before.is_some());
            attempts -= 1;
            // Whoever opens or closes the database in the meantime moves rows between the
            // file and its log, and creates or removes the log.
            let settled = match before {
                Some(_) => at_rest(&file)? == before,
                None => findings.is_ok() || attempts == 0,
            };
            if settled {
                return findings;
            }
            if attempts == 0 {
                let reason = "other programs keep changing it. Try again".to_owned();
                return Err(StoreError::Sqlite(reason));
            }
            thread::sleep(Duration::from_millis(10));
        }
    };
    look().map_err(|error: StoreError| error.about(path))
}

/// If all rows are in the file itself: what changes when somebody writes to it. `None` if
/// some may be in a log, because a program has the database open or died while it had.
fn at_rest(file: &Path) -> io::Result<Option<(u64, u64, i64, i64)>> {
    // A log begins with a header. If there is nothing else in it, SQLite waits in vain for
    // the program that wrote the header to go on.
    let log_header = 32;
    if size(&beside(file, "-wal"))? > log_header || size(&beside(file, "-journal"))? > 0 {
        return Ok(None);
    }
    let file = file.metadata()?;
    Ok(Some((
        file.ino(),
        file.size(),
        file.mtime(),
        file.mtime_nsec(),
    )))
}

/// The size of a file, or 0 if there is none.
fn size(file: &Path) -> io::Result<u64> {
    match file.metadata() {
        Ok(file) => Ok(file.len()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    }
}

/// The file that SQLite keeps beside a database under this ending.
fn beside(file: &Path, ending: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

fn examine(file: &Path, at_rest: bool) -> Result<Findings, StoreError> {
    // SQLite creates a log even to read, unless it is told that the file cannot change. A
    // log that exists is read with the help of its index, which must not be updated.
    let parameters = if at_rest {
        "immutable=1"
    } else {
        "mode=ro&readonly_shm=1"
    };
    if !at_rest && beside(file, "-wal").exists() && !beside(file, "-shm").exists() {
        return Err(StoreError::Unusable(
            "its log, which ends in -wal, is there without the index of the log, which ends in \
             -shm. Copy that file too, or let one of the runtimes open the database"
                .to_owned(),
        ));
    }
    let name = CString::new(uri(file, parameters)).map_err(io::Error::from)?;
    let connection = Connection::open(&name, sqlite::READ_ONLY_URI, PATIENCE)?;
    let first = connection.number("PRAGMA schema_version", &[]);
    if first.is_err_and(|error| error.needs_to_write()) {
        return Err(StoreError::Unusable(
            "a program died while it was writing. Let one of the runtimes open the database, \
             which takes back what was not finished"
                .to_owned(),
        ));
    }
    let Some(schema) = schema::version(&connection)? else {
        return Ok(Findings::default());
    };
    if schema > SCHEMA_VERSION {
        return Err(schema::unsupported(schema));
    }
    let mut findings = Findings {
        schema,
        ..Findings::default()
    };
    for (table, columns) in TABLES {
        examine_table(&connection, table, columns, &mut findings)?;
    }
    Ok(findings)
}

fn examine_table(
    connection: &Connection,
    table: &'static str,
    columns: &[Column],
    findings: &mut Findings,
) -> Result<(), StoreError> {
    // An older schema lacks some of the columns.
    let mut present = Vec::new();
    for column in columns {
        let exists = "SELECT COUNT(*) FROM pragma_table_info(?1) WHERE name = ?2";
        if connection.number(exists, &[table.into(), column.0.into()])? > 0 {
            present.push(column);
        }
    }
    let names: String = present
        .iter()
        .map(|(name, _)| format!("{name}, "))
        .collect();
    let mut rows = connection.prepare(&format!("SELECT {names} rowid FROM {table}"))?;
    let mut count = 0;
    while let Some(row) = rows.step()? {
        count += 1;
        let problems = present.iter().enumerate().filter_map(|(at, (_, read))| {
            let error = read(row.bytes(at)).err()?.to_string();
            // The text begins with the place, which differs from row to row.
            let kind = error.split_once(": ").map_or(&*error, |(_, kind)| kind);
            Some(kind.to_owned())
        });
        let mut problems: Vec<String> = problems.collect();
        problems.dedup();
        for problem in problems {
            let known = findings
                .refused
                .iter_mut()
                .find(|(of, kind, _)| *of == table && *kind == problem);
            match known {
                Some((_, _, rows)) => *rows += 1,
                None => findings.refused.push((table, problem, 1)),
            }
        }
    }
    findings.rows.push((table, count));
    Ok(())
}

fn uri(file: &Path, parameters: &str) -> String {
    let mut uri = "file://".to_owned();
    for byte in file.as_os_str().as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' => {
                uri.push(char::from(*byte));
            }
            _ => uri += &format!("%{byte:02X}"),
        }
    }
    uri + "?" + parameters
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::Instant;

    use ml_contracts::{Expect, fixture};

    use super::*;
    use crate::support::Scratch;
    use crate::{Store, sqlite::READ_WRITE};

    /// Every file in a directory with its content.
    fn everything(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let entries = fs::read_dir(directory).unwrap();
        let mut files: Vec<_> = entries
            .map(|entry| entry.unwrap().path())
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect();
        files.sort();
        files
    }

    fn run(store: &Store, statement: &str) {
        store.connection().execute(statement, &[]).unwrap();
    }

    /// Copies a database without what a program that has it open keeps beside it.
    fn at_rest_in(directory: &Path, store: Store) -> PathBuf {
        let from = PathBuf::from(
            store
                .connection()
                .prepare("SELECT file FROM pragma_database_list")
                .and_then(|mut files| files.step().map(|row| row.unwrap().text(0).unwrap()))
                .unwrap(),
        );
        drop(store);
        let to = directory.join("copy.db");
        fs::copy(from, &to).unwrap();
        to
    }

    #[test]
    fn what_is_refused_is_counted_by_table_and_kind() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        run(
            &store,
            r#"INSERT INTO sessions (session_id, workspace, created_at, todos, pending_steering)
               VALUES ('a', '/', 1, '[NaN]', '[Infinity]'), ('b', '/', 1, '{}', '["\udfff"]'),
               ('c', '/', 1, '[]', ''), ('d', '/', 1, '[1, -Infinity]', '[]')"#,
        );
        run(
            &store,
            r#"INSERT INTO messages VALUES ('a', 1, 1, '{"x": "\ud800"}'), ('a', 2, 1, '"text"'),
               ('a', 3, 2, 'torn {'), ('b', 1, 1, '{}')"#,
        );
        run(
            &store,
            "INSERT INTO events VALUES ('a', 1, '{}'), ('a', 2, '\"text\"')",
        );
        let store_path = scratch.join("state.db");
        drop(store);
        let before = everything(&scratch);
        let findings = inspect(&store_path).unwrap();
        assert_eq!(everything(&scratch), before);
        assert_eq!(findings.schema, 7);
        assert_eq!(
            findings.rows,
            [("sessions", 4), ("messages", 4), ("events", 2)]
        );
        let refused: Vec<_> = findings
            .refused
            .iter()
            .map(|(table, kind, rows)| (*table, kind.as_str(), *rows))
            .collect();
        assert_eq!(
            refused,
            [
                ("sessions", "a number that is not finite", 2),
                ("sessions", "not a list", 1),
                ("sessions", "an unpaired surrogate", 1),
                ("messages", "an unpaired surrogate", 1),
                ("messages", "expected a value", 1),
                ("events", "not an object", 1),
            ]
        );
    }

    #[test]
    fn older_databases_are_read_and_nothing_is_converted() {
        let scratch = Scratch::new();
        let contract = fixture("sqlite-migrations");
        let mut schemas = Vec::new();
        for row in contract.list("rows") {
            let name = row.text("name");
            let directory = scratch.join(name);
            fs::create_dir(&directory).unwrap();
            let path = directory.join("state.db");
            let file = CString::new(path.to_str().unwrap()).unwrap();
            let connection = Connection::open(&file, READ_WRITE, PATIENCE).unwrap();
            for statement in row.text("seed_sql").split(';') {
                if !statement.trim().is_empty() {
                    connection.execute(statement, &[]).unwrap();
                }
            }
            drop(connection);
            let before = everything(&directory);
            let findings = inspect(&path);
            assert_eq!(everything(&directory), before, "{name}");
            let Ok(findings) = findings else {
                continue;
            };
            assert!(findings.refused.is_empty(), "{name}");
            let saved = u64::from(row.text("seed_sql").contains("INSERT INTO sessions"));
            if findings.schema > 0 {
                let rows = [("sessions", saved), ("messages", 0), ("events", 0)];
                assert_eq!(findings.rows, rows, "{name}");
            }
            schemas.push(findings.schema);
        }
        // Nothing yet, every version from 0 to 7, and the irregular ones.
        assert_eq!(schemas, [0, 0, 1, 2, 3, 4, 5, 6, 7, 7, 6, 3, 2, 1, 7]);
    }

    #[test]
    fn a_file_that_nobody_has_open_is_read_wherever_it_is() {
        let scratch = Scratch::new();
        let store = Store::open(&scratch.join("state.db")).unwrap();
        run(&store, "INSERT INTO events VALUES ('s', 1, '{}')");
        let directory = scratch.join("50% ü ?a=b&c#d+e");
        fs::create_dir(&directory).unwrap();
        let path = at_rest_in(&directory, store);
        let before = everything(&directory);
        let mode = |mode| fs::set_permissions(&directory, fs::Permissions::from_mode(mode));
        mode(0o500).unwrap();
        let findings = inspect(&path);
        mode(0o700).unwrap();
        assert_eq!(findings.unwrap().rows[2], ("events", 1));
        assert_eq!(everything(&directory), before);

        // The log is beside the file, not beside the link to it.
        let link = scratch.join("link.db");
        symlink(&path, &link).unwrap();
        let store = Store::open(&path).unwrap();
        run(&store, "INSERT INTO events VALUES ('s', 2, '{}')");
        assert_eq!(inspect(&link).unwrap().rows[2], ("events", 2));
        assert!(!scratch.join("link.db-wal").exists());
    }

    #[test]
    fn a_log_that_ends_early_is_read_up_to_there() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let store = Store::open(&path).unwrap();
        run(&store, "PRAGMA wal_checkpoint(TRUNCATE)");
        run(&store, "INSERT INTO events VALUES ('s', 1, '{}')");
        let whole = ["", "-wal", "-shm"].map(|ending| fs::read(beside(&path, ending)).unwrap());
        let length = whole[1].len();
        let (header, frame) = (32, 24 + 4_096);
        assert_eq!((length - header) % frame, 0);
        // The process that wrote it can have died at any time, also between the header and
        // the first page.
        for (at, end) in [0, 1, 31, 32, 33, header + frame, length - 1, length]
            .into_iter()
            .enumerate()
        {
            let directory = scratch.join(at.to_string());
            fs::create_dir(&directory).unwrap();
            let copy = directory.join("copy.db");
            let [file, log, index] = &whole;
            for (ending, content) in [("", &file[..]), ("-wal", &log[..end]), ("-shm", index)] {
                fs::write(beside(&copy, ending), content).unwrap();
            }
            let before = everything(&directory);
            let started = Instant::now();
            let findings = inspect(&copy).unwrap();
            assert!(started.elapsed() < PATIENCE, "{end}");
            assert_eq!(findings.rows[2], ("events", u64::from(end == length)));
            assert!(everything(&directory) == before, "{end}");
        }
    }

    #[test]
    fn what_a_dead_process_did_not_finish_is_not_taken_for_whole() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let copy = scratch.join("copy.db");
        let name = CString::new(path.to_str().unwrap()).unwrap();
        let connection = Connection::open(&name, READ_WRITE, PATIENCE).unwrap();
        // Without a log, changes go to the file, and what was there goes to a journal.
        for statement in [
            "CREATE TABLE t (x)",
            // Writes what does not fit into one page of memory before the transaction ends.
            "PRAGMA cache_size = 1",
            "PRAGMA cache_spill = 1",
            "BEGIN",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 9999) \
             INSERT INTO t SELECT hex(zeroblob(50)) FROM n",
        ] {
            connection.execute(statement, &[]).unwrap();
        }
        for ending in ["", "-journal"] {
            fs::copy(beside(&path, ending), beside(&copy, ending)).unwrap();
        }
        let journal = fs::read(beside(&copy, "-journal")).unwrap();
        assert!(journal.starts_with(b"\xd9\xd5\x05\xf9"), "it counts");
        let before = everything(&scratch);
        let reason = inspect(&copy).unwrap_err().to_string();
        assert!(reason.contains("died while it was writing"), "{reason}");
        assert!(everything(&scratch) == before);
    }

    #[test]
    fn what_cannot_be_inspected_says_why() {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let reason = |path: &Path| inspect(path).unwrap_err().to_string();
        assert!(reason(&path).contains("No such file"));
        assert!(!path.exists());
        fs::write(&path, "a text, and not a database at all").unwrap();
        assert!(reason(&path).contains("was never a database"));
        fs::write(&path, "").unwrap();
        assert_eq!(inspect(&path).unwrap(), Findings::default());

        let store = Store::open(&path).unwrap();
        run(&store, "INSERT INTO events VALUES ('s', 1, '{}')");
        // A copy without the index of the log.
        for ending in ["", "-wal"] {
            fs::copy(
                beside(&path, ending),
                scratch.join(format!("copy.db{ending}")),
            )
            .unwrap();
        }
        assert!(reason(&scratch.join("copy.db")).contains("Copy that file too"));
        assert!(!scratch.join("copy.db-shm").exists());

        run(&store, "UPDATE schema_version SET version = 8");
        assert!(reason(&path).contains("A newer runtime has written it"));
        run(&store, "DROP TABLE schema_version");
        assert!(reason(&path).contains("another program"));
    }
}
