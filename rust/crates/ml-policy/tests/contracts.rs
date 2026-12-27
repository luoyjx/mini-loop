//! Replays what the Python runtime decided.

use std::cell::RefCell;

use ml_contracts::{Expect, fixture};
use ml_policy::fingerprint::{action_id, input_hash};
use ml_policy::stuck::{Activity, Limits, Outcome, Step};
use ml_policy::{
    Catalog, Gate, Grant, Mode, Overseer, Risk, Rule, Ruling, Situation, SubagentRole, ToolSpec,
    Verdict,
};
use ml_protocol::{Block, Cancelled, Json, MessageId, Object, SessionId, ToolCall, object};

fn call(block: &Json) -> ToolCall {
    let block = Block::from_json(block.clone()).unwrap();
    ToolCall::from_use(block.tool_use().unwrap()).unwrap()
}

fn tool(definition: &Json) -> ToolSpec {
    let schema = definition
        .get("input_schema")
        .or_else(|| definition.get("schema"))
        .and_then(Json::as_object);
    let mut tool = ToolSpec::new(
        definition.text("name"),
        definition.text("description"),
        schema.unwrap().clone(),
    );
    if let Some(risk) = definition.get("risk").and_then(Json::as_str) {
        tool.risk = [Risk::Read, Risk::Write, Risk::Exec, Risk::External]
            .into_iter()
            .find(|it| it.name() == risk);
    }
    for capability in definition
        .get("capabilities")
        .and_then(Json::as_array)
        .unwrap_or(&[])
    {
        tool = tool.capability(capability.as_str().unwrap());
    }
    tool
}

#[test]
fn actions_have_the_same_names_and_hashes() {
    for case in fixture("actions").list("inputs") {
        let call = call(case.at("block"));
        assert_eq!(
            input_hash(&call.input),
            case.text("input_hash"),
            "{}",
            case.text("canonical")
        );
        let id = action_id(&SessionId::new("s"), &MessageId::new("m"), &call);
        assert_eq!(id.as_str(), case.text("action_id"), "{}", call.name);
    }
}

#[test]
fn a_call_without_an_id_is_never_recognised() {
    let call = ToolCall {
        id: String::new(),
        name: "bash".into(),
        input: Object::new(),
    };
    let name = || action_id(&SessionId::new("s"), &MessageId::new("m"), &call);
    assert_ne!(name(), name());
}

