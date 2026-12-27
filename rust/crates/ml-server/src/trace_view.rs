//! One recorded turn as a page that can be read without any other tool.
//!
//! What was said and done is somebody else's text, so everything goes through [`escape`].
//! What was not recorded is not made up: a step without an end is shown as open.

use std::collections::HashMap;

use ml_protocol::text::{commas, head, len, words};
use ml_protocol::{Json, Object, Style, json};

/// Rows of a page. The last ones are kept, because the end is where the answer is.
const MAX_ROWS: usize = 2_000;
/// Characters of a row that are shown before it is opened.
const PREVIEW: usize = 240;
/// Characters of one field of an opened row.
const FIELD: usize = 20_000;
/// Fields that every event has. The rest is what makes it different.
const COMMON: [&str; 10] = [
    "type",
    "seq",
    "ts",
    "session",
    "trajectory_id",
    "trace_id",
    "group_id",
    "agent",
    "depth",
    "record_type",
];

const STYLE: &str = include_str!("trace_view.css");
const SCRIPT: &str = include_str!("trace_view.js");

/// How long something took.
#[derive(Clone, Copy)]
enum Span {
    /// It has no length.
    None,
    /// Its end was not recorded.
    Open,
    Milliseconds(f64),
}

/// One line of the page, with what it shows when it is opened.
struct Row {
    kind: &'static str,
    label: String,
    seq: Option<String>,
    at: Option<f64>,
    span: Span,
    content: String,
    detail: Vec<(&'static str, Json)>,
    is_error: bool,
    /// How deep it was delegated, and to whom.
    nested: Option<(u64, String)>,
}

impl Row {
    fn new(kind: &'static str, label: impl Into<String>, event: &Object) -> Row {
        let depth = event.get("depth").and_then(Json::as_u64).unwrap_or(0);
        Row {
            kind,
            label: label.into(),
            seq: event.get("seq").filter(|seq| !seq.is_null()).map(plain),
            at: event.get("ts").and_then(Json::as_f64),
            span: Span::None,
            content: String::new(),
            detail: Vec::new(),
            is_error: false,
            nested: (depth > 0).then(|| (depth, text(event, "agent", "None"))),
        }
    }

    fn with(mut self, content: impl Into<String>) -> Row {
        self.content = content.into();
        self
    }

    fn detail(mut self, name: &'static str, value: impl Into<Json>) -> Row {
        self.set(name, value);
        self
    }

