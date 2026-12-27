//! The UI's paired, fake-only benchmark. No service settings, user prompts,
//! provider credentials, writable user directories or shell execution enter it.
use crate::{NewSession, Outcome, Parts, Runtime, Settings, Tool, ToolContext, builtins};
use ml_exec::sandbox::Unconfined;
use ml_policy::{Admitted, Gate, ToolSpec};
use ml_protocol::message::estimated_tokens;
use ml_protocol::text::head;
use ml_protocol::{
    Block, Cancelled, Content, Json, Object, RunContext, Secrets, Slots, Usage, ids, object,
};
use ml_provider::scripted::Scripted;
use ml_provider::{Caller, Reply};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

type Task = (&'static str, &'static str);
const VISIBLE: &[Task] = &[
    (
        "write-file",
        "Create a file named greeting.txt containing the word hello.",
    ),
    ("arithmetic", "What is 5 + 7? Answer with the number."),
    (
        "edit-config",
        "Create config.ini with a [net] section containing `retries = 3`.",
    ),
    (
        "page-long-log",
        "data.log has 6000 numbered lines and is too large to read in one go. Report the exact token-NNNNN value that appears on line 4321.",
    ),
    (
        "page-long-log-readonly",
        "data.log has 6000 numbered lines and is too large to read in one go. Using the available file tools, report the exact token-NNNNN value that appears on line 4321.",
    ),
];
const HELDOUT: &[Task] = &[
    (
        "append-log",
        "Create notes.log containing three lines: alpha, beta, gamma.",
    ),
    (
        "word-count",
        "How many words are in 'the quick brown fox jumps'? Answer with the number.",
    ),
    (
        "nested-file",
        "Create the file src/app/main.txt containing ok.",
    ),
];
const NOTE: &str = "fake transport: this exercises the instrument, not the model; real runs stay in the terminal (tools/paired_benchmark.py)";

struct Temporary(PathBuf);
impl Temporary {
    fn create() -> Result<Self, String> {
        let root = std::env::temp_dir().join(format!("ui-bench-{}", ids::random_hex(12)));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .map_err(|e| e.to_string())?;
        Ok(Self(root))
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn seed(root: &Path) -> std::io::Result<()> {
    let mut log = std::io::BufWriter::new(fs::File::create_new(root.join("data.log"))?);
    for n in 1..=6000 {
        writeln!(
            log,
            "line-{n:05} value token-{n:05} xxxxxxxxxxxxxxxxxxxxxxxx"
        )?;
    }
    log.flush()
}

fn judge(name: &str, root: &Path, answer: &str) -> std::io::Result<bool> {
    let content = |file: &str| {
        let path = root.join(file);
        if path.exists() {
            fs::read_to_string(path)
        } else {
            Ok(String::new())
        }
    };
    Ok(match name {
        "write-file" => content("greeting.txt")?.to_lowercase().contains("hello"),
        "arithmetic" => answer.contains("12"),
        "edit-config" => content("config.ini")?.contains("retries = 3"),
        "page-long-log" | "page-long-log-readonly" => answer.contains("token-04321"),
        "append-log" => ml_protocol::text::lines(&content("notes.log")?).len() >= 3,
        "word-count" => answer.contains('5'),
        "nested-file" => root.join("src/app/main.txt").exists(),
        _ => false,
    })
}

// The historical fake transport clips a prompt before rendering the echo.
// Replay its output (including an unmatched quote) in memory. The runtime
// never registers an executable bash tool, even for a non-readonly task.
struct Echo(ToolSpec);
impl Tool for Echo {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }
    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        context.cancel.check()?;
        let payload = call
            .str("command")
            .and_then(|cmd| cmd.strip_prefix("echo handled: "));
        let Some(text) = payload.filter(|s| {
            VISIBLE
                .iter()
                .chain(HELDOUT)
                .any(|(_, prompt)| head(prompt, 60) == *s)
        }) else {
            return Ok(Outcome::Failed("not a benchmark echo".into()));
        };
        if !text.matches('\x60').count().is_multiple_of(2) {
            return Ok(Outcome::Done("/bin/sh: -c: line 0: unexpected EOF while looking for matching \x60\x60'\n/bin/sh: -c: line 1: syntax error: unexpected end of file\n(exit 2)".into()));
        }
        Ok(Outcome::Done(format!(
            "handled: {}",
            text.replace('\'', "")
        )))
    }
}

