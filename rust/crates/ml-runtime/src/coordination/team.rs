//! Named workers share their parent's budget and tool gate. Roster, message queues
//! and reviews live in a single session namespace, so delivery and review are atomic.
use super::{
    Session, ToolContext, flag, optional, required, safe_name, spec, tasks, worktrees::Trees,
};
use crate::{Outcome, subagent};
use ml_policy::{Risk, ToolSpec};
use ml_protocol::text::len;
use ml_protocol::{Event, Json, Object, Style, clock, ids, object};

pub(super) fn tools() -> Vec<ToolSpec> {
    vec![
        spec(
            "spawn_teammate",
            "Register and run a teammate. Wait for its summary.",
            Risk::Exec,
            &["name", "role", "prompt"],
            &[],
        ),
        spec(
            "run_teammate",
            "Run an existing teammate with its inbox and another prompt.",
            Risk::Exec,
            &["name", "prompt"],
            &[],
        ),
        spec(
            "assign_task",
            "Claim an unblocked task for a teammate and run it in the bound checkout.",
            Risk::Exec,
            &["task_id", "teammate"],
            &[],
        ),
        spec(
            "send_message",
            "Send a typed message to a teammate.",
            Risk::Write,
            &["to", "content"],
            &["type", "metadata"],
        ),
        spec(
            "read_inbox",
            "Read and drain your own inbox.",
            Risk::Read,
            &[],
            &[],
        ),
        spec(
            "broadcast",
            "Send a message to all other teammates.",
            Risk::Write,
            &["content"],
            &[],
        ),
        spec(
            "list_teammates",
            "List teammates in this team.",
            Risk::Read,
            &[],
            &[],
        ),
        spec(
            "request_shutdown",
            "Retire an idle teammate and record the request.",
            Risk::Write,
            &["target"],
            &["reason"],
        ),
        spec(
            "request_plan",
            "Ask a teammate to submit a plan on its next run.",
            Risk::Write,
            &["teammate", "task"],
            &[],
        ),
        spec(
            "submit_plan",
            "Submit a plan to the lead for approval.",
            Risk::Write,
            &["plan"],
            &[],
        ),
        spec(
            "review_plan",
            "Approve or reject a teammate's submitted plan.",
            Risk::Write,
            &["request_id", "approve"],
            &["feedback"],
        ),
        spec(
            "list_protocols",
            "List plans and shutdown requests.",
            Risk::Read,
            &[],
            &[],
        ),
    ]
}

pub(super) fn actor<'a>(context: &'a ToolContext<'_>) -> &'a str {
    context
        .scope
        .origin
        .label
        .rsplit('>')
        .next()
        .and_then(|id| id.strip_prefix("teammate:"))
        .unwrap_or("lead")
}

fn members(state: &Object) -> impl Iterator<Item = &str> {
    state
        .iter()
        .filter_map(|(key, _)| key.strip_prefix("member:"))
}

fn role<'a>(state: &'a Object, name: &str) -> Result<&'a str, String> {
    state
        .str(&format!("member:{name}"))
        .ok_or_else(|| format!("no teammate named {name} in this team"))
}

fn inbox(name: &str) -> String {
    format!("inbox:{name}")
}

pub(super) fn view(session: &Session) -> Result<Object, String> {
    let id = session.id().as_str();
    let state = session.feature("team")?;
    let messages = state
        .get(&inbox("lead"))
        .and_then(Json::as_array)
        .unwrap_or_default();
    let recent = messages
        .iter()
        .skip(messages.len().saturating_sub(50))
        .cloned()
        .collect::<Json>();
    Ok(object! {"session"=>id,"team"=>id,"name"=>"lead","inbox"=>recent})
}

struct Mail<'a> {
    team: &'a str,
    from: &'a str,
    now: f64,
}

