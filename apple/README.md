# Proactive · One conversation per bot

The Mac and iPhone clients open the last bot you used. Every bot has one continuous conversation. By default it stays on this device. To keep a topic separate, choose **New bot**, give it a name and start typing. There are no sessions or folders inside a bot.

![Proactive on Mac with a draft and a cited answer](../docs/audits/proactive-style-compact-mac-2026-12-31.png)

## Appearance and controls in 0.9.1

Open the [design guide](../docs/proactive/design.html) in a browser to switch themes, copy a swatch or try the sample composer. Its examples stay on the page. The app itself follows the system appearance. Indigo marks primary actions and focus, a light tint separates your messages, and the bot replies directly on the page. A selection bar identifies the current bot. Changing a bot’s name updates its initials and keeps its color.

On the welcome screen, **Draft a check-in** and **Get a brief** put editable examples in the message field. Review the draft and send it when ready. The clock menu keeps the same shortcuts available after the first message. A starter cannot replace a draft. See [comparisons and checks](../docs/audits/proactive-style-2026-12-31.md).

## Continue a project

Choose **Start a project** on the welcome screen or use the folder button in an existing chat. Enter the project, contact, draft language and optional context. **Draft in chat** prepares a message and adds the project to this bot. The combination of project and contact keeps two conversations about the same launch separate.

- Open **Continue project**. After sending a message yourself, choose **I sent it**. Copying alone leaves the project at **Draft ready**.
- Enter a reply or a short progress update and choose **Update & draft**. Review the prior version and the suggested next question. The comparison uses the bot's drafts. Edits made in the copy sheet stay temporary.
- Add a matching saved note in the same bot. The project strip shows **Notes changed** if the current references differ. Review the notes and choose **Refresh from notes**.
- Ask “What are my projects?” or “你在跟进什么？” for up to ten open projects, with changed notes first. Use **Finish** to close one or **Reopen & draft** to restart with current notes.
- A new draft or closure retires that draft's reminder. Scheduling another is optional. A repeated starting request will leave an existing scheduled reminder intact.

Project updates are part of chat. The Apple archive, local web preview and connected workspace are separate. In connected mode the Router stores the shared project state. The project actions do not require or call a model. See the [workflow and verification](../docs/audits/proactive-projects-2026-12-31.md).

## Draft a check-in

Try “Remember that Atlas is waiting for a review.” Then send “Check in with Maya about Atlas”. In Chinese, try “帮我跟进 Atlas，问问小陈”. Proactive chooses a question based on the latest project update or matching note and can cite up to three current notes. Review the sources and choose **Edit & copy**. Edits are temporary. Expand **Remind me later** only if you want to revisit the draft. Nobody is contacted.

With a connected model and matching notes, **Refine with notes…** fills the composer with a separate request. Review the exact notes before choosing **Send once**. This step shares the approved input with the model provider. It does not deliver the message to your colleague.

## Connect to the Router

1. From the repository root with Node.js 22.24 or 22.12, run `apple/scripts/router.sh start`. The job lasts for this Mac login. Use `status` to check it and `stop` to shut it down.
2. Choose **Window → Connect to Router… → This Mac → Connect**. **Window → Connected iPhone Preview** opens the same workspace in WebKit. For a separate device, use the [trusted HTTPS setup](../proactive-router/README.md). The iOS target still needs Xcode and device validation.
3. Send `Remember that Maya owns Atlas.` followed by `Prepare a brief on Atlas.` You can keep sending messages. The response has a job receipt and the original note. Send `Remind me in 30 seconds to call Maya.` and close the clients. On return, the Router has delivered one reminder into that bot.
4. To watch a project, open **Window → Router Connection… → Choose project file…**. Share one .md or .txt file with a short name, such as `Legal`. Check the Router’s device and bot grants before sharing project material. Send `Watch Legal` in the intended bot. Future risks, deadlines and action items can prompt a question in that conversation. Choose **Stop watching** for this bot or **Remove** to revoke the file for every bot.

**Switch to local** restores the device's archive. The shared workspace starts separately. No existing conversations or drafts move to the Router. A connected client keeps its own draft and reading position. The service needs an awake host for live checks. It catches overdue reminders on restart and uses the time zone shown under **Router connection**. There is no operating-system push.

[Integration checks and screenshots](../docs/audits/proactive-router-2026-12-30.md) cover both the Mac client and mobile WebKit. The following examples describe the default local mode.

## Remote computers in 0.11.0

