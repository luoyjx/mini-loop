//! A fixed tool surface discovered at startup, with a private stdio child
//! per session. A broken or cancelled exchange closes the connection. Never
//! replay a request whose outcome is unknown.
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, TryLockError};
use std::time::{Duration, Instant};

use super::{check_fields, lock, required, spec};
use crate::{Outcome, Tool, ToolContext};
use ml_exec::ChildGroup;
use ml_policy::{Admitted, Risk, ToolSpec};
use ml_protocol::{CancelToken, Cancelled, Json, Object, Secrets, Style, object, text};

const MAX_FRAME: usize = 8 * 1024 * 1024;
const MAX_TOOLS: usize = 256;
const VERSION: &str = "2024-11-05";

struct Config {
    name: String,
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    secrets: Secrets,
    timeout: Duration,
}

fn names(config: &Object, key: &str) -> Result<Vec<String>, String> {
    let Some(array) = config.get(key) else {
        return Ok(Vec::new());
    };
    array
        .as_array()
        .ok_or("Expected an MCP string array")?
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|s| !s.contains('\0'))
                .map(str::to_owned)
                .ok_or_else(|| "Invalid MCP string".into())
        })
        .collect()
}

fn normalize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    if out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("unnamed");
    }
    out
}

impl Config {
    fn parse(name: &str, raw: &Json) -> Result<Self, String> {
        if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
            return Err("Invalid MCP server name".into());
        }
        let config = raw.as_object().ok_or("Expected an MCP server object")?;
        if config
            .iter()
            .any(|(key, _)| !matches!(key, "command" | "args" | "env_passthrough" | "timeout"))
        {
            return Err("Unsupported MCP setting".into());
        }
        let program = required(config, "command")?;
        if !Path::new(program).is_absolute() || program.contains('\0') {
            return Err("MCP command must be an absolute path".into());
        }
        let timeout = match config.get("timeout") {
            None => 60.0,
            Some(value) => value
                .as_f64()
                .filter(|v| (0.01..=300.0).contains(v))
                .ok_or("Invalid MCP timeout in seconds")?,
        };
        let mut env = Vec::new();
        for key in names(config, "env_passthrough")? {
            if key.is_empty()
                || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || key.to_ascii_uppercase().starts_with("MINILOOP_")
            {
                return Err("Invalid or reserved name in MCP env_passthrough".into());
            }
            if let Ok(value) = std::env::var(&key) {
                env.push((key, value));
            }
        }
        let secrets = Secrets::from_environment(env.clone());
        if secrets.too_short().next().is_some() {
            return Err("MCP credential is too short to mask safely".into());
        }
        Ok(Self {
            name: name.into(),
            program: program.into(),
            args: names(config, "args")?,
            env,
            secrets,
            timeout: Duration::from_secs_f64(timeout),
        })
    }

    fn all(config: Option<&str>) -> Result<Vec<Self>, String> {
        let Some(raw) = config else {
            return Ok(Vec::new());
        };
        if raw.len() > 256 * 1024 {
            return Err("MCP configuration too large".into());
        }
        let value = Json::parse(raw).map_err(|_| "Invalid MINILOOP_MCP_SERVERS JSON")?;
        let root = value
            .as_object()
            .ok_or("Expected an MCP configuration object")?;
        let entries = match root.get("mcpServers") {
            Some(servers) if root.len() == 1 => {
                servers.as_object().ok_or("Expected named MCP servers")?
            }
            _ => root,
        };
        if entries.len() > 16 {
            return Err("Too many MCP servers".into());
        }
        let mut seen = HashSet::new();
        entries
            .iter()
            .map(|(name, raw)| {
                if !seen.insert(normalize(name)) {
                    return Err("MCP server name collision".into());
                }
                Self::parse(name, raw)
            })
            .collect()
    }
}

struct Budget<'a> {
    cancel: &'a CancelToken,
    stopped: &'a CancelToken,
    until: Instant,
}

