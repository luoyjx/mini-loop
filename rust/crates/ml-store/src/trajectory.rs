//! A file for each turn with everything that happened in it, for whoever audits it.
//!
//! Every line is one JSON object: first how the turn began, then its events, at last how it
//! ended. Lines are only added, so what a process wrote before it died can still be read.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ml_protocol::{Json, Masked, Object, Problems, SessionId, Style, clock, ids, object, text};

use crate::files::{self, PRIVATE_FILE};

const SCHEMA: &str = "mini-loop.trajectory.v1";
/// The fields that hold what people and models wrote.
const CONTENT: [&str; 11] = [
    "content",
    "error",
    "input",
    "message",
    "model_input",
    "model_output",
    "output",
    "prompt",
    "summary",
    "system",
    "text",
];
/// The most characters of the input that a summary shows.
const PREVIEW: usize = 160;

/// The name of a trajectory: `traj_` and 24 hexadecimal digits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TrajectoryId(String);

impl TrajectoryId {
    /// Reads a name from outside. `None` if it is not one, for example because it is a path.
    pub fn parse(text: &str) -> Option<TrajectoryId> {
        let digits = text.strip_prefix("traj_")?;
        let valid = digits.len() == 24
            && digits
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        valid.then(|| TrajectoryId(text.to_owned()))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why a trajectory could not be read.
#[derive(Debug)]
pub enum TrajectoryError {
    /// There is no such trajectory.
    Missing,
    /// The file could not be read or written.
    Io(io::Error),
}

impl fmt::Display for TrajectoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrajectoryError::Missing => f.write_str("there is no such trajectory"),
            TrajectoryError::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for TrajectoryError {}

impl From<io::Error> for TrajectoryError {
    fn from(error: io::Error) -> TrajectoryError {
        TrajectoryError::Io(error)
    }
}

impl From<TrajectoryError> for io::Error {
    fn from(error: TrajectoryError) -> io::Error {
        match error {
            TrajectoryError::Missing => io::Error::new(io::ErrorKind::NotFound, error),
            TrajectoryError::Io(error) => error,
        }
    }
}

/// How a turn begins.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    /// The session.
    pub session: &'a SessionId,
    /// Whose it is.
    pub owner: &'a str,
    /// The number of the turn.
    pub run_index: u64,
    /// What the turn was asked.
    pub input: &'a Masked<String>,
    /// The model, the workspace, the system prompt and so on.
    pub metadata: &'a Masked<Object>,
}

/// How a turn ended.
#[derive(Clone, Copy, Debug)]
pub struct End<'a> {
    /// `completed`, `cancelled` and so on.
    pub status: &'a str,
    /// The answer.
    pub output: Option<&'a Masked<String>>,
    /// What went wrong.
    pub error: Option<&'a Masked<String>>,
    /// How long it took.
    pub duration_ms: f64,
}

/// The trajectories in one directory.
#[derive(Debug)]
pub struct Trajectories {
    root: PathBuf,
    capture_content: bool,
    /// The trajectories that this process has begun and not ended. Whoever writes to a file
    /// holds the lock.
    active: Mutex<HashSet<TrajectoryId>>,
    problems: Problems,
}

/// A trajectory without its events.
struct Record {
    /// Whether this process was still recording it when we began to read.
    running: bool,
    start: Object,
    end: Option<Object>,
    counts: Counts,
    /// Whether there are lines that could not be read.
    damaged: bool,
}

#[derive(Default)]
struct Counts {
    events: u64,
    model_calls: u64,
    tool_calls: u64,
    tool_errors: u64,
    errors: u64,
}

impl Trajectories {
    /// Keeps trajectories in `root`. Without `capture_content`, what people and models
    /// wrote is replaced by its size.
    pub fn open(root: &Path, capture_content: bool) -> io::Result<Trajectories> {
        let (root, _) = files::create_root(root)?;
        Ok(Trajectories {
            root,
            capture_content,
            active: Mutex::default(),
            problems: Problems::default(),
        })
    }

