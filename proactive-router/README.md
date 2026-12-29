# Proactive Router sandbox

This independent Node.js process routes sample work events into threads for the
[Apple inbox](../apple/README.md). It can keep checking for changes while the
app is closed. All effects stay in memory. It has no connection to mini-loop,
an AI model, a mail account or a Slack workspace.

## Try a release review

From the repository root, using Node.js 22, run one command.

```sh
node proactive-router/router.mjs
```

1. Connect the native Mac client to `http://127.0.0.1:48761` with a blank token.
   Start with the “Launch date at risk” thread in the Northstar workspace.
2. Check the **Release watch** workflow. The first check requested by a user
   advances the sample and brings in a Linear QA update. The same update
   arrives automatically after about 90 seconds if the workflow, its connectors
   and the thread stay active. The Router checks every 15 seconds and merges
   the new evidence once.
3. Inspect the sources, edit the proposed Slack message and approve it.
   The receipt confirms a write to the sandbox outbox. No message leaves
   this computer. A reply in the thread can only surface existing evidence.
4. Stop the Router with Control-C. A restart clears the sample workspace,
   outbox and command history. Reconnect or refresh the client after a restart.

This server accepts requests only on IPv4 loopback. Local processes can read
and change the sample workspace without authentication. Use fictional text.
The listener checks the Host and any Origin header and does not enable CORS.
The phone web preview uses separate browser storage. A physical iPhone's
loopback address points to the phone itself. Native clients can also use
their own operator's HTTPS Router with a session token.

## HTTP contract

Both routes return `200 application/json` with a full v1 inbox snapshot.
[The shared sample](../docs/proactive/work-sample.js) shows every field after
the `globalThis.proactiveSample = ` prefix. Wire responses contain only JSON.
The native client accepts snapshots up to 2 MiB. It checks identifiers and
source and action references against each workflow's declared connectors.

| Route | Behavior |
| --- | --- |
| `GET /v1/inbox` | Read the latest snapshot. Polling is read-only. |
| `POST /v1/commands` | Send one JSON command, limited to 32 KiB. |

Every command requires a unique UUID string in `id`, the current integer
`revision`, a `kind` from the table and a `targetID`. Omit unused fields.
Use the revision from the most recent snapshot. For example, if it were
`1798512000123`, a request to check for new release evidence would look like this.

```json
{
  "id": "6192AC29-B7FD-4358-859C-32737505521E",
  "revision": 1798512000123,
  "kind": "refresh",
  "targetID": "release"
}
```

| Kind | Target | Additional field | Effect |
| --- | --- | --- | --- |
| `reply` | Thread | `text` | Append a question and a deterministic reply from the current evidence. |
| `approve` | Thread in review | `text` | Record this exact final draft at the destination fixed by the proposal, then finish the thread. |
| `decline` | Thread in review | None | Finish without dispatching, even if the workflow is paused. |
| `snooze` / `resume` | Thread | None | Pause until manually resumed. Resume restores review if there is a proposal. |
| `workflow` | Workflow | `enabled` boolean | Enable or pause checks and actions for that workflow. |
| `connector` | Connector | `enabled` boolean | Enable or pause use of that sample connector across workflows. |
| `refresh` | Workflow | None | Read MCP evidence and append a receipt to an open thread, if one exists. |

Text must be nonblank and at most 4,000 UTF-16 code units. Approval,
replies and checks require an enabled workflow and all its connectors.
The server serializes commands and checks. A changed inbox or conflicting
command ID returns `409`. Fetch again and review the changed proposal.
An identical retry within the last 1,024 successful commands returns the
current inbox without acting again. The workspace retains the last 40
messages per thread. These are process-local safeguards.

Errors have one string field, `error`. Status codes include `400` for malformed
JSON, `403` for disallowed origins or hosts, `404` for unknown routes or targets,
`413` for oversized bodies, `415` for missing JSON content type, `422` for
invalid command fields and `503` for connector failures. After a timeout
or missing receipt, fetch the inbox before making another decision.

## Connector boundary

[The Router](inbox.mjs) owns the checks, availability rules and approval
decisions. [Its MCP client](mcp-client.mjs) starts one fixed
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

Run the HTTP and MCP integration tests from the repository root.

```sh
node --test proactive-router/router.test.mjs
```
