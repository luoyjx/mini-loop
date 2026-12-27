//! Cross-language checks on complete replies assembled from arbitrarily split SSE bytes.

use ml_contracts::{Expect, fixture};
use ml_protocol::{Json, Message};
use ml_provider::wire::{self, Stream};
use ml_provider::{ProviderError, Request};
use std::sync::Arc;

#[test]
fn streaming_request_matches_the_python_client() {
    for name in ["provider", "streams"] {
        let data = fixture(name);
        let input = data.map("request");
        let request = Request {
            model: input.text("model").into(),
            max_tokens: input.number("max_tokens") as u64,
            system: input.get("system").cloned(),
            tools: input.get("tools").cloned(),
            messages: input
                .list("messages")
                .iter()
                .map(|m| Arc::new(Message::from_json(m.clone()).unwrap()))
                .collect(),
        };
        let mut expected = data.list("cases")[0].list("frames")[0].map("body").clone();
        // The Rust client streams even when the Python sample used the direct endpoint.
        expected.insert("stream", true);
        assert_eq!(wire::body(&request), expected, "{name}");
    }
}

#[test]
fn final_reply_requires_a_complete_stream() {
    let data = fixture("streams");
    assert_eq!(data.list("cases").len(), 9);
    for row in data.list("cases") {
        let name = row.text("name");
        let mut stream = Stream::default();
        let result = row
            .text("wire")
            .as_bytes()
            .chunks(13)
            .try_for_each(|chunk| stream.push(chunk, &mut |_| {}))
            .and_then(|()| stream.finish());
        if row.at("reply") == &Json::Null {
            assert!(result.is_err(), "{name}");
            continue;
        }
        let got = result.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let expected = row.map("reply");
        assert_eq!(
            got.stop_reason.as_deref(),
            expected.str("stop_reason"),
            "{name}"
        );
        assert_eq!(got.id.as_deref(), expected.str("id"), "{name}");
        assert_eq!(got.model.as_deref(), expected.str("model"), "{name}");
        let blocks = got.content.iter().map(|b| b.as_object().clone()).collect();
        assert!(same_fields(&blocks, expected.at("content")), "{name}");
    }
}

fn content(row: &Json) -> Result<Json, ProviderError> {
    let mut stream = Stream::default();
    for chunk in row.text("sse").as_bytes().chunks(17) {
        stream.push(chunk, &mut |_| {})?;
    }
    Ok(stream
        .finish()?
        .content
        .iter()
        .map(|b| b.as_object().clone())
        .collect())
}

/// Python's SDK adds absent optional attributes as null. Preserve the exact
/// tool input (including explicit nulls) and compare the populated fields of
/// SDK objects in both directions. List order is significant.
fn same_fields(wire: &Json, sdk: &Json) -> bool {
    match (wire, sdk) {
        (Json::Object(left), Json::Object(right)) => {
            left.iter().all(|(key, value)| {
                right.get(key).is_some_and(|other| {
                    if key == "input" {
                        value == other
                    } else {
                        same_fields(value, other)
                    }
                })
            }) && right
                .iter()
                .all(|(key, value)| value.is_null() || left.get(key).is_some())
        }
        (Json::Array(left), Json::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same_fields(a, b))
        }
        _ => wire == sdk,
    }
}

#[test]
fn recorded_streams_keep_all_provider_blocks() {
    for (name, streams) in [
        ("provider-caller", 80),
        ("provider-server-tool", 16),
        ("provider-web-search", 7),
        ("provider-web-fetch", 21),
        ("provider-bash-execution", 13),
        ("provider-container-upload", 3),
        ("provider-text-editor", 24),
        ("provider-tool-search", 6),
        ("provider-code-execution", 14),
    ] {
        let mut seen = 0;
        for row in fixture(name).list("cases") {
            if row.text("mode") != "stream" {
                continue;
            }
            let got = content(row).unwrap();
            assert!(
                same_fields(&got, row.at("expected_content")),
                "{name} stream {seen}: {got:?}"
            );
            seen += 1;
        }
        assert_eq!(seen, streams, "{name}");
    }
}

#[test]
fn partial_arguments_preserve_the_complete_prefix_and_refuse_invalid_json() {
    let recorded = fixture("provider-partial-input");
    let rows = recorded.list("cases");
    assert_eq!(rows.len(), 98);
    for row in rows {
        let name = row.text("name");
        let reply = content(row);
        if row.get("error").is_some() || name.starts_with("nonfinite-") {
            assert!(reply.is_err(), "{name}: {reply:?}");
        } else {
            let expected = Json::parse(row.text("expected_json")).unwrap();
            let got = reply.unwrap_or_else(|err| panic!("{name}: {err:?}"));
            assert!(same_fields(&got, &expected), "{name}: {got:?}");
        }
    }
}
