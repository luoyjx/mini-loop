//! The part of the system's SQLite library that the store needs, made safe.
//!
//! The borrow checker keeps the library's rules: a connection is not `Sync`, so one thread
//! at a time uses it; a statement cannot outlive its connection; and what was read from a
//! row cannot outlive the step that led to it. The library copies whatever it is given.

use std::ffi::{CStr, c_char, c_int, c_uchar, c_void};
use std::fmt;
use std::ptr::{self, NonNull};
use std::slice;
use std::time::Duration;

/// Opens a file for reading and writing, and creates it if there is none.
pub(crate) const READ_WRITE: c_int = 0x2 | 0x4;
/// Opens an existing file for reading. Its name is a URI, which may hold parameters.
pub(crate) const READ_ONLY_URI: c_int = 0x1 | 0x40;
/// Leaves it to the caller that one thread at a time uses the connection.
const NO_MUTEX: c_int = 0x8000;

const OK: c_int = 0;
const BUSY: c_int = 5;
const READ_ONLY: c_int = 8;
const CORRUPT: c_int = 11;
const NOT_A_DATABASE: c_int = 26;
const ROW: c_int = 100;
const DONE: c_int = 101;

/// The type of a column that holds NULL.
const NULL: c_int = 5;
/// The encoding of all text here.
const UTF8: c_uchar = 1;
/// `SQLITE_TRANSIENT`: the library copies the text before it returns.
const COPY: *const c_void = ptr::without_provenance(usize::MAX);

/// `struct sqlite3`, whose contents only the library knows.
#[repr(C)]
struct RawConnection([u8; 0]);

/// `struct sqlite3_stmt`, likewise.
#[repr(C)]
struct RawStatement([u8; 0]);

