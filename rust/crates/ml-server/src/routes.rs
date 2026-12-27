//! What clients can ask of the sessions over HTTP.

use std::collections::HashMap;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ml_policy::Mode;
use ml_protocol::text::commas;
use ml_protocol::{EventSeq, Json, Object, RunContext, Style, clock, object};
use ml_runtime::{
    Answer as Decision, Frame, NewSession, Refusal, Runtime, Session, TurnError, Watcher,
};
use ml_store::{Trajectories, TrajectoryError, TrajectoryId};

use crate::auth::Auth;
use crate::body::{Body, flag, number};
use crate::http::{Handler, Request, Response, Sink, event_frame, ping_frame};
use crate::{page, trace_view};

/// The largest recording that is put together in memory, in bytes.
const MAX_DOCUMENT: u64 = 8 * 1024 * 1024;
/// Answers that are kept for clients that ask for the same thing again.
const MAX_ANSWERS: usize = 1024;
/// Callers whose requests are counted.
const MAX_CALLERS: usize = 4096;
/// The longest list of sessions or recordings.
const MAX_LIST: i64 = 500;
/// How often a quiet stream shows that it is still there.
const PING: Duration = Duration::from_secs(15);
/// How often a stream looks whether its turn or its client is gone.
const LOOK: Duration = Duration::from_millis(100);

/// Whoever needs no token. The pages are empty until they have one.
const PUBLIC: [&str; 5] = ["/assistant", "/healthz", "/", "/ui", "/favicon.ico"];

const MODES: &str = "'readonly', 'interactive' or 'auto'";

/// A response, or the one that says why not.
type Answer = Result<Response, Response>;

/// The sessions of a runtime for clients that are allowed to see them.
pub struct Api {
    runtime: Arc<Runtime>,
    auth: Auth,
    address: SocketAddr,
    started: f64,
    /// The answers that were given under a key of the client, by caller, session and key.
    answers: Mutex<HashMap<(String, String, String), Json>>,
    /// The minute in which a caller asked last, and how often in it.
    windows: Mutex<HashMap<String, (u64, u64)>>,
}

impl Handler for Api {
    fn handle(&self, request: &Request) -> Response {
        let answer = self.answer(request).unwrap_or_else(|refusal| refusal);
        page::SECURITY_HEADERS
            .into_iter()
            .fold(answer, |answer, (name, value)| answer.header(name, value))
    }
}

impl Api {
    /// Serves `runtime` to whoever `auth` lets in, on `address`.
    pub fn new(runtime: Arc<Runtime>, auth: Auth, address: SocketAddr) -> Api {
        Api {
            runtime,
            auth,
            address,
            started: clock::now(),
            answers: Mutex::default(),
            windows: Mutex::default(),
        }
    }

