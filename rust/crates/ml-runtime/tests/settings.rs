//! Replays how the Python runtime reads its environment.

use std::collections::BTreeSet;
use std::path::Path;

use ml_contracts::{Expect, fixture};
use ml_protocol::{Json, Object, Style};
use ml_runtime::{Settings, paths};

/// Settings of features that only the other runtimes have, and the value with which such a
/// feature is off. A setting that merely adjusts one of them has no value here.
const ELSEWHERE: [(&str, &str); 9] = [
    ("enable_features", "false"),
    ("enable_workflows", "false"),
    ("decision_mode", "\"off\""),
    ("token_efficiency_mode", "\"off\""),
    ("ast_outline_enabled", "false"),
    ("memory_root", "null"),
    ("user_resources_root", "null"),
    ("repo_root", "null"),
    ("skills_dir", "\"<builtin>\""),
];

fn read(environment: &Object) -> Result<Settings, String> {
    Settings::read(&|name| environment.str(name).map(str::to_owned))
}

/// The recorded settings with the directories of this process.
fn located(settings: &Object) -> Object {
    let here = paths::resolve(Path::new("."));
    let above = here.parent().unwrap().display().to_string();
    let text = settings.write(Style::PYTHON);
    let text = text
        .replace("<cwd>", &here.display().to_string())
        .replace("<parent>", &above);
    match Json::parse(&text) {
        Ok(Json::Object(settings)) => settings,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_environment_means_the_same() {
    let contract = fixture("configuration");
    let (mut same, mut refused, mut ignored) = (0, 0, 0);
    for case in contract.list("cases") {
        let name = case.text("name");
        let environment = case.map("env");
        // Only ASCII digits make a number here.
        let is_foreign_number = environment.iter().any(|(_, value)| {
            let text = value.as_str().unwrap();
            text.chars().any(|c| c.is_numeric() && !c.is_ascii())
        });
        if is_foreign_number {
            assert!(
                read(environment).unwrap_err().contains("is not an integer"),
                "{name}"
            );
            refused += 1;
            continue;
        }
        let read = read(environment);
        if let Some(settings) = case.at("settings").as_object() {
            let settings = located(settings);
            // Two things that nobody asked for: Python takes an empty directory for skills as
            // the current one, and `FALSE` as a yes.
            let unasked = |key: &str| match key {
                "skills_dir" => environment.str("MINILOOP_SKILLS_DIR") == Some(""),
                "enable_features" => environment.str("MINILOOP_FEATURES") == Some("FALSE"),
                _ => false,
            };
            let wanted = ELSEWHERE
                .iter()
                .any(|(key, off)| !unasked(key) && settings.at(key).write(Style::PYTHON) != *off);
            if wanted {
                assert!(
                    read.unwrap_err().contains("this runtime does not have"),
                    "{name}"
                );
                refused += 1;
                continue;
            }
            for (key, value) in read.unwrap().to_json() {
                match settings.get(&key) {
                    Some(expected) => assert_eq!(value, *expected, "{name}: {key}"),
                    None => assert!(["state_db", "sandbox"].contains(&key.as_str()), "{key}"),
                }
            }
            same += 1;
            continue;
        }
        let expected = case.text("error");
        match read {
            Err(error) if error.contains("this runtime does not have") => {
                let own = Settings::read(&|_| None).unwrap().to_json();
                let setting = expected.split(' ').next().unwrap();
                assert!(!own.contains_key(setting), "{name}: {error}");
                refused += 1;
            }
            Err(error) => {
                assert_eq!(error, expected, "{name}");
                same += 1;
            }
            Ok(settings) => {
                let defaults = Settings::read(&|_| None).unwrap();
                assert_eq!(settings, defaults, "{name}: {expected}");
                ignored += 1;
            }
        }
    }
    assert_eq!((same, refused, ignored), (58, 31, 42));
}

#[test]
fn every_setting_of_python_is_known_or_left_out_on_purpose() {
    let contract = fixture("configuration");
    let recorded = contract.list("cases")[0].map("settings");
    let own = Settings::read(&|_| None).unwrap().to_json();
    let missing: BTreeSet<&str> = recorded
        .iter()
        .map(|(key, _)| key)
        .filter(|key| !own.contains_key(key) && !ELSEWHERE.iter().any(|(name, _)| name == key))
        .collect();
    let adjusts = |key: &str| {
        [
            "token_efficiency_",
            "ast_outline_",
            "workflow_",
            "team_",
            "decision_",
            "typesafe_",
        ]
        .iter()
        .any(|feature| key.starts_with(feature))
    };
    assert!(missing.iter().all(|key| adjusts(key)), "{missing:?}");
}

#[test]
fn a_credential_is_never_shown() {
    let key = ["fixture", "secret", "key"].join("-");
    let settings =
        Settings::read(&|name| (name == "ANTHROPIC_API_KEY").then(|| key.clone())).unwrap();
    assert_eq!(settings.api_key.as_deref(), Some(key.as_str()));
    assert!(!settings.to_json().write(Style::PYTHON).contains(&key));
}

#[test]
fn confinement_is_on_unless_somebody_turns_it_off() {
    let sandbox = |value: Option<&str>| {
        let value = value.map(str::to_owned);
        let settings = Settings::read(&|name| value.clone().filter(|_| name == "MINILOOP_SANDBOX"));
        settings.map(|settings| settings.to_json().text("sandbox").to_owned())
    };
    assert_eq!(sandbox(None).unwrap(), "on");
    assert_eq!(sandbox(Some("")).unwrap(), "on");
    assert_eq!(sandbox(Some("network")).unwrap(), "network");
    assert_eq!(sandbox(Some("off")).unwrap(), "off");
    for wrong in ["0", "false", "no", "OFF", "none"] {
        assert!(sandbox(Some(wrong)).is_err(), "{wrong}");
    }
}