#[link(name = "sqlite3")]
#[allow(unsafe_code)]
unsafe extern "C" {
    safe fn sqlite3_threadsafe() -> c_int;
    fn sqlite3_open_v2(
        name: *const c_char,
        connection: *mut *mut RawConnection,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(connection: *mut RawConnection) -> c_int;
    fn sqlite3_errmsg(connection: *mut RawConnection) -> *const c_char;
    fn sqlite3_busy_timeout(connection: *mut RawConnection, milliseconds: c_int) -> c_int;
    fn sqlite3_db_readonly(connection: *mut RawConnection, name: *const c_char) -> c_int;
    fn sqlite3_get_autocommit(connection: *mut RawConnection) -> c_int;
    fn sqlite3_changes(connection: *mut RawConnection) -> c_int;
    fn sqlite3_prepare_v2(
        connection: *mut RawConnection,
        sql: *const c_char,
        length: c_int,
        statement: *mut *mut RawStatement,
        rest: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(statement: *mut RawStatement) -> c_int;
    fn sqlite3_reset(statement: *mut RawStatement) -> c_int;
    fn sqlite3_step(statement: *mut RawStatement) -> c_int;
    fn sqlite3_bind_null(statement: *mut RawStatement, at: c_int) -> c_int;
    fn sqlite3_bind_int64(statement: *mut RawStatement, at: c_int, value: i64) -> c_int;
    fn sqlite3_bind_double(statement: *mut RawStatement, at: c_int, value: f64) -> c_int;
    fn sqlite3_bind_text64(
        statement: *mut RawStatement,
        at: c_int,
        text: *const c_char,
        length: u64,
        destructor: *const c_void,
        encoding: c_uchar,
    ) -> c_int;
    fn sqlite3_data_count(statement: *mut RawStatement) -> c_int;
    fn sqlite3_column_type(statement: *mut RawStatement, column: c_int) -> c_int;
    fn sqlite3_column_int64(statement: *mut RawStatement, column: c_int) -> i64;
    fn sqlite3_column_double(statement: *mut RawStatement, column: c_int) -> f64;
    fn sqlite3_column_text(statement: *mut RawStatement, column: c_int) -> *const c_uchar;
    fn sqlite3_column_bytes(statement: *mut RawStatement, column: c_int) -> c_int;
}

/// Why SQLite did not do it, in its own words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Error {
    code: c_int,
    message: String,
}

impl Error {
    /// Whether the file is damaged or was never a database.
    pub(crate) fn is_unreadable(&self) -> bool {
        matches!(self.code, CORRUPT | NOT_A_DATABASE)
    }

    /// Whether somebody else has a lock that is in the way.
    pub(crate) fn is_busy(&self) -> bool {
        self.code == BUSY
    }

    /// Whether it cannot go on without changing a file that was opened to be read.
    pub(crate) fn needs_to_write(&self) -> bool {
        self.code == READ_ONLY
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// An open database.
#[derive(Debug)]
pub(crate) struct Connection(NonNull<RawConnection>);

// SAFETY: `open` makes sure that the library was built for programs with several threads.
// Then a connection is not tied to the thread that opened it, as long as no two threads use
// it at once; and they cannot, because it is not `Sync`.
#[allow(unsafe_code)]
unsafe impl Send for Connection {}

impl Connection {
    /// Opens the file `name`, and waits up to `patience` when somebody else has it locked.
    #[allow(unsafe_code)]
    pub(crate) fn open(name: &CStr, flags: c_int, patience: Duration) -> Result<Connection, Error> {
        let refusal = |message: &str| Error {
            code: 1,
            message: message.to_owned(),
        };
        if sqlite3_threadsafe() == 0 {
            return Err(refusal("this SQLite library is not made for threads"));
        }
        let mut raw = ptr::null_mut();
        // SAFETY: `name` ends with a NUL byte, `raw` has room for the result, and without
        // the name of a file system the library takes its own.
        let code =
            unsafe { sqlite3_open_v2(name.as_ptr(), &mut raw, flags | NO_MUTEX, ptr::null()) };
        // Also a failure leaves a connection behind, which says why and must be closed.
        let raw = NonNull::new(raw).ok_or_else(|| refusal("out of memory"))?;
        let connection = Connection(raw);
        connection.check(code)?;
        connection.wait_for_locks(patience)?;
        Ok(connection)
    }

    /// Sets how long to wait when somebody else has a lock.
    #[allow(unsafe_code)]
    pub(crate) fn wait_for_locks(&self, patience: Duration) -> Result<(), Error> {
        let milliseconds = c_int::try_from(patience.as_millis()).unwrap_or(c_int::MAX);
        // SAFETY: the connection is open.
        self.check(unsafe { sqlite3_busy_timeout(self.0.as_ptr(), milliseconds) })
    }

    /// Whether the file can only be read. The library opens it then all the same, whatever
    /// it was asked for, and fails at the first change.
    #[allow(unsafe_code)]
    pub(crate) fn is_read_only(&self) -> bool {
        // SAFETY: the connection is open, and the name ends with a NUL byte.
        unsafe { sqlite3_db_readonly(self.0.as_ptr(), c"main".as_ptr()) != 0 }
    }

    fn check(&self, code: c_int) -> Result<(), Error> {
        if code == OK {
            Ok(())
        } else {
            Err(self.error(code))
        }
    }

    #[allow(unsafe_code)]
    fn error(&self, code: c_int) -> Error {
        // SAFETY: the connection is open. The library returns text that ends with a NUL
        // byte and that lasts until the next call, and it is copied before that.
        let message = unsafe { CStr::from_ptr(sqlite3_errmsg(self.0.as_ptr())) };
        let message = message.to_string_lossy().into_owned();
        Error { code, message }
    }

    /// Compiles one statement.
    #[allow(unsafe_code)]
    pub(crate) fn prepare(&self, sql: &str) -> Result<Statement<'_>, Error> {
        let mut raw = ptr::null_mut();
        let length = c_int::try_from(sql.len()).unwrap_or(c_int::MAX);
        // SAFETY: the connection is open, `length` is no longer than `sql`, and `raw` has
        // room for the result. Nobody wants to know where the statement ends.
        let code = unsafe {
            let sql = sql.as_ptr().cast();
            sqlite3_prepare_v2(self.0.as_ptr(), sql, length, &mut raw, ptr::null_mut())
        };
        self.check(code)?;
        let raw = NonNull::new(raw).ok_or_else(|| Error {
            code: 1,
            message: "not a statement".to_owned(),
        })?;
        Ok(Statement {
            connection: self,
            raw,
        })
    }

    /// Runs one statement to its end and returns how many rows it changed, if it is one
    /// that changes rows.
    pub(crate) fn execute(&self, sql: &str, values: &[Value<'_>]) -> Result<usize, Error> {
        self.prepare(sql)?.execute(values)
    }

    /// The whole number that a query yields, or 0 if it yields nothing.
    pub(crate) fn number(&self, sql: &str, values: &[Value<'_>]) -> Result<i64, Error> {
        let mut query = self.prepare(sql)?;
        query.bind(values)?;
        Ok(query.step()?.map_or(0, |row| row.integer(0)))
    }

    /// Begins a transaction that has the right to write from its start. What it reads
    /// cannot change before it ends.
    pub(crate) fn begin(&self) -> Result<Transaction<'_>, Error> {
        self.execute("BEGIN IMMEDIATE", &[])?;
        Ok(Transaction(self))
    }
}

impl Drop for Connection {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the connection is open, and nothing uses it afterwards: statements
        // borrow it, so they are gone. One that was leaked would make the library refuse
        // and keep both.
        unsafe { sqlite3_close(self.0.as_ptr()) };
    }
}

/// Changes that become valid together. Dropped without [`commit`](Self::commit), also by a
/// panic, it takes them back.
pub(crate) struct Transaction<'c>(&'c Connection);

impl Transaction<'_> {
    /// Makes the changes valid.
    pub(crate) fn commit(self) -> Result<(), Error> {
        self.0.execute("COMMIT", &[]).map(|_| ())
    }
}