    fn answer(&self, request: &Request) -> Answer {
        if let Some(reason) = self.auth.refuses_to_answer(request, self.address) {
            return Err(Response::error(403, reason));
        }
        let caller = if PUBLIC.contains(&request.path.as_str()) {
            String::new()
        } else {
            self.caller(request)?
        };
        let missing = || Response::error(404, "Not Found");
        let segments = request.segments().ok_or_else(missing)?;
        let path: Vec<&str> = segments.iter().map(String::as_str).collect();
        let methods = methods(&path);
        if methods.is_empty() {
            return Err(without_slash(request, &path).unwrap_or_else(missing));
        }
        let method = request.method.as_str();
        if !methods.contains(&method) {
            let refusal = Response::error(405, "Method Not Allowed");
            return Err(refusal.header("allow", methods.join(", ")));
        }
        let caller = caller.as_str();
        match (method, path.as_slice()) {
            ("GET", ["assistant"]) if self.runtime.settings().features.assistant => {
                Ok(Response::new(
                    200,
                    "text/html; charset=utf-8",
                    include_str!("assistant.html"),
                ))
            }
            ("GET", ["healthz"]) => Ok(self.health()),
            ("GET", [""] | ["ui"]) => {
                Ok(Response::new(200, "text/html; charset=utf-8", page::ui()))
            }
            ("POST", ["benchmark"]) => {
                self.count(caller)?;
                ml_runtime::benchmark::run()
                    .map(ok)
                    .map_err(|e| Response::error(503, e))
            }
            ("GET", ["sessions"]) => self.sessions(caller, request),
            ("POST", ["sessions"]) => self.create(caller, request),
            ("POST", ["sessions", id, "cron"]) if self.runtime.settings().features.all => {
                // Validate the public wire schema before resolving a session.
                // Access to its jobs still requires both authentication and ownership.
                let input = Body::read(request)?.cron()?;
                let session = self.session(caller, id)?;
                self.count(caller)?;
                match session.extension_route("POST", &["cron"], &input) {
                    Some(Ok(body)) => Ok(ok(body)),
                    Some(Err(reason)) => Err(Response::error(400, reason)),
                    None => Err(missing()),
                }
            }
            (_, ["sessions", id, rest @ ..]) => {
                let session = self.session(caller, id)?;
                self.session_route(caller, &session, method, rest, request)
            }
            ("GET", ["trajectories"]) => self.recordings(caller, request),
            ("GET", ["trajectories", id, rest @ ..]) => {
                self.recording(caller, id, rest.first().copied(), request)
            }
            ("GET", ["improvements"]) => {
                let mut proposals = Vec::new();
                if self.runtime.settings().features.improve {
                    for session in self
                        .runtime
                        .list()
                        .into_iter()
                        .filter(|s| s.owner() == caller)
                    {
                        if let Some(response) =
                            session.extension_route("GET", &["improvements"], &Object::new())
                        {
                            let obj = response.map_err(|e| Response::error(500, e))?;
                            for run in obj.get("runs").and_then(Json::as_array).unwrap_or_default()
                            {
                                proposals.push(Json::from(
                                    object! {"session"=>session.id().as_str(),"run"=>run.clone()},
                                ));
                            }
                        }
                    }
                }
                Ok(ok(object! {"proposals"=>proposals}))
            }
            ("GET", ["self-audit", "suggestions"]) => Ok(ok(object! {"suggestions" => nothing()})),
            ("GET", ["self-audit", "bench-task-drafts"]) => Ok(ok(object! {"drafts" => nothing()})),
            ("GET", ["self-audit"]) => self.problems(),
            _ => Err(missing()),
        }
    }

    // -- who asks, and how often

    /// The caller, from the header. A browser cannot set one for a stream of events, so
    /// there, and only there, the address may contain the token.
    fn caller(&self, request: &Request) -> Result<String, Response> {
        let header = request
            .header("authorization")
            .filter(|header| !header.is_empty());
        let query = request
            .query("access_token")
            .filter(|token| !token.is_empty() && request.path.ends_with("/events"))
            .map(|token| format!("Bearer {token}"));
        let caller = self.auth.authenticate(header.or(query.as_deref()));
        caller.map(|caller| caller.id).ok_or_else(|| {
            Response::error(401, "a bearer token is required").header("www-authenticate", "Bearer")
        })
    }

    /// The session with this id. That it belongs to somebody else is not said: it would
    /// tell that it exists.
    fn session(&self, caller: &str, id: &str) -> Result<Arc<Session>, Response> {
        let session = self
            .runtime
            .get(id)
            .filter(|session| session.owner() == caller);
        session.ok_or_else(|| Response::error(404, format!("No session '{id}'")))
    }

    /// Counts a request that is expensive to answer, and refuses it if there were too many
    /// in this minute.
    fn count(&self, caller: &str) -> Result<(), Response> {
        let limit = self.runtime.settings().rate_limit_per_minute;
        if limit == 0 {
            return Ok(());
        }
        let now = clock::now() as u64;
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() >= MAX_CALLERS && !windows.contains_key(caller) {
            windows.clear();
        }
        let (minute, count) = windows.entry(caller.to_owned()).or_default();
        if *minute != now / 60 {
            (*minute, *count) = (now / 60, 0);
        }
        *count += 1;
        if *count <= limit {
            return Ok(());
        }
        let wait = 60 - now % 60;
        let text = format!("rate limit exceeded ({limit}/minute); retry in {wait}s");
        Err(Response::error(429, text).header("retry-after", wait.to_string()))
    }

    // -- the program