impl Mail<'_> {
    fn deliver(
        &self,
        state: &mut Object,
        to: &str,
        kind: &str,
        content: &str,
        metadata: Object,
    ) -> Result<(), String> {
        if to != "lead" {
            role(state, to)?;
        }
        if len(content) > 16000 {
            return Err("message exceeds 16,000 characters".into());
        }
        if kind.len() > 128 || metadata.write(Style::COMPACT).len() > 16_384 {
            return Err("message type or metadata is too large".into());
        }
        let key = inbox(to);
        if !state.contains_key(&key) {
            state.insert(&key, Json::Array(Vec::new()));
        }
        let Some(Json::Array(messages)) = state.get_mut(&key) else {
            return Err("invalid inbox".into());
        };
        messages.push(Json::Object(object! {
            "from"=>format!("{}/{}",self.team,self.from),"to"=>format!("{}/{to}",self.team),
            "content"=>content,"type"=>kind,"metadata"=>metadata,"ts"=>Json::float(self.now)
        }));
        messages.drain(..messages.len().saturating_sub(100));
        Ok(())
    }

    fn send(
        &self,
        state: &mut Object,
        input: &Object,
        action: &str,
        request: &str,
    ) -> Result<String, String> {
        match action {
            "send_message" => {
                let to = required(input, "to")?;
                let kind = optional(input, "type")?.unwrap_or("message");
                let metadata = match input.get("metadata") {
                    None | Some(Json::Null) => Object::new(),
                    Some(Json::Object(map)) => map.clone(),
                    _ => return Err("metadata must be an object".into()),
                };
                self.deliver(state, to, kind, required(input, "content")?, metadata)?;
                Ok(format!("Sent message to {to}"))
            }
            "broadcast" => {
                let peers = members(state)
                    .filter(|&n| n != self.from)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                for to in &peers {
                    self.deliver(
                        state,
                        to,
                        "broadcast",
                        required(input, "content")?,
                        Object::new(),
                    )?;
                }
                Ok(format!("Broadcast to {} teammate(s)", peers.len()))
            }
            "request_plan" => {
                let target = required(input, "teammate")?;
                role(state, target)?;
                let task = required(input, "task")?;
                self.deliver(
                    state,
                    target,
                    "plan_request",
                    &format!("Please submit a plan for: {task}"),
                    Object::new(),
                )?;
                Ok(format!("Sent message to {target}"))
            }
            "submit_plan" | "request_shutdown" => {
                let (kind, target, payload, status) = if action == "submit_plan" {
                    if self.from == "lead" {
                        return Err("only teammates submit plans to the lead".into());
                    }
                    ("plan_approval", "lead", required(input, "plan")?, "pending")
                } else {
                    let target = required(input, "target")?;
                    role(state, target)?;
                    (
                        "shutdown",
                        target,
                        optional(input, "reason")?.unwrap_or_default(),
                        "approved",
                    )
                };
                let key = format!("request:{request}");
                if state.contains_key(&key) {
                    return Err("request id collision".into());
                }
                state.insert(key,object!{"request_id"=>request,"type"=>kind,
                    "sender"=>format!("{}/{}",self.team,self.from),"target"=>format!("{}/{target}",self.team),
                    "status"=>status,"payload"=>payload,"created_at"=>Json::float(self.now),"feedback"=>""});
                if kind == "shutdown" {
                    // Workers run synchronously. When the lead regains control the worker
                    // is already idle. A later reuse of its name must not inherit its mail.
                    state.remove(&format!("member:{target}"));
                    state.remove(&inbox(target));
                } else {
                    self.deliver(
                        state,
                        target,
                        "plan_approval_request",
                        payload,
                        object! {"request_id"=>request},
                    )?;
                }
                Ok(request.into())
            }
            "review_plan" => {
                let id = required(input, "request_id")?;
                let Some(Json::Object(row)) = state.get_mut(&format!("request:{id}")) else {
                    return Err(format!("no plan request {id}"));
                };
                if row.str("type") != Some("plan_approval") || row.str("status") != Some("pending")
                {
                    return Err("request is not a pending plan".into());
                }
                let to = required(row, "sender")?
                    .strip_prefix(&format!("{}/", self.team))
                    .ok_or("wrong team")?
                    .to_owned();
                let approve = flag(input, "approve", false)?;
                if !input.contains_key("approve") {
                    return Err("approve must be a boolean".into());
                }
                let status = if approve { "approved" } else { "rejected" };
                let feedback = optional(input, "feedback")?.unwrap_or_default();
                row.insert("status", status);
                row.insert("feedback", feedback);
                self.deliver(
                    state,
                    &to,
                    "plan_approval_response",
                    if feedback.is_empty() {
                        status
                    } else {
                        feedback
                    },
                    object! {"request_id"=>id,"approve"=>approve},
                )?;
                Ok(format!("Plan {id} {status}"))
            }
            _ => Err("unknown team operation".into()),
        }
    }
}

fn drain(session: &Session, name: &str, auto: bool) -> Result<Option<String>, String> {
    let key = inbox(name);
    if !session.feature("team")?.contains_key(&key) {
        return Ok(None);
    }
    let (count, body) = session.update_feature("team", |state| {
        let Some(Json::Array(mut messages)) = state.remove(&key) else {
            return Ok((0, None));
        };
        // A context hook has an 8 KiB presentation budget. Never acknowledge a
        // delivery of text that would be cut off or deduplicated by the host.
        let mut size = 0;
        let count = if auto {
            messages
                .iter()
                .take_while(|message| {
                    size += len(&message.write(Style::COMPACT)) + 1;
                    size <= 7800
                })
                .count()
        } else {
            messages.len()
        };
        let delivered = messages.drain(..count).collect::<Json>();
        if !messages.is_empty() {
            state.insert(key, Json::Array(messages));
        }
        let body = if count == 0 {
            "Use read_inbox for a large pending message.".into()
        } else {
            delivered.write(Style::COMPACT)
        };
        Ok((count, Some(body)))
    })?;
    if count > 0 {
        session.emit(
            None,
            Event::new("team_inbox", object! {"count"=>count,"name"=>name}),
        );
    }
    Ok(body)
}

