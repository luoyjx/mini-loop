# Delegate a task in Proactive 0.10.0

A task belongs to one bot and one chosen host. The connected Mac, iOS client and phone page use the same card. A separate worker prepares the text while the Router keeps responding to chat. Opening the card, writing a normal message or receiving a model reply cannot dispatch it. A task never needs to grant the worker general access to a computer.

In 0.11.0 a person can separately open [Remote computer](COMPUTERS.md) from task details or the clock menu. Task workers have no display or input privileges. A computer shown in that menu can be a different machine from the task host.

## Try a local task

Use Node 22.24 from the repository root. For Node 22.12 use `node --experimental-sqlite`. Start a single [Router](README.md#run-the-connected-workspace) and connect **This Mac**. For a named Mac in the foreground run the following instead of the login job.

```sh
node proactive-router/service.mjs --host-label "Studio Mac"
```

1. Choose **Delegate a task** by the composer on Apple clients. On the connected phone page choose **New task** in the clock menu. The standalone website and local-only clients keep their local behavior.
2. Pick **Studio Mac** and **Brief**. Enter two lines such as “Risk of a late shipment.” and “Next steps include confirming the pickup date.” Choose **Create proposal** on Apple or **Preview** on the web. The Router saves the input to this bot. Check the host and text on the card.
3. Choose **Start task**. Leave the app or keep chatting. A result in the same bot links back to the original card through **View task**. The clock menu also jumps back to a recent task. Select **Stop task** during pickup or execution to request cancellation. Closing a client leaves accepted work running.
4. For **Email draft**, enter one recipient, one subject and the actual text to prepare. A list of two or more bullet points becomes a short update. Written prose keeps its content. These specialists use deterministic formatting and extraction with no model calls. They cannot research a project or follow arbitrary instructions.
5. Edit the result or choose **Keep in chat** to finish locally. On a conflict, compare the current version with the unsaved text and copy the edits before closing. With a [connected mailbox](GRAPH.md) and send access, **Review email** displays the exact sender, recipient, subject, body and expiration. **Send once** is a separate decision.

## Grant a device access

For a second device, configure a [trusted HTTPS origin](README.md#connection-and-data-boundary) and add `--host-label "Studio Mac"` to that service command. Use that origin in the iOS connection form or visit `/connected/phone.html` on the same origin. Use a separate grant for each device. Keep the owner credential on the host. For example, run on the Router host in a private directory with a new absolute output path.

```sh
node proactive-router/devices.mjs issue "Work phone" "$HOME/proactive-phone.key" \
  --scope chat --days 7 --bots proactive --hosts local --permissions dispatch,stop
node proactive-router/devices.mjs list
node proactive-router/devices.mjs revoke DEVICE_ID
```

The first command creates the grant. The second lists its ID and scope. Use the third only to revoke that ID. The secret exists in the new private file. Transfer it privately to the intended device, enter it in the connection form and remove the extra copy. Use the same `--data` directory for the service, device CLI and mailbox setup when isolating a workspace.

| Setting | Effect |
| --- | --- |
| `--scope read` | See permitted conversations including complete task inputs, drafts, addresses and receipts. Cannot change them. |
| `--scope chat` | Existing chat operations, including model usage and watches. No new task privileges by default. |
| `--bots proactive,bot-1` | Limit conversations to the listed IDs. The initial bot is `proactive`. Other IDs come from the authenticated workspace's `bots[].id`. A restricted device cannot create bots. Omitting this option includes future bots. |
| `--permissions dispatch,stop` | Dispatch permits proposals, starting, editing, keeping and local handoff requests. Stop is independent. |
| `--permissions dispatch,stop,cloud` | Also permit selecting a remote worker. Restrict execution targets with `--hosts`. No automatic fallback. |
| `--permissions send` | Allow reviewing and approving a single email, keeping a draft and checking its receipt. Combine with other rights only as needed. |
| `--scope worker` | Only claim assigned text preparation through `/v1/worker`. No workspace, model, mailbox or chat API access. |

The owner has all rights. Issue a replacement grant and revoke the old one to change access. A device grant limits its view of bot history. Model usage, published source names and project access through chat watches still belong to this single-user workspace. Do not use bot limits as tenant isolation. SQLite stores plaintext, including historical task inputs and drafts. Already downloaded content cannot be revoked.

## Run a separate specialist

Only configure a second machine the user trusts with the selected text. On the Router host issue a worker grant restricted to the intended bots.

```sh
node proactive-router/devices.mjs issue "East writer" "$HOME/east-writer.key" \
  --scope worker --days 7 --bots proactive
```

Transfer just that key privately to the worker. Keep it in a regular file owned by the worker user, mode 0600. Run the same checkout and Node version on the worker with the exact trusted origin, without a trailing slash.

```sh
node proactive-router/remote-worker.mjs --origin https://router.example.com:8443 \
  --key "$HOME/east-writer.key"
```

The worker makes outbound HTTPS requests. HTTP is supported only on IPv4 loopback for development. No hosted relay, tunnel or inbound control port is provisioned. The Router must be reachable from both machines. A worker's host ID is `cloud-` followed by the first 16 characters of its grant ID. Use that ID in a separate phone grant, replacing the example suffix.

```sh
node proactive-router/devices.mjs issue "Travel phone" "$HOME/travel-phone.key" \
  --scope chat --days 7 --bots proactive --permissions dispatch,stop,cloud \
  --hosts local,cloud-0123456789abcdef
```

Select **East writer** explicitly. Each lease contains only its random ID, the task kind and up to 2,000 UTF-16 units of selected text. Recipients, subject, history, file paths, access tokens and model settings are excluded from the packet unless typed into that text. The returned plain text is limited to 4,000 units. Trust the operator of a remote worker with what it receives. Its acknowledgement cannot establish deletion of a remote copy. Stop the worker with Ctrl-C. Revoke its grant to block new polls and discard unconfirmed results.

## Request a private Mac copy

For a local email draft choose **Ask to open on Mac**. The request waits up to five minutes. **Cancel handoff** is available until the owner claims it. Connect through **This Mac**, open the task, choose **Open a copy in TextEdit…** and confirm. The app asks the Router to claim the exact card version before creating a new private temporary directory and a plain-text file containing only the draft body. The file can remain on that Mac. Edits in TextEdit stay local. The acknowledgement says whether the app opened the copy. Closing TextEdit is under the Mac user's control.

Only the local owner client implements this operation. The Router rejects claims from its HTTPS listener, browser requests carrying an Origin and non-owner grants. The owner token is privileged. This check does not attest to the identity of a local executable. No screen streaming, keyboard or mouse injection, arbitrary command, file picker or application selection is available to a remote user.

## Recovery and protocol

- `GET /v1/workspace` and its deltas include per-device `execution` metadata and optional `controls[].card` fields. The card ID and original message index remain stable. Every transition changes the control version. Saving content also increments the draft revision. `GET /v1/streams` is filtered to the same bots.
- `POST /v1/commands` uses the existing workspace, bot and unique request IDs. A `dispatch` command creates only a proposal. A `control` command cites the card ID, version and action. Start repeats the displayed host ID. Edit supplies the new body. Send requires the reviewing device's fresh decision ID. Reusing a request ID with the same input returns current state. A 409 needs a fresh review, 422 rejects one operation, and 401 ends access.
- A queued job has 60 seconds for pickup. The local runtime allows two concurrent task slots and a 30-second execution deadline. Remote workers process one lease at a time, appear offline after 15 seconds without contact and have a 45-second lease. Stopping an active task waits for acknowledgement. A missing acknowledgement is unconfirmed. There is no reassignment to another computer.
- Restart rechecks queued grants and fails interrupted preparations. A consumed send cannot be replayed. After a missing reply, use **Check receipt** or inspect the original Outlook record manually. A matching Sent Items copy confirms mailbox state only. Review [mail limitations](GRAPH.md#what-a-decision-does) before enabling this operation.
- The [validation record](../docs/audits/proactive-tasks-2026-12-31.md) separates the tested clients, local transport fixtures and remaining release checks.