    fn active(&self) -> MutexGuard<'_, HashSet<TrajectoryId>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins the trajectory of a turn.
    pub fn start(&self, start: Start<'_>) -> io::Result<TrajectoryId> {
        let id = TrajectoryId(format!("traj_{}", ids::random_hex(12)));
        self.start_at(id, start, clock::now())
    }

    pub(crate) fn start_at(
        &self,
        id: TrajectoryId,
        start: Start<'_>,
        now: f64,
    ) -> io::Result<TrajectoryId> {
        let line = self.line(object! {
            "record_type" => "trajectory_start",
            "schema_version" => SCHEMA,
            "trajectory_id" => id.as_str(),
            "trace_id" => id.as_str(),
            "group_id" => start.session,
            "session" => start.session,
            "owner" => start.owner,
            "run_index" => start.run_index,
            "started_at" => now,
            "input" => start.input.as_str(),
            "metadata" => Object::clone(start.metadata),
        });
        let mut active = self.active();
        let mut options = OpenOptions::new();
        let file = self.file(&id, options.append(true).create_new(true))?;
        if let Err(error) = add(&file, &line) {
            // Without its beginning nobody knows whose it is, so nobody would delete it.
            let _ = fs::remove_file(self.path(&id));
            return Err(error);
        }
        active.insert(id.clone());
        Ok(id)
    }

    /// Adds an event.
    pub fn append(&self, id: &TrajectoryId, event: &Masked<Object>) -> io::Result<()> {
        let mut event = Object::clone(event);
        event.insert("record_type", "event");
        let line = self.line(event);
        let _writing = self.active();
        add(&self.file(id, OpenOptions::new().append(true))?, &line)
    }

    /// Ends the trajectory.
    pub fn finish(&self, id: &TrajectoryId, end: End<'_>) -> io::Result<()> {
        self.finish_at(id, end, clock::now())
    }

    pub(crate) fn finish_at(&self, id: &TrajectoryId, end: End<'_>, now: f64) -> io::Result<()> {
        let record = self.read(id, drop);
        // The turn is over, whether or not that can be written.
        let mut active = self.active();
        active.remove(id);
        let record = record?;
        let line = self.line(object! {
            "record_type" => "trajectory_end",
            "trajectory_id" => id.as_str(),
            "trace_id" => id.as_str(),
            "group_id" => record.group(),
            "session" => record.start.get("session"),
            "owner" => record.owner(),
            "status" => end.status,
            "ended_at" => now,
            "duration_ms" => text::round3(end.duration_ms),
            "output" => end.output.map(|output| output.as_str()),
            "error" => end.error.map(|error| error.as_str()),
            "metrics" => record.counts.to_json(),
        });
        add(&self.file(id, OpenOptions::new().append(true))?, &line)
    }

    /// A record as it is written, without content if that is not wanted.
    fn line(&self, record: Object) -> String {
        let mut record = Json::Object(record);
        if !self.capture_content {
            record = without_content(record);
        }
        let mut line = record.write(Style::COMPACT);
        line.push('\n');
        line
    }

    /// Opens the file of a trajectory. It is an error if a symbolic link is in its place.
    fn file(&self, id: &TrajectoryId, options: &mut OpenOptions) -> Result<File, TrajectoryError> {
        // Without O_NONBLOCK, a pipe in the place of the file would keep us waiting.
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
        let path = self.path(id);
        match options.custom_flags(flags).mode(PRIVATE_FILE).open(path) {
            Ok(file) if file.metadata()?.is_file() => Ok(file),
            Ok(_) => Err(TrajectoryError::Missing),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(TrajectoryError::Missing),
            Err(error) => Err(TrajectoryError::Io(error)),
        }
    }

    fn path(&self, id: &TrajectoryId) -> PathBuf {
        self.root.join(format!("{}.jsonl", id.0))
    }