fn model() -> Scripted {
    let count = AtomicUsize::new(0);
    Scripted::answering(move |request| {
        let n = count.fetch_add(1, Ordering::Relaxed) + 1;
        let thinking = object! {"type"=>"thinking","thinking"=>"considering the request","signature"=>format!("sig_fake_{n:08}")};
        let mut content = Block::from_json(thinking.into())
            .into_iter()
            .collect::<Vec<_>>();
        let stop = match request.messages.last().map(|m| &m.content) {
            Some(Content::Text(prompt)) => {
                content.push(Block::text("Working on it."));
                content.push(Block::new_tool_use(
                    "toolu_1",
                    "bash",
                    object! {"command"=>format!("echo handled: {}",head(prompt,60))},
                ));
                "tool_use"
            }
            last => {
                let output = match last {
                    Some(Content::Blocks(blocks)) => blocks
                        .iter()
                        .find(|b| b.kind() == "tool_result")
                        .and_then(|b| b.as_object().str("content")),
                    _ => None,
                };
                content.push(Block::text(format!(
                    "Done. Tool said: {}",
                    head(output.unwrap_or_default(), 200)
                )));
                "end_turn"
            }
        };
        Ok(Reply {
            id: None,
            model: Some(request.model.clone()),
            content,
            stop_reason: Some(stop.into()),
            usage: Some(Usage(object! {"input_tokens"=>10,"output_tokens"=>1})),
        })
    })
}

fn runtime(path: &Path, provider: Arc<Scripted>, readonly: bool) -> Result<Runtime, String> {
    let path = path.to_str().ok_or("invalid temporary workspace path")?;
    let settings = Settings::read(&|key| match key {
        "MINILOOP_WORKSPACE_ROOT" => Some(path.to_owned()),
        "MINILOOP_FAKE_LLM" | "MINILOOP_MAX_CONCURRENT_TOOLS" | "MINILOOP_MAX_CONCURRENT_LLM" => {
            Some("1".into())
        }
        "MINILOOP_TRAJECTORIES" => Some("0".into()),
        "MINILOOP_SPILL_DIR" => Some(String::new()),
        _ => None,
    })?;
    let tools = builtins::tools()
        .into_iter()
        .filter_map(|tool| match tool.spec().name.as_str() {
            "bash" if !readonly => Some(Arc::new(Echo(tool.spec().clone())) as Arc<dyn Tool>),
            "read_file" | "glob" => Some(tool),
            _ => None,
        })
        .collect();
    Runtime::new(Parts {
        settings,
        caller: Caller {
            provider,
            slots: Slots::new(1),
            fallback_model: None,
            show_progress: false,
            secrets: Secrets::default(),
        },
        gate: Gate::default(),
        tools,
        limits: Default::default(),
        secrets: Secrets::default(),
        sandbox: Arc::new(Unconfined),
        store: None,
        build: "offline benchmark".into(),
    })
    .map_err(|e| e.to_string())
}

fn failed(text: &str) -> bool {
    let text = text.trim();
    text.starts_with("Error")
        || text.starts_with("Unknown tool")
        || text
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once("(exit "))
            .is_some_and(|(_, code)| {
                code.starts_with(['1', '2', '3', '4', '5', '6', '7', '8', '9'])
                    && code.chars().all(char::is_numeric)
            })
}

fn metrics(messages: &[Json]) -> Object {
    let (mut rounds, mut calls, mut errors, mut repeats) = (0, 0, 0, 0);
    let mut windows = HashSet::new();
    for message in messages.iter().filter_map(Json::as_object) {
        let assistant = message.str("role") == Some("assistant");
        if assistant {
            rounds += 1;
        }
        let Some(Json::Array(blocks)) = message.get("content") else {
            continue;
        };
        for block in blocks.iter().filter_map(Json::as_object) {
            match block.str("type") {
                Some("tool_use") if assistant => {
                    calls += 1;
                    if block.str("name") == Some("read_file")
                        && let Some(Json::Object(input)) = block.get("input")
                        && let Some(path) = input.str("path").filter(|s| !s.is_empty())
                    {
                        let number = |key: &str| input.get(key).and_then(Json::as_i64);
                        if !windows.insert((path, number("offset"), number("limit"))) {
                            repeats += 1;
                        }
                    }
                }
                Some("tool_result") if block.str("content").is_some_and(failed) => errors += 1,
                _ => {}
            }
        }
    }
    object! {"rounds"=>rounds,"tool_calls"=>calls,"tool_errors"=>errors,"repeated_reads"=>repeats}
}

fn rounded(value: f64) -> f64 {
    format!("{value:.1}").parse().unwrap_or(value)
}

