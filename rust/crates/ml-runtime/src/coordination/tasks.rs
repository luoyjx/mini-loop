//! All claim checks and their updates run in one transaction on the session board.
use super::{Session, optional, required, safe_name, spec};
use ml_policy::{Risk, ToolSpec};
use ml_protocol::text::{head, len, quoted};
use ml_protocol::{Json, Object, Style, ids, object};

pub(super) fn tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "create_task",
            "Create a persistent task (optionally blockedBy other task ids).",
            Risk::Write,
            &["subject"],
            &["description", "blockedBy", "worktree"],
        ),
        spec(
            "list_tasks",
            "List all persistent tasks and their status.",
            Risk::Read,
            &[],
            &[],
        ),
        spec(
            "get_task",
            "Get one task's full JSON by id.",
            Risk::Read,
            &["task_id"],
            &[],
        ),
        spec(
            "claim_task",
            "Claim a pending, unblocked task (sets you as owner).",
            Risk::Write,
            &["task_id"],
            &[],
        ),
        spec(
            "complete_task",
            "Mark a task completed; reports newly-unblocked tasks.",
            Risk::Write,
            &["task_id"],
            &[],
        ),
    ]
}

fn id_list(row: &Object) -> Result<Vec<&str>, String> {
    match row.get("blockedBy") {
        Some(Json::Array(values)) if values.len() <= 128 => values
            .iter()
            .map(|v| {
                v.as_str()
                    .filter(|id| safe_name(id, 128))
                    .ok_or_else(|| "blockedBy contains an invalid task id".to_owned())
            })
            .collect(),
        Some(Json::Null) | None => Ok(Vec::new()),
        _ => Err("blockedBy must be a list of at most 128 task ids".into()),
    }
}

fn get<'a>(board: &'a Object, id: &str) -> Result<&'a Object, String> {
    board
        .get(id)
        .and_then(Json::as_object)
        .ok_or_else(|| format!("task {id} not found"))
}

pub(super) fn find(session: &Session, id: &str) -> Result<Object, String> {
    get(&session.feature("tasks")?, id).cloned()
}

