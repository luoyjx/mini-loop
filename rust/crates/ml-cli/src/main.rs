//! The mini-loop command line.

mod assemble;
mod signals;
mod terminal;

use std::io::{self, Write};
use std::net::ToSocketAddrs;
use std::path::PathBuf;
use std::process::{self, ExitCode};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ml_protocol::{CancelToken, Style};
use ml_runtime::{Settings, paths};
use ml_server::auth::Auth;
use ml_server::http::{Limits, Server};
use ml_server::routes::Api;

use crate::signals::Signals;
use crate::terminal::{Task, say};

const USAGE: &str = "\
Usage: mini-loop [OPTIONS] [COMMAND]

Commands:
  serve             Answer over HTTP on HOST:PORT; what happens without a command
  run MESSAGE       Run one turn and print the answer
  inspect DATABASE  Count the rows of a database that this program cannot read

Options:
  --state FILE      Keep sessions in this database, as MINILOOP_STATE_DB does
  --workspace DIR   run: work in this directory, and not in a new one
  --session ID      run: go on with this session of the database
  --dump-config     Print the settings and what they switch on, and stop
  --help            Print this text, and stop

The other settings are environment variables; rust/README.md lists them.
";

/// What clients may ask for. The body is as long as in the other runtimes: enough for a
/// conversation that fills the context, and not enough to use up the memory.
const LIMITS: Limits = Limits {
    connections: 100,
    body: 10 * 1024 * 1024,
    patience: Duration::from_secs(30),
};

/// How long requests may go on once the program was told to stop.
const GRACE: Duration = Duration::from_secs(10);

/// The exit status after Ctrl-C, as shells expect it.
const INTERRUPTED: u8 = 130;

/// What the arguments ask for.
#[derive(Debug, PartialEq)]
struct Arguments {
    command: Command,
    state: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
enum Command {
    Serve,
    Run {
        message: String,
        session: Option<String>,
        workspace: Option<PathBuf>,
    },
    Inspect(PathBuf),
    DumpConfig,
    Help,
}

fn main() -> ExitCode {
    // Before anything else can start a thread.
    let signals = match Signals::block() {
        Ok(signals) => signals,
        Err(error) => return fail(&format!("cannot wait for signals: {error}")),
    };
    let arguments = match parse(std::env::args().skip(1)) {
        Ok(arguments) => arguments,
        Err(error) => {
            say(&format!("{error}\n\n{USAGE}"));
            return ExitCode::from(2);
        }
    };
    match execute(arguments, signals) {
        Ok(status) => status,
        Err(error) => fail(&error),
    }
}

fn fail(error: &str) -> ExitCode {
    say(error);
    ExitCode::FAILURE
}

fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Arguments, String> {
    let (mut words, mut state, mut session, mut workspace) = (Vec::new(), None, None, None);
    let mut dump = false;
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .ok_or_else(|| format!("{argument} needs a value"))
        };
        match argument.as_str() {
            "--state" => state = Some(PathBuf::from(value()?)),
            "--session" => session = Some(value()?),
            "--workspace" => workspace = Some(PathBuf::from(value()?)),
            "--dump-config" => dump = true,
            "--help" | "-h" => {
                return Ok(Arguments {
                    command: Command::Help,
                    state: None,
                });
            }
            // The rest is what somebody wants to say, whatever it looks like.
            "--" => words.extend(arguments.by_ref()),
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            _ => words.push(argument),
        }
    }
    let is_run = words.first().is_some_and(|word| word == "run");
    if !is_run && (session.is_some() || workspace.is_some()) {
        return Err("--session and --workspace belong to run".to_owned());
    }
    if session.is_some() && workspace.is_some() {
        return Err(
            "a session keeps its workspace; use either --session or --workspace".to_owned(),
        );
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let command = match words.as_slice() {
        _ if dump => Command::DumpConfig,
        [] | ["serve"] => Command::Serve,
        ["run", message] => Command::Run {
            message: (*message).to_owned(),
            session,
            workspace,
        },
        ["run", ..] => return Err("run needs one message; put it in quotation marks".to_owned()),
        ["inspect", database] => Command::Inspect(PathBuf::from(*database)),
        ["inspect", ..] => return Err("inspect needs one database".to_owned()),
        [other, ..] => return Err(format!("unknown command {other}")),
    };
    Ok(Arguments { command, state })
}