impl Budget<'_> {
    fn check(&self) -> Result<(), String> {
        if self.cancel.is_cancelled() || self.stopped.is_cancelled() {
            return Err("MCP stopped".into());
        }
        if Instant::now() >= self.until {
            return Err("MCP request timed out".into());
        }
        Ok(())
    }
    fn pause(&self) -> Result<(), String> {
        self.check()?;
        self.cancel
            .wait(Duration::from_millis(3))
            .map_err(|_| "MCP cancelled".into())
    }
}

struct Connection {
    io: UnixStream,
    group: ChildGroup,
    incoming: Vec<u8>,
    serial: u64,
}

impl Connection {
    fn open(config: &Config, budget: &Budget<'_>) -> Result<Self, String> {
        budget.check()?;
        let (io, child) = UnixStream::pair().map_err(|_| "Cannot create MCP streams")?;
        io.set_nonblocking(true)
            .map_err(|_| "Cannot configure MCP streams")?;
        let mut command = Command::new(&config.program);
        command
            .args(&config.args)
            .current_dir("/")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .envs(config.env.iter().map(|(k, v)| (k, v)))
            .stdin(OwnedFd::from(
                child
                    .try_clone()
                    .map_err(|_| "Cannot duplicate MCP stream")?,
            ))
            .stdout(OwnedFd::from(child))
            .stderr(Stdio::null());
        let group = ChildGroup::spawn(command).map_err(|_| "Cannot start configured MCP server")?;
        let mut conn = Self {
            io,
            group,
            incoming: Vec::new(),
            serial: 0,
        };
        let hello = conn.rpc(
            "initialize",
            object! {
                "protocolVersion"=>VERSION,"capabilities"=>Object::new(),
                "clientInfo"=>object!{"name"=>"mini-loop","version"=>env!("CARGO_PKG_VERSION")}
            },
            budget,
        )?;
        if !matches!(
            hello.str("protocolVersion"),
            Some(VERSION | "2025-03-26" | "2025-06-18" | "2025-11-25")
        ) {
            return Err("Incompatible MCP protocol version".into());
        }
        conn.send(
            object! {"jsonrpc"=>"2.0","method"=>"notifications/initialized"},
            budget,
        )?;
        Ok(conn)
    }

    fn send(&mut self, msg: Object, budget: &Budget<'_>) -> Result<(), String> {
        let mut line = msg.write(Style::COMPACT);
        if line.len() > MAX_FRAME {
            return Err("MCP request too large".into());
        }
        line.push('\n');
        let mut pending = line.as_bytes();
        while !pending.is_empty() {
            budget.check()?;
            match self.io.write(pending) {
                Ok(0) => return Err("MCP stream closed".into()),
                Ok(n) => pending = &pending[n..],
                Err(e) if e.kind() == ErrorKind::WouldBlock => budget.pause()?,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err("Cannot write MCP request".into()),
            }
        }
        Ok(())
    }

    fn receive(&mut self, budget: &Budget<'_>) -> Result<Object, String> {
        let mut offset = 0;
        let mut buf = [0u8; 8192];
        loop {
            budget.check()?;
            if let Some(end) = self.incoming[offset..].iter().position(|b| *b == b'\n') {
                let end = offset + end;
                if end > MAX_FRAME {
                    return Err("MCP response too large".into());
                }
                let reply = Json::parse_bytes(&self.incoming[..end]);
                self.incoming.drain(..=end);
                match reply {
                    Ok(Json::Object(value)) if value.str("jsonrpc") == Some("2.0") => {
                        return Ok(value);
                    }
                    _ => return Err("Invalid MCP response".into()),
                }
            }
            offset = self.incoming.len();
            if offset > MAX_FRAME {
                return Err("MCP response too large".into());
            }
            match self.io.read(&mut buf) {
                Ok(0) => return Err("MCP stream closed".into()),
                Ok(n) => self.incoming.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => budget.pause()?,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err("Cannot read MCP reply".into()),
            }
        }
    }