    /// Reads a trajectory line by line and hands over its events.
    fn read(
        &self,
        id: &TrajectoryId,
        mut event: impl FnMut(Object),
    ) -> Result<Record, TrajectoryError> {
        // Asked before the file is read. If the turn ended between the two, it would have no
        // end in what was read and not be running either, as if it had been interrupted.
        let running = self.active().contains(id);
        let mut lines = Lines::of(self.file(id, OpenOptions::new().read(true))?);
        let start = lines.header()?;
        let mut end = None;
        let mut counts = Counts::default();
        while let Some(record) = lines.next()? {
            match record.str("record_type") {
                Some("trajectory_end") => end = Some(record),
                Some("event") => {
                    counts.add(&record);
                    event(record);
                }
                _ => {}
            }
        }
        Ok(Record {
            running,
            start,
            end,
            counts,
            damaged: lines.damaged,
        })
    }

    /// The whole trajectory. Check [`size`](Self::size) before.
    pub fn get(&self, id: &TrajectoryId) -> Result<Object, TrajectoryError> {
        let mut events = Vec::new();
        let record = self.read(id, |event| events.push(Json::Object(event)))?;
        let (start, end) = (&record.start, record.end.as_ref());
        let of_end = |key| end.and_then(|end| end.get(key));
        let schema = start.get("schema_version");
        let mut whole = object! {"schema_version" => schema.map_or(SCHEMA.into(), Json::from)};
        record.describe(id, &mut whole);
        whole.insert("input", start.get("input"));
        whole.insert("output", of_end("output"));
        whole.insert("error", of_end("error"));
        let metadata = start.get("metadata").cloned();
        whole.insert("metadata", metadata.unwrap_or(Object::new().into()));
        whole.insert("metrics", record.metrics());
        whole.insert("events", events);
        whole.insert("partial", record.is_partial());
        Ok(whole)
    }

    /// What a list shows of it. Reads the file without keeping it in memory.
    pub fn summary(&self, id: &TrajectoryId) -> Result<Object, TrajectoryError> {
        let record = self.read(id, drop)?;
        let metadata = match record.start.get("metadata") {
            Some(Json::Object(metadata)) => metadata,
            Some(other) if is_true(other) => return Err(damaged("its metadata are no object")),
            _ => &Object::new(),
        };
        let input = match record.start.get("input") {
            Some(Json::Str(input)) if text::len(input) > PREVIEW => {
                Json::Str(text::head(input, PREVIEW - 1).to_owned() + "…")
            }
            input => input.into(),
        };
        let mut summary = Object::new();
        record.describe(id, &mut summary);
        summary.insert("metrics", record.metrics());
        summary.insert("partial", record.is_partial());
        summary.insert("input_preview", input);
        for key in ["model", "workspace", "build"] {
            summary.insert(key, metadata.get(key));
        }
        Ok(summary)
    }

    /// The summaries of the newest trajectories, of one session if it is given.
    pub fn list(&self, session: Option<&SessionId>, limit: usize) -> Vec<Object> {
        let mut found = self.find(session).unwrap_or_else(|error| {
            self.problems
                .report(format!("cannot list the trajectories: {error}"));
            Vec::new()
        });
        found.sort_by(|(id, started), (other, later)| {
            later.total_cmp(started).then_with(|| id.0.cmp(&other.0))
        });
        let summaries = found.iter().filter_map(|(id, _)| match self.summary(id) {
            Ok(summary) => Some(summary),
            Err(error) => {
                self.report_unreadable(id.as_str(), &error);
                None
            }
        });
        summaries.take(limit).collect()
    }

    /// How many trajectories a session has.
    pub fn count(&self, session: &SessionId) -> usize {
        self.find(Some(session)).map_or(0, |found| found.len())
    }