impl Drop for Transaction<'_> {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the connection is open.
        let ended = unsafe { sqlite3_get_autocommit(self.0.0.as_ptr()) } != 0;
        // After some errors the library has already done it.
        if !ended {
            let _ = self.0.execute("ROLLBACK", &[]);
        }
    }
}

/// A value for a place in a statement.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Value<'a> {
    Null,
    Integer(i64),
    Real(f64),
    Text(&'a str),
}

impl From<i64> for Value<'_> {
    fn from(value: i64) -> Self {
        Value::Integer(value)
    }
}

impl From<f64> for Value<'_> {
    fn from(value: f64) -> Self {
        Value::Real(value)
    }
}

impl<'a> From<&'a str> for Value<'a> {
    fn from(value: &'a str) -> Self {
        Value::Text(value)
    }
}

impl<'a> From<&'a String> for Value<'a> {
    fn from(value: &'a String) -> Self {
        Value::Text(value)
    }
}

impl<'a, T: Into<Value<'a>>> From<Option<T>> for Value<'a> {
    fn from(value: Option<T>) -> Self {
        value.map_or(Value::Null, Into::into)
    }
}

/// A compiled statement.
pub(crate) struct Statement<'c> {
    connection: &'c Connection,
    raw: NonNull<RawStatement>,
}

impl Statement<'_> {
    /// Goes back to the start and fills in `?1`, `?2` and so on.
    #[allow(unsafe_code)]
    pub(crate) fn bind(&mut self, values: &[Value<'_>]) -> Result<(), Error> {
        self.reset();
        let raw = self.raw.as_ptr();
        for (at, value) in (1..).zip(values) {
            // SAFETY: the statement is compiled and not running. The library refuses a place
            // that it does not have, and copies the text, whose length is given.
            let code = unsafe {
                match *value {
                    Value::Null => sqlite3_bind_null(raw, at),
                    Value::Integer(value) => sqlite3_bind_int64(raw, at, value),
                    Value::Real(value) => sqlite3_bind_double(raw, at, value),
                    Value::Text(text) => {
                        let length = text.len() as u64;
                        sqlite3_bind_text64(raw, at, text.as_ptr().cast(), length, COPY, UTF8)
                    }
                }
            };
            self.connection.check(code)?;
        }
        Ok(())
    }

    /// The next row. After the last one, and after an error, the statement holds no lock
    /// and can run again.
    #[allow(unsafe_code)]
    pub(crate) fn step(&mut self) -> Result<Option<Row<'_>>, Error> {
        // SAFETY: the statement is compiled, and its connection is open.
        let code = unsafe { sqlite3_step(self.raw.as_ptr()) };
        if code == ROW {
            return Ok(Some(Row(self)));
        }
        let end = if code == DONE {
            Ok(None)
        } else {
            Err(self.connection.error(code))
        };
        self.reset();
        end
    }

    /// Runs the statement to its end with these values. Returns how many rows it changed.
    #[allow(unsafe_code)]
    pub(crate) fn execute(&mut self, values: &[Value<'_>]) -> Result<usize, Error> {
        self.bind(values)?;
        while self.step()?.is_some() {}
        // SAFETY: the connection is open.
        let changed = unsafe { sqlite3_changes(self.connection.0.as_ptr()) };
        Ok(usize::try_from(changed).unwrap_or(0))
    }

    #[allow(unsafe_code)]
    fn reset(&mut self) {
        // SAFETY: the statement is compiled. The result repeats an error that is known.
        unsafe { sqlite3_reset(self.raw.as_ptr()) };
    }
}