    fn health(&self) -> Response {
        let settings = self.runtime.settings();
        let is_authenticated = self.auth.is_configured();
        ok(object! {
            "status" => "ok",
            "model" => settings.model.as_str(),
            "fake_llm" => settings.fake_llm,
            "features" => settings.features.all,
            "max_concurrent_llm" => settings.max_concurrent_llm,
            "max_concurrent_tools" => settings.max_concurrent_tools,
            "experimental_workflows" => settings.features.workflows,
            "authenticated" => is_authenticated,
            "build" => self.runtime.build(),
            "pid" => u64::from(std::process::id()),
            "started_at" => Json::float(self.started),
            "uptime_s" => Json::float(ml_protocol::text::round3(clock::now() - self.started)),
            "posture" => self.runtime.posture(is_authenticated),
            "trajectories" => self.runtime.trajectories().is_some(),
            "workspace_binding" => !settings.bindable_roots.is_empty(),
            "sessions" => self.runtime.list().len(),
        })
    }

    /// What the operator should know. With several callers nobody is the operator.
    fn problems(&self) -> Answer {
        let problems = if self.auth.is_configured() {
            Vec::new()
        } else {
            self.runtime.problems()
        };
        let text = if problems.is_empty() {
            "No problems recorded.\n".to_owned()
        } else {
            problems
                .iter()
                .map(|problem| format!("- {problem}\n"))
                .collect()
        };
        Ok(Response::new(200, "text/plain; charset=utf-8", text))
    }

    // -- sessions

    fn sessions(&self, caller: &str, request: &Request) -> Answer {
        let limit = limit(request)?;
        let sessions = self.runtime.list();
        let owned = sessions
            .iter()
            .rev()
            .filter(|session| session.owner() == caller);
        let list: Json = owned.take(limit).map(|session| session.info()).collect();
        Ok(Response::json(200, &list))
    }

    fn create(&self, caller: &str, request: &Request) -> Answer {
        let mut body = Body::read(request)?;
        let new = NewSession {
            system: body.text("system"),
            model: body.text("model"),
            mode: body
                .optional_word("mode", MODES, Mode::from_name)
                .unwrap_or_default(),
            workspace: body.text("workspace").map(PathBuf::from),
            owner: caller.to_owned(),
        };
        body.check()?;
        let session = self
            .runtime
            .create(new)
            .map_err(|refusal| self.refused(&refusal))?;
        Ok(ok(session.info()))
    }

    fn session_route(
        &self,
        caller: &str,
        session: &Arc<Session>,
        method: &str,
        path: &[&str],
        request: &Request,
    ) -> Answer {
        let id = session.id().as_str();
        match (method, path) {
            ("GET", []) => Ok(ok(session.info())),
            ("DELETE", []) => {
                if !self
                    .runtime
                    .delete(id, false)
                    .map_err(|refusal| self.refused(&refusal))?
                {
                    return Err(Response::error(404, format!("No session '{id}'")));
                }
                Ok(ok(object! {"deleted" => id}))
            }
            ("POST", ["mode"]) => {
                let mut body = Body::read(request)?;
                let mode = body
                    .word("mode", MODES, Mode::from_name)
                    .unwrap_or_default();
                body.check()?;
                session.set_mode(mode);
                Ok(ok(
                    object! {"session" => id, "permission_mode" => mode.name()},
                ))
            }
            ("POST", ["steer"]) => self.steer(caller, session, request),
            ("POST", ["fork"]) => {
                self.count(caller)?;
                let child = self
                    .runtime
                    .fork(session)
                    .map_err(|refusal| self.refused(&refusal))?;
                Ok(ok(child.info()))
            }
            ("POST", ["cancel"]) => {
                let cancelled = session.cancel("cancelled over HTTP");
                Ok(ok(
                    object! {"session" => id, "cancelled" => cancelled, "info" => session.info()},
                ))
            }
            ("POST", ["messages"]) => self.message(caller, session, request),
            ("POST", ["messages", "stream"]) => self.message_stream(caller, session, request),
            ("GET", ["events"]) => self.events(session, request),
            ("GET", ["transcript"]) => self.transcript(session, request),
            ("GET", ["approvals"]) => {
                let open = self.runtime.approvals().list(Some(session.id()));
                Ok(ok(
                    object! {"session" => id, "approvals" => open.into_iter().collect::<Json>()},
                ))
            }
            ("POST", ["approvals", approval]) => self.decide(session, approval, request),
            ("GET", ["trajectories"]) => {
                let limit = limit(request)?;
                let list = self.trajectories()?.list(Some(session.id()), limit);
                Ok(Response::json(200, &list.into_iter().collect()))
            }
            _ => {
                if method != "GET" {
                    self.count(caller)?;
                }
                let empty_arm = matches!(path, ["cron", _, "arm"])
                    && request.body.is_empty()
                    && self.auth.is_configured();
                let input = if method == "POST" && !empty_arm {
                    Body::read(request)?.fields
                } else {
                    Object::new()
                };
                let path = if path == ["propose-improvement"] {
                    &["improvements", "propose"][..]
                } else {
                    path
                };
                match session.extension_route(method, path, &input) {
                    Some(Ok(body)) => Ok(ok(body)),
                    Some(Err(reason)) => {
                        let status = if reason.starts_with("No cron ")
                            || reason.starts_with("Error: no such job ")
                            || reason == "No such memory"
                        {
                            404
                        } else {
                            400
                        };
                        Err(Response::error(status, reason))
                    }
                    None if method == "GET"
                        && matches!(
                            path,
                            ["workflows"
                                | "cron"
                                | "skills"
                                | "memory"
                                | "tasks"
                                | "goal"
                                | "team"]
                        ) =>
                    {
                        Ok(ok(absent(id, path[0])))
                    }
                    None => Err(Response::error(404, "Not Found")),
                }
            }
        }
    }

