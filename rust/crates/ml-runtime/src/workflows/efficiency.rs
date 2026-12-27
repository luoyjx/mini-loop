//! Deterministic observation reduction on the outgoing copy only. The original
//! masked results remain recoverable via the ordinary conversation history.
use super::*;
use ml_protocol::{Content, Role, message::estimated_tokens};
use ml_provider::Request;

fn critical(line: &str) -> bool {
    if line.contains(['/', '\\', '.']) || line.chars().any(char::is_numeric) {
        return true;
    }
    line.split(|c: char| !c.is_alphanumeric()).any(|token| {
        matches!(
            token.to_ascii_lowercase().as_str(),
            "error"
                | "fail"
                | "failed"
                | "failure"
                | "exception"
                | "traceback"
                | "panic"
                | "fatal"
                | "warn"
                | "warning"
                | "denied"
                | "timeout"
                | "exit"
        )
    })
}

pub(super) fn fold(text: &str) -> String {
    // Remove complete ANSI CSI sequences. Preserve malformed or incomplete control text.
    let mut normalized = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((prefix, after)) = rest.split_once("\x1b[") {
        normalized.push_str(prefix);
        let count = after
            .bytes()
            .take_while(|b| (0x20..=0x3f).contains(b))
            .count();
        if after
            .as_bytes()
            .get(count)
            .is_some_and(|b| (0x40..=0x7e).contains(b))
        {
            rest = &after[count + 1..];
        } else {
            normalized.push_str("\x1b[");
            rest = after;
        }
    }
    normalized.push_str(rest);
    let mut lines = normalized.split('\n').peekable();
    let mut out = Vec::new();
    while let Some(line) = lines.next() {
        let mut count = 1;
        while lines.peek() == Some(&line) {
            lines.next();
            count += 1;
        }
        if count == 1 || line.trim_matches('\r').is_empty() {
            out.push(line.to_owned());
            continue;
        }
        let marker = format!(
            "[repeated {} additional time{}]",
            count - 1,
            if count == 2 { "" } else { "s" }
        );
        if !critical(line) && marker.len() < (line.len() + 1) * (count - 1) {
            out.push(line.to_owned());
            out.push(marker);
        } else {
            out.extend(std::iter::repeat_n(line.to_owned(), count));
        }
    }
    out.join("\n")
}

pub(super) fn apply(mode: &str, session: &Session, request: &mut Request) {
    if !matches!(mode, "shadow" | "enforce") {
        return;
    }
    let mut candidates = request.messages.clone();
    let mut changed = 0usize;
    for message in &mut candidates {
        if message.role != Role::User || !message.has_tool_results() {
            continue;
        }
        let mut edits = Vec::new();
        for (index, block) in message.blocks().iter().enumerate() {
            if block.kind() != "tool_result"
                || block.as_object().get("is_error") == Some(&Json::Bool(true))
            {
                continue;
            }
            let Some(text) = block.as_object().str("content") else {
                continue;
            };
            if text.len() > 512 * 1024 || !text.contains(['\n', '\x1b']) {
                continue;
            }
            let reduced = fold(text);
            if reduced.len() < text.len() {
                edits.push((index, block.clone().with("content", reduced)));
            }
        }
        if !edits.is_empty()
            && let Content::Blocks(blocks) = &mut Arc::make_mut(message).content
        {
            for (index, block) in edits {
                blocks[index] = block;
                changed += 1;
            }
        }
    }
    let before = estimated_tokens(request.messages.iter().map(AsRef::as_ref));
    let after = if changed == 0 {
        before
    } else {
        estimated_tokens(candidates.iter().map(AsRef::as_ref))
    };
    let enforce = mode == "enforce" && after < before;
    if enforce {
        request.messages = candidates;
    }
    let receipt = object! {"component"=>"deterministic-lossless","stage"=>"observation","mode"=>mode,
    "applied"=>enforce,"changed"=>changed,"before_tokens_estimate"=>before,"after_tokens_estimate"=>after,
    "saved_tokens_estimate"=>if enforce{before-after}else{0},"potential_savings"=>before.saturating_sub(after)};
    session.emit(None, Event::new("token_efficiency", receipt.clone()));
    let _ = session.update_feature("efficiency", |state| {
        for (key, increment) in [
            ("requests", 1),
            ("potential_savings", before.saturating_sub(after)),
            (
                "saved_tokens_estimate",
                if enforce { before - after } else { 0 },
            ),
        ] {
            let count = state.get(key).and_then(Json::as_u64).unwrap_or(0);
            state.insert(key, count.saturating_add(increment as u64));
        }
        state.insert("last", receipt);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_diagnostics_paths_and_numbers() {
        for text in ["error", "panic", "app.rs", "src/main", "line 42", "exit"] {
            let repeated = format!("{text}\n").repeat(30);
            assert_eq!(fold(&repeated), repeated);
        }
        assert_eq!(fold("\x1b[31merror\x1b[0m\n\n\n"), "error\n");
    }
}
