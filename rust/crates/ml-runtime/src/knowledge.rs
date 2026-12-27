//! Owner-scoped knowledge and operator-configured MCP servers.
mod mcp;
mod memory;
mod skills;

use crate::{Outcome, Session, Settings, Tool, ToolContext, extensions::Extension};
use ml_exec::ResourceDir;
use ml_policy::{Admitted, Risk, ToolSpec};
use ml_protocol::{Cancelled, Json, Object, object, sha256};
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn owner_root(root: &Path, owner: &str) -> PathBuf {
    root.join(format!("u-{}", sha256::hex(owner)))
}

fn required<'a>(input: &'a Object, name: &str) -> Result<&'a str, String> {
    input
        .str(name)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| format!("Expected non-empty string {name}"))
}

fn check_fields(input: &Object, allowed: &[&str]) -> Result<(), String> {
    if input
        .iter()
        .any(|(k, v)| !allowed.contains(&k) || v.as_str().is_none())
    {
        return Err("Unexpected field or invalid string value".into());
    }
    Ok(())
}

fn read_text(dir: &ResourceDir, name: &OsStr, max: usize) -> Result<String, String> {
    let mut data = String::new();
    dir.reader(name)
        .and_then(|f| f.take(max as u64 + 1).read_to_string(&mut data))
        .map_err(|_| "Cannot read resource")?;
    if data.len() > max {
        return Err("Resource exceeds size limit".into());
    }
    Ok(data)
}

pub(crate) struct Knowledge {
    skills: skills::Skills,
    memory: Option<memory::Memory>,
    servers: Arc<mcp::Servers>,
}

impl Knowledge {
    pub(crate) fn new(settings: &Settings) -> Result<Self, String> {
        let options = &settings.features;
        let user_root = options.user_resources_root.clone();
        let memory =
            (options.all || options.memory_root.is_some() || user_root.is_some()).then(|| {
                let path = user_root
                    .clone()
                    .or_else(|| options.memory_root.clone())
                    .unwrap_or_else(|| settings.workspace_root.join(".memory"));
                memory::Memory::new(path, user_root.is_some())
            });
        Ok(Self {
            skills: skills::Skills::new(
                options.skills_dir.as_deref().filter(|_| !options.inspect),
                user_root,
            )?,
            memory,
            servers: mcp::Servers::new(options.mcp.as_deref(), options.all, options.inspect)?,
        })
    }
}

struct Command {
    service: Arc<Knowledge>,
    spec: ToolSpec,
}

fn spec(
    name: &str,
    description: &str,
    risk: Risk,
    required: &[&str],
    optional: &[&str],
) -> ToolSpec {
    let properties: Object = required
        .iter()
        .chain(optional)
        .map(|&field| {
            let mut schema = object! {"type"=>"string"};
            match field {
                "scope" => {
                    schema.insert("enum", ["agent", "user"].into_iter().collect::<Json>());
                }
                "type" => {
                    schema.insert("enum", memory::TYPES.into_iter().collect::<Json>());
                }
                _ => {}
            }
            (field, schema)
        })
        .collect();
    let mut schema =
        object! {"type"=>"object","properties"=>properties,"additionalProperties"=>false};
    if !required.is_empty() {
        schema.insert("required", required.iter().copied().collect::<Json>());
    }
    ToolSpec::new(name, description, schema).risk(risk)
}

impl Tool for Command {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        context.cancel.check()?;
        let session = &context.scope.session;
        let owner = session.owner();
        let secrets = context.secrets();
        let input = &call.input;
        let result = (|| match (call.name.as_str(), &self.service.memory) {
            ("load_skill", _) => self.service.skills.load(session, input),
            ("remember", Some(memory)) => memory.write(owner, secrets, input),
            ("recall", Some(memory)) => {
                check_fields(input, &["query"])?;
                memory.recall(owner, secrets, input.str("query").unwrap_or(""))
            }
            ("forget", Some(memory)) => {
                check_fields(input, &["name"])?;
                memory.remove(owner, secrets, required(input, "name")?)
            }
            _ => Err("Unknown knowledge tool".into()),
        })();
        context.cancel.check()?;
        Ok(result.map_or_else(Outcome::Failed, Outcome::Done))
    }
}

impl Extension for Knowledge {
    fn opened(&self, session: &Session) {
        // Pin the catalogue before a later session can publish a new skill.
        let _ = self.skills.descriptions(session);
    }

    fn completed(&self, session: &Session, input: &str, answer: &str) {
        self.skills.capture(session, input, answer);
    }

    fn context(&self, session: &Session) -> Option<String> {
        let mut parts = Vec::new();
        if let Ok(skills) = self.skills.descriptions(session)
            && skills != "(no skills available)"
        {
            parts.push(format!(
                "Available skills (load by name with load_skill):\n{skills}"
            ));
        }
        if let Some(memory) = &self.memory
            && let Ok(index) = memory.index(session.owner(), &session.shared.secrets)
            && !index.is_empty()
        {
            parts.push(format!("Saved memories (use recall to read):\n{index}"));
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }

    fn tools(self: Arc<Self>) -> Vec<Arc<dyn Tool>> {
        let mut specs = vec![spec(
            "load_skill",
            "Load a named skill's full instructions. Use scope=agent for deployment-provided skills or scope=user for the current owner's skills.",
            Risk::Read,
            &["name"],
            &["scope"],
        )];
        if self.memory.is_some() {
            specs.extend([
                spec(
                    "remember",
                    "Save or update a named long-term memory for the current user.",
                    Risk::Write,
                    &["name", "content"],
                    &["description", "type"],
                ),
                spec(
                    "recall",
                    "Search long-term memories for the current user. Omit query to list.",
                    Risk::Read,
                    &[],
                    &["query"],
                ),
                spec(
                    "forget",
                    "Delete a long-term memory by exact name.",
                    Risk::Write,
                    &["name"],
                    &[],
                ),
            ]);
        }
        specs
            .into_iter()
            .map(|spec| {
                Arc::new(Command {
                    service: self.clone(),
                    spec,
                }) as Arc<dyn Tool>
            })
            .chain(self.servers.tools())
            .collect()
    }

    fn route(
        &self,
        session: &Arc<Session>,
        method: &str,
        path: &[&str],
        input: &Object,
    ) -> Option<Result<Object, String>> {
        match (method, path) {
            ("GET", ["skills"]) => Some(
                self.skills
                    .descriptions(session)
                    .map(|s| object! {"session"=>session.id().as_str(),"catalogue"=>s}),
            ),
            ("POST", ["personal-skills", rest @ ..]) => {
                Some(self.skills.route(session, rest, input))
            }
            (_, ["memory", rest @ ..]) => self
                .memory
                .as_ref()
                .map(|m| m.route(session, method, rest, input)),
            _ => None,
        }
    }

    fn close(&self, session: &Session) {
        let id = session.id().as_str();
        self.skills.close(id);
        self.servers.close(id);
    }

    fn stop(&self) {
        self.servers.stop();
    }
}
