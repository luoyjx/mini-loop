//! Replays what the Python runtime recorded about the tools of this crate, as far as the
//! public interface shows it.

use std::fs;
use std::ops::Deref;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ml_contracts::{Expect, fixture};
use ml_exec::sandbox::Unconfined;
use ml_exec::{CommandResult, Workspace, specs};
use ml_policy::{Admitted, Gate, Mode, Overseer, Risk, Rule, Ruling, Situation, Verdict};
use ml_protocol::text::{self, commas};
use ml_protocol::{CancelToken, Cancelled, Json, Masked, Object, Secrets, ToolCall};
use ml_protocol::{ids, object, sha256};

/// A directory that is removed at the end of a test.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        let path = std::env::temp_dir().join(format!("ml-exec-{}", ids::random_hex(8)));
        fs::create_dir(&path).unwrap();
        Scratch(fs::canonicalize(path).unwrap())
    }

    fn workspace(&self) -> Workspace {
        self.workspace_with(Secrets::default())
    }

    fn workspace_with(&self, secrets: Secrets) -> Workspace {
        let time = Duration::from_secs(60);
        Workspace::open(&self.join("workspace"), time, secrets, &Unconfined).unwrap()
    }
}

impl Deref for Scratch {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Nobody;

impl Overseer for Nobody {
    fn ask(&self, _: &ToolCall, _: &Rule) -> Result<Option<bool>, Cancelled> {
        Ok(None)
    }
    fn record(&self, _: Ruling<'_>) {}
}

fn admitted(name: &str, input: &Object) -> Admitted {
    let call = ToolCall {
        id: "t".into(),
        name: name.into(),
        input: input.clone(),
    };
    let situation = Situation {
        mode: Mode::Auto,
        tool: None,
        inside_workspace: &|_| true,
    };
    match Gate::new([]).admit(call, &situation, &Nobody) {
        Ok(Verdict::Admitted(call)) => call,
        other => panic!("{other:?}"),
    }
}

/// Runs a call of a file tool, and gives the answer as the model sees it.
fn answer(workspace: &Workspace, name: &str, input: &Object) -> (String, bool) {
    let call = admitted(name, input);
    let answer = match name {
        "read_file" => workspace.read_file(&call),
        "write_file" => workspace.write_file(&call),
        "edit_file" => workspace.edit_file(&call),
        "glob" => workspace.glob(&call, &CancelToken::new()).unwrap(),
        other => panic!("{other} is not a file tool"),
    };
    match answer {
        Ok(text) => (text, false),
        Err(text) => (format!("Error: {text}"), true),
    }
}

fn write(path: &Path, content: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// The tools that other crates provide.
const ELSEWHERE: [&str; 5] = ["TodoWrite", "task", "load_skill", "compress", "ask_user"];

#[test]
fn the_tools_are_described_in_the_same_way() {
    let tools = specs();
    let (definitions, metadata) = (fixture("default-tools"), fixture("default-tool-metadata"));
    let recorded = definitions
        .list("cases")
        .iter()
        .zip(metadata.list("cases"))
        .filter(|(definition, _)| !ELSEWHERE.contains(&definition.text("name")))
        .collect::<Vec<_>>();
    assert_eq!(definitions.list("cases").len(), 10);
    assert_eq!(recorded.len(), tools.len());
    for (tool, (definition, metadata)) in tools.iter().zip(recorded) {
        assert_eq!(tool.name, definition.text("name"));
        assert_eq!(tool.description, definition.text("description"));
        assert_eq!(&tool.input_schema, definition.map("input_schema"));
        assert_eq!(tool.name, metadata.text("name"));
        assert_eq!(tool.risk.map(Risk::name), Some(metadata.text("risk")));
        assert_eq!(tool.parallel, metadata.flag("parallel_safe"));
        assert_eq!(tool.risk == Some(Risk::Read), metadata.flag("readonly"));
        let capabilities: Json = tool.capabilities.iter().collect();
        assert_eq!(&capabilities, metadata.at("capabilities"));
    }
}

#[test]
fn files_are_read_and_changed_in_the_same_way() {
    let contract = fixture("file-tools");
    let cases = contract.list("cases");
    assert_eq!(cases.len(), 34);
    for case in cases {
        let name = case.text("name");
        let scratch = Scratch::new();
        let workspace = scratch.workspace();
        let root = workspace.root();
        for directory in case.list("directories") {
            fs::create_dir_all(root.join(directory.as_str().unwrap())).unwrap();
        }
        for file in case.list("files") {
            let text = file.at("text");
            let mut content = text.text("unit").repeat(text.number("repeat")).into_bytes();
            content.extend(text.text("suffix").as_bytes());
            let hex = file.text("hex").as_bytes().chunks(2);
            content.extend(
                hex.map(|it| u8::from_str_radix(std::str::from_utf8(it).unwrap(), 16).unwrap()),
            );
            write(&root.join(file.text("path")), &content);
        }
        let call = case.at("call");
        let (output, is_error) = answer(&workspace, call.text("name"), call.map("input"));
        let output = output.replace(root.to_str().unwrap(), "$WORKSPACE");
        assert!(
            output == case.text("expected_output"),
            "{name}: {output:.300}"
        );
        assert_eq!(is_error, case.flag("expected_error"), "{name}");

        let mut left = files_below(root);
        for file in case.list("expected_files") {
            let path = root.join(file.text("path"));
            let content = fs::read(&path).unwrap();
            assert_eq!(content.len(), file.number("bytes"), "{name}");
            assert_eq!(sha256::hex(&content), file.text("sha256"), "{name}");
            left.retain(|it| *it != path);
        }
        assert_eq!(
            left,
            [""; 0].map(PathBuf::from),
            "{name} left something behind"
        );
    }
}

fn files_below(directory: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(directory).unwrap().map(|entry| entry.unwrap());
    entries
        .flat_map(|entry| match entry.file_type().unwrap().is_dir() {
            true => files_below(&entry.path()),
            false => vec![entry.path()],
        })
        .collect()
}

#[test]
fn patterns_find_the_same_files() {
    let contract = fixture("glob-tools");
    assert_eq!(contract.number("output_cap"), ml_exec::OUTPUT_CAP);
    let cases = contract.list("cases");
    assert_eq!(cases.len(), 38);
    for case in cases {
        let name = case.text("name");
        let scratch = Scratch::new();
        let workspace = scratch.workspace();
        let root = workspace.root();
        let outside = scratch.join("outside");
        write(&outside.join("outside.txt"), b"outside");
        for directory in case.list("directories") {
            fs::create_dir_all(root.join(directory.as_str().unwrap())).unwrap();
        }
        for file in case.list("files") {
            write(&root.join(file.as_str().unwrap()), b"");
        }
        if let Some(series) = case.at("series").as_object() {
            for number in 0..series.number("count") {
                let start = [series.text("directory"), series.text("prefix")].concat();
                write(&root.join(format!("{start}_{number:04}.txt")), b"");
            }
        }
        let outside = outside.to_str().unwrap();
        for link in case.list("links") {
            let target = link.text("target").replace("$OUTSIDE", outside);
            symlink(target, root.join(link.text("path"))).unwrap();
        }
        let root = root.to_str().unwrap();
        let pattern = case.text("pattern").replace("$WORKSPACE", root);
        let pattern = pattern.replace("$OUTSIDE", outside);
        let (output, is_error) = answer(&workspace, "glob", &object! {"pattern" => pattern});
        let output = output
            .replace(root, "$WORKSPACE")
            .replace(outside, "$OUTSIDE");
        assert_eq!(output, case.text("expected_output"), "{name}");
        assert_eq!(is_error, case.flag("expected_error"), "{name}");
    }
}

/// What the model gets if the whole output has been kept in a file. The file belongs to
/// another crate, which adds this line.
fn with_artifact(rendered: String, output: &str) -> String {
    let bytes = commas(output.len() as u64);
    format!(
        "{rendered}\n[full output preserved: <artifact> ({bytes} bytes); outside the \
         workspace; read it with bash, e.g. sed -n '1,200p' <artifact> or grep <pattern> \
         <artifact>]"
    )
}

/// Checks the text for the model and what has to be kept because that text is shortened.
fn check_spilled(result: &CommandResult, case: &Json, has_store: bool) {
    let name = case.text("name");
    let mut rendered = result.render();
    let mut preserved = case.list("preserved").iter();
    if let Some(output) = result.shortened().filter(|_| has_store) {
        rendered = with_artifact(rendered, &output);
        let expected = preserved.next().unwrap_or_else(|| panic!("{name}: kept"));
        assert_eq!(output.len(), expected.number("bytes"), "{name}");
        assert_eq!(
            sha256::hex(output.as_bytes()),
            expected.text("sha256"),
            "{name}"
        );
    }
    assert!(preserved.next().is_none(), "{name}: not kept");
    assert_eq!(text::len(&rendered), case.number("render_chars"), "{name}");
    assert_eq!(sha256::hex(&rendered), case.text("render_sha256"), "{name}");
}

#[test]
fn long_output_is_shortened_and_kept_in_the_same_way() {
    let contract = fixture("spill");
    let cases = contract.list("bash");
    assert_eq!(cases.len(), 8);
    for case in cases {
        let scratch = Scratch::new();
        let secret = [("DEMO".to_owned(), ["fixture", "-secret"].concat())];
        let secrets = Secrets::new(secret.into_iter().filter(|_| case.flag("secret")));
        let workspace = scratch.workspace_with(secrets);
        let call = admitted("bash", &object! {"command" => case.text("command")});
        let result = workspace.bash(&call, &CancelToken::new()).unwrap();
        // The other crate leaves the line out if it could not write the file.
        check_spilled(&result, case, case.flag("enabled") && !case.flag("broken"));
    }

    let cases = contract.list("projections");
    assert_eq!(cases.len(), 3);
    for case in cases {
        let mask = |text: &str| Secrets::default().mask(text);
        let mut stdout = case.text("stdout_prefix").to_owned();
        stdout += &case
            .text("stdout_pattern")
            .repeat(case.number("stdout_repeat"));
        stdout += case.text("stdout_suffix");
        let stderr = case.text("stderr");
        let projection = || mask(&[stdout.as_str(), stderr].concat());
        let error = case.at("error").as_str();
        let result = CommandResult {
            stdout: mask(&stdout),
            stderr: mask(stderr),
            exit_code: Some(0),
            timed_out: error.is_some(),
            overflowed: false,
            duration_ms: 0,
            error: error.map(str::to_owned),
            projection: case.flag("projection").then(projection),
        };
        check_spilled(&result, case, true);
    }
    // The other parts of this contract are about the store for the files.
}

#[test]
fn a_result_is_written_down_in_the_same_way() {
    // `batch-step-boundary` holds no result of a command. The only recorded one is here.
    let contract = fixture("efficiency-agent-observation");
    let rows = contract.list("rows").iter();
    let recorded = rows
        .filter_map(|row| row.get("results")?.as_array())
        .flatten()
        .filter_map(|result| result.get("command_result"))
        .filter(|result| !result.is_null())
        .collect::<Vec<_>>();
    assert_eq!(recorded.len(), 1);
    let result = CommandResult {
        stdout: Masked::literal(""),
        stderr: Masked::literal(""),
        exit_code: Some(7),
        timed_out: false,
        overflowed: false,
        duration_ms: 12,
        error: None,
        projection: None,
    };
    assert_eq!(&Json::Object(result.to_json()), recorded[0]);
}

#[test]
fn recovery_compares_only_regular_files_inside_the_workspace() {
    let scratch = Scratch::new();
    let workspace = scratch.workspace();
    let data = vec![b'x'; 17_000];
    let file = workspace.root().join("recorded");
    fs::write(&file, &data).unwrap();
    assert_eq!(workspace.matches_file("recorded", &data), Some(true));
    assert_eq!(
        workspace.matches_file("recorded", &data[..16_999]),
        Some(false)
    );
    assert_eq!(workspace.matches_file("absent", &[]), Some(false));
    assert_eq!(workspace.matches_file(".", &[]), None);
    fs::write(scratch.join("outside"), &data).unwrap();
    symlink(scratch.join("outside"), workspace.root().join("link")).unwrap();
    assert_eq!(workspace.matches_file("link", &data), None);
    assert_eq!(workspace.matches_file("../outside", &data), None);
}
