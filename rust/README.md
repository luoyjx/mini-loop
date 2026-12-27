# Rust implementation

The core of mini-loop as one program, `mini-loop`: sessions, turns, tools, permissions,
approvals, subagents, context management, a SQLite store and the HTTP interface with the
Web UI. A second program, `ml-confine`, confines shell commands on Linux and also serves
the Python and Go runtimes.

See the [interactive diagram](../docs/architecture/rust-core.html) and
[extension validation record](../docs/audits/rust-extensions-2026-12-27.md).

Python [contracts](contracts.toml) provide reference observations. See
[extensions](#extensions) for the operating boundaries of this version and
the [Go port](../go/README.md) for its standalone services. The reasons for
the Rust implementation's shape are in the
[design](../docs/RUST_PORT_DESIGN.md) (in Chinese).

## Build and try it

It needs Rust 1.101, a linker, and the SQLite library of the system. macOS has both once the
command line tools are installed; on Linux SQLite is in a package such as `libsqlite3-dev`.

```sh
cd rust
cargo build --release
```

For an offline demonstration, explicitly enable the scripted model. It takes precedence
over any API key in the environment.

```sh
MINILOOP_FAKE_LLM=1 target/release/mini-loop run "list the files"
```

For a real request, unset `MINILOOP_FAKE_LLM` and configure the endpoint and its
credential. Omitting a key does not enable the scripted model. To serve the offline
Web UI on <http://127.0.0.1:8000> and keep sessions in a new state file, run

```sh
umask 077
mkdir -p var
MINILOOP_FAKE_LLM=1 target/release/mini-loop --state ./var/demo.db
```

## Commands

| Command | What it does |
|---|---|
| `serve` | Answers over HTTP on `HOST:PORT`. This is what happens without a command. |
| `run MESSAGE` | Runs one turn in the terminal. The answer goes to standard output, everything else to standard error. Questions about risky commands are asked in the terminal; without one, the answer is no. |
| `inspect DATABASE` | Counts the rows of a state database that this program would refuse to read. It changes nothing. |

| Option | Meaning |
|---|---|
| `--state FILE` | Keep sessions in this database, as `MINILOOP_STATE_DB` does. Without either, sessions end with the process. |
| `--workspace DIR` | For `run`: work in this directory and not in a new one. |
| `--session ID` | For `run`: go on with this session of the database. |
| `--dump-config` | Print the settings and what they switch on, and stop. |

Exit codes are 0 for success, 1 for a failed command and 2 for invalid arguments.
Interrupting a turn returns 130. The first Ctrl-C or SIGTERM requests orderly
shutdown of the server. A second signal ends it immediately.

The landing page (`/`), inline web app (`/ui`), optional static assistant page (`/assistant`) and health check (`/healthz`) are public. Configure bearer tokens
for access outside loopback. A single token shares the default owner. Use named
tokens to separate owners. A nonempty token list takes precedence. Session event
streams also accept an access token in the query, which can be logged by proxies.

## Commands of the model are confined

The CLI and server require a working shell sandbox by default. On macOS
they use Seatbelt. On Linux install `ml-confine` outside writable trees.
The helper requires namespaces, mount isolation, seccomp and Landlock ABI 2
or newer. Check the deployment as the account that runs the service.

```sh
target/release/ml-confine --check
```

A linked worktree can write shared Git metadata only after reciprocal
registration checks. Reads are broad except for configured exclusions.
Protect sensitive directories as a whole to cover future files. A hard link
or an extra copy can expose data through another path. Standard output and
error must be pipes, terminals or the null device. A regular input file must
be readable inside the restricted filesystem.

| `MINILOOP_SANDBOX` | Meaning |
|---|---|
| `on`, or not set | Confine commands. Where that is impossible, the program says why and does not start. |
| `network` | Confine them, but let them use the network. |
| `off` | Run them on the host with all rights of the user. |

The confinement limits neither processor time nor memory nor the number of processes.

## Settings

Names, defaults and meanings are those of the Python runtime. A value that cannot be
understood stops the program instead of being replaced by a default.

| Variable | Default | Meaning |
|---|---|---|
| `ANTHROPIC_API_KEY` | | The key for the model |
| `ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | Another endpoint with the same interface |
| `MODEL_ID` | `claude-sonnet-4-6` | The model |
| `MINILOOP_FALLBACK_MODEL` | | The model to use after repeated overload |
| `MINILOOP_FAKE_LLM` | off | A scripted model answers |
| `MINILOOP_STATE_DB` | | The database for sessions; the same as `--state` |
| `MINILOOP_SANDBOX` | `on` | See above |
| `MINILOOP_CONFINE` | | Linux: the path of `ml-confine`, if it is not beside the program, in `/usr/local/bin` or in `/usr/bin` |
| `HOST`, `PORT` | `127.0.0.1`, `8000` | Where to listen. Anything beyond this machine needs a token. |
| `MINILOOP_API_TOKEN` | | One token for all clients |
| `MINILOOP_API_TOKENS` | | `name:token,…`: a token for each person, who sees only their own sessions |
| `MINILOOP_RATE_LIMIT_PER_MINUTE` | 0 | Requests per client that start work; 0 for no limit |
| `MINILOOP_WORKSPACE_ROOT` | `./workspaces` | Where sessions get a directory of their own |
| `MINILOOP_BINDABLE_ROOTS` | | `dir:dir`: where a session may be bound to an existing directory |
| `MINILOOP_PROJECT_DOC_MAX_BYTES` | 0 | How many bytes of `AGENTS.md` a bound session is given |
| `MINILOOP_MAX_TOKENS` | 8000 | The most tokens of one reply |
| `MINILOOP_TOKEN_THRESHOLD` | 100000 | The size at which the conversation is summarized |
| `MINILOOP_MAX_TURNS` | 50 | Rounds of a turn |
| `MINILOOP_TURN_TOKEN_BUDGET` | 0 | Tokens for a turn and everything that it delegates; 0 for no limit |
| `MINILOOP_SUBAGENT_MAX_ROUNDS`, `MINILOOP_SUBAGENT_MAX_DEPTH` | 30, 2 | Rounds and depth of subagents |
| `MINILOOP_MAX_CONCURRENT_LLM`, `MINILOOP_MAX_CONCURRENT_TOOLS` | 8, 8 | How many requests and read-only calls may be under way |
| `MINILOOP_BASH_TIMEOUT` | 120 | Seconds for a command |
| `MINILOOP_APPROVAL_TIMEOUT` | 300 | Seconds to wait for a human |
| `MINILOOP_GUARDIAN` | off | A reviewing agent answers questions before a human does |
| `MINILOOP_SPILL_DIR` | `./var/spill` | Where output goes that is too long for the model; empty for nowhere |
| `MINILOOP_TRAJECTORIES` | on | Record each turn in a file |
| `MINILOOP_TRAJECTORY_ROOT` | below the workspaces | Where |
| `MINILOOP_TRAJECTORY_CAPTURE_CONTENT` | on | Whether what people and models wrote is part of it |

## Extensions

The normal catalogue includes `load_skill` with a bundled `code_review` skill.
The following settings opt into additional capabilities. Each row is independent
unless it names a prerequisite. `--dump-config` shows settings and tool names
without launching MCP children. Runtime discovery adds their individual tools.

| Setting | Action |
| --- | --- |
| `MINILOOP_FEATURES=all` | Enable persistent task boards when a database is supplied, background bash, UTC cron, synchronous teammates, memory, plan mode and goals. Also accepts `1` or `true`. |
| `MINILOOP_SKILLS_DIR` | Replace the bundled skill with an operator-owned directory of `name/SKILL.md` entries. |
| `MINILOOP_MEMORY_ROOT` | Enable owner memory at this location. With full features it otherwise defaults to `.memory` under the workspace root. |
| `MINILOOP_USER_RESOURCES_ROOT` | Store personal skills and memory in owner directories. Takes precedence over the memory root. |
| `MINILOOP_REPO_ROOT` | Select a trusted Git root for full-feature worktree tools. Only session-created checkouts may be selected and removed. |
| `MINILOOP_MCP_SERVERS` | Configure trusted local stdio servers as JSON. Commands use absolute paths and an explicit environment allowlist. |
| `MINILOOP_EXPERIMENTAL_WORKFLOWS=1` | Enable read-only DAG runs. Nodes run serially in topological order. |
| `MINILOOP_VERIFY=1` | Allow a worker to edit files and retry a caller-supplied acceptance command. Requires `auto` and a working sandbox. |
| `MINILOOP_IMPROVE=1` | Verify changes in an independent clone, then retain the branch and commit for review. No push or merge. Same execution requirements as verification. |
| `MINILOOP_TOKEN_EFFICIENCY_MODE` | `off`, `shadow` for measurement or `enforce` for folding noisy tool observations on the outgoing copy. History retains the masked original. |
| `MINILOOP_DECISIONS` | `off`, `llm` or `jev` for typed decisions. Jev requires `TYPESAFE_API_KEY` and contacts the external decision service. |
| `MINILOOP_AST_OUTLINE_ENABLED=1` | Requires an absolute `MINILOOP_AST_OUTLINE_BINARY`. Optional `MINILOOP_AST_OUTLINE_SHA256` pins its digest. Timeout and output limit default to 10 seconds and 1,000,000 bytes. Supports 0.8.9 text and 1.9.x JSON. |
| `MINILOOP_ASSISTANT=1` | Serve a local [assistant workspace](http://127.0.0.1:8000/assistant) with reminders, draft review and opt-in [proactive watches](../docs/RUST_PROACTIVE_AGENT.md). Includes goals and planning. |

For a loopback trial from `rust/`, first build the release executable.
A scripted model keeps this run offline. Commands still use the default sandbox.

```sh
MINILOOP_FAKE_LLM=1 MINILOOP_FEATURES=all MINILOOP_ASSISTANT=1 \
  MINILOOP_EXPERIMENTAL_WORKFLOWS=1 \
  target/release/mini-loop --state ./trial.sqlite serve
```

Open `/ui` for the conversation and `/assistant` for reminders and review.
The assistant page keeps the bearer token in memory. Without authentication
all clients share the anonymous identity. Use separate tokens for separate owners.
To register an MCP executable use, for example,
`MINILOOP_MCP_SERVERS='{"docs":{"command":"/opt/bin/docs-mcp","args":["--stdio"],"timeout":60,"env_passthrough":["DOCS_TOKEN"]}}'`.
Each server is a trusted host process outside the shell sandbox. Discovery
runs at startup. Connections are per session and do not survive a restart.

### Session operations

All paths below follow `/sessions/{id}/` and require the session owner.
Use JSON objects on POST. Tool calls are still subject to role, permission
and approval rules. See [host injection](../EXTENDING.md#rust-host-extensions).

| Operation | Example or result |
| --- | --- |
| `GET skills`, `POST personal-skills/preview` and `POST personal-skills/{draft_id}/commit` | Preview a named skill from successful authenticated turns in this process. Commit its digest explicitly. The file becomes visible next session. |
| `GET memory`, `GET memory/{name}`, `POST memory`, `DELETE memory/{name}` | List, read, remember and forget. `POST memory/search` accepts `{"query":"release"}`. |
| `GET tasks`, `GET team`, `GET worktrees` | Inspect dependencies, mailbox and registered checkouts. Teammates use bounded child turns. |
| `GET background`, `GET background/{id}` and `POST background/{id}/cancel` | The admitted `bash` call sets `run_in_background=true`. Up to 8 unfinished jobs and 64 recent records per session. |
| `POST cron`, `GET cron`, `DELETE cron/{id}`, `POST cron/{id}/arm` | Five-field UTC schedules. Restored definitions need explicit rearming. |
| `POST plan` | `{"enabled":true}` enforces read-only tools. A model can propose a plan. The owner releases the restriction with `{"enabled":false}`. |
| `POST goal`, `GET goal`, `DELETE goal` | `{"objective":"inspect the build","max_steps":3}` gives up to 20 read-only steps. Zero records a goal without scheduling it. |
| `POST assistant` and `GET assistant` | `{"message":"Review today's changes","key":"daily","interval_seconds":86400}`. `due_at` is Unix time in seconds. Omit the interval for a single reminder. |
| `POST assistant/drafts`, `POST assistant/{id}/approve` or `reject` | A message becomes visible in `GET assistant/outbox` only after approval. `DELETE assistant/{id}` removes an inactive item. No external delivery. |
| `GET proactive`, `POST proactive/policy` | Read cards and activity. Set `{"paused":true}`, daily limit, cooldown or UTC quiet hours. Default 6 review batches per rolling 24 hours. |
| `POST proactive/watches`, `POST` or `DELETE proactive/watches/{id}` | Subscribe with `{"topic":"external.demo","instruction":"Flag deadlines"}`. Optional `due_at`, `grace_seconds` and `min_bytes` check for missing success evidence. Toggle with `{"enabled":false}`. |
| `POST proactive/signals` | Owner-reported `{"topic":"external.demo","event_id":"b1","text":"Release delayed"}`. Evidence watches require `bytes`. Built-in topics only accept local signals. |
| `POST proactive/cards/{id}/dismiss`, `snooze` or `draft` | Snooze accepts `{"seconds":3600}`. Draft copies a suggestion into the pending inbox once. Approval remains a separate operation. |
| `POST workflows` | `{"definition":{"name":"demo","return_from":"read","nodes":[{"id":"read","kind":"agent","prompt_template":"Read README.md"}]},"args":{}}`. Use an `action_id` for replay. |
| `POST verify` or `POST improvements` | `{"objective":"Fix the failing check","acceptance_command":"make check","max_rounds":3}`. Treat the command as code. For proposals, place the service workspaces outside the trusted Git source tree. |
| `GET workflows`, `GET verify`, `GET improvements` | Append `/{run_id}` for detail, or POST `/{run_id}/cancel`. `GET efficiency` reports observation statistics when enabled. |

`serve` drives the scheduler. Embedders call `Runtime::tick`. Running shell
processes, teammate turns, MCP connections, skill previews and goal step
allowances last only for the process. Queued reminders resume from SQLite.
An interrupted reminder requires review. With the assistant enabled, watches
start empty. Local `task.ready` and `background.failed` need their producers
enabled via `MINILOOP_FEATURES=all`. `workflow.failed` needs a configured
workflow or verification source. `draft.waiting` counts drafts waiting 24 h.
The private reviewer has no tools or conversation history. It can send the
instruction and masked signal text to the configured provider. Use
`MINILOOP_FAKE_LLM=1` for offline previews. Pausing holds new events and
cancels the current review. Disabling a watch drops its pending events.
Unfinished reviews keep their charge and are never retried automatically.

The local assistant has no mail, chat connectors or distributed worker fleet.
The CLI reads process variables
at startup. It has no automatic `.env` loading or live settings reload.
The main model transport uses the Anthropic API. `POST /benchmark` exercises
the fixed scripted comparison in isolation and never calls that API.

## Sharing a state file

The program works on the state database of the other runtimes, schema version 7, and does not
convert older ones. Python and Rust can take turns in the same session. Whoever runs a turn
holds a lease on it, and the other one then sees what has happened. `inspect` says beforehand
whether there are rows that this program refuses, such as text with halves of surrogate pairs.

Extension state is in a separate `ml_features` table keyed by session and
namespace. A SQLite trigger deletes it with the parent session. Other runtimes
can use the core session rows. They do not interpret the Rust extensions.
With no database, extension records stay in memory. Skills and memory use
their configured files independently.

## How it is built

| Crate | What it does |
|---|---|
| `ml-protocol` | Messages, events, identifiers, usage, JSON as Python writes it, secrets, cancellation |
| `ml-policy` | Which calls may run, what is remembered about approvals, which tools a role gets, when a model is stuck |
| `ml-context` | The system prompt, what a long conversation keeps, cache marks, project instructions |
| `ml-provider` | Requests to the model, streams, retries, the token budget |
| `ml-store` | The database, leases, the journal of actions, recordings, files for long output |
| `ml-exec` | File tools, commands, the choice of a confinement |
| `ml-runtime` | Sessions, turns, harness, opt-in services and an offline benchmark |
| `ml-server` | HTTP, server-sent events, tokens, the Web UI |
| `ml-cli` | The program `mini-loop` |
| `ml-confine` | The program `ml-confine`; needs none of the others |
| `ml-contracts` | For tests: reads what the Python runtime has recorded |

The parts in the middle do not know each other; a test keeps it so. Four rules are types, and
breaking them does not compile: a tool runs only a call that the gate has admitted
(`Admitted`), a request needs a permit of the budget (`ModelPermit`), what is stored or sent
to clients has been searched for secrets (`Masked`), and a round of tool calls is answered
however it ends (`OpenBatch`).

There is no async runtime: a turn is a thread, and stopping it is a `CancelToken` that
everything which waits is waiting on. Code of others is limited to `libc`, `seccompiler` and
`serde_json`. HTTPS goes through the `curl` of the system, SQLite is the library of the
system, and the HTTP server is part of `ml-server`.

## Tests

```sh
export CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2
nice -n 10 cargo test --locked --workspace
nice -n 10 cargo clippy --workspace --all-targets --locked -- -D warnings
nice -n 10 cargo build --locked -p ml-cli
../.venv/bin/python -I crates/ml-cli/tests/handoff.py target/debug/mini-loop
python3 -I crates/ml-cli/tests/loopback.py target/debug/mini-loop
python3 -I crates/ml-cli/tests/extensions.py target/debug/mini-loop
```

Workspace tests use `python3` with the standard library, including `pty` and
`sqlite3`. Use the repository Python environment for the handoff test.
The loopback test serves a local model response, reads a temporary file and
resumes the session in a second process. The extension smoke test needs
a working default shell sandbox. It uses loopback, two test principals and
a temporary database across two processes. Contract tests read [`go/testdata`](../go/testdata), which the Python
runtime has recorded. [`contracts.toml`](contracts.toml) says for each contract how it is
treated here; a new one without an entry fails a test. The acceptance tests of `ml-confine`
need Linux with user namespaces: [`tools/confine-acceptance.sh`](tools/confine-acceptance.sh).

Run `nice -n 10 python3 tools/verify_guards.py` from this directory to exercise
the permission, duplicate action, token budget, compaction and worktree guards.
Each test must pass unchanged and fail with one specific mutation in a temporary
copy. The check needs the locked Cargo packages available offline.

The local `run --session` command trusts the caller's access to the database.
Protect database files and trajectory directories with filesystem permissions.
Keep binding roots separate from managed workspaces, the database, spill files and
trajectories. Owners scope API access. Processes still run under one OS account.
Commands cannot request the server's bearer tokens through environment injection.
Use independent deployments for mutually untrusted users.