    /// The trajectories, of one session if it is given, and when each began. Reads only how
    /// they begin, because there may be many long ones.
    fn find(&self, session: Option<&SessionId>) -> io::Result<Vec<(TrajectoryId, f64)>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let name = entry?.file_name();
            let name = name.to_string_lossy();
            let Some(stem) = name.strip_suffix(".jsonl") else {
                continue;
            };
            let Some(id) = TrajectoryId::parse(stem) else {
                continue;
            };
            let file = self.file(&id, OpenOptions::new().read(true));
            match file.and_then(|file| Lines::of(file).header()) {
                Ok(start) => {
                    if session.is_none_or(|session| start.str("session") == Some(session.as_str()))
                    {
                        let started = start.get("started_at").and_then(Json::as_f64);
                        found.push((id, started.unwrap_or(0.0)));
                    }
                }
                Err(error) => self.report_unreadable(stem, &error),
            }
        }
        Ok(found)
    }

    /// The size of the file in bytes.
    pub fn size(&self, id: &TrajectoryId) -> Result<u64, TrajectoryError> {
        Ok(self.raw(id)?.metadata()?.len())
    }

    /// The file as it is, to be copied in pieces.
    pub fn raw(&self, id: &TrajectoryId) -> Result<File, TrajectoryError> {
        self.file(id, OpenOptions::new().read(true))
    }

    /// Removes the trajectories of a session and returns how many there were. One whose
    /// beginning cannot be read stays: it may be somebody else's.
    pub fn delete_for_session(&self, session: &SessionId) -> io::Result<usize> {
        let mut removed = 0;
        for (id, _) in self.find(Some(session))? {
            let mut active = self.active();
            match fs::remove_file(self.path(&id)) {
                Ok(()) => {
                    active.remove(&id);
                    removed += 1;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => self.problems.report(format!(
                    "{}: cannot be deleted with its session: {error}",
                    id.0
                )),
            }
        }
        Ok(removed)
    }

    /// What did not work, for the operator.
    pub fn problems(&self) -> Vec<String> {
        self.problems.list()
    }

    fn report_unreadable(&self, name: &str, error: &TrajectoryError) {
        // It may have been deleted while we were looking.
        if let TrajectoryError::Io(error) = error {
            self.problems.report(format!(
                "{name}: neither listed nor deleted, because it cannot be read: {error}"
            ));
        }
    }
}

impl Record {
    /// Adds the fields that a trajectory and its summary have in common.
    fn describe(&self, id: &TrajectoryId, out: &mut Object) {
        let (start, end) = (&self.start, self.end.as_ref());
        let status = match end {
            Some(end) => end.get("status").map_or("completed".into(), Json::from),
            None if self.running => "running".into(),
            None => "interrupted".into(),
        };
        out.insert("id", id.as_str());
        out.insert("trajectory_id", id.as_str());
        let trace = start.get("trace_id");
        out.insert("trace_id", trace.map_or(id.as_str().into(), Json::from));
        out.insert("group_id", self.group());
        out.insert("session", start.get("session"));
        out.insert("owner", self.owner());
        out.insert("run_index", start.get("run_index"));
        out.insert("status", status);
        out.insert("started_at", start.get("started_at"));
        out.insert("ended_at", end.and_then(|end| end.get("ended_at")));
        out.insert("duration_ms", end.and_then(|end| end.get("duration_ms")));
    }

    fn group(&self) -> Json {
        let group = self.start.get("group_id");
        group.or_else(|| self.start.get("session")).into()
    }

    fn owner(&self) -> Json {
        self.start
            .get("owner")
            .map_or("anonymous".into(), Json::from)
    }

    fn metrics(&self) -> Json {
        let written = self.end.as_ref().and_then(|end| end.get("metrics"));
        written.map_or_else(|| self.counts.to_json().into(), Json::from)
    }

    fn is_partial(&self) -> bool {
        self.damaged || self.end.is_none()
    }
}

impl Counts {
    fn add(&mut self, event: &Object) {
        self.events += 1;
        match event.str("type") {
            Some("model_start") => self.model_calls += 1,
            Some("tool_use") => self.tool_calls += 1,
            Some("error") => self.errors += 1,
            Some("tool_result") => {
                let failed = ["error", "denied"]
                    .iter()
                    .any(|key| event.get(key).is_some_and(is_true));
                self.tool_errors += u64::from(failed);
            }
            _ => {}
        }
    }

    fn to_json(&self) -> Object {
        object! {
            "event_count" => self.events,
            "model_calls" => self.model_calls,
            "tool_calls" => self.tool_calls,
            "tool_errors" => self.tool_errors,
            "errors" => self.errors,
        }
    }
}

/// The records in a file. A line that is not one is left out: the last line is torn if its
/// writer died.
struct Lines {
    file: BufReader<File>,
    line: Vec<u8>,
    damaged: bool,
}