    fn rpc(&mut self, method: &str, params: Object, budget: &Budget<'_>) -> Result<Object, String> {
        self.serial += 1;
        let id = self.serial;
        self.send(
            object! {"jsonrpc"=>"2.0","id"=>id,"method"=>method,"params"=>params},
            budget,
        )?;
        for _ in 0..256 {
            let mut reply = self.receive(budget)?;
            // Never service server-initiated sampling, roots or credential requests.
            if let Some(request) = reply.str("method") {
                if let Some(remote_id) = reply.get("id") {
                    let mut response = object! {"jsonrpc"=>"2.0","id"=>remote_id};
                    if request == "ping" {
                        response.insert("result", Object::new());
                    } else {
                        response.insert(
                            "error",
                            object! {"code"=>-32601,"message"=>"Method not found"},
                        );
                    }
                    self.send(response, budget)?;
                }
                continue;
            }
            if reply.get("id").and_then(Json::as_u64) != Some(id) {
                continue;
            }
            if reply.contains_key("error") {
                return Err(format!("MCP {method} failed"));
            }
            return match reply.remove("result") {
                Some(Json::Object(result)) => Ok(result),
                _ => Err("Invalid MCP result".into()),
            };
        }
        Err("Too many unexpected MCP messages".into())
    }

    fn discover(&mut self, config: &Config, budget: &Budget<'_>) -> Result<Vec<Remote>, String> {
        let mut remote = Vec::new();
        let mut seen = HashSet::new();
        let mut params = Object::new();
        let mut bytes = 0;
        for _ in 0..16 {
            let page = self.rpc("tools/list", params, budget)?;
            let tools = page
                .get("tools")
                .and_then(Json::as_array)
                .ok_or("Missing MCP tool list")?;
            for raw in tools {
                budget.check()?;
                if remote.len() >= MAX_TOOLS {
                    return Err("Too many MCP tools".into());
                }
                let item = raw.as_object().ok_or("Invalid MCP tool")?;
                let name = required(item, "name")?;
                if name.len() > 128
                    || name.chars().any(char::is_control)
                    || !seen.insert(normalize(name))
                {
                    return Err("Invalid or duplicate MCP tool name".into());
                }
                let description = item.str("description").unwrap_or("");
                let cut = text::head(description, 4000);
                let suffix = if cut.len() < description.len() {
                    " [truncated]"
                } else {
                    ""
                };
                let schema = item
                    .get("inputSchema")
                    .and_then(Json::as_object)
                    .filter(|s| s.str("type") == Some("object"))
                    .ok_or("Invalid MCP input schema")?;
                bytes += schema.write(Style::COMPACT).len() + cut.len();
                if bytes > 1024 * 1024 {
                    return Err("MCP catalogue too large".into());
                }
                if config.secrets.mask_json(raw).into_inner() != *raw {
                    return Err("Credential in MCP catalogue".into());
                }
                let spec = ToolSpec::new(
                    format!("mcp__{}__{}", normalize(&config.name), normalize(name)),
                    format!("[mcp:{}] {cut}{suffix}", config.name),
                    schema.clone(),
                )
                .risk(Risk::External);
                remote.push(Remote {
                    name: name.into(),
                    spec,
                });
            }
            match page.get("nextCursor") {
                None | Some(Json::Null) => return Ok(remote),
                Some(Json::Str(cursor)) if !cursor.is_empty() => {
                    params = object! {"cursor"=>cursor}
                }
                _ => return Err("Invalid MCP cursor".into()),
            }
        }
        Err("Too many MCP tool pages".into())
    }
}

#[derive(PartialEq)]
struct Remote {
    name: String,
    spec: ToolSpec,
}

#[derive(Default)]
struct Client {
    stop: CancelToken,
    connection: Mutex<Option<Connection>>,
}

struct Server {
    config: Config,
    remote: Vec<Remote>,
    clients: Mutex<HashMap<String, Arc<Client>>>,
    stopped: CancelToken,
}