    // -- turns

    fn said(caller: &str, request: &Request) -> Result<(String, RunContext), Response> {
        let mut body = Body::read(request)?;
        let message = body.required_text("message");
        body.check()?;
        Ok((message, RunContext::from_client(caller, "http")))
    }

    fn message(&self, caller: &str, session: &Arc<Session>, request: &Request) -> Answer {
        let (message, context) = Api::said(caller, request)?;
        let id = session.id().as_str();
        let key = request
            .header("idempotency-key")
            .filter(|key| !key.is_empty());
        let key = key.map(|key| (caller.to_owned(), id.to_owned(), key.to_owned()));
        let answers = || self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        // The turn that this asks for may have deleted a file or sent a letter. A client
        // that did not get the answer and asks again gets it now, and no second turn.
        if let Some(answer) = key.as_ref().and_then(|key| answers().get(key).cloned()) {
            return Ok(Response::json(200, &answer));
        }
        self.count(caller)?;
        if session.is_busy() {
            return Err(Response::error(
                409,
                format!(
                    "session {id} is running a turn; POST /sessions/{id}/steer to redirect it, \
                     /sessions/{id}/cancel to stop it, or retry"
                ),
            ));
        }
        let turn = session
            .submit(&message, context)
            .and_then(|turn| turn.wait());
        let answer = turn.map_err(|error| self.ended(&error))?;
        let answer = Json::from(object! {
            "session" => id,
            "final" => self.runtime.secrets().mask(&answer).as_str(),
            "info" => session.info(),
        });
        if let Some(key) = key {
            let mut answers = answers();
            if answers.len() >= MAX_ANSWERS {
                answers.clear();
            }
            answers.insert(key, answer.clone());
        }
        Ok(Response::json(200, &answer))
    }

    fn steer(&self, caller: &str, session: &Arc<Session>, request: &Request) -> Answer {
        let (message, context) = Api::said(caller, request)?;
        self.count(caller)?;
        let id = session.id().as_str();
        let answer = |queued: usize, busy: bool, delivered: &str| {
            Ok(ok(object! {
                "session" => id, "queued" => queued, "busy" => busy, "delivered" => delivered,
            }))
        };
        // Nobody would read it before the next turn, so it becomes one.
        if !session.is_busy() {
            session
                .submit(&message, context)
                .map_err(|error| self.ended(&error))?;
            return answer(0, false, "new_turn");
        }
        let queued = session
            .steer(&message)
            .map_err(|error| self.ended(&error))?;
        answer(queued, true, "steering")
    }

