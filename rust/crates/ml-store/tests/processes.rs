//! What other processes find when one has the files open, dies in the middle of its work, or
//! runs out of space.

use std::io::{self, BufRead, BufReader, Lines, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, hint};

use ml_protocol::{
    ActionId, Json, Masked, MessageId, Object, RowOrdinal, Secrets, SessionId, object,
};
use ml_store::journal::Call;
use ml_store::state::{Findings, inspect};
use ml_store::trajectory::{End, Start};
use ml_store::{Journal, JournalError, SessionRow, Spill, Status, Store, StoreError, Trajectories};

use support::Scratch;

mod support;

/// How many messages a step adds.
const BATCH: usize = 5;

fn session() -> SessionId {
    SessionId::new("s")
}

fn masked(text: &str) -> Masked<String> {
    Secrets::default().mask(text)
}

/// The messages that a step adds, all in one transaction.
fn batch(step: usize) -> Vec<Masked<Json>> {
    let message = |at| {
        let content = format!("{step}.{at} {}", "x".repeat(step * 97 % 3_000));
        Secrets::default().mask_json(&object! {"role" => "user", "content" => content}.into())
    };
    (0..BATCH).map(message).collect()
}

/// The version of the transcript that a step adds to. From time to time a new one begins.
fn epoch(step: usize) -> u64 {
    step as u64 / 7 + 1
}

fn event(step: usize) -> Masked<Object> {
    Secrets::default().mask_object(&object! {"type" => "status", "seq" => step})
}

fn action(step: usize) -> ActionId {
    ActionId::new(step.to_string())
}

/// The session after so many steps.
fn row(steps: usize) -> SessionRow<Masked<Json>> {
    let empty = Secrets::default().mask_json(&Json::Array(Vec::new()));
    SessionRow {
        id: session(),
        workspace: "/ws".to_owned(),
        workspace_bound: false,
        system: None,
        created_at: 1.0,
        run_count: steps as u64,
        status: "running".to_owned(),
        owner: "anonymous".to_owned(),
        todos: empty.clone(),
        steering: empty,
    }
}

/// Goes through the steps, each of which has five transactions, and calls `done` after each.
fn work(store: &Store, steps: usize, mut done: impl FnMut()) -> Result<(), JournalError> {
    let journal = Journal::durable(store.clone());
    for step in 0..steps {
        let call = Call {
            id: &action(step),
            session: &session(),
            message: &MessageId::new("m"),
            tool_use_id: "u",
            tool_name: "bash",
            input_hash: "hash",
        };
        assert_eq!(journal.begin(call)?, None);
        store.append_messages(&session(), epoch(step), &batch(step))?;
        store.append_event(&session(), &event(step))?;
        journal.finish(&action(step), Status::Completed, None)?;
        store.upsert_session(&row(step + 1))?;
        done();
    }
    Ok(())
}

/// How many steps are complete. Fails unless the database holds the first transactions of
/// the work, each of them whole, and nothing else.
fn complete_steps(store: &Store) -> usize {
    let id = session();
    let row = store.load_session(&id).unwrap();
    let complete = row.map_or(0, |row| usize::try_from(row.run_count).unwrap());

    let messages = (1..=store.transcript_epoch(&id).unwrap())
        .flat_map(|epoch| store.load_messages(&id, Some(epoch)).unwrap());
    let messages: Vec<Json> = messages.collect();
    let begun = messages.len().div_ceil(BATCH);
    let expected: Vec<Json> = (0..begun).flat_map(batch).map(Masked::into_inner).collect();
    assert!(messages == expected, "a part of a step is missing");

    let events = store.load_events(&id, RowOrdinal(0), None).unwrap().events;
    let expected = (0..events.len()).map(|step| event(step).into_inner());
    assert!(events == expected.collect::<Vec<_>>());
    assert_eq!(
        store.last_event(&id).unwrap(),
        RowOrdinal(events.len() as u64)
    );

    // What a step does later is not there without what it does before.
    assert!(events.len() >= complete && begun >= events.len() && begun <= complete + 1);
    let journal = Journal::durable(store.clone());
    let known = |step| journal.get(&action(step)).unwrap();
    for step in 0..complete {
        assert_eq!(known(step).unwrap().status, Status::Completed);
    }
    assert!(known(complete).is_some() || begun == complete);
    assert!(known(complete + 1).is_none());
    complete
}

/// Every file in a directory with its content.
fn everything(directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let entries = fs::read_dir(directory).unwrap();
    let paths = entries.map(|entry| entry.unwrap().path());
    let mut files: Vec<_> = paths
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect();
    files.sort();
    files
}