    /// Shows a field, or another value for it. One without a value is not shown.
    fn set(&mut self, name: &'static str, value: impl Into<Json>) {
        let value = value.into();
        match self.detail.iter_mut().find(|(known, _)| *known == name) {
            Some((_, old)) => *old = value,
            None => self.detail.push((name, value)),
        }
    }
}

/// The page of a recording as [`ml_store::Trajectories::get`] returns it. `generated` says
/// when the page was made.
pub fn page(recording: &Object, title: &str, generated: &str) -> String {
    let mut rows = Vec::new();
    let mut tokens = [0, 0];
    collect(recording, &mut rows, &mut tokens);
    let omitted = rows.len().saturating_sub(MAX_ROWS);
    rows.drain(..omitted);

    let began = recording.get("started_at").and_then(Json::as_f64);
    let last = rows.iter().filter_map(|row| row.at).reduce(f64::max);
    let ended = recording
        .get("ended_at")
        .and_then(Json::as_f64)
        .or(last)
        .or(began);
    let status = text(recording, "status", "completed");
    let took = match recording.get("duration_ms").and_then(Json::as_f64) {
        Some(duration) => milliseconds(duration),
        None => status.clone(),
    };
    let is_fine = matches!(status.as_str(), "completed" | "running");
    let title = escape(title);
    let mut page = format!(
        "<!doctype html><html><head><meta charset='utf-8'><title>{title}</title><meta name='viewport' \
         content='width=device-width,initial-scale=1'><style>{STYLE}</style></head><body><h1>{title}</h1><div \
         class=\"meta\">session {} · 1 turn(s) · generated {}</div><div class=\"totals\">{}</div><input id=\"q\" \
         type=\"search\" placeholder=\"filter records\"><section class=\"turn\"><div class=\"turn-head\"><b>turn \
         1</b><span>{}</span><span class=\"status{}\">{}{}</span><span class=\"status\">{}</span></div>",
        escape(recording.str("session").unwrap_or_default()),
        escape(generated),
        totals(recording.get("metrics"), tokens),
        escape(recording.str("trajectory_id").unwrap_or_default()),
        if is_fine { "" } else { " err" },
        escape(&status),
        if recording.get("partial").is_some_and(is_true) {
            " · partial"
        } else {
            ""
        },
        escape(&took),
    );
    if let (Some(began), Some(ended)) = (began, ended) {
        overview(&rows, began, ended, &mut page);
    }
    if omitted > 0 {
        page.push_str(&format!(
            "<div class=\"omitted\">{} earlier records omitted from this page -- export the trajectory as JSONL \
             for the full log</div>",
            commas(omitted as u64)
        ));
    }
    for row in &rows {
        write_row(row, began, &mut page);
    }
    page.push_str(&format!(
        "</section><script>{SCRIPT}</script></body></html>"
    ));
    page
}

// -- what happened

/// Puts beginnings and ends together, and makes a row of everything else, also of what this
/// version does not know.
fn collect(recording: &Object, rows: &mut Vec<Row>, tokens: &mut [i64; 2]) {
    let mut open: HashMap<&str, usize> = HashMap::new();
    let mut steps = 0;
    let mut requests = 0;
    if let Some(input) = recording.get("input").filter(|input| !input.is_null()) {
        let input = plain(input);
        let mut row = Row::new("user", "user", &Object::new()).with(input.as_str());
        row.seq = Some("0".to_owned());
        row.at = recording.get("started_at").and_then(Json::as_f64);
        rows.push(row.detail("Input", input));
    }
    let has_output = recording
        .get("output")
        .is_some_and(|output| !output.is_null());
    let events = recording
        .get("events")
        .and_then(Json::as_array)
        .unwrap_or_default();
    for event in events.iter().filter_map(Json::as_object) {
        let kind = text(event, "type", "event");
        let span = event.str("span_id").filter(|span| !span.is_empty());
        let get = |key: &str| event.get(key).cloned();
        let row = match kind.as_str() {
            "model_start" => {
                requests += 1;
                // The steps are those of the turn. What a subagent asks is its own story.
                let is_step = event.str("purpose") == Some("agent_turn")
                    && event.get("depth").and_then(Json::as_u64).unwrap_or(0) == 0;
                if is_step {
                    steps += 1;
                    rows.push(Row::new("step", format!("step {steps}"), event));
                }
                let label = format!("#{requests} {}", text(event, "model", "model"));
                let mut row = Row::new("model", label, event)
                    .with(format!(
                        "purpose={} messages={}",
                        text(event, "purpose", "None"),
                        text(event, "message_count", "None")
                    ))
                    .detail("Request", requests)
                    .detail("Purpose", get("purpose"))
                    .detail("Model", get("model"))
                    .detail("Messages", get("message_count"))
                    .detail("Tool catalog", get("tool_count"))
                    .detail("Max tokens", get("max_tokens"));
                row.span = Span::Open;
                row
            }
            "tool_use" => {
                let input = get("input").unwrap_or_else(|| Object::new().into());
                let mut row = Row::new("tool", text(event, "name", "tool"), event)
                    .with(pretty(&input))
                    .detail("Tool", get("name"))
                    .detail("Input", get("input"))
                    .detail("Call id", get("id"))
                    .detail("Action id", get("action_id"));
                row.span = Span::Open;
                row
            }
            "model_end" | "tool_result" => {
                if let Some(row) = span.and_then(|span| open.remove(span)) {
                    let row = &mut rows[row];
                    row.span = match event.get("duration_ms").and_then(Json::as_f64) {
                        Some(duration) => Span::Milliseconds(duration),
                        None => Span::Open,
                    };
                    if kind == "model_end" {
                        end_model(row, event, tokens);
                    } else {
                        end_tool(row, event);
                    }
                }
                continue;
            }
            "assistant_text" => {
                let said = text(event, "text", "");
                Row::new("assistant", "assistant", event)
                    .with(said.as_str())
                    .detail("Text", said)
            }
            "tool_catalog" => {
                let schemas = get("schemas").unwrap_or_else(|| Json::Array(Vec::new()));
                let count = schemas.as_array().map_or(0, <[Json]>::len);
                Row::new("reference", "catalog", event)
                    .with(format!(
                        "{count} tools · fingerprint {}",
                        text(event, "fingerprint", "?")
                    ))
                    .detail("Fingerprint", get("fingerprint"))
                    .detail("Schemas", schemas)
            }
            "capability_plan" => {
                let is_confined = event.get("sandbox_confined").is_some_and(is_true);
                Row::new("reference", "capability", event)
                    .with(format!(
                        "{} · {} · {}",
                        text(event, "permission_mode", "?"),
                        if is_confined {
                            "confined"
                        } else {
                            "unconfined"
                        },
                        text(event, "fingerprint", "?")
                    ))
                    .detail("Capability plan", particulars(event))
            }
            "system_prompt" => {
                let characters = commas(len(&text(event, "text", "")) as u64);
                Row::new("reference", "system", event)
                    .with(format!(
                        "{characters} chars · hash {}",
                        text(event, "hash", "?")
                    ))
                    .detail("Hash", get("hash"))
                    .detail("System prompt", get("text"))
            }
            "steering_delivered" => {
                let said = text(event, "text", "");
                Row::new(
                    "steer",
                    format!("steer x{}", text(event, "count", "1")),
                    event,
                )
                .with(said.as_str())
                .detail("Interjection", said)
                .detail("Steers delivered", get("count"))
            }
            "compact" => {
                let label = format!("compact/{}", text(event, "kind", "None"));
                let particulars = particulars(event);
                let mut row = Row::new("compaction", label, event).with(pretty(&particulars));
                row.is_error = event.str("kind") == Some("failed");
                row.detail("Compaction", particulars)
            }
            "error" => {
                let particulars = particulars(event);
                let mut row = Row::new("error", "error", event).with(pretty(&particulars));
                row.is_error = true;
                row.detail("Error", particulars)
            }
            // The head and the last row of the page say the same.
            "trajectory_start" | "trajectory_end" => continue,
            "done" if has_output => continue,
            _ => {
                let particulars = particulars(event);
                Row::new("event", kind.as_str(), event)
                    .with(pretty(&particulars))
                    .detail("Payload", particulars)
            }
        };
        if let (Span::Open, Some(span)) = (row.span, span) {
            open.insert(span, rows.len());
        }
        rows.push(row);
    }
    let error = recording.get("error").filter(|error| !error.is_null());
    if has_output || error.is_some() {
        let said = [error, recording.get("output")];
        let last = said.into_iter().flatten().find(|text| is_true(text));
        let last = last.cloned().unwrap_or_else(|| "".into());
        let label = format!("final/{}", text(recording, "status", "completed"));
        let mut row = Row::new("final", label, &Object::new()).with(plain(&last));
        row.at = recording.get("ended_at").and_then(Json::as_f64);
        row.is_error = error.is_some();
        rows.push(row.detail("Final", last));
    }
}

fn end_model(row: &mut Row, event: &Object, tokens: &mut [i64; 2]) {
    let get = |key: &str| event.get(key).cloned();
    if let Some(served) = event.get("served_model").filter(|served| is_true(served)) {
        row.set("Served by", served.clone());
        // Another model than the one that was asked for. One should not have to open the row
        // to find that out.
        let asked = row.detail.iter().find(|(name, _)| *name == "Model");
        if asked.is_some_and(|(_, asked)| is_true(asked) && asked != served) {
            row.content
                .push_str(&format!(" · served by {}", plain(served)));
        }
    }
    row.set("Stop reason", get("stop_reason"));
    row.set("Status", text(event, "status", "completed"));
    row.set("Duration", length(row.span));
    if let Some(error) = event.get("error").filter(|error| is_true(error)) {
        row.is_error = true;
        row.set("Error", error.clone());
    }
    if let Some(usage) = event.get("usage").filter(|usage| is_true(usage)) {
        for (sum, key) in tokens.iter_mut().zip(["input_tokens", "output_tokens"]) {
            *sum = sum.saturating_add(usage.get(key).and_then(Json::as_i64).unwrap_or(0));
        }
        row.set("Usage", usage.clone());
    }
    if let Some(output @ (Json::Array(_) | Json::Object(_))) = event.get("model_output") {
        row.set("Output", output.clone());
    }
}

fn end_tool(row: &mut Row, event: &Object) {
    let is_denied = event.get("denied").is_some_and(is_true);
    let has_failed = event.get("error").is_some_and(is_true);
    let output = event.get("output").cloned().unwrap_or_else(|| "".into());
    row.is_error = is_denied || has_failed;
    row.content = format!("{} -> {}", row.label, plain(&output));
    row.set("Output", output);
    row.set(
        "Status",
        match (is_denied, has_failed) {
            (true, _) => "denied",
            (_, true) => "error",
            _ => "completed",
        },
    );
    row.set("Duration", length(row.span));
    if event.get("replayed").is_some_and(is_true) {
        row.set("Replayed", "reused a recorded outcome");
    }
    if let Some(command @ Json::Object(_)) = event.get("command_result") {
        row.set("Command", command.clone());
    }
}

// -- how it looks

fn totals(metrics: Option<&Json>, [input, output]: [i64; 2]) -> String {
    let count = |key: &str| {
        metrics
            .and_then(|metrics| metrics.get(key)?.as_i64())
            .unwrap_or(0)
    };
    let totals = [
        ("model calls", count("model_calls")),
        ("tool calls", count("tool_calls")),
        ("tool errors", count("tool_errors")),
        ("errors", count("errors")),
        ("input tokens", input),
        ("output tokens", output),
    ];
    let totals = totals.map(|(name, count)| {
        let sign = if count < 0 { "-" } else { "" };
        format!("{name} <b>{sign}{}</b>", commas(count.unsigned_abs()))
    });
    totals.join(" · ")
}

/// Where in the turn the requests and the calls were.
fn overview(rows: &[Row], began: f64, ended: f64, page: &mut String) {
    let total = (ended - began).max(1e-9);
    page.push_str("<div class=\"overview\">");
    for row in rows {
        let (Some(at), false) = (row.at, matches!(row.span, Span::None)) else {
            continue;
        };
        let left = ((at - began) / total * 100.0).max(0.0);
        let nested = if row.nested.is_some() { " nested" } else { "" };
        let title = escape(&format!("{} · {}", row.label, length(row.span)));
        let kind = row.kind;
        page.push_str(&match row.span {
            Span::Milliseconds(took) => {
                let width = (took / 1000.0 / total * 100.0).max(0.25).min(100.0 - left);
                let error = if row.is_error { " err" } else { "" };
                format!(
                    "<div class=\"sp {kind}{nested}{error}\" style=\"left:{left:.2}%;width:{width:.2}%\" \
                     title=\"{title}\"></div>"
                )
            }
            _ => format!(
                "<div class=\"sp {kind}{nested} open\" style=\"left:{left:.2}%\" title=\"{title}\"></div>"
            ),
        });
    }
    page.push_str("</div>");
}

fn write_row(row: &Row, began: Option<f64>, page: &mut String) {
    let label = escape(&row.label);
    if row.kind == "step" {
        page.push_str(&format!(
            "<hr class=\"step-rule\"><div class=\"step-label\">{label}</div>"
        ));
        return;
    }
    let indent = row
        .nested
        .as_ref()
        .map(|(depth, _)| format!(" style=\"padding-left:{:.1}rem\"", *depth as f64 * 1.4));
    let offset = began
        .zip(row.at)
        .map(|(began, at)| format!("+{:.1}s", (at - began).max(0.0)));
    page.push_str(&format!(
        "<details class=\"row kind-{}{}\"{}><summary><span class=\"idx\">{}</span><span class=\"off\">{}</span><span \
         class=\"badge\">{label}</span>",
        row.kind,
        if row.is_error { " err" } else { "" },
        indent.unwrap_or_default(),
        escape(row.seq.as_deref().unwrap_or_default()),
        offset.unwrap_or_default(),
    ));
    if let Some((_, agent)) = &row.nested {
        page.push_str(&format!(
            "<span class=\"agent-chip\">{}</span>",
            escape(agent)
        ));
    }
    page.push_str(&format!(
        "<span class=\"prev\">{}</span>",
        escape(&preview(&row.content))
    ));
    if !matches!(row.span, Span::None) {
        page.push_str(&format!("<span class=\"dur\">{}</span>", length(row.span)));
    }
    page.push_str("</summary><div class=\"inspector\">");
    if let Some((depth, agent)) = &row.nested {
        page.push_str(&format!(
            "<h4>Agent</h4><pre>{} (delegation depth {depth})</pre>",
            escape(agent)
        ));
    }
    for (name, value) in row.detail.iter().filter(|(_, value)| !value.is_null()) {
        page.push_str(&format!(
            "<h4>{name}</h4><pre>{}</pre>",
            escape(&field(&pretty(value)))
        ));
    }
    page.push_str("</div></details>");
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#x27;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn preview(text: &str) -> String {
    let line = words(text).collect::<Vec<_>>().join(" ");
    match head(&line, PREVIEW) {
        start if start.len() < line.len() => format!("{start}..."),
        _ => line,
    }
}

fn field(text: &str) -> String {
    let start = head(text, FIELD);
    if start.len() == text.len() {
        return text.to_owned();
    }
    let omitted = commas((len(text) - FIELD) as u64);
    format!("{start}\n[... {omitted} more characters -- export the trajectory for the full record]")
}

fn length(span: Span) -> String {
    match span {
        Span::Milliseconds(took) => milliseconds(took),
        Span::Open | Span::None => "in flight".to_owned(),
    }
}

fn milliseconds(took: f64) -> String {
    if took >= 60_000.0 {
        format!("{:.1} min", took / 60_000.0)
    } else if took >= 1_000.0 {
        format!("{:.2} s", took / 1_000.0)
    } else {
        format!("{took:.0} ms")
    }
}

// -- values

/// What an event says besides what every event says.
fn particulars(event: &Object) -> Json {
    let fields = event.iter().filter(|(key, _)| !COMMON.contains(key));
    fields
        .map(|(key, value)| (key, value.clone()))
        .collect::<Object>()
        .into()
}

fn text(event: &Object, key: &str, default: &str) -> String {
    event.get(key).map_or_else(|| default.to_owned(), plain)
}

/// A value as it reads in the middle of a sentence.
fn plain(value: &Json) -> String {
    match value {
        Json::Str(text) => text.clone(),
        Json::Null => "None".to_owned(),
        Json::Bool(true) => "True".to_owned(),
        Json::Bool(false) => "False".to_owned(),
        Json::Float(number) => json::float_text(*number),
        other => other.write(Style::UNICODE),
    }
}

fn pretty(value: &Json) -> String {
    match value {
        Json::Str(text) => text.clone(),
        other => other.write(Style::PRETTY),
    }
}

/// Whether a value says yes. Empty ones do not.
fn is_true(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(value) => *value,
        Json::Int(number) => number.as_i64() != Some(0),
        Json::Float(number) => *number != 0.0,
        Json::Str(text) => !text.is_empty(),
        Json::Array(items) => !items.is_empty(),
        Json::Object(object) => !object.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};
    use ml_protocol::sha256;