    fn decide(&self, session: &Session, approval: &str, request: &Request) -> Answer {
        let mut body = Body::read(request)?;
        let read = |word: &str| match word {
            "allow" => Some(true),
            "deny" => Some(false),
            _ => None,
        };
        let allow = body
            .word("decision", "'allow' or 'deny'", read)
            .unwrap_or_default();
        let text = body.text("answer");
        let remember = body.flag("remember");
        body.check()?;
        let decision = Decision {
            allow,
            text,
            remember,
        };
        if !self
            .runtime
            .approvals()
            .resolve(session.id(), approval, decision)
        {
            return Err(Response::error(
                404,
                format!("No pending approval '{approval}'"),
            ));
        }
        let decision = if allow { "allow" } else { "deny" };
        Ok(ok(
            object! {"approval_id" => approval, "decision" => decision},
        ))
    }

    // -- events

    /// Starts a turn and shows what happens in it until it ends. It goes on if the client
    /// leaves.
    fn message_stream(&self, caller: &str, session: &Arc<Session>, request: &Request) -> Answer {
        let (message, context) = Api::said(caller, request)?;
        self.count(caller)?;
        let watcher = session.watch(false);
        let turn = session
            .submit(&message, context)
            .map_err(|error| self.ended(&error))?;
        let id = session.id().as_str().to_owned();
        Ok(Response::events(Box::new(move |sink, gone| {
            let mut frames = Frames::new(sink, &id, false, 0);
            while !gone.is_cancelled() {
                // In this order: what the turn told last was told before it ended.
                let has_ended = turn.wait_for(Duration::ZERO).is_some();
                let wait = if has_ended { Duration::ZERO } else { LOOK };
                match watcher.next(wait) {
                    Some(frame) => frames.next(&watcher, &frame)?,
                    None if has_ended => break,
                    None => frames.keep_open()?,
                }
            }
            Ok(())
        })))
    }

    /// Shows what happens in a session, after the event that the client has seen last.
    fn events(&self, session: &Arc<Session>, request: &Request) -> Answer {
        let cursor = last_event_id(request.header("last-event-id").unwrap_or_default());
        let has_envelope = flag(request, "envelope")?;
        // First this, and then what is stored: what happens in between comes twice, and not
        // never.
        let watcher = session.watch(true);
        let caught_up = session
            .catch_up(EventSeq(cursor))
            .map_err(|_| Response::error(503, "event catch-up failed"))?;
        let id = session.id().as_str().to_owned();
        Ok(Response::events(Box::new(move |sink, gone| {
            let mut frames = Frames::new(sink, &id, has_envelope, cursor);
            if let Some(reason) = caught_up.gap {
                frames.reset(reason)?;
                if reason == "cursor_ahead" {
                    frames.delivered = 0;
                }
            }
            for event in &caught_up.events {
                frames.event(event)?;
            }
            while !gone.is_cancelled() {
                match watcher.next(LOOK) {
                    Some(frame) => frames.next(&watcher, &frame)?,
                    None => frames.keep_open()?,
                }
            }
            Ok(())
        })))
    }

    fn transcript(&self, session: &Session, request: &Request) -> Answer {
        let id = session.id();
        let failed = |_| Response::error(503, "the database did not answer");
        let store = self.runtime.store();
        let current = store
            .map_or(Ok(0), |store| store.transcript_epoch(id))
            .map_err(failed)?;
        let epoch = number(request, "epoch", i64::try_from(current).unwrap_or(0))?;
        let Some((store, epoch)) = store
            .zip(u64::try_from(epoch).ok())
            .filter(|(_, epoch)| (1..=current).contains(epoch))
        else {
            let text = format!("no epoch {epoch} (current: {current})");
            return Err(Response::error(404, text));
        };
        let messages = store.load_messages(id, Some(epoch)).map_err(failed)?;
        Ok(ok(object! {
            "session" => id.as_str(), "epoch" => epoch, "epochs" => current, "messages" => messages,
        }))
    }

    // -- recordings

    fn trajectories(&self) -> Result<&Trajectories, Response> {
        let trajectories = self.runtime.trajectories();
        trajectories.ok_or_else(|| Response::error(503, "Trajectory recording is disabled"))
    }