#[test]
fn catalogs_fit_in_the_same_way() {
    let contract = fixture("context");
    for case in contract.list("catalogs") {
        let tools: Vec<ToolSpec> = case.list("input").iter().map(tool).collect();
        let catalog = Catalog::new(&tools);
        let names = |key: &str| {
            case.list(key)
                .iter()
                .map(|name| name.as_str().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(catalog.sent, names("sent"));
        assert_eq!(catalog.omitted, names("omitted"));
        assert_eq!(&catalog.definitions, case.at("schemas"));
        assert_eq!(catalog.fingerprint, case.text("fingerprint"));
        assert_eq!(catalog.problem().is_some(), catalog.trimmed_to.is_some());
    }
}

#[test]
fn grants_cover_the_same_words() {
    for case in fixture("approvals").list("candidates") {
        let call = call(case.at("block"));
        let offered = Grant::offered(&call);
        assert_eq!(
            &Json::from(offered.as_ref().map(Json::from)),
            case.at("default"),
            "{call:?}"
        );
        assert_eq!(
            &Json::from(Grant::proposed(&call).as_ref().map(Json::from)),
            case.at("proposed"),
            "{call:?}"
        );
        assert_eq!(
            offered.is_some_and(|grant| grant.is_too_broad()),
            case.flag("banned"),
            "{call:?}"
        );
    }
}

#[test]
fn the_same_patterns_count_as_stuck() {
    let contract = fixture("stuck-thresholds");
    let mut replayed = 0;
    for case in contract.list("cases") {
        let Some(limits) = case.at("thresholds").as_object() else {
            continue;
        };
        let limit = |key: &str| usize::try_from(limits.at(key).as_i64().unwrap()).unwrap_or(0);
        let limits = Limits {
            same_result: limit("repeat_action_result"),
            same_failure: limit("repeat_action_error"),
            alternating: limit("alternating"),
            monologue: limit("monologue"),
            unproductive_tool: limit("unproductive_tool"),
            nudges: limit("max_nudges"),
        };
        // Python lets a threshold of zero match any history; here it turns the rule off.
        if limits.same_result == 0 || limits.same_failure == 0 || limits.monologue == 0 {
            continue;
        }
        let mut activity = Activity::default();
        activity.rounds_without_tools = case.number("rounds_without_tools");
        for step in case.list("steps") {
            let outcome = match (step.flag("denied"), step.flag("failed")) {
                (true, _) => Outcome::Denied,
                (_, true) => Outcome::Failed,
                _ => Outcome::Done,
            };
            let text = |key: &str| step.text(key).to_owned();
            activity.push(Step {
                tool: text("name"),
                input: text("input_hash"),
                output: text("output_hash"),
                outcome,
            });
        }
        let signal = activity.inspect(&limits);
        assert_eq!(
            &Json::from(signal.as_ref().map(|signal| signal.reminder())),
            case.at("reminder"),
            "{}",
            case.text("name")
        );
        let described = signal.map(|signal| {
            object! {"advice" => signal.advice, "detail" => signal.detail, "pattern" => signal.pattern, "tool_name" => signal.tool}
        });
        assert_eq!(
            &Json::from(described),
            case.at("signal"),
            "{}",
            case.text("name")
        );
        replayed += 1;
    }
    assert!(replayed >= 30, "only {replayed} cases were replayed");
}

#[test]
fn roles_get_the_same_tools() {
    let contract = fixture("role-policy");
    let tools: Vec<ToolSpec> = contract.list("tools").iter().map(tool).collect();
    let mut replayed = 0;
    // The other cases configure roles of their own, which this runtime does not offer.
    for case in contract
        .list("cases")
        .iter()
        .filter(|case| case.flag("default"))
    {
        let role = SubagentRole::from_name(case.text("role"));
        assert_eq!(role.is_none(), case.flag("failed"), "{}", case.text("name"));
        let selected: Vec<&str> = tools
            .iter()
            .filter(|tool| role.is_some_and(|role| role.may_use(tool)))
            .map(|tool| tool.name.as_str())
            .collect();
        let expected: Vec<&str> = case
            .list("names")
            .iter()
            .map(|name| name.as_str().unwrap())
            .collect();
        assert_eq!(selected, expected, "{}", case.text("name"));
        replayed += 1;
    }
    assert!(replayed >= 5, "only {replayed} cases were replayed");
}

/// Answers like the callback of the contract and notes what the gate records.
struct Callback {
    answers: RefCell<Vec<bool>>,
    record: RefCell<Vec<Json>>,
}

impl Overseer for Callback {
    fn ask(&self, _: &ToolCall, _: &Rule) -> Result<Option<bool>, Cancelled> {
        Ok(Some(self.answers.borrow_mut().remove(0)))
    }

    fn record(&self, ruling: Ruling<'_>) {
        self.record.borrow_mut().push(Json::from(object! {
            "decision" => if ruling.allowed { "allow" } else { "deny" },
            "reason" => ruling.reason,
            "rule" => ruling.rule,
            "tool" => ruling.tool,
        }));
    }
}

#[test]
fn the_gate_decides_and_records_the_same() {
    let mut replayed = 0;
    // A callback that fails, and one that is cancelled, belong to the runtime.
    for case in fixture("permission-events")
        .list("cases")
        .iter()
        .filter(|case| case.text("approval_fault").is_empty())
    {
        if case.flag("masked") {
            continue;
        }
        let answers = case
            .list("answers")
            .iter()
            .map(|answer| answer.as_bool().unwrap())
            .collect();
        let callback = Callback {
            answers: RefCell::new(answers),
            record: RefCell::default(),
        };
        let name = case.text("tool_name");
        let risk = case.at("risk").as_str().and_then(|risk| {
            [Risk::Read, Risk::Write, Risk::Exec, Risk::External]
                .into_iter()
                .find(|it| it.name() == risk)
        });
        let tool = ToolSpec {
            risk,
            ..ToolSpec::new(name, "", Object::new())
        };
        let input = object! {"command" => case.text("command")};
        let call = ToolCall {
            id: "permission-tool".into(),
            name: name.into(),
            input,
        };
        let mode = Mode::from_name(case.text("mode")).unwrap();
        let situation = Situation {
            mode,
            tool: Some(&tool),
            inside_workspace: &|_| true,
        };
        let verdict = Gate::default().admit(call, &situation, &callback).unwrap();
        let label = case.text("name");
        match verdict {
            Verdict::Admitted(_) => assert_eq!(case.list("handler_calls").len(), 1, "{label}"),
            Verdict::Refused(text) => {
                assert_eq!(text, case.list("tool_results")[0].text("output"), "{label}")
            }
        }
        let expected: Vec<Json> = case
            .list("permission_events")
            .iter()
            .map(|event| {
                ["decision", "reason", "rule", "tool"]
                    .into_iter()
                    .map(|key| (key, event.at(key)))
                    .collect::<Object>()
                    .into()
            })
            .collect();
        assert_eq!(callback.record.into_inner(), expected, "{label}");
        replayed += 1;
    }
    assert!(replayed >= 8, "only {replayed} cases were replayed");
}

#[test]
fn shell_typo_guard_matches_python() {
    let recorded = fixture("commands");
    let commands = recorded.list("dangerous");
    assert_eq!(commands.len(), 6);
    for row in commands {
        let command = row.text("command");
        assert_eq!(
            ml_policy::gate::is_denied(command),
            row.flag("blocked"),
            "{command}"
        );
    }
}

#[test]
fn default_masks_hide_the_same_values_before_publication() {
    let recorded = fixture("secrets");
    let mut tested = 0;
    for row in recorded.list("masks") {
        // This runtime has no custom replacement string or minimum length.
        if !row.map("settings").is_empty() {
            continue;
        }
        let entries = row.list("values").iter().map(|entry| {
            (
                entry.text("name").to_owned(),
                entry.text("value").to_owned(),
            )
        });
        let registry = ml_protocol::Secrets::new(entries);
        assert_eq!(
            registry.mask(row.text("text")).into_inner(),
            row.text("masked")
        );
        let names: Json = registry.names().collect();
        let short: Json = registry.too_short().collect();
        assert_eq!(&names, row.at("names"));
        assert_eq!(&short, row.at("short"));
        tested += 1;
    }
    assert_eq!(tested, 12);
}
