//! Rules about the workspace as a whole, which no single crate can check.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use ml_contracts::Expect;
use ml_protocol::Json;

fn workspace() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect()
}

/// For each crate the crates that it needs, with those for tests and build scripts.
fn dependencies() -> BTreeMap<String, BTreeSet<String>> {
    let output = Command::new(env::var_os("CARGO").unwrap())
        .args([
            "metadata",
            "--format-version=1",
            "--no-deps",
            "--offline",
            "--locked",
        ])
        .current_dir(workspace())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata = Json::parse_bytes(&output.stdout).unwrap();
    let crates = metadata.list("packages").iter().map(|package| {
        let needs = package.list("dependencies").iter().map(|it| {
            let name = it.text("name");
            if package.text("name") == "ml-server" && matches!(name, "ml-exec" | "ml-provider") {
                assert_eq!(
                    it.text("kind"),
                    "dev",
                    "{name} may only be used in server tests"
                );
            }
            name.to_owned()
        });
        (package.text("name").to_owned(), needs.collect())
    });
    crates.collect()
}

/// What each crate may need besides `ml-protocol` and the support for tests. The parts in
/// the middle do not know each other; the runtime puts them together. The one exception is
/// that only `ml-policy` can admit a call, and `ml-exec` takes nothing else.
#[test]
fn crates_need_only_what_they_may() {
    let allowed: BTreeMap<&str, &[&str]> = BTreeMap::from([
        ("ml-protocol", [].as_slice()),
        ("ml-contracts", &[]),
        ("ml-confine", &[]),
        ("ml-context", &[]),
        ("ml-policy", &[]),
        ("ml-provider", &[]),
        ("ml-store", &[]),
        ("ml-exec", &["ml-policy"]),
        (
            "ml-runtime",
            &[
                "ml-context",
                "ml-policy",
                "ml-provider",
                "ml-store",
                "ml-exec",
            ],
        ),
        (
            "ml-server",
            &[
                "ml-policy",
                "ml-runtime",
                "ml-store",
                "ml-exec",
                "ml-provider",
            ],
        ),
        (
            "ml-cli",
            &[
                "ml-exec",
                "ml-policy",
                "ml-provider",
                "ml-runtime",
                "ml-server",
                "ml-store",
            ],
        ),
    ]);
    let found = dependencies();
    assert!(found.keys().eq(allowed.keys()), "{:?}", found.keys());
    for (name, needs) in &found {
        for other in needs.iter().filter(|other| found.contains_key(*other)) {
            let is_common = ["ml-protocol", "ml-contracts"].contains(&other.as_str());
            assert!(
                is_common || allowed[name.as_str()].contains(&other.as_str()),
                "{name} → {other}"
            );
        }
    }
    let confine = &found["ml-confine"];
    assert!(
        confine.iter().all(|other| !found.contains_key(other)),
        "it is used without the others"
    );
}

/// New dependencies need the approval of the owner, see `AGENTS.md`.
#[test]
fn code_of_others_is_what_was_approved() {
    let approved = ["libc", "seccompiler", "serde_json"];
    let found = dependencies();
    for (name, needs) in &found {
        for other in needs.iter().filter(|other| !found.contains_key(*other)) {
            assert!(approved.contains(&other.as_str()), "{name} → {other}");
        }
    }
    // What the approved ones bring along, and nothing from anywhere but the registry.
    let brought = [
        "itoa",
        "memchr",
        "proc-macro2",
        "quote",
        "serde",
        "serde_core",
        "serde_derive",
        "syn",
        "unicode-ident",
        "zmij",
    ];
    let lock = fs::read_to_string(workspace().join("Cargo.lock")).unwrap();
    for package in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            let line = package.lines().find_map(|line| line.strip_prefix(key))?;
            line.strip_prefix(" = \"")?.strip_suffix('"')
        };
        let name = field("name").unwrap();
        if found.contains_key(name) {
            continue;
        }
        assert!(
            approved.contains(&name) || brought.contains(&name),
            "{name}"
        );
        let registry = "registry+https://github.com/rust-lang/crates.io-index";
        assert_eq!(field("source"), Some(registry), "{name}");
        assert_eq!(field("checksum").map(str::len), Some(64), "{name}");
    }
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The compiler refuses `unsafe` wherever nobody allows it. Only these files do, for calls of
/// the system and of SQLite.
#[test]
fn unsafe_code_stays_where_it_is() {
    let allowed = [
        "ml-cli/src/signals.rs",
        "ml-confine/src/linux/sys.rs",
        "ml-exec/src/path.rs",
        "ml-exec/src/process.rs",
        "ml-protocol/src/ids.rs",
        "ml-provider/src/http/curl.rs",
        "ml-store/src/spill.rs",
        "ml-store/src/sqlite.rs",
    ];
    let crates = workspace().join("crates");
    let mut files = Vec::new();
    sources(&crates, &mut files);
    let mut found = BTreeSet::new();
    for file in files {
        let path = file.strip_prefix(&crates).unwrap().display().to_string();
        let is_source = path.split('/').nth(1) == Some("src");
        if is_source && fs::read_to_string(&file).unwrap().contains("(unsafe_code)") {
            found.insert(path);
        }
    }
    assert!(found.iter().eq(allowed), "{found:#?}");
    for name in dependencies().keys() {
        let manifest = fs::read_to_string(crates.join(name).join("Cargo.toml")).unwrap();
        assert!(
            manifest.contains("[lints]\nworkspace = true\n"),
            "{name} has the common lints"
        );
    }
}

/// The program must end the open work of a turn when something panics.
#[test]
fn panics_unwind_in_every_build() {
    let manifest = fs::read_to_string(workspace().join("Cargo.toml")).unwrap();
    for profile in ["release", "dev"] {
        let section = manifest
            .split(&format!("[profile.{profile}]\n"))
            .nth(1)
            .unwrap();
        assert!(
            section
                .lines()
                .next()
                .unwrap()
                .starts_with("panic = \"unwind\""),
            "{profile}"
        );
    }
}

/// The manifest uses a deliberately small TOML subset. Keep the inventory exact
/// even when a fixture is renamed or removed, and reject missing replay sources.
#[test]
fn every_source_fixture_has_an_explicit_disposition() {
    let root = workspace();
    let manifest = fs::read_to_string(root.join("contracts.toml")).unwrap();
    let mut lines = manifest.lines().filter(|line| !line.starts_with('#'));
    assert_eq!(lines.next(), Some("[contracts]"));
    let mut classified = BTreeSet::new();
    for line in lines {
        let (name, value) = line.split_once(" = ").unwrap();
        assert!(classified.insert(name.to_owned()), "duplicate {name}");
        let value = value.strip_prefix('"').unwrap().strip_suffix('"').unwrap();
        assert!(!value.contains(['"', '\\']));
        let (kind, detail) = value.split_once(' ').unwrap();
        assert!(!detail.is_empty(), "{name}");
        match kind {
            "A" | "B" => {
                for file in detail.split(", ") {
                    assert!(file.starts_with("crates/") && file.ends_with(".rs"));
                    assert!(root.join(file).is_file(), "{name}: missing {file}");
                }
            }
            "C" | "open" => {}
            _ => panic!("unknown classification for {name}"),
        }
    }
    let source: BTreeSet<_> = fs::read_dir(ml_contracts::repository().join("go/testdata"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter_map(|file| {
            Some(
                file.strip_prefix("python-")?
                    .strip_suffix(".json")?
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(source, classified);
}