    /// Whether a recording is the caller's. Those that do not say whose they are belong to
    /// the owner of the session, also after it was deleted.
    fn owns(&self, caller: &str, recording: &Object) -> bool {
        match recording.get("owner") {
            Some(Json::Null) | None => {
                let session = recording.str("session").unwrap_or_default();
                self.runtime.owner_of(session).as_deref() == Some(caller)
            }
            Some(owner) => owner.as_str() == Some(caller),
        }
    }

    fn recordings(&self, caller: &str, request: &Request) -> Answer {
        let session = request.query("session_id");
        let session = session.map(|id| self.session(caller, id)).transpose()?;
        let limit = limit(request)?;
        let id = session.as_ref().map(|session| session.id());
        let list = self.trajectories()?.list(id, limit);
        let owned = list
            .into_iter()
            .filter(|recording| self.owns(caller, recording));
        Ok(Response::json(200, &owned.collect()))
    }

    fn recording(&self, caller: &str, id: &str, form: Option<&str>, request: &Request) -> Answer {
        let trajectories = self.trajectories()?;
        let format = request.query("format").unwrap_or("json");
        if form == Some("export") && !matches!(format, "json" | "jsonl") {
            return Err(Response::error(400, "format must be 'json' or 'jsonl'"));
        }
        let missing = || Response::error(404, format!("No trajectory '{id}'"));
        let failed = |error: TrajectoryError| match error {
            TrajectoryError::Missing => missing(),
            TrajectoryError::Io(_) => Response::error(500, "the recording cannot be read"),
        };
        let known = TrajectoryId::parse(id).ok_or_else(missing)?;
        // Whose it is stands at the beginning. Somebody else's is not read any further.
        let summary = trajectories.summary(&known).map_err(failed)?;
        if !self.owns(caller, &summary) {
            return Err(Response::error(404, "No such trajectory"));
        }
        let attachment = format!("attachment; filename=\"{id}.{format}\"");
        if form == Some("export") && format == "jsonl" {
            let file = trajectories.raw(&known).map_err(failed)?;
            let copy = Response {
                status: 200,
                headers: Vec::new(),
                body: crate::http::Body::Stream(Box::new(move |sink, _| send_file(file, sink))),
            };
            return Ok(copy
                .header("content-type", "application/x-ndjson")
                .header("content-disposition", attachment));
        }
        let size = trajectories.size(&known).map_err(failed)?;
        if size > MAX_DOCUMENT {
            let (as_what, instead) = match form {
                Some("export") => ("export as one JSON document", "Use ?format=jsonl"),
                Some(_) => (
                    "render as one page",
                    "Download it with /export?format=jsonl",
                ),
                None => (
                    "render as one JSON document",
                    "Download it with /export?format=jsonl",
                ),
            };
            return Err(Response::error(
                413,
                format!(
                    "trajectory is {} bytes; too large to {as_what} (limit {}). {instead}, which streams.",
                    commas(size),
                    commas(MAX_DOCUMENT)
                ),
            ));
        }
        let recording = trajectories.get(&known).map_err(failed)?;
        Ok(match form {
            Some("view") => {
                let title = format!("mini-loop trace · {id}");
                let page = trace_view::page(&recording, &title, &crate::date::plain(clock::now()));
                Response::new(200, "text/html; charset=utf-8", page)
            }
            Some(_) => Response::new(200, "application/json", recording.write(Style::PRETTY))
                .header("content-disposition", attachment),
            None => ok(recording),
        })
    }

    // -- what went wrong

    fn refused(&self, refusal: &Refusal) -> Response {
        let status = match refusal {
            Refusal::Invalid(_) => 400,
            Refusal::Forbidden(_) => 403,
            Refusal::Conflict(_) => 409,
            Refusal::Stopped => 503,
            Refusal::Failed(_) => 500,
        };
        Response::error(
            status,
            self.runtime.secrets().mask(&refusal.to_string()).as_str(),
        )
    }

    fn ended(&self, error: &TurnError) -> Response {
        let status = match error {
            TurnError::Closed(_) => 503,
            TurnError::Lost(_) | TurnError::Cancelled => 409,
            TurnError::Failed(_) => 500,
        };
        Response::error(
            status,
            self.runtime.secrets().mask(&error.to_string()).as_str(),
        )
    }
}