1. Connect to a [Router](../proactive-router/README.md) with at least one [remote computer assigned to this bot and device](../proactive-router/COMPUTERS.md). Open **Remote computer…** from the clock menu or **Task details**. You can leave a message draft in place. The list shows the available destinations and whether each supports viewing, control or browser access.
2. For a remote browser or cloud desktop, review the full HTTPS address and choose **Open in browser**. The client verifies the approved destination with the Router before handing the URL to the system. Sign in directly with the provider. Ending the provider session is a separate action on its website.
3. For a VNC target, **View screen** starts a view-only session. Devices with control permission can explicitly turn on **Allow clicks and typing** before connecting. **Next tap** switches between left click, right click and scrolling. **Keys** sends one named key. The text field sends 1–120 printable ASCII characters to the computer. Avoid entering credentials there.
4. **Disconnect** closes the viewer. Changing bots, dismissing the sheet or moving the app to the background clears the picture and attempts to end the session. The Router limits a session to 15 minutes and closes inactive connections after 45 seconds. A network interruption can leave the last input uncertain. Check the screen before entering it again.

Screen images and controls use a separate, memory-only transport. They do not enter the chat transcript, model context or command retry queue. The Mac connected check uses a private local RFB fixture to exercise the screen and inputs. It checks provider URL handoffs without opening an external website. The iOS target uses the shared Swift code and still needs native SDK and device validation.

## Delegate work in 0.10.0

1. Connect to the [Router](../proactive-router/README.md). **Router connection** shows your device name, bot scope and task permissions. A device restricted to assigned bots cannot create another bot. Ordinary chat access alone leaves task dispatch unavailable.
2. Select **Delegate a task** beside the clock in the composer. Pick a computer and choose **Brief** or **Email draft**. Enter the text you want organized. For email, include one recipient and a subject. **Create proposal** saves these details to the connected bot. The card shows which worker will receive the text.
3. Choose **Start task** to send only the preparation text to the selected worker. A remote worker requires explicit selection. Leave the chat open or return later. Choose **Stop task** while work is active and check the latest status. Disconnecting from the workspace leaves accepted tasks running.
4. Use **View task** beside the result or the clock’s **Jump to task** menu to return to the original card. Edit the draft or keep it in the chat. If the card changes while editing, copy any unsaved changes before closing and review the latest version.
5. Where the Router has an Outlook account and the device has send access, choose **Review email**. Check the sender, recipient, subject, full message and expiration. **Send once** opens a final confirmation for this version. If the result is uncertain, use **Check receipt** when available or check Outlook directly. A successful submission does not prove recipient delivery.

For a local email draft, **Ask to open on Mac** requests a handoff. **Cancel handoff** withdraws the request before the Mac claims it. Within five minutes the owner can open this task through **This Mac**, choose **Open a copy in TextEdit…** and confirm. The Mac claims that version, creates a private temporary plain-text copy of the body and reports whether it opened. TextEdit changes stay separate. No remote client can launch an app on that Mac by requesting a handoff.

Connected drafts, reading positions and pending request IDs for non-owner device grants are separated by credential. Replacing a device credential starts a fresh local profile. Older workspace-only profiles stay with the owner. An operation declined by the Router does not remove unrelated chat access.

The connected Mac check starts, edits and keeps an email task in an isolated workspace without a mailbox. The Debug check exercises the handoff claim and validates the temporary file in place of launching TextEdit. It then activates a synthetic account and a local Graph test adapter to verify one send approval, one submission and a separate Sent Items lookup. It never contacts a real mailbox. The same SwiftUI sources target iOS 17+. This Mac has no iPhoneOS SDK or simulator runtime.

## Connected conversations in 0.9.0

Use the clock beside the composer for editable examples. Try **Morning brief** or ask “Prepare me for the Atlas meeting tomorrow at 2 PM ET.” The bot keeps its own schedule. Pause and resume under the message. One-time reminders follow their original schedule during quiet hours.

Ask “What do you remember?” to review current notes with their sources. Confirming **Forget note** removes the earlier versions from recall. Past messages remain searchable. “Use Atlas notes once: Draft a launch update.” shows a preview before sharing with the selected model. **Keep local** declines the request.