fn execute(arguments: Arguments, signals: Signals) -> Result<ExitCode, String> {
    match &arguments.command {
        Command::Help => return print(USAGE).map(|()| ExitCode::SUCCESS),
        Command::Inspect(database) => return inspect(database),
        _ => {}
    }
    let mut settings = Settings::from_environment()?;
    if let Some(state) = &arguments.state {
        settings.state_db = Some(paths::resolve(state));
    }
    let variable = |name: &str| std::env::var(name).ok();
    let auth = Auth::from_settings(
        variable("MINILOOP_API_TOKENS").as_deref(),
        variable("MINILOOP_API_TOKEN").as_deref(),
    )?;
    match arguments.command {
        Command::DumpConfig => {
            let description = assemble::describe(settings, &auth)?;
            print(&format!("{}\n", description.write(Style::PRETTY)))?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Run {
            message,
            session,
            workspace,
        } => {
            // Whoever starts the program decides where it works.
            settings.local_terminal = true;
            let workspace = workspace.map(|path| paths::resolve(&path));
            settings.bindable_roots.extend(workspace.clone());
            let runtime = Arc::new(assemble::runtime(settings)?);
            restore(&runtime);
            let result = terminal::run(
                &runtime,
                Task {
                    message,
                    session,
                    workspace,
                },
                signals,
            );
            runtime.stop();
            Ok(if result? {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(INTERRUPTED)
            })
        }
        _ => serve(settings, auth, signals),
    }
}

fn serve(settings: Settings, auth: Auth, signals: Signals) -> Result<ExitCode, String> {
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_owned());
    let port = std::env::var("PORT").unwrap_or_else(|_| "8000".to_owned());
    let port: u16 = port
        .trim()
        .parse()
        .map_err(|_| format!("PORT='{port}' is not a port"))?;
    if let Some(reason) = auth.refuses_to_listen_on(&host) {
        return Err(reason);
    }
    // An empty name would mean every address of this machine.
    let host = if host.is_empty() {
        "127.0.0.1"
    } else {
        host.as_str()
    };
    let cannot = |error: io::Error| format!("cannot listen on {host}:{port}: {error}");
    let mut addresses = (host, port).to_socket_addrs().map_err(cannot)?;
    let address = addresses
        .next()
        .ok_or_else(|| format!("{host} has no address"))?;
    let server = Server::bind(address, LIMITS).map_err(cannot)?;
    let address = server.address();

    let runtime = Arc::new(assemble::runtime(settings)?);
    let count = restore(&runtime);
    let posture = runtime.posture(auth.is_configured());
    say(&format!(
        "mini-loop {} listens on http://{address} ({}, {}, {count} sessions restored)",
        runtime.build(),
        posture.str("sandbox").unwrap_or_default(),
        posture.str("state_store").unwrap_or_default(),
    ));
    let stop = CancelToken::new();
    let (told, stopping) = mpsc::channel();
    let token = stop.clone();
    let wait = move || {
        signals.wait();
        say("stopping; once more to stop at once");
        token.cancel();
        // The receiver lives as long as the program does.
        let _ = told.send(());
        signals.wait();
        process::exit(i32::from(INTERRUPTED));
    };
    thread::Builder::new()
        .name("signals".to_owned())
        .spawn(wait)
        .map_err(|error| error.to_string())?;
    // While the server still answers: whoever waits for a turn is told how it ended.
    let ending = runtime.clone();
    let end = thread::Builder::new()
        .name("stop".to_owned())
        .spawn(move || {
            if stopping.recv().is_ok() {
                ending.stop();
            }
        });
    let end = end.map_err(|error| error.to_string())?;
    let features = &runtime.settings().features;
    let scheduler = if features.all || features.assistant {
        let live = runtime.clone();
        let stopping = stop.clone();
        Some(
            thread::Builder::new()
                .name("scheduler".into())
                .spawn(move || {
                    while stopping.wait(Duration::from_secs(1)).is_ok() {
                        live.tick(ml_protocol::clock::now() as u64);
                    }
                })
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let result = server.run(
        Arc::new(Api::new(runtime.clone(), auth, address)),
        &stop,
        GRACE,
    );
    stop.cancel();
    if let Some(worker) = scheduler {
        let _ = worker.join();
    }
    if let Err(error) = result {
        runtime.stop();
        return Err(format!("the server failed: {error}"));
    }
    // A panic in it was reported by the thread itself.
    let _ = end.join();
    Ok(ExitCode::SUCCESS)
}

/// Brings back what the database holds. A session that cannot be read stays in it as it is
/// and keeps nobody from using the others.
fn restore(runtime: &ml_runtime::Runtime) -> usize {
    if let Err(refusal) = runtime.restore() {
        say(&format!("not every session could be restored: {refusal}"));
    }
    runtime.list().len()
}

fn inspect(database: &std::path::Path) -> Result<ExitCode, String> {
    let found = ml_store::state::inspect(database)
        .map_err(|error| format!("cannot read {}: {error}", database.display()))?;
    let mut text = format!("schema version {}\n", found.schema);
    for (table, count) in &found.rows {
        text.push_str(&format!("{table}: {count} rows\n"));
    }
    for (table, problem, count) in &found.refused {
        text.push_str(&format!(
            "{table}: {count} rows cannot be read: {problem}\n"
        ));
    }
    if found.refused.is_empty() {
        text.push_str("this program can read all of them\n");
    }
    print(&text)?;
    Ok(if found.refused.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn print(text: &str) -> Result<(), String> {
    let written = io::stdout().write_all(text.as_bytes());
    written.map_err(|error| format!("cannot write the answer: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Result<Arguments, String> {
        parse(arguments.iter().map(|argument| (*argument).to_owned()))
    }

    #[test]
    fn without_a_command_it_serves() {
        let serve = Arguments {
            command: Command::Serve,
            state: None,
        };
        assert_eq!(read(&[]).as_ref(), Ok(&serve));
        assert_eq!(read(&["serve"]).as_ref(), Ok(&serve));
        let state = Some(PathBuf::from("a.db"));
        assert_eq!(read(&["--state", "a.db"]), Ok(Arguments { state, ..serve }));
    }

    #[test]
    fn a_message_may_look_like_an_option() {
        let run = |message: &str| Command::Run {
            message: message.to_owned(),
            session: None,
            workspace: None,
        };
        assert_eq!(read(&["run", "hello"]).unwrap().command, run("hello"));
        assert_eq!(
            read(&["run", "--", "--help"]).unwrap().command,
            run("--help")
        );
        assert!(read(&["run", "--helpful"]).is_err());
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        for arguments in [
            &["--state"][..],
            &["run"],
            &["run", "two", "words"],
            &["inspect"],
            &["dance"],
            &["--session", "a"],
            &["run", "--session", "a", "--workspace", "b", "c"],
        ] {
            assert!(read(arguments).is_err(), "{arguments:?}");
        }
    }
}