/// Like a nonnegative Python integer, with underscores only between digits. A large
/// positive number is ahead of the log, not an invitation to silently start over.
fn last_event_id(header: &str) -> u64 {
    let text = header.trim();
    let mut digits = 0;
    let mut cursor = 0u64;
    let mut after_digit = false;
    for byte in text.strip_prefix('+').unwrap_or(text).bytes() {
        match byte {
            b'0'..=b'9' => {
                digits += 1;
                if digits > ml_protocol::json::MAX_INT_DIGITS {
                    return 0;
                }
                cursor = cursor
                    .saturating_mul(10)
                    .saturating_add(u64::from(byte - b'0'));
                after_digit = true;
            }
            b'_' if after_digit => after_digit = false,
            _ => return 0,
        }
    }
    if after_digit { cursor } else { 0 }
}

#[test]
fn reconnect_headers_have_the_meaning_recorded_by_python() {
    use ml_contracts::{Expect, fixture};
    let contract = fixture("event-catchup");
    let mut checked = 0;
    for case in contract.list("cases") {
        let name = case.text("name");
        if !name.starts_with("header-") {
            continue;
        }
        let cursor = last_event_id(case.text("header"));
        if case.list("reads").is_empty() {
            assert_eq!(cursor, 0, "{name}");
        } else if let [reset] = case.list("resets") {
            assert_eq!(reset.text("reason"), "cursor_ahead", "{name}");
            assert!(cursor > case.number("live_sequence") as u64, "{name}");
        } else {
            assert_eq!(Some(cursor + 1), case.list("ids")[0].as_u64(), "{name}");
        }
        checked += 1;
    }
    assert_eq!(checked, 12);
}

/// The events of one stream.
struct Frames<'a> {
    sink: &'a mut dyn Sink,
    session: &'a str,
    has_envelope: bool,
    /// The number of the event that the client has got last.
    delivered: u64,
    sent: Instant,
}

impl<'a> Frames<'a> {
    fn new(sink: &'a mut dyn Sink, session: &'a str, has_envelope: bool, delivered: u64) -> Self {
        Frames {
            sink,
            session,
            has_envelope,
            delivered,
            sent: Instant::now(),
        }
    }

    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.sent = Instant::now();
        self.sink.send(bytes)
    }

    /// Sends an event unless the client has it, and says first if some before it are gone.
    fn next(&mut self, watcher: &Watcher, frame: &Frame) -> io::Result<()> {
        if frame.seq.0 <= self.delivered {
            return Ok(());
        }
        if (self.delivered + 1..frame.seq.0).contains(&watcher.shed().0) {
            self.reset("slow_consumer")?;
        }
        self.event(&frame.event)
    }

    fn event(&mut self, event: &Object) -> io::Result<()> {
        let seq = event.get("seq").and_then(Json::as_u64);
        let kind = if self.has_envelope {
            "agent_event"
        } else {
            event.str("type").unwrap_or_default()
        };
        self.delivered = seq.unwrap_or(self.delivered);
        self.send(&event_frame(seq, kind, &event.write(Style::PYTHON)))
    }

    /// Tells the client that it has not seen everything and should read the session again.
    /// This is about the connection and not in the log, so it has no number.
    fn reset(&mut self, reason: &str) -> io::Result<()> {
        let kind = if self.has_envelope {
            "agent_event"
        } else {
            "stream_reset"
        };
        let data = object! {
            "type" => "stream_reset",
            "session" => self.session,
            "reason" => reason,
            "cursor" => self.delivered,
        };
        self.send(&event_frame(None, kind, &data.write(Style::PYTHON)))
    }

    fn keep_open(&mut self) -> io::Result<()> {
        if self.sent.elapsed() < PING {
            Ok(())
        } else {
            self.send(&ping_frame())
        }
    }
}

