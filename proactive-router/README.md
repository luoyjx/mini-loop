# Proactive Router Agent

## Run the connected workspace

The [Apple clients](../apple/README.md) and the Router's phone page can join one private workspace. They start in local mode. Connecting opens a separate history. It never imports a local bot, uploads a draft or assumes ownership of a local reminder.

Tested with Node.js 22.24 and 22.12. The Mac script activates built-in SQLite when needed. For the direct commands and tests below on 22.12, use `node --experimental-sqlite` in place of `node`. There is no package installation. From the repository root, choose one way to run the service.

- **Current Mac login** — Run `apple/scripts/router.sh start`. Use `apple/scripts/router.sh status` to check the authenticated connection and `apple/scripts/router.sh stop` to stop the job. This launches the entry point from this checkout on loopback only. Start it again after logout. Stop and start after updating code.
- **Foreground example** — Run `node proactive-router/service.mjs --sample`. This creates a fictional `Atlas.md` in the Router directory if missing and makes the name available. Use Ctrl-C to stop. Use `--data /absolute/private-directory --port 48763` to keep a separate test workspace. Do not run two owners against the same directory.
- **Operator-managed source** — Use `node proactive-router/service.mjs --source "Atlas=/absolute/path/to/atlas.md"`. Repeat the option for additional names. Restart without an entry to remove that grant. Command-line names have priority over the Mac list.

On Mac open **Window → Connect to Router… → This Mac → Connect**. Then use **Window → Connected iPhone Preview** or open `/connected/phone.html` on the Router origin and enter its token. The ordinary LAN QR preview is a separate static demo.

For 0.10.0 see [Delegate a task](TASKS.md). The connected composer can send selected notes to a named host. The original card tracks pickup, cancellation, editing and a separate decision for [Outlook](GRAPH.md). A remote device can request a local TextEdit copy. Opening it requires the Mac owner’s confirmation.

In 0.11.0 the clock menu also offers [Remote computer](COMPUTERS.md) when the operator grants a destination. Open an approved cloud PC or remote browser portal, or view a managed VNC display and explicitly opt into control. These grants are independent of remote task preparation.

## Project check-ins

Choose **Start a project** in the current bot. A project and contact identify one check-in. The `projects` capability enables shared actions using the same chat permission, send receipt and SQLite transaction as other messages. The Router projects current note IDs alongside project status on full and incremental reads. Native and web clients validate those references against the merged chat. Updating an earlier version cannot overwrite a newer project action.

Ask “What are my projects?” or “你在跟进什么？” to get a summary. **I sent it** records a user report. **Add update** records progress and prepares another draft. **Finish** closes the check-in. A replacement draft or closure retires its linked reminder. These actions never call a provider or deliver mail. Updates are visible to readers of this bot. A separate **Send once** request covers only the previewed saved notes and prompt. See [project checks](../docs/audits/proactive-projects-2026-12-31.md).

## Connected office work

The connected clients use the same bot history for recurring work, memory and specialist results. Try the following in a disposable bot. The clock menu inserts examples without sending them.

| Message | What to expect |
| --- | --- |
| `Check in with Maya about Atlas` | A local draft using up to three current notes in this bot. Open the citations or edit a copy. Scheduling a follow-up is optional. The Router does not contact Maya, start a job or use a provider. |
| `Remind me every weekday at 9 AM ET to review the pipeline.` | A dated next occurrence, pause, resume and cancel controls. Use `Move routine 1 to 10 AM.` to reschedule the matching number. |
| `Send me a morning brief every weekday at 8 AM ET.` | A summary of the current bot's notes and recent verified sources. Ask `What are my routines?` for the schedule. |
| `Brief me on Atlas every Monday at 9 AM if anything changes.` | A comparison against the last summary. A quiet check updates the control without creating an empty message. |
| `Prepare me for the Atlas meeting tomorrow at 2 PM PT.` | A one-time preparation an hour before the meeting. A meeting that has already started cannot generate a late nudge. |
| `Quiet hours from 6 PM to 8 AM ET.` | Routine and project prompts wait for the end of the window. Explicit one-time reminders stay on schedule. Use `Turn off quiet hours.` to stop deferring. |
| `Watch Atlas` then `Alert me when Atlas is below $1,800.` | A watched local file with a single clear line like `Price: $1,750` triggers below the limit. Equal prices and repeated observations stay quiet. Change the limit with `Change the Atlas price alert to $1,700.` |
| `Remember my tone preference is concise.` then `What do you remember?` | Review notes with links to the original messages. `Update note #1: Use a warm tone.` uses the number shown. Forgetting a note requires confirmation and removes earlier revisions from future recall. The original transcript and past citations remain. |
| `Use Atlas notes once: Draft a short update for Maya.` | With a model selected, preview the exact question and up to three matching notes. **Send once** confirms this one request. **Keep local** declines it. A changed note, provider, credential or expired approval cannot authorize another request. |

