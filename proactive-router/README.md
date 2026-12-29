# Proactive Router Agent sandbox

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