    #[test]
    fn the_page_is_that_of_python() {
        let contract = fixture("trace-view");
        assert_eq!(sha256::hex(STYLE), contract.text("css_sha256"));
        assert_eq!(sha256::hex(SCRIPT), contract.text("js_sha256"));
        for case in contract.list("cases") {
            let page = page(
                case.map("document"),
                "mini-loop trace · fixture",
                "2000-01-02 03:04:05",
            );
            let expected = case.text("page");
            let at = page
                .bytes()
                .zip(expected.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            let around = |text: &str| {
                let start = (0..=at.saturating_sub(80))
                    .rev()
                    .find(|at| text.is_char_boundary(*at));
                head(&text[start.unwrap_or(0)..], 240).to_owned()
            };
            assert!(
                page == expected,
                "{} differs:\n{}\n{}",
                case.text("name"),
                around(&page),
                around(expected)
            );
        }
        assert_eq!(contract.list("cases").len(), 11);
    }

    /// Counts that are no numbers count as zero. This program does not write any; Python
    /// takes some for numbers and fails on others.
    #[test]
    fn odd_counts_do_not_keep_a_page_from_being_shown() {
        let contract = fixture("trace-metrics");
        let (mut same, mut others, mut unreadable) = (0, 0, 0);
        for case in contract.list("rows") {
            let Ok(Json::Object(recording)) = Json::parse(case.text("document_wire")) else {
                unreadable += 1;
                continue;
            };
            let page = page(
                &recording,
                "mini-loop trace · fixture",
                "2000-01-02 03:04:05",
            );
            assert!(
                page.trim_end().ends_with("</html>"),
                "{}",
                case.text("name")
            );
            if case.at("page_sha256").as_str() == Some(sha256::hex(&page).as_str()) {
                same += 1;
            } else {
                others += 1;
            }
        }
        assert_eq!((same, others, unreadable), (10, 27, 34));
    }
}