A returning client verifies the revision and appended messages. A broken delta triggers a full read. After a lost response, the original request ID can confirm delivery without discarding newer draft text. A revoked connection returns to local mode. See [schedules, read-only MCP, price alerts and device access](../proactive-router/README.md#connected-office-work), [optional Mac login startup](../proactive-router/LAUNCH.md) and [native verification](../docs/audits/proactive-complete-2026-12-31.md).

<a id="use-a-cloud-model-in-070"></a>

## Use a cloud model

Connect to **This Mac**. Open the clock beside the composer and choose **Models & usage…**. A new workspace uses **Local only**.

1. Under **API keys on this Mac**, choose a provider and click **Add key…**. Enter its key in the secure field and choose **Save key**. For Qwen use a Virginia key with the United States deployment scope. Saving a key does not run a test request.
2. Under **Replies**, choose a configured provider for this bot. Alternatively change the workspace default for bots set to inherit it. The Mac operator controls the daily USD budget and output token limit. A connected iOS or web client with chat access can select a configured provider, but cannot see or enter keys.
3. Try “Draft a short launch date check-in for Maya.” Type a follow-up while the answer streams or choose **Stop**. Expand the model line for estimated cost, token counts and time to first token. A late reply quotes the original question when another message intervenes.
4. A cloud turn includes the new request and up to four recent completed ordinary exchanges with that model in the same bot. Avoid entering sensitive text. Local notes and files are excluded from automatic context. You can confirm a one-time selection of notes in chat. Switching to a different provider starts fresh model context and preserves the transcript. Select **Local only** to stop using cloud replies for that bot.

[Models, prices and protocol notes](../proactive-router/providers/README.md) · [Usage and privacy](../proactive-router/README.md) · [Release verification](../docs/audits/proactive-models-2026-12-30.md)

## Try a follow-up

Open the clock beside the message field. Examples fill an empty draft for editing. Choose a scheduled item to jump to its message.

- Send “Remind me in 10 seconds to review the launch brief.” You can change the time, cancel it, or ask “What are my reminders?” Choose **Done** or **Snooze 15 min** when it arrives.
- Say “I’m waiting for Legal to approve the Atlas brief.” Pick a time to follow up or dismiss the offer. Nothing is sent to Legal.
- Save “Remember that Maya owns Atlas.” Ask “Brief me on Atlas” for an immediate reply with sources. Try “Brief me on Atlas in 30 seconds if anything changes” and change the owner with “Actually, Jordan Lee owns Atlas.” Only a change to the visible brief triggers a post. An unchanged check leaves a status under the original reply.

These are one-time local checks using specific English phrases. Keep the app or page open for live delivery. Overdue checks run on return. There are no OS notifications. [See the implementation and test evidence](../docs/audits/proactive-followup-2026-12-30.md).

## Try the prototype

1. Tell Proactive “Remember that the team meets on Wednesdays.” Leave a draft in the composer.
2. Choose **New bot** on Mac or **Bots → New bot** on iPhone. Name it “Product launch”. The new conversation opens empty.
3. Type “Remember that Maya owns the launch notes.” Ask “Who owns the launch notes?” Then send “Actually, Jordan Lee owns the launch notes.” Ask again to check the handoff. Use **Show source** under each answer to compare the original messages.
4. Say “Remember that the release date is October 14.” Then send “Actually, the release date is October 21.” Ask “What’s the release date?” and choose **Show source** below the answer to check the wording and time of your correction. Choose **Hide source** to collapse it.
5. Select the name or avatar at the top of the chat. Rename the bot to “October launch” and choose **Save**. The conversation and any draft stay in place. Use **New bot** only when you want a separate history.
6. Switch back to Proactive. The first draft is still there. Ask “What do you remember?” and the reply will only mention Wednesdays. Quit and reopen to resume the most recently selected bot.

Choose the magnifying glass or press **⌘F** on Mac to [find a message in this bot](../docs/audits/proactive-find-2026-12-30.md). For example, search for “launch notes” to compare what Maya and Jordan were asked to do. Results include older corrections and ordinary messages. Each matching message counts once. The arrows move between matches, starting with the newest. Close the bar to keep reading there. Your draft stays in place.

On Mac, ⌘N opens the new bot sheet. Return sends and Shift-Return inserts a newline. The chat opens up to 60 messages around your last reading position, or at the end. Choose **Earlier messages** or **Later messages** for the next page in either direction. Scroll up, switch bots, and return to the earlier message. Use the double chevron in the header (**Jump to latest**) to return to the end. The native client keeps at most 180 messages loaded while paging and returns to at most 60 when you jump to the end. Sending a message also returns you to the end. [Reopening the app or reloading the web preview](../docs/audits/proactive-resume-2026-12-30.md) restores your draft and the last message you were reading in each bot. Reaching the end or sending clears that bot’s saved position. Reading positions stay on this device or in this browser.

[Long drafts](../docs/audits/proactive-input-2026-12-30.md) stay with the current bot. If the draft exceeds 4,000 UTF-16 code units, the composer shows the excess and disables sending until you shorten it. Some emoji count as multiple units. On Mac, the insertion point starts at the end of a restored draft when the composer gets automatic focus. On Mac and in the phone web preview, Return leaves candidate selection to the input method.

The prototype uses a small offline reply grammar and readable local storage. Use sample data.

[Date corrections](../docs/audits/proactive-corrections-2026-12-30.md) apply to dates saved with “Remember that” in this bot. Use the same name, such as “the release date”, and a full month and day, optionally followed by a year. “Actually,” and “Correction:” update an existing date. Repeating “Remember that” with a new date works too. The bot leaves ordinary comments and other projects’ dates alone. A question about your first message will still return the original words.

[Owner changes](../docs/audits/proactive-owners-2026-12-30.md) work with a single named owner and a specific item. “Who’s responsible for the launch notes?” and “Who owns the launch notes?” read the same entry. Reviewing or approving the notes does not change their owner. This only updates your local conversation. Nobody gets a notification or a new task.

[Recall a project](../docs/audits/proactive-recall-2026-12-30.md) by asking “What do you remember about Atlas?” after saving “Remember that Atlas wants a one-page brief.” and “Remember that Maya owns Atlas.” Choose **Show 2 sources** to see both messages. This question finds up to three recent saved notes in this bot that contain the phrase. It uses the latest saved owner and date at the time of the question.

To [check the surrounding conversation](../docs/audits/proactive-context-2026-12-30.md), choose **View in chat** beside a quote. The original message is outlined, even if it sits thousands of messages away. Choose **Back to answer** above the composer to return to the reply you were reading. Your draft and the expanded quote stay in place. Switching bots, sending or closing the quote clears the return point.

[Show source](../docs/audits/proactive-sources-2026-12-30.md) is available on direct answers about a saved date or owner. It shows the user message behind that particular answer, even if it is older than the latest 60 messages. Later corrections leave earlier answers and their sources intact. The quote stays in the conversation and does not create a new message. Only one answer shows its sources at a time. Switching bots or sending a message closes it.

## Build and test

The macOS 14+ build uses Swift 6 and Apple's command line SDK. Run the commands from the repository root. The Node commands assume 22.24. On 22.12 replace `node` with `node --experimental-sqlite` for the connected tests and the Node suite. The Mac artifact is signed locally for the current architecture. It is not notarized.

```sh
apple/scripts/build-mac.sh
open apple/.build/Proactive.app
apple/scripts/test-domain.sh
apple/scripts/test-long-chat.sh
node --test --test-concurrency=1 proactive-router/*.test.mjs docs/proactive/design.test.mjs docs/proactive/phone.test.js docs/proactive/session.test.js
CONFIGURATION=Debug apple/scripts/build-mac.sh apple/.build/Debug
node apple/scripts/test-bots.mjs apple/.build/Debug/Proactive.app
node apple/scripts/test-connected.mjs apple/.build/Debug/Proactive.app
```

The [long chat check](../docs/audits/proactive-scale-2026-12-30.md) opens 1,000 and 10,000 messages in temporary SQLite archives and nonpersistent WebKit views. It verifies full-history search, the 180-message paging limit in both directions, browser write coordination, citation navigation, consecutive sends and draft recovery after a storage failure. It also measures owner and topic recall after two handoffs with 502 and 4,997 saved notes. Both UI checks need a graphical Mac session. The local check uses a temporary SQLite archive and loopback preview to verify bot creation, separate drafts, switching, recall, older history, reopening and static file isolation. The Node suite also checks the separate, historical Router sample.

[Proactive.xcodeproj](Proactive.xcodeproj/project.pbxproj) contains the shared Proactive-iOS and Proactive-macOS schemes. The iOS 17+ target requires full Xcode for a native build. Signing and a trusted device are required for installation on a physical phone. The current development Mac lacks the iOS SDK, so the iOS code has only been syntax-checked.

```sh
xcodebuild -project apple/Proactive.xcodeproj -scheme Proactive-iOS \
  -destination 'generic/platform=iOS Simulator' -jobs 2 CODE_SIGNING_ALLOWED=NO build
```

## Phone web preview

**Window → iPhone Preview** on Mac opens the [phone page](../docs/proactive/phone.html) in a 402-point WebKit view. It works locally. **Share QR code** optionally serves the eight public assets over HTTP on port 48577 to the same IPv4 subnet. Use a trusted network. Closing the panel leaves sharing on until you stop it or quit. The preview uses browser local storage, has no Router connection and cannot access native conversations. It is separate from the iOS app.

The web preview keeps the whole conversation in local storage and displays up to 180 messages at once. Scroll in either direction to see more. The double chevron in the top right jumps to the latest message without covering the text. Switching bots saves only a selection hint. Draft edits save separately for each bot. If another tab edits the same draft or local storage fills up, a warning identifies a copy kept in this tab. Closing the tab discards that copy. If sending fails, keep the tab open and retry.

**Find in chat** also works in the preview. Use the magnifying glass or ⌘F / Ctrl+F. A send, rename or new bot waits for other tabs on the same origin using Web Locks or, on plain HTTP, an empty IndexedDB store. With both unavailable, save checks for a changed copy but simultaneous writes can still collide. Use one tab in that case. A conflicting rename requires another explicit save.

## Code and storage

| File | Responsibility |
| --- | --- |
| [Components.swift](Apps/Shared/Components.swift) and [Interaction.swift](Apps/Shared/Interaction.swift) | Adaptive colors, type, button shapes, fields, keyboard focus and pointer feedback |
| [Phone styles](../docs/proactive/phone.css) and [design checks](../docs/proactive/design.test.mjs) | Match the native color pairs, avatar tones and corner sizes, and verify text contrast |
| [RouterForm.swift](Apps/Shared/RouterForm.swift) | Connection, Mac project grants, in-chat actions and receipts |
| [WorkspaceRouter.swift](Packages/ProactiveKit/Sources/ProactiveDomain/WorkspaceRouter.swift) | Authenticated transport, commands and snapshot validation |
| [RouterComputers.swift](Packages/ProactiveKit/Sources/ProactiveDomain/RouterComputers.swift) | Scoped destination checks, ephemeral computer requests, PNG validation and pointer mapping |
| [ComputerPanel.swift](Apps/Shared/ComputerPanel.swift) and [ComputerSheetView.swift](Apps/Shared/ComputerSheetView.swift) | Explicit connection review, VNC viewing, user input and disconnect |
| [RouterHistory.swift](Packages/ProactiveKit/Sources/ProactiveDomain/RouterHistory.swift) | Shared messages with device-local navigation and drafts |
| [WorkspaceView.swift](Apps/Shared/WorkspaceView.swift) | Mac sidebar, iOS navigation stack and name-only bot creation |
| [ChatView.swift](Apps/Shared/ChatView.swift) | The current bot’s messages, find bar, highlighted matches and composer |
| [BotStore.swift](Apps/Shared/BotStore.swift) | Selection, independent drafts, bounded paging, search cancellation and stale input protection |
| [BotFollowUp.swift](Packages/ProactiveKit/Sources/ProactiveDomain/BotFollowUp.swift) | Local time parsing, opt-in offers, change-only briefs and permitted reminder actions |
| [BotArchive.swift](Packages/ProactiveKit/Sources/ProactiveDomain/BotArchive.swift) | Schema, ordered messages, per-bot queries, atomic turns and one-time migration |
| [BotDatabase.swift](Packages/ProactiveKit/Sources/ProactiveDomain/BotDatabase.swift) | Prepared statements and transactions over Apple's built-in SQLite |
| [BotReply.swift](Packages/ProactiveKit/Sources/ProactiveDomain/BotReply.swift) | Local rules for identity, explicit notes, topic recall, dates, owner changes and questions about previous messages |

On Mac the archive lives in `~/Library/Application Support/dev.miniloop.proactive/bots-v1.sqlite`. The first run reads the previously saved main conversation from `office-v1.json` if there were interactions beyond the scripted walkthrough. It preserves the original files. There is no historical recovery for messages already discarded by older clients. The web preview has its own storage per browser origin. SQLite adds follow-up state and ordered brief references on demand. The connected check uses an isolated [Router](../proactive-router/README.md) and a temporary archive. It never sends the existing local history to the service. The optional model path requires explicit configuration. The UI checks use synthetic keys, isolated workspaces and simulated model replies.

See the [0.4.11 verification record](../docs/audits/proactive-find-2026-12-30.md) and [initial bot scenarios](../docs/audits/proactive-bots-2026-12-29.md).