impl Lines {
    fn of(file: File) -> Lines {
        Lines {
            file: BufReader::new(file),
            line: Vec::new(),
            damaged: false,
        }
    }

    fn next(&mut self) -> io::Result<Option<Object>> {
        loop {
            self.line.clear();
            if self.file.read_until(b'\n', &mut self.line)? == 0 {
                return Ok(None);
            }
            match Json::parse_bytes(&self.line) {
                Ok(Json::Object(record)) => return Ok(Some(record)),
                _ => self.damaged = true,
            }
        }
    }

    /// The first record, which says how the turn began.
    fn header(&mut self) -> Result<Object, TrajectoryError> {
        let first = self.next()?;
        let header = first.filter(|start| start.str("record_type") == Some("trajectory_start"));
        header.ok_or_else(|| damaged("it does not begin like a trajectory"))
    }
}

fn damaged(reason: &str) -> TrajectoryError {
    TrajectoryError::Io(io::Error::new(io::ErrorKind::InvalidData, reason))
}

/// Adds a line to the end of a file, or leaves the file as it was: the next line would be
/// lost together with half of this one.
fn add(mut file: &File, line: &str) -> io::Result<()> {
    let end = file.metadata()?.len();
    let written = file.write_all(line.as_bytes());
    if written.is_err() {
        // The error of writing says more than one of this would.
        let _ = file.set_len(end);
    }
    written
}

/// The same value with only the kind and the size of what people and models wrote.
fn without_content(value: Json) -> Json {
    match value {
        Json::Array(items) => items.into_iter().map(without_content).collect(),
        Json::Object(object) => {
            let entries = object.into_iter().map(|(key, value)| {
                let value = if CONTENT.contains(&key.as_str()) {
                    size_of(&value)
                } else {
                    without_content(value)
                };
                (key, value)
            });
            Json::Object(entries.collect())
        }
        other => other,
    }
}

fn size_of(content: &Json) -> Json {
    let (kind, size) = match content {
        Json::Null => return Json::Null,
        Json::Str(text) => return format!("[redacted: {} chars]", text::len(text)).into(),
        Json::Bool(_) => ("bool", 1),
        Json::Int(_) => ("int", 1),
        Json::Float(_) => ("float", 1),
        Json::Array(items) => ("list", items.len()),
        Json::Object(object) => ("dict", object.len()),
    };
    format!("[redacted: {kind}, {size} item(s)]").into()
}