impl Drop for Statement<'_> {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the statement is compiled, its connection is still open, and nothing uses
        // it afterwards. The result repeats an error that is known.
        unsafe { sqlite3_finalize(self.raw.as_ptr()) };
    }
}

/// The row at which a statement stands. Its columns are counted from 0.
pub(crate) struct Row<'s>(&'s Statement<'s>);

impl Row<'_> {
    /// The arguments that all functions for columns take. They may be called because this
    /// type exists only while the statement stands at a row, and because the column exists.
    #[allow(unsafe_code)]
    fn place(&self, column: usize) -> (*mut RawStatement, c_int) {
        let raw = self.0.raw.as_ptr();
        // SAFETY: the statement is compiled.
        let count = unsafe { sqlite3_data_count(raw) };
        let column = c_int::try_from(column).unwrap_or(c_int::MAX);
        assert!(
            column < count,
            "the statement does not select column {column}"
        );
        (raw, column)
    }

    /// The whole number in a column, converted if it holds something else.
    #[allow(unsafe_code)]
    pub(crate) fn integer(&self, column: usize) -> i64 {
        let (raw, column) = self.place(column);
        // SAFETY: see `place`.
        unsafe { sqlite3_column_int64(raw, column) }
    }

    /// The number in a column, converted if it holds something else.
    #[allow(unsafe_code)]
    pub(crate) fn real(&self, column: usize) -> f64 {
        let (raw, column) = self.place(column);
        // SAFETY: see `place`.
        unsafe { sqlite3_column_double(raw, column) }
    }

    /// The bytes of the text in a column, converted if it holds something else. Empty for
    /// NULL.
    #[allow(unsafe_code)]
    pub(crate) fn bytes(&self, column: usize) -> &[u8] {
        let (raw, column) = self.place(column);
        // SAFETY: see `place`. The length belongs to the text because it is asked for after
        // it. The text stays where it is until the statement moves on, and that needs a
        // unique borrow, which the lifetime of the result excludes; the functions above read
        // it without changing it.
        unsafe {
            let start = sqlite3_column_text(raw, column);
            let length = usize::try_from(sqlite3_column_bytes(raw, column)).unwrap_or(0);
            if start.is_null() {
                &[]
            } else {
                slice::from_raw_parts(start, length)
            }
        }
    }

    /// The text in a column. An error if it is not UTF-8.
    pub(crate) fn text(&self, column: usize) -> Result<String, Error> {
        match std::str::from_utf8(self.bytes(column)) {
            Ok(text) => Ok(text.to_owned()),
            Err(error) => Err(Error {
                code: CORRUPT,
                message: format!("a text column holds {error}"),
            }),
        }
    }

    /// What `read` finds in a column, unless it holds NULL.
    #[allow(unsafe_code)]
    pub(crate) fn optional<T>(&self, column: usize, read: fn(&Self, usize) -> T) -> Option<T> {
        let (raw, place) = self.place(column);
        // SAFETY: see `place`.
        let kind = unsafe { sqlite3_column_type(raw, place) };
        (kind != NULL).then(|| read(self, column))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        Connection::open(c":memory:", READ_WRITE, Duration::ZERO).unwrap()
    }

    fn numbers(connection: &Connection) -> Vec<i64> {
        let mut statement = connection.prepare("SELECT x FROM t ORDER BY x").unwrap();
        let mut numbers = Vec::new();
        while let Some(row) = statement.step().unwrap() {
            numbers.push(row.integer(0));
        }
        numbers
    }

    #[test]
    fn values_come_back_as_they_were_stored() {
        let connection = memory();
        let long = "x".repeat(100_000);
        let texts = ["", "\0", "a\0b\0", "汉字😀 é\u{2028}\n", long.as_str()];
        connection.execute("CREATE TABLE t (x)", &[]).unwrap();
        let mut insert = connection.prepare("INSERT INTO t VALUES (?1)").unwrap();
        for text in texts {
            assert_eq!(insert.execute(&[text.into()]).unwrap(), 1);
        }
        for value in [
            Value::from(i64::MIN),
            Value::from(0.1),
            Value::from(None::<&str>),
        ] {
            insert.execute(&[value]).unwrap();
        }
        let mut select = connection
            .prepare("SELECT x, length(CAST(x AS BLOB)) FROM t ORDER BY rowid")
            .unwrap();
        for text in texts {
            let row = select.step().unwrap().unwrap();
            assert_eq!(row.text(0).unwrap(), text);
            assert_eq!(row.integer(1), i64::try_from(text.len()).unwrap());
            assert_eq!(
                row.optional(0, Row::text),
                Some(Ok(text.to_owned())),
                "empty text is not NULL"
            );
        }
        assert_eq!(select.step().unwrap().unwrap().integer(0), i64::MIN);
        assert_eq!(select.step().unwrap().unwrap().real(0), 0.1);
        let row = select.step().unwrap().unwrap();
        assert_eq!(row.optional(0, Row::real), None);
        assert_eq!((row.bytes(0), row.integer(0)), (&[][..], 0));
        assert!(select.step().unwrap().is_none());
        assert!(
            select.step().unwrap().is_some(),
            "a statement can run again"
        );
    }

    #[test]
    fn errors_are_sqlites_own() {
        let connection = memory();
        let error = |sql: &str| connection.execute(sql, &[]).unwrap_err().to_string();
        assert_eq!(error("SELECT * FROM t"), "no such table: t");
        assert_eq!(error("SELEC"), "near \"SELEC\": syntax error");
        assert_eq!(error("  "), "not a statement");
        connection
            .execute("CREATE TABLE t (x UNIQUE)", &[])
            .unwrap();
        connection.execute("INSERT INTO t VALUES (1)", &[]).unwrap();
        assert_eq!(
            error("INSERT INTO t VALUES (1)"),
            "UNIQUE constraint failed: t.x"
        );
        let mut statement = connection.prepare("SELECT ?1").unwrap();
        let excess = statement.bind(&[Value::Null, Value::Null]);
        assert_eq!(excess.unwrap_err().to_string(), "column index out of range");
        let missing = Connection::open(c"/nowhere/at/all", READ_ONLY_URI, Duration::ZERO);
        assert_eq!(
            missing.unwrap_err().to_string(),
            "unable to open database file"
        );
    }

    #[test]
    fn text_that_is_not_utf8_is_an_error() {
        let connection = memory();
        let mut statement = connection
            .prepare("SELECT CAST(x'61ff' AS TEXT), x'61'")
            .unwrap();
        let row = statement.step().unwrap().unwrap();
        assert_eq!(row.bytes(0), b"a\xff");
        assert!(row.text(0).unwrap_err().to_string().contains("utf-8"));
        assert_eq!(row.text(1).unwrap(), "a", "a blob is read like text");
    }

    #[test]
    #[should_panic(expected = "does not select column 1")]
    fn a_column_that_was_not_selected_cannot_be_read() {
        let connection = memory();
        let mut statement = connection.prepare("SELECT 1").unwrap();
        statement.step().unwrap().unwrap().integer(1);
    }

    #[test]
    fn a_transaction_counts_only_when_it_is_committed() {
        let connection = memory();
        connection
            .execute("CREATE TABLE t (x UNIQUE)", &[])
            .unwrap();
        let insert = |x: i64| connection.execute("INSERT INTO t VALUES (?1)", &[x.into()]);

        let transaction = connection.begin().unwrap();
        insert(1).unwrap();
        assert!(connection.begin().is_err(), "transactions do not nest");
        transaction.commit().unwrap();

        let transaction = connection.begin().unwrap();
        insert(2).unwrap();
        assert!(insert(1).is_err());
        drop(transaction);
        assert_eq!(numbers(&connection), [1]);

        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _transaction = connection.begin().unwrap();
            insert(3).unwrap();
            panic!("in the middle");
        }));
        assert!(panic.is_err());
        assert_eq!(numbers(&connection), [1]);

        // The library ends this transaction by itself.
        let transaction = connection.begin().unwrap();
        insert(4).unwrap();
        assert!(
            connection
                .execute("INSERT OR ROLLBACK INTO t VALUES (1)", &[])
                .is_err()
        );
        drop(transaction);
        assert_eq!(numbers(&connection), [1]);
        connection.begin().unwrap().commit().unwrap();
    }
}