Use a city zone such as `America/Los_Angeles` or ET, CT, MT, PT or UTC to keep a schedule in that zone. Otherwise the Router records its local zone at creation. Missed periods coalesce on return. Only an awake, running host can deliver on time. [Automatic startup](LAUNCH.md) is opt-in.

### Read a specific MCP resource

In the Router directory, a private `resources.json` file (mode 0600) can name at most 16 resources. The format below is an example. Replace both values with addresses supplied by the server operator. An optional `token` field contains a bearer credential for the configured HTTPS server only.

```json
{"Launch":{"endpoint":"https://mcp.example.com/mcp","uri":"office://projects/launch"}}
```

1. Save the private file and ask `What are you watching?`. A file grant takes precedence over a conflicting resource name. An invalid resource grant list disables MCP reads.
2. Ask `Watch Launch`. The first read establishes a baseline. Later important edits offer a brief. Use **Stop watching** for just this bot. Removing or changing a grant cancels dependent work. Recheck access by asking what is being watched.
3. The [connector](resource.mjs) uses [Streamable HTTP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports), [initialization](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle) and [resources/read](https://modelcontextprotocol.io/specification/2025-11-25/server/resources) from MCP 2025-11-25. It accepts a single matching plain text or Markdown item, up to 256 KiB. It handles JSON or SSE replies, has no tools, never follows redirects and can close its own transport session. HTTP on 127.0.0.1 is permitted only without a bearer credential. There is no interactive OAuth or server discovery.

A watch checks remote resources roughly once a minute and local files roughly every three seconds. A specialist can re-read before and after preparing a brief. The remote timestamp is the local observation time. A grant allows the exact resource to be read, cached in the private workspace and quoted in that workspace. The connector never sends the chat to the MCP server. Project updates for the same watch are coalesced for five minutes and rechecked before delivery.

### Issue and revoke device access

Run these commands on the Router host. Supply an unused absolute output path in a private directory. The command prints the grant ID, label, scope and expiry. It writes the secret **only** to the new mode-0600 output file. Transfer that credential privately, then remove your extra copy. Keep it out of chat, URLs and version control.

```sh
node proactive-router/devices.mjs issue "Work phone" "$HOME/proactive-phone.key" --scope chat --days 30
node proactive-router/devices.mjs list
node proactive-router/devices.mjs revoke DEVICE_ID
```

The default is read-only for 30 days. Use 1–365 days. Read access includes all conversations unless you restrict it with `--bots`. A bot grant covers its published history, task text, receipts and streamed replies. The source catalog and model usage are shared. Chat access also allows commands, watches, settings selection and spending against the shared model budget. Older chat grants have no new task rights. See [device and worker grants](TASKS.md#grant-a-device-access) before enabling dispatch or sending. This is a single user's workspace. Revoking a device denies the next request, including a stream poll. Already displayed text cannot be recalled. Use `--data` to target a nondefault Router directory.

### Incremental updates

An authenticated client that has a complete snapshot can send `X-Proactive-Base: WORKSPACE_ID:REVISION` on both workspace reads and commands. A valid delta includes all bots in current order, fresh controls and settings, plus each bot's `messageStart`, `messageCount` and appended `messages`. Absolute citation indexes remain stable. The last 64 served revisions are eligible. Restart and expired bases fall back to a full response. An invalid delta prompts a fresh GET. Never replay a write to repair a read. SQLite still stores a complete workspace body per commit.

See [acceptance checks](../docs/audits/proactive-complete-2026-12-31.md) for test conditions, network sizes and remaining limitations.

### Optional model replies

See the [six-provider reference](providers/README.md) for the exact model IDs, request formats, official prices and region notes. The Router needs no model SDK. It ignores repository credentials, environment API keys and unrecognized model IDs. A fresh workspace uses local rules exclusively.

On the Mac running the service, connect with **This Mac** and open **Models & usage**. Save a provider key. Choose a specific provider for one bot or change the workspace default. Chat-enabled web and iOS clients can choose only already configured providers. Choosing **Local only** opts a bot out. Chat access allows spending the shared budget and changing bot preferences. Treat this as a single-user service.

The Mac writes `models.json` in the private Router directory, in plaintext with mode 0600. Keep this directory and backups private. The file contains exactly `providers`, `defaultProvider`, `dailyBudgetUSD` and `maxOutputTokens`. Under `providers`, each configured ID maps to an object with just a `key` field. IDs are `openai`, `anthropic`, `gemini`, `qwen`, `deepseek` and `glm`. A template with all providers disabled is below.

```json
{"dailyBudgetUSD":1,"defaultProvider":"local","maxOutputTokens":512,"providers":{}}
```

Use the Mac editor to preserve its canonical sorted JSON encoding. It refuses to overwrite files in a different format, externally modified values or files with unsafe permissions. A valid change is picked up without restarting. A missing or unreadable configuration disables cloud dispatch. No API call can set an endpoint, edit keys, override model IDs or grant access to project files.

**Dispatch and context.** A send includes the actual `expectedProvider`. A stale choice cannot silently send to another provider. Rule-based reminders, explicit notes, watch commands and specialist requests run locally. Other requests can go to one configured model. At most four completed cloud exchanges with the same bot and provider epoch accompany the new request, within a 12,000-byte history selection limit including the current request and system instructions. The current request is always retained. Switching providers or rotating a key clears eligibility for past context. Manual copies of sensitive material in the new request still go to the selected provider. Confirmed one-time note shares use a separate prompt with no chat history.

**Streaming and cost.** The server commits the user message and waits for a per-bot slot. There is one active generation per bot, up to three concurrently across the workspace, with up to five pending turns per bot including the active one. Each reply uses one outbound stream. While a stop control is present, clients read cumulative partial text from authenticated `GET /v1/streams`. Partial replies stay in memory. A successful completion writes the answer and settles usage together. Selecting a model, editing drafts and reading status do not call a provider.

The default estimate limit is $1 per UTC day. Set $0 to pause new paid requests. Limits allow $0–1,000 per day and 64–2,048 output tokens per reply, initially 512. The ledger reserves a conservative short-prompt estimate before dispatch and adjusts it on final usage. Estimates include cached input pricing where reported and use peak DeepSeek prices. Unknown charges, interrupted requests and canceled in-flight streams retain the reservation as an estimate. A stop cannot undo an accepted request. The limit controls admission to new requests. Actual invoices may differ. No automatic provider switch or retry occurs after an uncertain result. Choose **Try again** to make a new request.

**Intent handling.** “Could you remind me to call Legal in 10 minutes?” uses the local time parser. “Can you put together a brief for Atlas?” goes to the read-only specialist. For a less explicit request the model can propose a reminder or brief referencing words in that request. The Router validates the proposal and requires a user choice. Generated text cannot issue a tool call, start a file watch or send a message. See the [integration record](../docs/audits/proactive-models-2026-12-30.md).

### Try a project

1. Send `Remember that Maya owns Atlas.` and `Prepare a brief on Atlas.` Ask `Who owns Atlas?` immediately. The specialist posts separately, with a **Receipt** and links to any cited chat notes. Ask `What are you working on?` to check jobs.
2. Send `Remind me in 30 seconds to review the launch brief.` Close the clients while leaving the service running. Both clients see the same message on return. Absolute times use the Router's time zone shown in the connection sheet. A restart catches overdue work. There is no system push.
3. On the Mac that runs the Router, open **Window → Router Connection… → Choose project file…**. Select one UTF-8 Markdown or text file, enter the short name `Atlas` and confirm sharing. Skip the picker if using the sample. Send `What are you watching?` then `Watch Atlas`. The first read is a baseline. After the watch is ready, add a new line such as `Risk: Launch is blocked by missing Legal review.` to the file. Accept or dismiss the question in chat. `Stop watching Atlas` ends that bot's watch. Removing a grant ends every watch on that file.
4. Use **Switch to local** to return to the device archive. The Router continues to work while the Mac is awake and the process is running.

### Connection and data boundary

The default private directory is `~/Library/Application Support/dev.miniloop.proactive/Router` (mode 0700). It contains `workspace.sqlite`, `connection.json`, `access-token` and optionally `sources.json`, `resources.json`, device grants and `models.json`. Keep the token and connection file private. The original owner token grants the whole single-user workspace, including all bots and access to granted sources. Bot IDs separate topics within that trust boundary. To rotate the owner token, stop the service, move the private token out of the directory, restart and reconnect trusted clients. Revoke any separate device grants individually. The login job's logs contain startup and operational messages.

Only `http://127.0.0.1:48762` is enabled by default. A phone on another device needs an explicit HTTPS endpoint reachable from it. For example, replace the placeholders below with a private host, its local interface address and a certificate chain trusted by the phone.

```sh
node proactive-router/service.mjs \
  --origin https://router.example.com:8443 --bind 192.0.2.10 \
  --cert /private/tls/chain.pem --key /private/tls/key.pem
```

Use the HTTPS origin in the native connection form or add `/connected/phone.html` for the web client. Enter the token privately. Do not paste it into chat or a URL. Both listeners use the same owner. There is no public relay, automatic pairing, cross-origin API or account service.

| Module | Responsibility |
| --- | --- |
| [devices](devices.mjs) | Issue expiring read, chat or worker grants locally. Re-check access after receiving a write body. |
| [Computer access](computers.mjs) and [VNC viewer](rfb.mjs) | Read private destinations, recheck device and bot permissions, launch a fixed HTTPS URL or handle an expiring RFB session. Frames and input bypass chat and storage. |
| [task policy](tasks.mjs) and [runtime](task-runtime.mjs) | Project available actions per caller. Keep one card per job, revalidate grants, handle leases, stop acknowledgements, handoff and uncertain submissions. |
| [task harness](task-harness.mjs) and [remote worker](remote-worker.mjs) | Process selected text through a fixed child process on this host or an explicitly selected outbound worker. |
| [mail connector](graph-mail.mjs) | Verify the approved Outlook draft, submit it once and check for its matching sent copy. |
| [routines](routines.mjs) and [routine time](routine-time.mjs) | Wall-clock recurrence, meeting preparation, quiet hours, deduplication, verified source selection and pause/resume. |
| [memory](memory.mjs) | Manage note versions, source links and consent for one model reply without adding prior shares to ordinary context. |
| [resource](resource.mjs) and [threshold](threshold.mjs) | Read one pinned MCP resource. Separately, compare explicit USD prices in watched local files. |
| [service](service.mjs) | Connected web assets, exact Host and Origin checks, bearer authentication and bounded JSON commands. GET `/v1/workspace?since=N` returns 204 on an unchanged revision. POST `/v1/commands` returns the committed snapshot. |
| [store](store.mjs) | Exclusive SQLite owner, versioned workspace and atomic request receipts. Replays return current state. Reusing a request ID with different input fails. |
| [conversation](conversation.mjs) | Lightweight English rules shared with the [offline phone client](../docs/proactive/phone.js), bot identity, note citations, versioned actions and reminder delivery conditions. |
| [workspace](workspace.mjs) | Owns deadlines, source reads, grant changes, attempts and publication. A restart requeues interrupted read-only work. Two specialist processes may run concurrently. |
| [intelligence](intelligence.mjs) | Recognize direct requests, select eligible chat history and validate proposed actions before asking for confirmation. |
| [model runtime](model-runtime.mjs) and [settings](model-settings.mjs) | Queue by bot, reserve and settle daily usage, cancel stale work and recover without repeating an uncertain request. |
| [providers](providers/README.md) | One fixed destination per provider. Normalize visible text, usage, truncation and errors from six streaming APIs. |
| [source](source.mjs) | Only explicitly named regular .md and .txt files up to 256 KiB. A watch polls about every three seconds. Content versions suppress repeats. Read failures pause the watch and offer recovery. |
| [brief harness](brief-harness.mjs) and [worker](brief-worker.mjs) | Bounded child process, selected inputs over stdin, deterministic extraction of project context, risks and next steps. No external messages, writes to project files or model calls. |

The private database contains plaintext, including watched file or MCP snapshots while needed and excerpts in conversation history. Stopping a watch drops its cursor. Old posts and receipts remain. The service serializes the workspace on writes and delivers a message delta to current clients with a recent base revision. This favors a single user's prototype over large shared archives. Checks observe stable snapshots and may miss edits between polls. Only matching, current inputs can finish a job. A receipt records the job identity and content hashes. It conveys no third-party approval.

Run `node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js` and see the [integration record](../docs/audits/proactive-router-2026-12-30.md).

## Earlier MCP sandbox

This independent research example preserves the 0.3.0 workplace assistant.
The [current bot client](../apple/README.md) uses its own local history and has no connection to this sample.
It answers short questions, keeps track of reminders and asks before starting
a specialist brief. It keeps working as long as its Node process is alive. This Node.js example uses deterministic rules and fictional
evidence. It runs independently of mini-loop, model providers and real accounts.

## Try a launch conversation

Start the agent from the repository root with Node.js 22.

```sh
node proactive-router/router.mjs
```

The following walkthrough describes the archived 0.3.0 UI at commit `681ea79`. To exercise the service in the current tree, run `node --test proactive-router/router.test.mjs` or use the HTTP transport below.

1. Connect the 0.3.0 Mac app to `http://127.0.0.1:48761` with a blank token. In
   Northstar, ask “Why is Friday’s launch at risk?” or “When is the board meeting?”
2. Check **Release watch** or wait about 90 seconds. The agent polls the MCP
   fixture every 15 seconds while running. A new high-priority QA finding
   prompts an offer of help in the main conversation. Routine evidence stays in
   the thread. A newer risk supersedes the previous pending offer for that thread.
3. Accept the offer or type “Prepare a launch brief”. Ask “What’s the Acme
   renewal rate?” while the release analyst works. The conversation remains
   available. After about seven seconds the analyst’s report arrives in chat.
4. Try “Remind me in 10 seconds to check QA”. The agent posts one message
   when the time arrives. With the app closed, the message waits in memory
   for the next connection. This example has no system push delivery.
5. Inspect the original proposal, edit the draft and approve it separately.
   Only this explicit review action records text in the MCP sandbox outbox.
   Nothing leaves the computer. Control-C stops the agent and clears chats,
   jobs, reminders, the outbox and command history.

This server accepts requests only on IPv4 loopback. Local processes can read
and change the sample workspace without authentication. Use fictional text.
The listener checks the Host and any Origin header and does not enable CORS.
The phone web preview uses separate browser storage. A physical iPhone's
loopback address points to the phone itself. The old native client could also use
their own operator's HTTPS Router with a session token.

## Supported conversation

The bundled grammar is deliberately small and case-insensitive. It recognizes
launch, checkout, QA, Acme, renewal, board, meeting, deck and SSO topics. A
short follow-up such as “Why?” uses the most recent linked thread.

When the latest message is a pending offer of help, reply “yes”, “yes, please”,
“sure” or “go ahead” to request the read-only brief. Reply “no”, “no thanks”
or “not now” to dismiss the offer. After another message arrives, use the
offer’s buttons or request a brief by name. These replies can never authorize
a draft or send a message.

| Try typing | Behavior |
| --- | --- |
| “What are you watching?” | List active workflows that still have access to their required sources. |
| “What needs my attention?” | Surface the first active draft awaiting review. |
| “What changed with the launch?” | Look up the latest source for that topic. |
| “When is the board meeting?” | Read the revised start time from the calendar source. |
| “Prepare a launch brief” | Start the release analyst. Other examples include “Draft an Acme report” and “Create a board meeting brief”. |
| “What are you working on?” | List running briefs. |
| “Remind me in 15 minutes to check the deck” | Set a single timer. Use a positive whole number followed by seconds, minutes, hours or days and `to` plus the message. |

The timer wakes for the earliest deadline and rechecks long waits at least
once a minute while the process is running. On wake it delivers overdue
messages in time order. It does not schedule OS notifications. Use the
client time picker for absolute times and the job and reminder controls
to cancel work.

## Agent and worker boundaries

- [The conversation agent](assistant-agent.mjs) handles a small vocabulary
  of English questions about the launch, renewal, board meeting and SSO review.
  It uses the latest topic for follow-ups. It accepts relative reminders in
  seconds, minutes, hours or days, and a client can supply an exact time.
  Chat cannot approve, dispatch, modify permissions or choose an executable.
- [The inbox](inbox.mjs) serializes state changes and explicit MCP actions.
  Background evidence reads and specialist work happen outside this queue.
  Each signal is checked against the current thread, workflow, connector
  scope and source ID before it can trigger an offer. Snoozed and paused
  work receives no new offers.
- [The specialist launcher](specialist-harness.mjs) starts a fixed
  [worker process](specialist-worker.mjs) for a requested brief. It gives
  the worker an empty environment and a read-only copy of the selected
  source titles, times and excerpts, a workflow task and the job ID.
  The child receives no chat history, draft, connector or destination.
  The local worker uses task-specific templates and simulated processing
  time. The child still runs with the local user’s OS permissions.
- The agent tracks one running job per open thread. It verifies the worker’s
  result ID and size, marks failures or a 20-second timeout, and reports the
  outcome back in chat. Cancellation, snoozing, closing the thread or
  disabling a required connector or workflow stops active work and ignores
  late results. Each report reflects the evidence at delegation time.

## Adapting the specialist harness

The composition point is `createInbox(mcp, { runSpecialist })` in
[inbox.mjs](inbox.mjs). Its default runner is the local child process. A
trusted operator can supply an adapter implementing the following interface.

```ts
type SpecialistRequest = {
  id: string
  task: 'release' | 'renewals' | 'meetings' | 'reviews'
  sources: Array<{ title: string, stamp: string, excerpt: string }>
}

type RunSpecialist = (request: SpecialistRequest, signal: AbortSignal) => Promise<string>
```

An adapter should submit the scoped request without blocking the event loop,
track the returned job until completion, propagate aborts, enforce a deadline
and verify the job ID. Resolve with a plain-text report of 1–4,000 UTF-16
code units, or reject on failure. The agent commits the corresponding terminal
state and chat message. The launcher and worker never receive approval
authority. [The tests](router.test.mjs) demonstrate a controllable adapter,
a real worker with a shortened delay and a cancellation race.

## HTTP transport

Both routes return `200 application/json` with a full v1 inbox snapshot.
[The shared sample](../docs/proactive/work-sample.js) shows the initial state after
the `globalThis.proactiveSample = ` prefix. Wire responses contain only JSON.
The 0.3.0 native client accepts snapshots up to 2 MiB. It checks identifiers and
source and action references against each workflow's declared connectors.

| Route | Behavior |
| --- | --- |
| `GET /v1/inbox` | Read the latest snapshot. Polling is read-only. |
| `POST /v1/commands` | Send one JSON command, limited to 32 KiB. |

The `assistant` object holds three ordered collections. Message roles are
`user`, `router`, `alert`, `result` and `reminder`. An alert can carry an
`offer` in state `pending`, `accepted` or `dismissed`. Messages can reference
a `threadID`, `jobID` or `reminderID`. Jobs transition from `running` to
`completed`, `failed` or `cancelled`. Reminders transition from `scheduled`
to `delivered` or `cancelled`. The originating command UUID identifies the job
or reminder. Timestamps `at`, `startedAt` and `dueAt` use integer Unix seconds.
Seed messages use illustrative `stamp` strings.

Every command requires a unique UUID string in `id`, the current integer
`revision`, a `kind` from the table and a `targetID`. Omit unused fields.
Use the revision from the most recent snapshot. For example, if it were
`1798512000123`, a request to prepare a launch brief would look like this.

```json
{
  "id": "6192AC29-B7FD-4358-859C-32737505521E",
  "revision": 1798512000123,
  "kind": "chat",
  "targetID": "main",
  "text": "Prepare a launch brief"
}
```

| Kind | Target | Additional field | Effect |
| --- | --- | --- | --- |
| `chat` | `main` | `text` | Answer immediately, set a relative reminder or start a requested brief. |
| `schedule` | `main` | `text`, `dueAt` | Schedule one message within the next 365 days. |
| `cancelReminder` | Scheduled reminder | None | Cancel before delivery. |
| `delegate` | Open thread | None | Acknowledge and start a specialist brief asynchronously. |
| `acceptHelp` / `dismissHelp` | Pending alert message | None | Start the offered brief or dismiss the offer. |
| `cancelJob` | Running job | None | Stop the worker and suppress any late result. |
| `reply` | Thread | `text` | Append a question and a deterministic reply from the current evidence. |
| `approve` | Thread in review | `text` | Record this exact final draft at the destination fixed by the proposal, then finish the thread. |
| `decline` | Thread in review | None | Finish without dispatching, even if the workflow is paused. |
| `snooze` / `resume` | Thread | None | Pause until manually resumed. Resume restores review if there is a proposal. |
| `workflow` | Workflow | `enabled` boolean | Enable or pause checks and actions for that workflow. |
| `connector` | Connector | `enabled` boolean | Enable or pause use of that sample connector across workflows. |
| `refresh` | Workflow | None | Read MCP evidence and append a receipt to an open thread, if one exists. |

Text must be nonblank and at most 4,000 UTF-16 code units. Approval,
replies and checks require an enabled workflow and all its connectors.
Each new alert, result or due reminder can advance the revision. A stale
revision or conflicting command ID returns `409`. Fetch again and review the changed proposal.
An identical retry within the last 1,024 successful commands returns the
current inbox without acting again. The workspace retains the last 40
messages per thread and 80 in the main chat. It keeps up to 24 jobs and 24
reminders, evicting finished records first. Older messages can retain IDs
for evicted records. These are process-local safeguards.

Errors have one string field, `error`. Status codes include `400` for malformed
JSON, `403` for disallowed origins or hosts, `404` for unknown routes or targets,
`413` for oversized bodies, `415` for missing JSON content type, `422` for
invalid command fields and `503` for connector failures. After a timeout
or missing receipt, fetch the inbox before making another decision.

## Connector boundary

[The MCP client](mcp-client.mjs) starts one fixed
[fixture subprocess](sandbox-mcp.mjs) with an empty environment. The pair
uses the [2025-11-25 lifecycle](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
over [stdio](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports)
and supports [tool discovery and calls](https://modelcontextprotocol.io/specification/2025-11-25/server/tools).
The Router calls `work.bootstrap` to load the sample, `work.check` to collect
signals and `work.dispatch` to record an approved draft. These tools simulate
the office services. The client API accepts no tool names, destinations,
arbitrary subprocesses or credentials for those services.

An operator deploying a live Router would need to handle user identity,
account consent, connector permissions, durable command reconciliation and
delivery receipts on that server. The local example is for a single developer.

Run the conversation, timer, worker, HTTP and MCP tests from the repository root.

```sh
node --test proactive-router/router.test.mjs
```
