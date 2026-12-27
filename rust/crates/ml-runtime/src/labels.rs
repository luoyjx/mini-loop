//! Short texts that a client shows instead of a whole tool call or commentary.
//!
//! They only describe. What is not recognised is shown as it is, so a label can be vague
//! but not wrong.

use ml_protocol::text::{head, len, lines, strip, words};
use ml_protocol::{Json, Object, Style, object};

/// The longest title, in characters.
const TITLE: usize = 80;
/// The longest description of what a tool works on.
const PREVIEW: usize = 60;
/// Where a sentence ends.
const STOPS: [&str; 8] = [". ", "。", "! ", "！", "? ", "？", "; ", "；"];
/// With any of these the first word of a command does not say what the command does.
const OPAQUE: [&str; 9] = ["|", "$(", "`", ">", "<", ";", "&&", "||", "\n"];

fn one_line(text: &str, limit: usize) -> String {
    let line = words(text).collect::<Vec<_>>().join(" ");
    if len(&line) <= limit {
        return line;
    }
    format!("{}…", head(&line, limit - 1))
}

/// The first sentence of what a model says before it calls tools, as a heading for them.
pub(crate) fn title(text: &str) -> Option<String> {
    let line = strip(lines(strip(text)).first()?);
    let line = line
        .trim_start_matches(['#', '*', '-', '>', '•', ' '])
        .trim_end();
    let end = STOPS
        .iter()
        .filter_map(|stop| Some(line.find(stop)? + stop.chars().next()?.len_utf8()))
        .min()
        .unwrap_or(line.len());
    let sentence = strip(&line[..end]);
    (!sentence.is_empty()).then(|| one_line(sentence, TITLE))
}

/// What a call does and to what. The caller masks `input`.
pub(crate) fn tool(name: &str, input: &Object) -> Object {
    let argument = |key: &str| match input.get(key) {
        Some(Json::Str(text)) => text.clone(),
        Some(value) => value.write(Style::PYTHON),
        None => String::new(),
    };
    let label = |verb: &str, object: String| object! {"verb" => verb, "object" => object};
    match name {
        "read_file" => label("read", one_line(&argument("path"), PREVIEW)),
        "glob" => label("search", one_line(&argument("pattern"), PREVIEW)),
        "write_file" => label("write", one_line(&argument("path"), PREVIEW)),
        "edit_file" => label("edit", one_line(&argument("path"), PREVIEW)),
        "bash" | "background_run" => {
            let command = argument("command");
            let opaque = OPAQUE.iter().any(|sign| command.contains(sign));
            let mut parts = words(&command);
            let verb = match parts.next().filter(|_| !opaque) {
                Some("rg" | "grep" | "egrep" | "fgrep") => "search",
                Some("ls" | "tree") => "list",
                Some("cat" | "head" | "tail" | "wc") => "read",
                _ => return label("run", one_line(&command, PREVIEW)),
            };
            let rest = one_line(&parts.collect::<Vec<_>>().join(" "), PREVIEW);
            label(
                verb,
                if rest.is_empty() {
                    ".".to_owned()
                } else {
                    rest
                },
            )
        }
        _ => label("call", name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use ml_contracts::{Expect, fixture};
    use ml_protocol::Json;

    #[test]
    fn labels_and_titles_are_the_recorded_ones() {
        let contract = fixture("lifecycle");
        for case in contract.list("titles") {
            let title = super::title(case.at("input").as_str().unwrap_or(""));
            assert_eq!(
                Json::from(title),
                *case.at("title"),
                "{:?}",
                case.at("input")
            );
        }
        for list in ["labels", "background_labels"] {
            for case in contract.list(list) {
                let tool = case
                    .get("tool")
                    .map_or("background_run", |tool| tool.as_str().unwrap());
                let input = case
                    .get("masked")
                    .unwrap_or(case.at("input"))
                    .as_object()
                    .unwrap();
                assert_eq!(
                    Json::from(super::tool(tool, input)),
                    *case.at("display"),
                    "{input:?}"
                );
            }
        }
    }
}