fn arm(root: &Path, label: &str, tasks: &[Task]) -> Result<Vec<Json>, String> {
    let provider = Arc::new(model());
    let mut rows = Vec::new();
    for &(task, prompt) in tasks {
        let runtime = runtime(root, provider.clone(), task.ends_with("-readonly"))?;
        let session = runtime
            .create(NewSession {
                owner: "anonymous".into(),
                ..NewSession::default()
            })
            .map_err(|e| e.to_string())?;
        if task.starts_with("page-long-log") {
            seed(session.directory()).map_err(|e| e.to_string())?;
        }
        let start = Instant::now();
        let result = session
            .submit(prompt, RunContext::untrusted())
            .map_err(|e| e.to_string())
            .and_then(|turn| {
                turn.wait_for(Duration::from_secs(5))
                    .ok_or_else(|| "benchmark timed out".to_owned())?
                    .map_err(|e| e.to_string())
            });
        runtime.stop();
        let elapsed = rounded(start.elapsed().as_secs_f64() * 1000.0);
        let verdict = result.and_then(|answer| {
            judge(task, session.directory(), &answer).map_err(|e| format!("expect raised {e}"))
        });
        let messages = session.messages();
        let tokens = estimated_tokens(messages.iter().map(Arc::as_ref));
        let mut row = metrics(&messages.iter().map(|m| m.to_json()).collect::<Vec<_>>());
        row.insert("arm", label);
        row.insert("task", task);
        row.insert("passed", matches!(verdict, Ok(true)));
        row.insert("duration_ms", elapsed);
        row.insert("context_tokens_estimate", tokens);
        row.insert("error", verdict.err());
        rows.push(row.into());
    }
    Ok(rows)
}

fn total(rows: &[Json], key: &str) -> Json {
    let mut integer = 0i128;
    let mut decimal = None;
    for value in rows.iter().filter_map(|r| r.get(key)) {
        if let Json::Float(v) = value {
            decimal = Some(decimal.unwrap_or(integer as f64) + v);
        } else {
            let v = value
                .as_i64()
                .map(i128::from)
                .unwrap_or_else(|| i128::from(value.as_bool() == Some(true)));
            if let Some(sum) = decimal.as_mut() {
                *sum += v as f64;
            } else {
                integer += v;
            }
        }
    }
    if let Some(v) = decimal {
        return Json::float(v);
    }
    if let Ok(sum) = u64::try_from(integer) {
        return sum.into();
    }
    Json::from(integer as i64)
}

fn names(rows: &[Json]) -> BTreeMap<&str, bool> {
    rows.iter()
        .filter_map(|row| Some((row.get("task")?.as_str()?, row.get("passed")?.as_bool()?)))
        .collect()
}

fn compare(base: &[Json], candidate: &[Json]) -> Result<Object, String> {
    let a = names(base);
    let b = names(candidate);
    if !a.keys().eq(b.keys()) {
        return Err("arms ran different task sets; nothing is comparable".into());
    }
    let mut wins = Vec::new();
    let mut regressions = Vec::new();
    for (name, &before) in &a {
        if before != b[name] {
            if before {
                regressions.push(*name);
            } else {
                wins.push(*name);
            }
        }
    }
    let mut dims = Object::new();
    let mut warnings = Vec::new();
    for key in [
        "duration_ms",
        "context_tokens_estimate",
        "rounds",
        "tool_calls",
        "tool_errors",
        "repeated_reads",
    ] {
        let old = total(base, key);
        let new = total(candidate, key);
        let x = old.as_f64().unwrap_or_default();
        let y = new.as_f64().unwrap_or_default();
        if x <= 0.0 && y <= 0.0 {
            continue;
        }
        let delta = (x > 0.0).then(|| rounded((y - x) * 100.0 / x));
        if let Some(pct) = delta.filter(|d| *d > 25.0) {
            warnings.push(format!("{key} worsened {pct:.1}%"));
        }
        dims.insert(
            key,
            object! {"baseline"=>old,"candidate"=>new,"delta_pct"=>delta},
        );
    }
    let passed = |rows: &[Json]| {
        rows.iter()
            .filter(|r| r.get("passed").and_then(Json::as_bool) == Some(true))
            .count()
    };
    let verdict = if !regressions.is_empty() {
        "regression"
    } else if !wins.is_empty() {
        "improvement"
    } else {
        "not_worse"
    };
    Ok(
        object! {"tasks"=>a.len(),"baseline_passed"=>passed(base),"candidate_passed"=>passed(candidate),
        "wins"=>wins.into_iter().collect::<Json>(),"regressions"=>regressions.into_iter().collect::<Json>(),
        "dimensions"=>dims,"dimension_warnings"=>warnings.into_iter().collect::<Json>(),"verdict"=>verdict},
    )
}