/// The methods of a path; none if there is no such path.
fn methods(path: &[&str]) -> &'static [&'static str] {
    // No id is empty. Only the root has an empty part.
    if path.len() > 1 && path.contains(&"") {
        return &[];
    }
    match path {
        ["" | "ui" | "assistant" | "healthz" | "trajectories" | "improvements" | "self-audit"]
        | ["self-audit", "suggestions" | "bench-task-drafts"]
        | ["trajectories", _]
        | ["trajectories", _, "export" | "view"] => &["GET"],
        ["benchmark"] => &["POST"],
        ["sessions"] => &["GET", "POST"],
        ["sessions", _] => &["DELETE", "GET"],
        [
            "sessions",
            _,
            "events" | "transcript" | "approvals" | "trajectories",
        ] => &["GET"],
        ["sessions", _, "extensions", ..] => &["GET", "POST", "DELETE"],
        [
            "sessions",
            _,
            "efficiency" | "skills" | "tasks" | "team" | "worktrees" | "background",
        ]
        | ["sessions", _, "workflows" | "verify" | "background", _]
        | ["sessions", _, "assistant", "outbox"] => &["GET"],
        [
            "sessions",
            _,
            "workflows" | "verify" | "improvements" | "cron" | "memory" | "plan" | "assistant",
        ] => &["GET", "POST"],
        ["sessions", _, "memory", "search"] => &["DELETE", "GET", "POST"],
        ["sessions", _, "memory", _] => &["DELETE", "GET"],
        ["sessions", _, "goal"] => &["DELETE", "GET", "POST"],
        ["sessions", _, "proactive"] => &["GET"],
        ["sessions", _, "proactive", "watches", _] => &["DELETE", "POST"],
        ["sessions", _, "proactive", "watches" | "signals" | "policy"]
        | [
            "sessions",
            _,
            "proactive",
            "cards",
            _,
            "dismiss" | "snooze" | "draft",
        ]
        | ["sessions", _, "assistant", "drafts" | "reminders"]
        | ["sessions", _, "improvements", "propose"] => &["POST"],
        ["sessions", _, "improvements", _] => &["GET"],
        ["sessions", _, "cron" | "assistant", _] => &["DELETE"],
        ["sessions", _, "propose-improvement"]
        | ["sessions", _, "personal-skills", "preview"]
        | ["sessions", _, "personal-skills", _, "commit"]
        | [
            "sessions",
            _,
            "workflows" | "verify" | "improvements" | "background",
            _,
            "cancel",
        ]
        | ["sessions", _, "cron", _, "arm"]
        | ["sessions", _, "assistant", _, "approve" | "reject"] => &["POST"],
        [
            "sessions",
            _,
            "mode" | "steer" | "fork" | "cancel" | "messages",
        ]
        | ["sessions", _, "messages", "stream"]
        | ["sessions", _, "approvals", _] => &["POST"],
        _ => &[],
    }
}

/// Sends a client to the path without the slashes at its end, if there is one.
fn without_slash(request: &Request, path: &[&str]) -> Option<Response> {
    let last = path.iter().rposition(|part| !part.is_empty())?;
    if methods(&path[..=last]).is_empty() {
        return None;
    }
    let (path, query) = request.target.split_at(request.path.len());
    let target = format!("{}{query}", path.trim_end_matches('/'));
    Some(Response::new(307, "text/plain; charset=utf-8", "").header("location", target))
}

/// Empty panes keep the UI usable when an optional module is disabled.
fn absent(session: &str, pane: &str) -> Object {
    let mut answer = object! {"session" => session};
    match pane {
        "workflows" => return object! {"enabled" => false, "runs" => nothing()},
        "cron" => answer.insert("jobs", nothing()),
        "skills" => answer.insert("catalogue", ""),
        "memory" => answer.insert("memories", nothing()),
        "tasks" => answer.insert("tasks", nothing()),
        "team" => answer.insert("team", Json::Null),
        _ => {
            answer.insert("goal", Json::Null);
            answer.insert("goal_armed", false);
            answer.insert("plan_mode", false)
        }
    };
    answer
}

fn send_file(mut file: std::fs::File, sink: &mut dyn Sink) -> io::Result<()> {
    let mut piece = vec![0; 64 * 1024];
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(()),
            count => sink.send(&piece[..count])?,
        }
    }
}

fn limit(request: &Request) -> Result<usize, Response> {
    let limit = number(request, "limit", 100)?.clamp(1, MAX_LIST);
    Ok(usize::try_from(limit).unwrap_or(1))
}

fn ok(answer: Object) -> Response {
    Response::json(200, &answer.into())
}

fn nothing() -> Json {
    Json::Array(Vec::new())
}