/// Whether Python takes the value for true.
fn is_true(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(value) => *value,
        Json::Int(_) | Json::Float(_) => value.as_f64() != Some(0.0),
        Json::Str(text) => !text.is_empty(),
        Json::Array(items) => !items.is_empty(),
        Json::Object(object) => !object.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;
    use std::sync::Barrier;
    use std::thread;

    use ml_protocol::Secrets;

    use super::*;
    use crate::support::Scratch;

    fn masked(text: &str) -> Masked<String> {
        Secrets::default().mask(text)
    }

    fn event(object: &Object) -> Masked<Object> {
        Secrets::default().mask_object(object)
    }

    /// Begins a trajectory of a session at this time.
    fn start(store: &Trajectories, session: &str, now: f64) -> TrajectoryId {
        let id = TrajectoryId(format!("traj_{}", ids::random_hex(12)));
        let start = Start {
            session: &SessionId::new(session),
            owner: "alice",
            run_index: 1,
            input: &masked("你好"),
            metadata: &event(&object! {"model" => "m"}),
        };
        store.start_at(id, start, now).unwrap()
    }

    fn end(status: &str) -> End<'_> {
        End {
            status,
            output: None,
            error: None,
            duration_ms: 1.0,
        }
    }

    #[test]
    fn only_names_that_were_given_out_are_names() {
        let id = format!("traj_{}", "0123456789abcdef01234567");
        assert_eq!(TrajectoryId::parse(&id).unwrap().as_str(), id);
        for wrong in [
            "",
            "traj_",
            &id[1..],
            &id[..28],
            &format!("{id}0"),
            &format!("{id}\n"),
            &id.to_uppercase(),
            &id.replace("89", "/."),
            &id.replace("89", "é"),
            &id.replace("89", "g8"),
        ] {
            assert_eq!(TrajectoryId::parse(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_file_that_was_cut_anywhere_is_read_up_to_there() {
        let scratch = Scratch::new();
        let store = Trajectories::open(&scratch, true).unwrap();
        let id = start(&store, "s", 1.0);
        for text in ["汉字😀", "\u{2028}\n\"quoted\" {"] {
            store
                .append(&id, &event(&object! {"type" => "error", "text" => text}))
                .unwrap();
        }
        store.finish(&id, end("completed")).unwrap();
        let path = store.path(&id);
        let whole = fs::read(&path).unwrap();
        let ends: Vec<usize> = (0..whole.len()).filter(|at| whole[*at] == b'\n').collect();
        assert_eq!(ends.len(), 4);
        for length in 0..=whole.len() {
            fs::write(&path, &whole[..length]).unwrap();
            let (read, summary) = (store.get(&id), store.summary(&id));
            // A line is complete also without the character that ends it.
            let lines = ends.iter().filter(|end| length >= **end).count();
            if lines == 0 {
                assert!(matches!(read, Err(TrajectoryError::Io(_))), "{length}");
                assert!(matches!(summary, Err(TrajectoryError::Io(_))), "{length}");
                assert_eq!(store.count(&SessionId::new("s")), 0);
                continue;
            }
            let (read, summary) = (read.unwrap(), summary.unwrap());
            let events = read.get("events").and_then(Json::as_array).unwrap();
            assert_eq!(events.len(), (lines - 1).min(2), "{length}");
            let status = if lines == 4 {
                "completed"
            } else {
                "interrupted"
            };
            for shown in [&read, &summary] {
                assert_eq!(shown.str("status"), Some(status), "{length}");
                assert_eq!(
                    shown.get("partial"),
                    Some(&Json::Bool(lines < 4)),
                    "{length}"
                );
            }
            assert_eq!(store.count(&SessionId::new("s")), 1);
        }
    }

    #[test]
    fn planted_links_pipes_and_directories_are_not_used() {
        let scratch = Scratch::new();
        let store = Trajectories::open(&scratch.join("traces"), true).unwrap();
        let victim = scratch.join("victim");
        let good = start(&store, "s", 1.0);
        // It would be a readable trajectory if somebody followed the link.
        fs::copy(store.path(&good), &victim).unwrap();
        let before = fs::read(&victim).unwrap();
        let planted = TrajectoryId(format!("traj_{}", "a".repeat(24)));
        let path = store.path(&planted);
        let new = Start {
            session: &SessionId::new("s"),
            owner: "",
            run_index: 0,
            input: &masked(""),
            metadata: &event(&Object::new()),
        };
        let pipe = |path: &Path| {
            assert!(Command::new("mkfifo").arg(path).status().unwrap().success());
        };
        let kinds: [&dyn Fn(&Path); 4] = [
            &|path| symlink(&victim, path).unwrap(),
            &|path| symlink(scratch.join("nothing"), path).unwrap(),
            &|path| fs::create_dir(path).unwrap(),
            &pipe,
        ];
        for (at, plant) in kinds.iter().enumerate() {
            plant(&path);
            assert!(store.start_at(planted.clone(), new, 1.0).is_err(), "{at}");
            assert!(
                store.append(&planted, &event(&Object::new())).is_err(),
                "{at}"
            );
            assert!(store.finish(&planted, end("completed")).is_err(), "{at}");
            assert!(store.get(&planted).is_err() && store.raw(&planted).is_err());
            assert_eq!(store.list(None, 9).len(), 1);
            assert_eq!(fs::read(&victim).unwrap(), before);
            assert!(!scratch.join("nothing").exists());
            let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir(&path));
        }
        // Deleting a session deletes neither the link nor what is behind it.
        symlink(&victim, &path).unwrap();
        assert_eq!(store.delete_for_session(&SessionId::new("s")).unwrap(), 1);
        assert!(victim.exists() && path.is_symlink());
        let report = store.problems().join("\n");
        assert!(report.contains(planted.as_str()), "{report}");
    }

    #[test]
    fn the_directory_is_private_only_if_it_is_new() {
        let scratch = Scratch::new();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let new = scratch.join("a/b");
        Trajectories::open(&new, true).unwrap();
        assert_eq!(mode(&new), 0o700);
        let shared = scratch.join("shared");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o750)).unwrap();
        let store = Trajectories::open(&shared, true).unwrap();
        let id = start(&store, "s", 1.0);
        assert_eq!((mode(&shared), mode(&store.path(&id))), (0o750, 0o600));
        fs::write(scratch.join("file"), "").unwrap();
        assert!(Trajectories::open(&scratch.join("file"), true).is_err());
    }

    #[test]
    fn the_newest_come_first_and_only_as_many_as_asked() {
        let scratch = Scratch::new();
        let store = Trajectories::open(&scratch, true).unwrap();
        let other = start(&store, "other", 9.5);
        let mut ids: Vec<_> = [3.0, 1.0, 2.0, 5.0, 4.0]
            .map(|now| (now, start(&store, "s", now)))
            .to_vec();
        ids.sort_by(|a, b| b.0.total_cmp(&a.0));
        let ids: Vec<String> = ids.into_iter().map(|(_, id)| id.0).collect();
        let list = |session: Option<&str>, limit| {
            let session = session.map(SessionId::new);
            let list = store.list(session.as_ref(), limit);
            let ids = list.iter().map(|summary| summary.str("id").unwrap());
            ids.map(str::to_owned).collect::<Vec<_>>()
        };
        assert_eq!(list(Some("s"), 9), ids);
        assert_eq!(list(Some("s"), 5), ids);
        assert_eq!(list(Some("s"), 2), ids[..2]);
        assert_eq!(list(Some("s"), 0), ids[..0]);
        assert_eq!(list(None, 2), [other.as_str(), &ids[0]]);
        assert!(list(Some("nobody"), 9).is_empty());

        // One that cannot be summarized does not take the place of one that can.
        let broken = store.path(&TrajectoryId(ids[0].clone()));
        let text = fs::read_to_string(&broken).unwrap();
        fs::write(&broken, text.replace("{\"model\":\"m\"}", "7")).unwrap();
        assert_eq!(list(Some("s"), 2), ids[1..3]);
        assert_eq!(store.problems().len(), 1);

        // Nor does something else in the directory.
        fs::write(scratch.join("traj_notes.jsonl"), "").unwrap();
        fs::write(scratch.join("notes.txt"), "").unwrap();
        assert_eq!(store.count(&SessionId::new("s")), 5);
        assert_eq!(store.delete_for_session(&SessionId::new("s")).unwrap(), 5);
        assert_eq!(list(None, 9), [other.as_str()]);
        assert!(scratch.join("traj_notes.jsonl").exists());

        fs::remove_dir_all(&*scratch).unwrap();
        assert!(store.list(None, 9).is_empty());
        assert!(store.delete_for_session(&SessionId::new("s")).is_err());
        assert_eq!(store.problems().len(), 2);
    }

    #[test]
    fn a_deleted_trajectory_is_not_begun_again_by_its_last_events() {
        let scratch = Scratch::new();
        let store = Trajectories::open(&scratch, true).unwrap();
        let id = start(&store, "s", 1.0);
        assert_eq!(store.get(&id).unwrap().str("status"), Some("running"));
        assert_eq!(store.delete_for_session(&SessionId::new("s")).unwrap(), 1);
        let missing =
            |result: io::Result<()>| result.unwrap_err().kind() == io::ErrorKind::NotFound;
        assert!(missing(store.append(&id, &event(&Object::new()))));
        assert!(missing(store.finish(&id, end("completed"))));
        assert!(matches!(store.get(&id), Err(TrajectoryError::Missing)));
        assert!(matches!(store.size(&id), Err(TrajectoryError::Missing)));
        assert_eq!(fs::read_dir(&*scratch).unwrap().count(), 0);
    }

    #[test]
    fn a_turn_that_is_ending_never_looks_interrupted() {
        let scratch = Scratch::new();
        let store = Trajectories::open(&scratch, true).unwrap();
        for _ in 0..300 {
            let id = start(&store, "s", 1.0);
            let looking = Barrier::new(2);
            thread::scope(|scope| {
                scope.spawn(|| {
                    looking.wait();
                    loop {
                        let summary = store.summary(&id).unwrap();
                        match summary.str("status").unwrap() {
                            "running" => {}
                            "completed" => break,
                            other => panic!("{other}"),
                        }
                    }
                });
                looking.wait();
                store.finish(&id, end("completed")).unwrap();
            });
        }
    }

    #[test]
    fn lines_of_two_threads_do_not_mix() {
        let scratch = Scratch::new();
        let store = Trajectories::open(&scratch, true).unwrap();
        let id = start(&store, "s", 1.0);
        thread::scope(|scope| {
            for name in ["a", "b", "c"] {
                let (store, id) = (&store, &id);
                scope.spawn(move || {
                    for length in 0..100 {
                        let text = name.repeat(length * 50);
                        let record = object! {"type" => "tool_use", "text" => text};
                        store.append(id, &event(&record)).unwrap();
                    }
                });
            }
        });
        store.finish(&id, end("completed")).unwrap();
        let read = store.get(&id).unwrap();
        assert_eq!(read.get("partial"), Some(&Json::Bool(false)));
        let events = read.get("events").and_then(Json::as_array).unwrap();
        for event in events {
            let text = event.get("text").and_then(Json::as_str).unwrap();
            let one_letter = ["a", "b", "c"]
                .iter()
                .any(|name| text.trim_start_matches(name).is_empty());
            assert!(one_letter);
        }
        let metrics = read
            .get("metrics")
            .and_then(|metrics| metrics.get("tool_calls"));
        assert_eq!((events.len(), metrics), (300, Some(&Json::from(300))));
        let size = fs::metadata(store.path(&id)).unwrap().len();
        assert_eq!(store.size(&id).unwrap(), size);
    }

    #[test]
    fn a_long_input_is_shown_by_its_beginning() {
        let scratch = Scratch::new();
        for (length, shown) in [(159, 159), (160, 160), (161, 160)] {
            let store = Trajectories::open(&scratch, true).unwrap();
            let input = "é".repeat(length);
            let id = store.start(Start {
                session: &SessionId::new("s"),
                owner: "",
                run_index: u64::MAX,
                input: &masked(&input),
                metadata: &event(&Object::new()),
            });
            let id = id.unwrap();
            let summary = store.summary(&id).unwrap();
            let preview = summary.str("input_preview").unwrap();
            assert_eq!(text::len(preview), shown);
            assert_eq!(preview.ends_with('…'), length > 160);
            assert_eq!(summary.get("run_index"), Some(&Json::from(u64::MAX)));
            assert_eq!(store.get(&id).unwrap().str("input"), Some(&*input));
        }
    }

    #[test]
    fn without_content_only_its_kind_and_size_are_written() {
        let content = Json::parse(
            r#"{"type": "x", "text": "é😀", "input": null, "error": false, "output": [1, 2],
                "summary": {"a": 1}, "message": 7, "prompt": 1.5, "content": "",
                "list": [{"text": "abc"}, "text", ["system"]],
                "nested": {"system": "s", "Text": "kept"}}"#,
        );
        let written = without_content(content.unwrap()).write(Style::PYTHON);
        assert_eq!(
            written,
            concat!(
                r#"{"type": "x", "text": "[redacted: 2 chars]", "input": null, "#,
                r#""error": "[redacted: bool, 1 item(s)]", "output": "[redacted: list, 2 item(s)]", "#,
                r#""summary": "[redacted: dict, 1 item(s)]", "message": "[redacted: int, 1 item(s)]", "#,
                r#""prompt": "[redacted: float, 1 item(s)]", "content": "[redacted: 0 chars]", "#,
                r#""list": [{"text": "[redacted: 3 chars]"}, "text", ["system"]], "#,
                r#""nested": {"system": "[redacted: 1 chars]", "Text": "kept"}}"#
            )
        );
    }
}