/// Run both visible and held-out arms in fresh, process-private temporary
/// directories. Concurrent requests are refused instead of joining a queue.
pub fn run() -> Result<Object, String> {
    static ACTIVE: Mutex<()> = Mutex::new(());
    let _slot = match ACTIVE.try_lock() {
        Ok(guard) => guard,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => return Err("benchmark already running".into()),
    };
    let temp = Temporary::create()?;
    let baseline = arm(&temp.0.join("a"), "baseline", VISIBLE)?;
    let candidate = arm(&temp.0.join("b"), "candidate", VISIBLE)?;
    let comparison = compare(&baseline, &candidate)?;
    let heldout_base = arm(&temp.0.join("a"), "baseline", HELDOUT)?;
    let heldout_cand = arm(&temp.0.join("b"), "candidate", HELDOUT)?;
    let heldout = compare(&heldout_base, &heldout_cand)?;
    Ok(
        object! {"real"=>false,"note"=>NOTE,"baseline"=>baseline,"candidate"=>candidate,
        "comparison"=>comparison,"heldout_comparison"=>heldout},
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};
    use std::os::unix::fs::symlink;

    #[test]
    fn paired_ui_response_matches_the_fake_transport() {
        let mut report = run().unwrap();
        for key in ["baseline", "candidate"] {
            let Some(Json::Array(rows)) = report.get_mut(key) else {
                panic!("missing arm")
            };
            for value in rows {
                let Json::Object(row) = value else {
                    panic!("missing row")
                };
                assert!(row.remove("duration_ms").unwrap().as_f64().unwrap() >= 0.0);
            }
        }
        for key in ["comparison", "heldout_comparison"] {
            let Some(Json::Object(comparison)) = report.get_mut(key) else {
                panic!("missing comparison")
            };
            let Some(Json::Object(dimensions)) = comparison.get_mut("dimensions") else {
                panic!("missing dimensions")
            };
            dimensions.remove("duration_ms");
            if let Some(Json::Array(warnings)) = comparison.get_mut("dimension_warnings") {
                warnings.retain(|warning| !warning.as_str().unwrap().starts_with("duration_ms "));
            }
        }
        let contract = fixture("benchmark-http");
        for case in contract
            .list("cases")
            .iter()
            .filter(|c| c.text("name") != "one-round")
        {
            assert_eq!(&report, case.map("response"), "{}", case.text("name"));
        }
    }

    #[test]
    fn recorded_behavior_and_comparisons() {
        let contract = fixture("benchmark-statistics");
        for case in contract.list("behaviors") {
            assert_eq!(
                &metrics(case.list("messages")),
                case.map("result"),
                "{}",
                case.text("name")
            );
        }
        for case in contract.list("comparisons") {
            let result = compare(case.list("baseline"), case.list("candidate"));
            if let Some(message) = case.at("error").as_str() {
                assert_eq!(result.unwrap_err(), message);
            } else {
                assert_eq!(
                    &result.unwrap(),
                    case.map("result"),
                    "{}",
                    case.text("name")
                );
            }
        }
    }

    #[test]
    fn recorded_tasks_and_workspace_effects() {
        let contract = fixture("benchmark-tasks");
        let specs = contract.list("specs");
        assert_eq!(specs.len(), VISIBLE.len() + HELDOUT.len());
        for (spec, (name, prompt)) in specs.iter().zip(VISIBLE.iter().chain(HELDOUT)) {
            assert_eq!(spec.text("name"), *name);
            assert_eq!(spec.text("prompt"), *prompt);
            assert_eq!(spec.flag("setup"), name.starts_with("page-long-log"));
        }
        let root = Temporary::create().unwrap();
        seed(&root.0).unwrap();
        let bytes = fs::read(root.0.join("data.log")).unwrap();
        assert_eq!(
            ml_protocol::sha256::hex(bytes),
            contract.at("seed").text("sha256")
        );
        for (index, case) in contract.list("cases").iter().enumerate() {
            let workspace = root.0.join(index.to_string());
            fs::create_dir(&workspace).unwrap();
            let path = workspace.join(case.text("path"));
            assert!(
                path.starts_with(&workspace)
                    && !path
                        .components()
                        .any(|c| c == std::path::Component::ParentDir)
            );
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let bytes = case
                .text("hex_bytes")
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
                .collect::<Vec<_>>();
            match case.text("kind") {
                "missing" => {}
                "directory" => fs::create_dir(&path).unwrap(),
                "file" => fs::write(&path, bytes).unwrap(),
                "symlink" => {
                    let target = workspace.join("other");
                    fs::write(&target, bytes).unwrap();
                    symlink(target, &path).unwrap();
                }
                "broken" => symlink("missing", &path).unwrap(),
                "loop" => symlink(&path, &path).unwrap(),
                kind => panic!("unknown test kind {kind}"),
            }
            let result = judge(case.text("task"), &workspace, case.text("final"));
            match case.at("error").as_str() {
                Some("IsADirectoryError") => {
                    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::IsADirectory)
                }
                Some("UnicodeDecodeError") => {
                    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData)
                }
                Some(other) => panic!("unexpected error {other}"),
                None => assert_eq!(result.unwrap(), case.flag("passed"), "case {index}"),
            }
        }
        let path = root.0.clone();
        drop(root);
        assert!(!path.exists());
    }
}