impl Server {
    fn open(config: Config, deadline: Instant) -> Result<Self, String> {
        let token = CancelToken::new();
        let budget = Budget {
            cancel: &token,
            stopped: &token,
            until: deadline.min(Instant::now() + config.timeout),
        };
        let remote = Connection::open(&config, &budget)?.discover(&config, &budget)?;
        Ok(Self {
            config,
            remote,
            clients: Mutex::default(),
            stopped: token,
        })
    }

    fn run(
        &self,
        session: &crate::Session,
        index: Option<usize>,
        input: &Object,
        cancel: &CancelToken,
    ) -> Result<Outcome, String> {
        let client = {
            let mut clients = lock(&self.clients);
            if self.stopped.is_cancelled() || !session.is_accepting() {
                return Err("MCP server stopped".into());
            }
            let id = session.id().as_str();
            // Reclaim unused slots from failed handshakes. A long-lived
            // deployment must not create unbounded resident MCP processes.
            if !clients.contains_key(id) && clients.len() >= 64 {
                clients.retain(|_, client| {
                    Arc::strong_count(client) > 1
                        || client.connection.try_lock().map_or(true, |c| c.is_some())
                });
                if clients.len() >= 64 {
                    return Err("MCP session limit reached".into());
                }
            }
            clients.entry(id.into()).or_default().clone()
        };
        let budget = Budget {
            cancel,
            stopped: &client.stop,
            until: Instant::now() + self.config.timeout,
        };
        let mut slot = loop {
            budget.check()?;
            match client.connection.try_lock() {
                Ok(slot) => break slot,
                Err(TryLockError::WouldBlock) => budget.pause()?,
                Err(TryLockError::Poisoned(_)) => return Err("MCP connection unavailable".into()),
            }
        };
        // Taking the child out of its slot ensures every early return closes it.
        if let Some(conn) = slot.as_mut()
            && conn
                .group
                .try_wait()
                .map_err(|_| "MCP status unavailable")?
                .is_some()
        {
            slot.take();
        }
        let mut conn = match slot.take() {
            Some(conn) => conn,
            _ => {
                let mut conn = Connection::open(&self.config, &budget)?;
                if conn.discover(&self.config, &budget)? != self.remote {
                    return Err("MCP tools changed since startup".into());
                }
                conn
            }
        };
        let result = if let Some(index) = index {
            let name = &self.remote[index].name;
            let response = conn.rpc(
                "tools/call",
                object! {"name"=>name,"arguments"=>input.clone()},
                &budget,
            )?;
            render(response, &self.config.secrets)?
        } else {
            let names = self
                .remote
                .iter()
                .map(|tool| tool.spec.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Outcome::Done(format!(
                "Connected '{}'. Available tools: {names}",
                self.config.name
            ))
        };
        budget.check()?;
        *slot = Some(conn);
        Ok(result)
    }

    fn close(&self, id: &str) {
        let client = lock(&self.clients).remove(id);
        if let Some(client) = client {
            client.stop.cancel();
        }
    }

    fn stop(&self) {
        self.stopped.cancel();
        let clients = std::mem::take(&mut *lock(&self.clients));
        for client in clients.values() {
            client.stop.cancel();
        }
    }
}

fn render(mut response: Object, secrets: &Secrets) -> Result<Outcome, String> {
    let error = response
        .get("isError")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let text = match response.remove("content") {
        Some(Json::Array(content)) => content
            .into_iter()
            .map(|block| {
                if let Some(value) = block.get("text").and_then(Json::as_str) {
                    value.to_string()
                } else {
                    block.write(Style::COMPACT)
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => response
            .get("structuredContent")
            .ok_or("Missing MCP content")?
            .write(Style::COMPACT),
    };
    let masked = secrets.mask(&text);
    let cut = text::head(&masked, 50_000);
    let suffix = if cut.len() < masked.len() {
        "\n[MCP output truncated]"
    } else {
        ""
    };
    let value = format!("{cut}{suffix}");
    Ok(if error {
        Outcome::Failed(value)
    } else {
        Outcome::Done(value)
    })
}

struct Invoke {
    host: Arc<Server>,
    index: usize,
}

impl Tool for Invoke {
    fn spec(&self) -> &ToolSpec {
        &self.host.remote[self.index].spec
    }
    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        context.cancel.check()?;
        let result = self.host.run(
            &context.scope.session,
            Some(self.index),
            &call.input,
            context.cancel,
        );
        context.cancel.check()?;
        Ok(result.unwrap_or_else(Outcome::Failed))
    }
}

pub(super) struct Servers {
    servers: Vec<Arc<Server>>,
    spec: ToolSpec,
    offer: bool,
}

impl Servers {
    pub(super) fn new(raw: Option<&str>, all: bool, inspect: bool) -> Result<Arc<Self>, String> {
        let configs = Config::all(raw)?;
        let offer = all || !configs.is_empty();
        let names = configs
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut servers = Vec::new();
        let mut total = 0;
        for config in configs.into_iter().filter(|_| !inspect) {
            let server = Server::open(config, deadline)?;
            total += server.remote.len();
            if total > MAX_TOOLS {
                return Err("Too many MCP tools".into());
            }
            servers.push(Arc::new(server));
        }
        let description = format!(
            "Connect a configured MCP server for this session. Available: {}.",
            if names.is_empty() { "(none)" } else { &names }
        );
        let spec = spec("connect_mcp", &description, Risk::External, &["name"], &[]);
        Ok(Arc::new(Self {
            offer,
            servers,
            spec,
        }))
    }

    pub(super) fn tools(self: &Arc<Self>) -> Vec<Arc<dyn Tool>> {
        let mut tools = Vec::<Arc<dyn Tool>>::new();
        if self.offer {
            tools.push(self.clone());
        }
        for host in &self.servers {
            for index in 0..host.remote.len() {
                tools.push(Arc::new(Invoke {
                    host: host.clone(),
                    index,
                }));
            }
        }
        tools
    }

    pub(super) fn close(&self, id: &str) {
        for host in &self.servers {
            host.close(id);
        }
    }
    pub(super) fn stop(&self) {
        for host in &self.servers {
            host.stop();
        }
    }
}

impl Tool for Servers {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }
    fn run(&self, call: &Admitted, context: &ToolContext<'_>) -> Result<Outcome, Cancelled> {
        context.cancel.check()?;
        let result = (|| {
            check_fields(&call.input, &["name"])?;
            let name = required(&call.input, "name")?;
            let host = self
                .servers
                .iter()
                .find(|s| s.config.name == name)
                .ok_or("Unknown MCP server")?;
            host.run(&context.scope.session, None, &call.input, context.cancel)
        })();
        context.cancel.check()?;
        Ok(result.unwrap_or_else(Outcome::Failed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_ambiguous_or_unsafe_configuration_before_starting_children() {
        for malformed in [
            r#"{"a":{"command":"relative"}}"#,
            r#"{"a":{"command":"/bin/sh","timeout":0}}"#,
            r#"{"a":{"command":"/bin/sh","env_passthrough":["MINILOOP_API_TOKENS"]}}"#,
            r#"{"a":{"command":"/bin/sh","env_passthrough":["a=b"]}}"#,
            r#"{"a":{"command":"/bin/sh","env":{"TOKEN":"no"}}}"#,
            r#"{"a.b":{"command":"/bin/sh"},"a b":{"command":"/bin/sh"}}"#,
            r#"{"a":{"command":"/bin/sh","args":[42]}}"#,
        ] {
            assert!(Config::all(Some(malformed)).is_err(), "{malformed}");
        }
    }

    #[test]
    fn mask_before_clipping_remote_content() {
        let secrets = Secrets::new([("EXAMPLE_TOKEN".into(), "testcredential".into())]);
        let content = object! {"text"=>format!("{}testcredential tail", "x".repeat(49_995))};
        let response = object! {"content"=>vec![Json::Object(content)]};
        let Outcome::Done(text) = render(response, &secrets).unwrap() else {
            panic!("expected text");
        };
        assert!(text.ends_with("[MCP output truncated]"));
        assert!(!text.contains("test"));
    }
}