/// Inspects the database in a directory and makes sure that this changes nothing.
fn look(directory: &Path) -> Result<Findings, StoreError> {
    let before = everything(directory);
    let findings = inspect(&directory.join("state.db"));
    assert!(everything(directory) == before, "something was changed");
    findings
}

/// How a line begins that another process writes for the test that has started it.
const SAID: &str = "ml-store: ";

fn say(what: &str) {
    // The harness may have begun a line and not ended it.
    // The parent must see this marker before the test harness releases captured output.
    let mut output = io::stdout().lock();
    writeln!(output, "\n{SAID}{what}").unwrap();
    output.flush().unwrap();
}

/// Another process that runs [`other_process`]. It does not outlive this value.
struct Other {
    process: Child,
    output: Lines<BufReader<ChildStdout>>,
    /// What the test harness of the process writes. It says why the process has failed.
    harness: String,
}

impl Other {
    /// Lets another process do `job` in `directory`.
    fn start(job: &str, directory: &Path) -> Other {
        Other::spawn(
            &mut Command::new(env::current_exe().unwrap()),
            job,
            directory,
        )
    }

    fn spawn(program: &mut Command, job: &str, directory: &Path) -> Other {
        let mut process = program
            .args(["--exact", "other_process", "--ignored"])
            .env("ML_STORE_JOB", job)
            .env("ML_STORE_DIRECTORY", directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Other {
            output: BufReader::new(process.stdout.take().unwrap()).lines(),
            process,
            harness: String::new(),
        }
    }

    /// The next thing that it says, or nothing if it has ended.
    fn next(&mut self) -> Option<String> {
        for line in self.output.by_ref() {
            let line = line.unwrap();
            match line.strip_prefix(SAID) {
                Some(said) => return Some(said.to_owned()),
                None => self.harness += &(line + "\n"),
            }
        }
        None
    }

    /// Waits until it says something.
    fn hear(&mut self) -> String {
        let said = self.next();
        said.unwrap_or_else(|| panic!("the other process has ended:\n{}", self.harness))
    }

    /// Kills it. Returns how often it has said something that nobody had heard yet.
    fn kill(&mut self) -> usize {
        self.process.kill().unwrap();
        self.process.wait().unwrap();
        std::iter::from_fn(|| self.next()).count()
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
#[ignore = "the other tests start it as a process of its own"]
fn other_process() {
    let Ok(job) = env::var("ML_STORE_JOB") else {
        return;
    };
    let directory = PathBuf::from(env::var_os("ML_STORE_DIRECTORY").unwrap());
    let open = || Store::open(&directory.join("state.db")).unwrap();
    match job.as_str() {
        "work" => {
            say("about to open the database");
            work(&open(), usize::MAX, || say("a step is done")).unwrap();
        }
        "work and wait" => {
            let store = open();
            work(&store, 3, || ()).unwrap();
            say("waiting");
            // The test never writes anything. This ends when it is gone.
            io::stdin().read_to_end(&mut Vec::new()).unwrap();
        }
        "fill the disk" => fill_the_disk(&directory),
        other => panic!("{other}"),
    }
}

#[test]
fn whenever_a_process_is_killed_its_transactions_are_whole() {
    for round in 0..100 {
        let scratch = Scratch::new();
        let path = scratch.join("state.db");
        let mut other = Other::start("work", &scratch);
        // Half the time it is about to create the database, or just doing so. It takes some
        // milliseconds. Otherwise it is in the middle of a step.
        let (mut heard, pause) = match round % 2 {
            0 => (1, round * 30),
            _ => ([2, 3, 5, 9, 27][round / 2 % 5], round * 41 % 700),
        };
        for _ in 0..heard {
            other.hear();
        }
        let moment = Instant::now() + Duration::from_micros(pause as u64);
        while Instant::now() < moment {
            hint::spin_loop();
        }
        heard += other.kill();
        let done = heard - 1;

        let found = path.exists().then(|| look(&scratch));
        let store = Store::open(&path).unwrap();
        let complete = complete_steps(&store);
        assert!(complete == done || complete == done + 1);
        // Whoever only looks finds the same, or that nobody has got as far as a first row.
        match found {
            Some(Ok(found)) if done > 0 => {
                let events = store.last_event(&session()).unwrap().0;
                assert_eq!(found.rows[2], ("events", events));
            }
            None | Some(Ok(_)) => assert_eq!(done, 0),
            Some(Err(StoreError::Unusable(reason))) => {
                assert!(reason.contains("died while it was writing"), "{reason}");
                assert_eq!(complete, 0);
            }
            Some(Err(other)) => panic!("{other}"),
        }
        let left = Journal::durable(store.clone()).mark_unknown(&session());
        let left = left.unwrap();
        assert!(left.is_empty() || left == [action(complete)], "{left:?}");
        store.append_event(&session(), &event(0)).unwrap();
    }
}

#[test]
fn a_log_that_ends_anywhere_holds_the_transactions_up_to_there() {
    let scratch = Scratch::new();
    let mut other = Other::start("work", &scratch);
    for _ in 0..12 {
        other.hear();
    }
    other.kill();
    // Without the index of the log, which does not survive a power failure.
    let [database, log] =
        ["state.db", "state.db-wal"].map(|name| fs::read(scratch.join(name)).unwrap());
    let all = complete_steps(&Store::open(&scratch.join("state.db")).unwrap());
    assert!(all >= 11);
    let mut last = 0;
    for length in (0..log.len()).step_by(4_001).chain([log.len()]) {
        let copy = scratch.join(length.to_string());
        fs::create_dir(&copy).unwrap();
        fs::write(copy.join("state.db"), &database).unwrap();
        fs::write(copy.join("state.db-wal"), &log[..length]).unwrap();
        let complete = complete_steps(&Store::open(&copy.join("state.db")).unwrap());
        assert!(complete >= last, "{complete} after {last}");
        last = complete;
    }
    assert_eq!(last, all);
}

#[test]
fn a_database_can_be_inspected_whatever_another_process_does_with_it() {
    let scratch = Scratch::new();
    let rows = [("sessions", 1), ("messages", 15), ("events", 3)];
    let mut other = Other::start("work and wait", &scratch);
    other.hear();
    let log = fs::metadata(scratch.join("state.db-wal")).unwrap();
    assert!(log.len() > 0, "the rows are only there");
    assert_eq!(look(&scratch).unwrap().rows, rows);
    other.kill();
    assert_eq!(look(&scratch).unwrap().rows, rows);
    drop(Store::open(&scratch.join("state.db")).unwrap());
    let log = fs::metadata(scratch.join("state.db-wal"));
    assert!(
        log.is_err() || log.unwrap().len() == 0,
        "all is in the file"
    );
    assert_eq!(look(&scratch).unwrap().rows, rows);
}

/// Runs in a process that can only write small files, as if the disk were full.
fn fill_the_disk(directory: &Path) {
    let (small, large) = (masked("small"), masked(&"x".repeat(1_000_000)));
    let mask = |text: &Masked<String>| {
        Secrets::default().mask_object(&object! {"type" => "x", "text" => text.as_str()})
    };
    let root = directory.join("traces");
    let traces = Trajectories::open(&root, true).unwrap();
    let start = |input| {
        traces.start(Start {
            session: &session(),
            owner: "",
            run_index: 1,
            input,
            metadata: &mask(&small),
        })
    };
    let id = start(&small).unwrap();
    traces.append(&id, &mask(&small)).unwrap();
    let before = everything(&root);
    traces.append(&id, &mask(&large)).unwrap_err();
    assert!(everything(&root) == before, "half a line is left");
    start(&large).unwrap_err();
    assert!(everything(&root) == before, "half a beginning is left");
    let end = End {
        status: "completed",
        output: None,
        error: None,
        duration_ms: 1.0,
    };
    traces.finish(&id, end).unwrap();
    let whole = traces.get(&id).unwrap();
    assert_eq!(whole.get("partial"), Some(&Json::Bool(false)));

    let spill = Spill::new(directory.join("spill"));
    let kept = spill.save("s", "x", &small).unwrap();
    let kept = kept.path.parent().unwrap();
    let before = everything(kept);
    spill.save("s", "x", &large).unwrap_err();
    assert!(everything(kept) == before, "half the output is left");

    let store = Store::open(&directory.join("state.db")).unwrap();
    let mut done = 0;
    let failure = work(&store, usize::MAX, || done += 1).unwrap_err();
    assert!(
        matches!(failure, JournalError::Store(StoreError::Sqlite(_))),
        "{failure}"
    );
    assert_eq!(complete_steps(&store), done, "what is there can be read");
    say(&done.to_string());
}

#[test]
fn a_full_disk_leaves_nothing_half_written() {
    let scratch = Scratch::new();
    // The unit is 512 or 1,024 bytes. Whoever ignores the signal gets an error instead.
    let limited = r#"trap "" XFSZ; ulimit -f 400; exec "$0" "$@""#;
    let mut program = Command::new("/bin/sh");
    program
        .args(["-c", limited])
        .arg(env::current_exe().unwrap());
    let mut other = Other::spawn(&mut program, "fill the disk", &scratch);
    let done: usize = other.hear().parse().unwrap();
    assert!(done > 3);
    // This process has room, and goes on where the other one had to stop.
    let store = Store::open(&scratch.join("state.db")).unwrap();
    assert_eq!(complete_steps(&store), done);
    store.append_event(&session(), &event(0)).unwrap();
}