fn names(items: &[&str]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| quoted(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn render(session: &Session) -> Result<String, String> {
    let board = session.feature("tasks")?;
    if board.is_empty() {
        return Ok("No tasks.".into());
    }
    let mut lines = Vec::new();
    let hidden = board.len().saturating_sub(50);
    if hidden > 0 {
        lines.push(format!(
            "... ({hidden} older task(s) not shown; reference them by id)"
        ));
    }
    for (id, value) in board.iter().skip(hidden) {
        let row = value.as_object().ok_or("invalid task record")?;
        let glyph = match row.str("status") {
            Some("pending") => "[ ]",
            Some("in_progress") => "[>]",
            Some("completed") => "[x]",
            _ => "[?]",
        };
        let subject = required(row, "subject")?;
        let more = if len(subject) > 200 { "…" } else { "" };
        let mut line = format!("{glyph} {id}: {}{more}", head(subject, 200));
        if let Some(owner) = row.str("owner") {
            line.push_str(&format!(" @{owner}"));
        }
        let deps = id_list(row)?;
        if !deps.is_empty() {
            let missing = deps
                .iter()
                .copied()
                .filter(|dep| !board.contains_key(dep))
                .collect::<Vec<_>>();
            line.push_str(&format!(" (blockedBy: {}", names(&deps)));
            if !missing.is_empty() {
                line.push_str(&format!("; MISSING: {}", names(&missing)));
            }
            line.push(')');
        }
        if let Some(tree) = row.str("worktree") {
            line.push_str(&format!(" (worktree: {tree})"));
        }
        lines.push(line);
    }
    Ok(lines.join("\n"))
}

fn create(session: &Session, input: &Object) -> Result<String, String> {
    let id = format!("task_{}", ids::random_hex(6));
    let field = |v: &str| {
        let masked = session.shared.secrets.mask(v);
        if len(&masked) > 16000 {
            session
                .shared
                .problems
                .report(format!("{id}: task text truncated to 16,000 characters"));
            format!("{} [truncated]", head(&masked, 16000))
        } else {
            masked.into_inner()
        }
    };
    let subject = field(required(input, "subject")?);
    let description = field(optional(input, "description")?.unwrap_or_default());
    let tree = optional(input, "worktree")?.filter(|s| !s.is_empty());
    if tree.is_some_and(|name| !safe_name(name, 64)) {
        return Err("invalid worktree name".into());
    }
    let dependencies = id_list(input)?;
    if dependencies.contains(&id.as_str()) {
        return Err("a task cannot depend on itself".into());
    }
    let blocked: Json = dependencies.iter().copied().collect();
    let task = object! {"id"=>&id,"subject"=>&subject,"description"=>description,"status"=>"pending","owner"=>Json::Null,"blockedBy"=>blocked,"worktree"=>tree};
    let (missing, runnable) = session.update_feature("tasks", |board| {
        if board.contains_key(&id) {
            return Err("task id collision".into());
        }
        let missing = dependencies
            .into_iter()
            .filter(|dep| !board.contains_key(dep))
            .collect::<Vec<_>>();
        let runnable = ready(board, &task)?;
        board.insert(&id, task);
        Ok((missing, runnable))
    })?;
    for dep in missing {
        session
            .shared
            .problems
            .report(format!("{id}: blocked by missing task {dep}"));
    }
    if runnable && session.shared.settings.features.assistant {
        crate::proactive::observe(session, "task.ready", &id, &ready_text(&id, &subject));
    }
    Ok(format!("Created {id}: {subject}"))
}

// The board has one pending -> in_progress -> completed path. A task can
// become claimable only once, so its ID also identifies the transition.
fn ready_text(id: &str, subject: &str) -> String {
    let title = head(subject, 96)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title = title.replace(char::is_control, "");
    if title.is_empty() {
        format!("Task {id} is ready to claim.")
    } else {
        format!("Task {id} is ready to claim. {title}")
    }
}

fn ready(board: &Object, row: &Object) -> Result<bool, String> {
    Ok(id_list(row)?
        .iter()
        .all(|dep| get(board, dep).is_ok_and(|t| t.str("status") == Some("completed"))))
}

pub(super) fn claim(session: &Session, id: &str, owner: &str) -> Result<Object, String> {
    session.update_feature("tasks", |board| {
        let mut row = get(board, id)?.clone();
        let status = required(&row, "status")?;
        if status != "pending" {
            return Err(format!("task {id} is {status}, not claimable"));
        }
        if let Some(held) = row.str("owner") {
            return Err(format!("task {id} is already owned by {held}"));
        }
        if !ready(board, &row)? {
            return Err(format!(
                "task {id} is blocked by incomplete deps {}",
                names(&id_list(&row)?)
            ));
        }
        row.insert("status", "in_progress");
        row.insert("owner", owner);
        board.insert(id, row.clone());
        Ok(row)
    })
}

fn complete(session: &Session, id: &str, owner: &str) -> Result<String, String> {
    let (message, runnable) = session.update_feature("tasks", |board| {
        let mut row = get(board, id)?.clone();
        let status = required(&row, "status")?;
        if status != "in_progress" {
            return Err(format!(
                "task {id} must be in_progress before completion (is {status})"
            ));
        }
        let actual = required(&row, "owner")?;
        if owner != actual {
            return Err(format!("task {id} is owned by {actual}, not {owner}"));
        }
        row.insert("status", "completed");
        board.insert(id, row);
        let mut open = Vec::new();
        let mut runnable = Vec::new();
        for (next, value) in board.iter() {
            let item = value.as_object().ok_or("invalid task record")?;
            if item.str("status") == Some("pending")
                && id_list(item)?.contains(&id)
                && ready(board, item)?
            {
                open.push(next);
                if session.shared.settings.features.assistant && item.str("owner").is_none() {
                    let text = ready_text(next, item.str("subject").unwrap_or_default());
                    runnable.push((next.to_owned(), text));
                }
            }
        }
        let mut message = format!("Completed {id}.");
        if !open.is_empty() {
            message.push_str(&format!(" Now runnable: {}", open.join(", ")));
        }
        Ok((message, runnable))
    })?;
    if !runnable.is_empty() {
        crate::proactive::observe_batch(session, "task.ready", &runnable);
    }
    Ok(message)
}

pub(super) fn bind(session: &Session, id: &str, tree: &str) -> Result<(), String> {
    session.update_feature("tasks", |board| {
        let mut task = get(board, id)?.clone();
        task.insert("worktree", tree);
        board.insert(id, task);
        Ok(())
    })
}

pub(super) fn view(session: &Session) -> Result<Object, String> {
    let tasks: Json = session
        .feature("tasks")?
        .into_iter()
        .filter_map(|(_, value)| {
            let Json::Object(mut task) = value else {
                return None;
            };
            task.remove("description");
            Some(task)
        })
        .collect();
    Ok(object! {"session"=>session.id().as_str(),"tasks"=>tasks})
}

pub(super) fn run(
    session: &Session,
    action: &str,
    input: &Object,
    owner: &str,
) -> Result<String, String> {
    match action {
        "create_task" => create(session, input),
        "list_tasks" => render(session),
        "get_task" => Ok(find(session, required(input, "task_id")?)?.write(Style::PRETTY)),
        "claim_task" => {
            let id = required(input, "task_id")?;
            claim(session, id, owner)?;
            Ok(format!("Claimed {id} for {owner}"))
        }
        "complete_task" => complete(session, required(input, "task_id")?, owner),
        _ => Err("unknown task operation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readiness_requires_every_dependency_and_notices_are_bounded() {
        let mut board = object! {"done"=>object!{"status"=>"completed"}};
        let pending = object! {"blockedBy"=>["done","missing"].into_iter().collect::<Json>()};
        assert!(!ready(&board, &pending).unwrap());
        board.insert("missing", object! {"status"=>"in_progress"});
        assert!(!ready(&board, &pending).unwrap());
        board.insert("missing", object! {"status"=>"completed"});
        assert!(ready(&board, &pending).unwrap());
        assert!(ready(&board, &object! {}).unwrap());
        let text = ready_text(
            "t",
            &format!(" one\n two\u{0}   {}private tail", "界".repeat(96)),
        );
        assert!(text.starts_with("Task t is ready to claim. one two "));
        assert!(!text.contains("private tail"));
        assert!(len(&text) <= len("Task t is ready to claim. ") + 96);
    }
}