pub(super) fn context(session: &Session) -> Option<String> {
    match drain(session, "lead", true) {
        Ok(value) => value.map(|body| format!("<team_inbox>\n{body}\n</team_inbox>")),
        Err(e) => {
            session
                .shared
                .problems
                .report(format!("team inbox unavailable: {e}"));
            None
        }
    }
}

fn execute(
    trees: &Trees,
    context: &ToolContext<'_>,
    action: &str,
    input: &Object,
) -> Result<String, String> {
    let session = &context.scope.session;
    let name = required(
        input,
        if action == "assign_task" {
            "teammate"
        } else {
            "name"
        },
    )?;
    if !safe_name(name, 64) || name == "lead" {
        return Err("invalid or reserved teammate name".into());
    }
    let assignment = if action == "assign_task" {
        Some(required(input, "task_id")?)
    } else {
        None
    };
    let prompt = if assignment.is_some() {
        ""
    } else {
        required(input, "prompt")?
    };
    let title = if action == "spawn_teammate" {
        let title = required(input, "role")?;
        if title.is_empty() || len(title) > 256 {
            return Err("role must be 1–256 characters".into());
        }
        session.update_feature("team", |state| {
            let key = format!("member:{name}");
            if state.contains_key(&key) {
                return Err(format!("teammate {name} already exists"));
            }
            if members(state).count() >= 32 {
                return Err("team already has 32 members".into());
            }
            state.insert(key, title);
            Ok(())
        })?;
        title.to_owned()
    } else {
        role(&session.feature("team")?, name)?.to_owned()
    };
    let task = assignment.map(|id| tasks::find(session, id)).transpose()?;
    let _selected = task
        .as_ref()
        .and_then(|task| task.str("worktree"))
        .map(|tree| trees.select(session, tree, context.cancel))
        .transpose()?;
    let prompt = if let (Some(id), Some(existing)) = (assignment, task) {
        // A cancelled worker may have committed real edits before cancellation.
        // Only its existing owner can resume the assignment in that checkout.
        let row = if existing.str("owner") == Some(name)
            && existing.str("status") == Some("in_progress")
        {
            existing
        } else {
            tasks::claim(session, id, name)?
        };
        format!(
            "You own task {id}. Call complete_task when done. {}\n{}",
            required(&row, "subject")?,
            required(&row, "description")?
        )
    } else {
        prompt.to_owned()
    };
    let messages = drain(session, name, false)?.unwrap_or_else(|| "[]".into());
    let request = format!(
        "Your teammate name is {name}. Role: {title}.\n<team_inbox>\n{messages}\n</team_inbox>\n{prompt}"
    );
    let selected = trees.current(session);
    let child = ToolContext {
        workspace: selected.as_deref().unwrap_or(context.workspace),
        ..*context
    };
    match subagent::teammate(&child, name, &request).map_err(|_| "teammate cancelled")? {
        Outcome::Done(answer) => Ok(format!("{name}: {answer}")),
        Outcome::Failed(error) => Err(error),
        Outcome::Command(_) => Err("unexpected worker result".into()),
    }
}

pub(super) fn run(
    trees: &Trees,
    context: &ToolContext<'_>,
    action: &str,
    input: &Object,
) -> Result<String, String> {
    let session = &context.scope.session;
    let from = actor(context);
    match action {
        "spawn_teammate" | "run_teammate" | "assign_task" | "review_plan" | "request_plan"
        | "request_shutdown"
            if from != "lead" || context.scope.role.is_some() =>
        {
            Err("only the lead may direct teammates".into())
        }
        "spawn_teammate" | "run_teammate" | "assign_task" => execute(trees, context, action, input),
        "list_teammates" => {
            let roster = members(&session.feature("team")?)
                .map(|name| format!("  - {name}"))
                .collect::<Vec<_>>();
            Ok(if roster.is_empty() {
                "No teammates.".into()
            } else {
                roster.join("\n")
            })
        }
        "list_protocols" => {
            let rows = session
                .feature("team")?
                .into_iter()
                .filter_map(|(k, v)| k.starts_with("request:").then_some(v))
                .collect::<Vec<_>>();
            Ok(if rows.is_empty() {
                "No protocol requests.".into()
            } else {
                Json::Array(rows).write(Style::PRETTY)
            })
        }
        "read_inbox" => Ok(drain(session, from, false)?.unwrap_or_else(|| "(empty inbox)".into())),
        _ => {
            if action == "request_shutdown" {
                let target = required(input, "target")?;
                if session.feature("tasks")?.iter().any(|(_, task)| {
                    task.as_object().is_some_and(|record| {
                        record.str("owner") == Some(target)
                            && record.str("status") == Some("in_progress")
                    })
                }) {
                    return Err(format!("{target} still owns unfinished tasks"));
                }
            }
            let mail = Mail {
                team: session.id().as_str(),
                from,
                now: clock::now(),
            };
            let request = ids::random_hex(6);
            session.update_feature("team", |state| mail.send(state, input, action, &request))
        }
    }
}
