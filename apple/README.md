# Proactive · Work inbox for Mac and iPhone

Proactive is a US English messaging client for an independent workplace Router. It shows what changed, why it matters, which sources support the message and exactly what the Router wants to do. The Apple app owns presentation and user decisions. The Router owns workflow checks and connector dispatch. Neither requires a mini-loop runtime.

![Release watch in the Mac inbox](../docs/audits/proactive-office-mac-2026-12-29.png)

## Review a launch update

1. Open **Inbox → Launch date at risk**. The launch date is a sample. Select the source names to inspect the Linear issue, GitHub check and Slack request. Expand **Why now?** to see the trigger.
2. Ask “What changed on GitHub?” in the thread. This is a question, even if it contains the word “approve”.
3. Select **Review draft**. Check the connector scope and destination, then edit the text. Approval applies once to this draft. The local sample and bundled Router have no outside delivery path. **Done** shows the recorded decision.
4. **Later** sets a thread aside until manually resumed. **Workflows** controls checks. **Connectors** controls the use of individual integrations in the selected workspace. Disable Google Drive to see which workflows lose access. Turning a sample connector on does not sign in to a provider.
5. Open **Router settings** from the workspace name on Mac or the app mark on iPhone. **Restore sample** resets only the local office demo.

On Mac, use ⌘1 through ⌘3 to switch sections, ⌘F to search the current inbox filter, ⌘↑ and ⌘↓ to move between threads, ⇧⌘R to open the review and ⌘, to change Router settings. The review shortcut never sends a decision. On iPhone the native source uses tabs, a navigation stack and review sheets.

## Connect to the independent Router

Start the [reference Router](../proactive-router/README.md) from the repository root with Node.js 22.

```sh
node proactive-router/router.mjs
```

In Router settings, select **Connect** with the prefilled `http://127.0.0.1:48761` and no token. The reference process runs a separate fixture MCP server over stdio. Leave the launch review open for about 90 seconds or use **Workflows → Release watch → Check now**. A QA signal arrives on the same thread. An approval opened before the update needs a fresh review. Disconnect to return to your local inbox. Control-C stops the reference process and clears its in-memory outbox.

This example is for one local developer. Other processes on this Mac can access the loopback sample. Use fictional data. Real work requires an operator's compatible HTTPS Router and account authorization on that service. The optional bearer token lives in the native process for this connection. The app uses an ephemeral URL session, refuses redirects and never forwards a bearer token over HTTP. A physical iPhone cannot reach the Mac via 127.0.0.1.

The native client refreshes every 15 seconds while active. There is no resident mobile worker, background push or built-in OAuth flow. A live Router can act on approved text. Check the workspace, connector and recipient before confirming. A lost response blocks more commands until a refresh. The client does not automatically replay a decision.

## Build and test

The macOS 14+ build uses Swift 6 and Apple's command line SDK. Run the commands from the repository root. The Mac artifact is signed locally for the current architecture. It is not notarized.

```sh
apple/scripts/build-mac.sh
open apple/.build/Proactive.app
apple/scripts/test-domain.sh
node --test proactive-router/router.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js
CONFIGURATION=Debug apple/scripts/build-mac.sh apple/.build/Debug
node apple/scripts/test-inbox.mjs apple/.build/Debug/Proactive.app
```

The last check needs a Mac graphical session. It uses a temporary app workspace, an isolated loopback Router on a dynamic port and a loopback-only phone preview. It checks sources, a stale decision, edited approval, MCP receipts, preview asset isolation and reopening a local sample after corruption.

[Proactive.xcodeproj](Proactive.xcodeproj/project.pbxproj) contains the shared Proactive-iOS and Proactive-macOS schemes. The iOS 17+ target requires full Xcode for a native build. Signing and a trusted device are required for installation on a physical phone. The current development Mac lacks the iOS SDK, so the iOS code has only been syntax-checked.

```sh
xcodebuild -project apple/Proactive.xcodeproj -scheme Proactive-iOS \
  -destination 'generic/platform=iOS Simulator' -jobs 2 CODE_SIGNING_ALLOWED=NO build
```

## Phone web preview

**iPhone preview** on Mac opens the [phone page](../docs/proactive/phone.html) in a 402-point WebKit view. It works locally. **Share QR code** optionally serves the seven public assets over HTTP on port 48577 to the same IPv4 subnet. Use a trusted network. Closing the panel leaves sharing on until you stop it or quit. The preview uses browser local storage, has no Router connection and cannot access native conversations. It is separate from the iOS app.

## Code and data ownership

| Area | Responsibility |
| --- | --- |
| [Inbox](Packages/ProactiveKit/Sources/ProactiveDomain/Inbox.swift) | Versioned messages, source and connector references, proposal, role and command types. |
| [RouterClient](Packages/ProactiveKit/Sources/ProactiveDomain/RouterClient.swift) | Fetch snapshots and submit typed, revision-bound commands. |
| [InboxStore](Apps/Shared/InboxStore.swift) | Selection, transient questions, polling, connection isolation and reconciliation. |
| [ThreadList](Apps/Shared/ThreadList.swift) and [ConversationView](Apps/Shared/ConversationView.swift) | Inbox filters, trigger context, draft, questions and receipts. |
| [PanelView](Apps/Shared/PanelView.swift), [InputForm](Apps/Shared/InputForm.swift) and [LibraryView](Apps/Shared/LibraryView.swift) | Evidence, review, connection settings, workflows and permissions. |
| [SampleInbox](Packages/ProactiveKit/Sources/ProactiveDomain/SampleInbox.swift) | Offline sample decisions over the [shared fixture](../docs/proactive/work-sample.js). |
| [PhonePreview](Apps/Shared/PhonePreview.swift) | Mac WebKit host and optional static LAN preview. |

Only the offline sample is saved as plain JSON in `~/Library/Application Support/dev.miniloop.proactive/office-v1.json` on Mac. Unreadable files are preserved. Connected messages and unsent questions stay in memory. The older personal demo's `workspace-v1.json` is never opened, converted or reset. Its original domain tests remain separate regression coverage. See the [validation record](../docs/audits/proactive-office-2026-12-29.md).
