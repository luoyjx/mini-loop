#if os(macOS) && DEBUG
import AppKit
import ProactiveDomain
import WebKit

/// The test host supplies a new isolated Router and a temporary setup file.
@MainActor
func runRouterCheck(_ local: BotStore) {
    Task {
        do {
            guard let path = ProcessInfo.processInfo.environment["PROACTIVE_ROUTER_TEST_FILE"] else {
                print("Expected PROACTIVE_ROUTER_TEST_FILE for an isolated Router")
                exit(1)
            }
            let file = URL(fileURLWithPath: path).resolvingSymlinksInPath()
            let live = URL.applicationSupportDirectory.appending(path: "dev.miniloop.proactive/Router/connection.json")
            let temp = FileManager.default.temporaryDirectory.resolvingSymlinksInPath()
            let fixture = file.deletingLastPathComponent()
            guard file != live.resolvingSymlinksInPath(), file.lastPathComponent == "connection.json",
                  fixture.deletingLastPathComponent().path == temp.path,
                  fixture.lastPathComponent.hasPrefix("router-check-") else { throw BotError.input }
            let client = try WorkspaceRouter.onMac(file: file)
            let destination = FileManager.default.temporaryDirectory.appendingPathComponent("Router-Check-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: destination, withIntermediateDirectories: true)
            print("Screenshots: \(destination.path)")
            @MainActor func waitFor(_ label: String, _ ready: () -> Bool) async throws {
                for _ in 0..<150 {
                    if ready() { return }
                    try await Task.sleep(for: .milliseconds(80))
                }
                print("Timeout: \(label)")
                throw BotError.storage
            }
            try await waitFor("window") { NSApp.windows.contains(where: { $0.isVisible && $0.canBecomeMain }) }
            guard let window = NSApp.windows.first(where: { $0.isVisible && $0.canBecomeMain }) else {
                throw BotError.storage
            }
            window.setContentSize(NSSize(width: 1050, height: 735))
            @MainActor func capture(_ name: String) async throws {
                try await Task.sleep(for: .milliseconds(520))
                guard let view = (window.attachedSheet ?? window).contentView,
                      let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { throw BotError.storage }
                view.cacheDisplay(in: view.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])?.write(to: destination.appendingPathComponent(name + ".png"))
                print("Captured \(name)")
            }
            local.updateDraft("Only on my Mac", for: local.current.id)
            local.connectionOpen = true
            try await capture("connect")
            try await local.connect(client)
            guard let space = local.connected, space.draft.isEmpty, space.bots.count == 1 else { throw BotError.storage }
            let original = space.current.id
            try await capture("router-welcome")
            space.openFind()
            space.find("What can you do?", in: original)
            try await waitFor("connected greeting") { space.findSelection == 1 }
            try await capture("welcome-find")
            space.closeFind()
            try space.create("Atlas review")
            try await waitFor("create") { !space.transmitting && space.current.id != original }
            let atlas = space.current.id
            @MainActor func say(_ text: String) async throws {
                guard let space = local.connected, space.current.id == atlas else { throw BotError.storage }
                space.updateDraft(text, for: atlas)
                space.send(to: atlas)
                try await waitFor("send") { !space.transmitting }
                guard space.commandIssue == nil, space.draft.isEmpty else { throw BotError.storage }
            }
            try await say("Remember that Maya owns Atlas.")
            try await say("Prepare a brief on Atlas")
            try await say("Who owns Atlas?")
            guard space.messages.contains(where: { !$0.isUser && $0.text == "Maya owns Atlas." })
            else { throw BotError.storage }
            try await waitFor("specialist receipt") {
                space.controls.values.joined().contains { $0.label.hasPrefix("Completed") }
            }
            guard space.messages.filter({ $0.isUser }).count == 3, space.messages.contains(where: { $0.receipt?.botID == atlas }) else { throw BotError.storage }
            try await capture("specialist")
            space.openFind()
            space.find("Maya", in: atlas)
            try await waitFor("find") { space.findCount > 0 }
            space.closeFind()
            try await say("Brief me on Atlas")
            guard let brief = space.messages.last, let source = brief.sources.first else { throw BotError.storage }
            space.toggleSource(for: brief)
            space.viewInChat(source, from: brief)
            guard let visit = space.sourceVisit else { throw BotError.storage }
            space.backToAnswer(visit)
            try await capture("sources")
            print("PASS native connected chat, active specialist, follow-on turn, search, citations and return")

            if let sourceID = space.sources.first {
                try await say("Watch \(sourceID)")
                try await waitFor("read-only source") {
                    space.controls.values.joined().contains { $0.label.hasPrefix("Watching ") }
                }
                try await capture("watch")
                try await say("Alert me when Atlas is below $1,800.")
                try await waitFor("qualifying price") {
                    space.messages.contains(where: { !$0.isUser && $0.text.contains("Atlas is now $1,750") })
                }
                guard let alert = space.controls.values.joined().first(where: {
                    $0.actions.contains(where: { $0.key == "priceCancel" })
                }) else { throw BotError.storage }
                try await capture("price")
                space.act("priceCancel", on: alert, in: atlas)
                try await waitFor("cancel price alert") {
                    !space.transmitting && space.controls.values.joined().contains {
                        $0.id == alert.id && $0.actions.isEmpty
                    }
                }
                guard space.messages.filter({ $0.text.contains("Atlas is now $1,750") }).count == 1 else {
                    throw BotError.storage
                }
                print("PASS watched file price alert, evidence and explicit cancellation")
                guard let watch = space.controls.values.joined().first(where: { $0.label.hasPrefix("Watching ") })
                else { throw BotError.storage }
                space.act("stop", on: watch, in: atlas)
                try await waitFor("stop") {
                    !space.transmitting && space.controls.values.joined().contains { $0.id == watch.id && $0.label == "Stopped" }
                }
                print("PASS native source connect and stop")
            }
            guard let grants = space.projectFiles, try grants.entries().isEmpty else { throw BotError.storage }
            let legal = fixture.appending(path: "Legal.md")
            try Data("# Legal notes\n\n- [ ] Review the project terms.".utf8)
                .write(to: legal, options: .withoutOverwriting)
            guard let granted = try grants.add(legal, as: "Legal", reserved: space.sources).first else {
                throw BotError.storage
            }
            try await waitFor("project grant") { space.sources.contains("Legal") }
            space.connectionOpen = true
            try await capture("project-files")
            space.connectionOpen = false
            try await waitFor("close grant list") { window.attachedSheet == nil }
            try await say("Watch Legal")
            try await waitFor("read granted file") {
                space.controls.values.joined().contains { $0.label.hasPrefix("Watching Legal") }
            }
            _ = try grants.remove(granted)
            try await waitFor("revoke project grant") {
                !space.sources.contains("Legal") && space.messages.contains { $0.text.hasPrefix("Legal access was removed") }
            }
            guard space.sources.contains("Atlas"), FileManager.default.fileExists(atPath: legal.path)
            else { throw BotError.storage }
            print("PASS private project file grant, explicit Watch, revoke and preserve configured source")
            try await say("Remind me in 1 second to ask Legal.")
            guard let pending = space.pendingReminders.first else { throw BotError.storage }
            space.updateDraft("Ask Maya after lunch", for: atlas)
            try space.rename(atlas, to: "Atlas launch")
            try await waitFor("rename") { !space.transmitting && space.current.name == "Atlas launch" }
            guard let primary = space.bots.first(where: { $0.id == original }) else { throw BotError.storage }
            space.open(primary)
            space.updateDraft("Other chat", for: original)
            try await waitFor("arrival in another bot") { space.arrived.contains(atlas) }
            guard space.current.id == original, space.draft == "Other chat",
                  let project = space.bots.first(where: { $0.id == atlas }) else { throw BotError.storage }
            space.open(project)
            guard space.draft == "Ask Maya after lunch", space.pendingReminders.isEmpty,
                  let due = space.followUps.values.first(where: { $0.id == pending.id && $0.state == .delivered })
            else { throw BotError.storage }
            space.act(.cancel, on: pending)
            guard !space.transmitting else { throw BotError.storage }
            try await capture("due")
            space.act(.done, on: due)
            try await waitFor("complete") { !space.transmitting && space.followUps[due.messageID]?.state == .done }
            space.disconnect()
            guard local.connected == nil, local.draft == "Only on my Mac", local.bots.count == 1 else { throw BotError.storage }
            try await local.connect(client)
            guard let reopened = local.connected, reopened.current.id == atlas,
                  reopened.draft == "Ask Maya after lunch", reopened.followUps[due.messageID]?.state == .done,
                  reopened.messages.filter({ $0.text.hasPrefix("Reminder:") }).count == 1 else { throw BotError.storage }
            print("PASS remote-only delivery, rename, old control, independent drafts, switch and reconnect")
            reopened.routerPreviewOpen = true
            @MainActor func connectedPage(in view: NSView?) -> WKWebView? {
                if let page = view as? WKWebView, page.identifier?.rawValue == "RouterPreviewLoaded" { return page }
                for child in view?.subviews ?? [] {
                    if let page = connectedPage(in: child) { return page }
                }
                return nil
            }
            try await waitFor("embedded Router page") { connectedPage(in: window.attachedSheet?.contentView) != nil }
            guard let page = connectedPage(in: window.attachedSheet?.contentView) else { throw BotError.storage }
            let loaded = """
                !location.hash && document.querySelector('#router-login').hidden &&
                document.querySelector('#title').textContent === 'Atlas launch' &&
                document.querySelector('#log').textContent.includes('Reminder: ask Legal.') &&
                document.querySelector('#log').textContent.includes('Maya owns Atlas.') &&
                document.querySelector('#composer textarea').value === ''
                """
            for _ in 0..<60 {
                if try await page.evaluateJavaScript(loaded) as? Bool == true { break }
                try await Task.sleep(for: .milliseconds(100))
            }
            guard try await page.evaluateJavaScript(loaded) as? Bool == true else {
                print("Embedded Router page did not load the connected conversation")
                throw BotError.storage
            }
            let config = WKSnapshotConfiguration()
            config.afterScreenUpdates = true
            let image = try await page.takeSnapshot(configuration: config)
            guard let tiff = image.tiffRepresentation, let bitmap = NSBitmapImageRep(data: tiff),
                  let png = bitmap.representation(using: .png, properties: [:]) else { throw BotError.storage }
            try png.write(to: destination.appendingPathComponent("phone.png"))
            print("PASS authenticated embedded WKWebView, token fragment cleared, same bot, history and separate draft")
            reopened.routerPreviewOpen = false
            try await waitFor("close preview") { window.attachedSheet == nil }
            guard let settings = reopened.modelSettings, reopened.models?.providers.count == 6,
                  reopened.effectiveProvider == "local" else { throw BotError.storage }
            let withKey = try settings.apply(.setKey(provider: "openai", key: "fake-test-native"), to: settings.read())
            let updated = try settings.apply(.defaults(provider: "local", dailyBudgetUSD: 0.5,
                                                       maxOutputTokens: 320), to: withKey)
            try await waitFor("load private settings") {
                reopened.models?.providers.contains(where: { $0.configured && $0.id == "openai" }) == true
            }
            reopened.chooseProvider("openai")
            try await waitFor("select provider") { !reopened.transmitting && reopened.effectiveProvider == "openai" }
            let originalQuestion = "Draft a short launch date check-in for Maya."
            reopened.updateDraft(originalQuestion, for: atlas)
            reopened.send(to: atlas)
            try await waitFor("model stream") {
                !reopened.transmitting && reopened.partialReplies.values.contains(where: { $0.hasPrefix("Hi Maya") })
            }
            reopened.updateDraft("Follow up on Monday", for: atlas)
            try await capture("model-stream")
            reopened.updateDraft("Who owns Atlas?", for: atlas)
            reopened.send(to: atlas)
            try await waitFor("local question during stream") {
                !reopened.transmitting && reopened.messages.last?.text == "Maya owns Atlas."
            }
            reopened.updateDraft("Follow up on Monday", for: atlas)
            try Data().write(to: fixture.appending(path: "finish-reply"), options: .withoutOverwriting)
            try await waitFor("final model answer") {
                reopened.partialReplies.isEmpty && reopened.messages.last?.modelInfo?.provider == "openai"
            }
            guard reopened.messages.last?.text.hasSuffix("Friday’s review?") == true,
                  reopened.messages.last?.inReplyToText == originalQuestion,
                  reopened.draft == "Follow up on Monday", reopened.models?.usage.requests == 1,
                  reopened.models?.usage.outputTokens == 18 else { throw BotError.storage }
            try await capture("model-answer")
            reopened.modelOptionsOpen = true
            reopened.connectionOpen = true
            try await capture("models")
            reopened.connectionOpen = false
            try await waitFor("close settings") { window.attachedSheet == nil }
            reopened.updateDraft("Draft another check-in for Maya.", for: atlas)
            reopened.send(to: atlas)
            try await waitFor("second model stream") { !reopened.transmitting && !reopened.partialReplies.isEmpty }
            guard let active = reopened.controls.values.joined().first(where: \.isStreaming)
            else { throw BotError.storage }
            reopened.act("stopReply", on: active, in: atlas)
            try await waitFor("cancel stream") {
                !reopened.transmitting && reopened.partialReplies.isEmpty &&
                    !reopened.controls.values.joined().contains(where: \.isStreaming)
            }
            @MainActor func withAction(_ key: String) -> RouterControl? {
                reopened.controls.values.joined().first { row in row.actions.contains { $0.key == key } }
            }
            @MainActor func useAction(_ key: String) async throws {
                guard let row = withAction(key) else { throw BotError.storage }
                reopened.act(key, on: row, in: atlas)
                try await waitFor(key) { !reopened.transmitting }
                guard reopened.commandIssue == nil else { throw BotError.storage }
            }
            guard reopened.access == .owner, reopened.capabilities.isSuperset(of: ["routines", "memory", "delta"]),
                  reopened.incrementalCommands > 0 else { throw BotError.storage }
            try await say("Use Atlas notes once: Draft a short update for Maya.")
            guard withAction("shareOnce") != nil,
                  reopened.messages.last?.text.contains("Maya owns Atlas") == true,
                  reopened.messages.last?.text.contains("OpenAI") == true else { throw BotError.storage }
            try await capture("share-notes")
            try await useAction("cancelMemory")
            guard withAction("shareOnce") == nil, reopened.messages.last?.text == "Nothing shared." else {
                throw BotError.storage
            }
            print("PASS preview selected notes and decline one-time sharing without another provider request")
            reopened.chooseProvider("inherit")
            try await waitFor("return to workspace default") {
                !reopened.transmitting && reopened.provider == "inherit" && reopened.effectiveProvider == "local"
            }
            let removed = try settings.apply(.removeKey(provider: "openai"), to: updated)
            guard removed.configured.isEmpty, reopened.messages.filter({ $0.modelInfo != nil }).count == 1
            else { throw BotError.storage }
            print("PASS native model settings, private key removal, provider selection, streamed reply, interleaved local question, usage, draft and stop")
            try await say("Remember my tone preference is concise.")
            try await say("Actually, my tone preference is warm.")
            guard let changed = reopened.messages.last?.sources.first else { throw BotError.storage }
            try await say("What do you remember?")
            guard let notes = reopened.messages.last, notes.text.contains("warm"), !notes.text.contains("concise"),
                  notes.sources.contains(where: { $0.id == changed.id }) else { throw BotError.storage }
            try await capture("memory")
            try await useAction("forget\(changed.id - 1)")
            try await capture("forget")
            try await useAction("confirmForget")
            try await say("What do you remember?")
            guard let remaining = reopened.messages.last,
                  !remaining.text.contains("concise"), !remaining.text.contains("warm"),
                  remaining.text.contains("Maya owns Atlas") else { throw BotError.storage }
            print("PASS native memory correction, citations and confirmed removal without resurfacing the old value")
            try await say("Quiet hours from 6 PM to 8 AM.")
            try await say("Send me a morning brief every weekday at 8 AM.")
            guard let routine = withAction("routinePause") else { throw BotError.storage }
            try await capture("routine")
            try await useAction("routinePause")
            reopened.act("routineCancel", on: routine, in: atlas)
            guard !reopened.transmitting else { throw BotError.storage }
            try await useAction("routineResume")
            try await useAction("routineCancel")
            guard withAction("routinePause") == nil, withAction("routineResume") == nil else { throw BotError.storage }
            print("PASS native routine actions, pause and resume, stale controls and cancellation")
            guard let execution = reopened.execution,
                  let host = execution.hosts.first(where: { !$0.remote && execution.canDispatch(to: $0, for: atlas) })
            else { throw BotError.storage }
            let mail = RouterDispatch(hostID: host.id, kind: .email,
                                      instruction: "The launch moved to Friday.",
                                      to: "maya@example.org", subject: "Atlas launch")
            reopened.propose(mail, in: atlas)
            try await waitFor("proposal") { !reopened.transmitting && withAction("start")?.card != nil }
            try await capture("task-proposal")
            try await useAction("start")
            try await waitFor("return draft") { withAction("edit")?.card?.phase == "draft" }
            guard let editable = withAction("edit"), let card = editable.card, let result = card.resultMessageID,
                  !card.body.isEmpty, reopened.taskReferences[Int64(result) + 1] == editable,
                  withAction("review") == nil else { throw BotError.storage }
            reopened.showTask(editable)
            try await capture("task-draft")
            reopened.editTask("Can we meet Friday?", on: editable, in: atlas)
            try await waitFor("save draft") { !reopened.transmitting && withAction("edit")?.card?.body == "Can we meet Friday?" }
            try await useAction("handoff")
            guard let pendingCopy = withAction("resume"), pendingCopy.card?.phase == "handoff" else { throw BotError.storage }
            reopened.openTask(.textEdit(atlas, pendingCopy))
            try await capture("task-handoff")
            reopened.acceptCopy(pendingCopy, in: atlas)
            try await waitFor("local copy") {
                !reopened.transmitting && reopened.commandIssue == nil && reopened.taskCards.first?.card?.phase == "draft"
            }
            guard reopened.taskCards.first?.card?.body == "Can we meet Friday?" else { throw BotError.storage }
            print("PASS native owner handoff claim, private file check and receipt without launching TextEdit")
            reopened.act("keep", on: editable, in: atlas)
            guard !reopened.transmitting else { throw BotError.storage }
            try await useAction("keep")
            guard reopened.taskCards.first?.card?.phase == "kept" else { throw BotError.storage }
            print("PASS native task proposal, local worker, stable card and result link, stale edit and keep draft")
            try Data().write(to: fixture.appending(path: "load-test-mailbox"), options: .withoutOverwriting)
            try await waitFor("fixture mailbox") { reopened.execution?.mailFrom == "alex@example.com" }
            reopened.propose(RouterDispatch(hostID: host.id, kind: .email, instruction: "Please confirm Friday.",
                                           to: "maya@example.org", subject: "Atlas confirmation"), in: atlas)
            try await waitFor("mail proposal") { !reopened.transmitting && withAction("start")?.card != nil }
            try await useAction("start")
            try await waitFor("mail draft") { withAction("review")?.card?.body == "Please confirm Friday." }
            try await useAction("review")
            guard let review = withAction("send"), review.card?.canSend(at: Date()) == true,
                  review.card?.to == "maya@example.org", review.card?.from == "alex@example.com" else {
                throw BotError.storage
            }
            reopened.openTask(.send(atlas, review))
            try await capture("task-review")
            try await useAction("send")
            try await waitFor("mail accepted") { withAction("check")?.card?.phase == "accepted" }
            reopened.act("send", on: review, in: atlas)
            guard !reopened.transmitting else { throw BotError.storage }
            try await useAction("check")
            try await waitFor("mail receipt") {
                reopened.taskCards.first?.card?.phase == "sent" && reopened.taskCards.first?.card?.receipt != nil
            }
            try await capture("task-receipt")
            print("PASS native single-use approval, fixture acceptance, stale decision and sent-copy check")
            @MainActor func computerCheck() async throws {
                let before = reopened.draft
                let computers = reopened.computers
                guard let desktop = computers.first(where: { $0.kind == .desktop }),
                      let browser = computers.first(where: { $0.kind == .browser }),
                      let studio = computers.first(where: { $0.transport == .vnc }),
                      let snapshot = try await client.fetch() else { throw BotError.storage }
                let connection = client.computerClient(workspaceID: snapshot.workspaceID, botID: atlas)
                guard try await connection.open(browser).absoluteString == "https://example.org/browser",
                      try await connection.open(desktop).absoluteString == "https://example.org/desktop"
                else { throw BotError.storage }
                reopened.openComputers(for: atlas)
                guard let panel = reopened.computerSheet else { throw BotError.storage }
                try await capture("computer-picker")
                panel.select(desktop)
                try await capture("computer-web")
                panel.select(studio)
                guard !panel.control else { throw BotError.storage }
                try await capture("computer-review")
                panel.connect()
                try await waitFor("view-only desktop") { panel.image != nil }
                panel.send(.text("blocked"))
                guard !panel.sending, panel.display?.mode == .view else { throw BotError.storage }
                try await capture("computer-view")
                panel.stop()
                guard panel.image == nil, panel.display == nil else { throw BotError.storage }
                try await Task.sleep(for: .milliseconds(280))
                panel.control = true
                panel.connect()
                try await waitFor("control desktop") { panel.image != nil }
                guard let initial = panel.image, let live = panel.display, live.mode == .control,
                      let point = live.pixel(at: CGPoint(x: 353, y: 16), in: CGSize(width: 400, height: 240))
                else { throw BotError.storage }
                panel.send(.pointer(.click, x: point.x, y: point.y))
                try await waitFor("remote click") { !panel.sending && panel.image != nil && panel.image !== initial }
                try await capture("computer-control")
                panel.send(.text("A"))
                try await waitFor("text") { !panel.sending && panel.image != nil }
                try await Task.sleep(for: .milliseconds(40))
                panel.send(.key(.enter))
                try await waitFor("key") { !panel.sending && panel.image != nil }
                reopened.closeComputers()
                guard panel.image == nil, panel.display == nil, reopened.draft == before else { throw BotError.storage }
                try await Task.sleep(for: .milliseconds(300))
                do {
                    _ = try await connection.frame(live)
                    throw BotError.storage
                } catch WorkspaceError.stale {}
                print("PASS native browser and cloud destinations verified without launching an external browser")
                print("PASS VNC view, control, updated pixels, pointer, keyboard, disconnect and preserved draft")
            }
            try await computerCheck()
            reopened.disconnect()

            @MainActor func recoveryCheck() async throws {
                let writerClient = try WorkspaceRouter.onMac(file: fixture.appending(path: "writer.json"))
                try await local.connect(writerClient)
                guard let writer = local.connected, writer.access == .chat else { throw BotError.storage }
                // The fixture damages only this create response. A full read must
                // preserve its selection without repeating the command.
                try writer.create("Recovery")
                try await waitFor("delta repair") { !writer.transmitting && writer.current.name == "Recovery" }
                guard writer.bots.filter({ $0.name == "Recovery" }).count == 1 else { throw BotError.storage }
                let recoveryID = writer.current.id
                writer.updateDraft("Test a denied operation.", for: recoveryID)
                writer.send(to: recoveryID)
                try await waitFor("operation declined") { !writer.transmitting }
                guard writer.commandIssue == "This operation is unavailable.", writer.access == .chat,
                      writer.canSend, writer.syncIssue == nil else { throw BotError.storage }
                print("PASS single-action denial keeps chat access")
                let unconfirmed = "Remember that Lee owns Recovery."
                writer.updateDraft(unconfirmed, for: recoveryID)
                writer.send(to: recoveryID)
                try await waitFor("lost receipt") { !writer.transmitting && writer.syncIssue != nil }
                guard writer.draft == unconfirmed, !writer.canSend, writer.unconfirmedProvider == "local"
                else { throw BotError.storage }
                try await capture("disconnected")
                try Data().write(to: fixture.appending(path: "restore"), options: .withoutOverwriting)
                try await waitFor("receipt recovered") {
                    writer.incrementalPolls > 0 && writer.syncIssue == nil && writer.unconfirmedProvider == nil
                }
                guard writer.draft.isEmpty, writer.messages.filter({ $0.isUser && $0.text == unconfirmed }).count == 1
                else { throw BotError.storage }
                print("PASS native incremental command and poll, damaged delta repair and lost response without resending")
                writer.updateDraft("Keep my next question", for: recoveryID)
                writer.disconnect()

                let readerClient = try WorkspaceRouter.onMac(file: fixture.appending(path: "reader.json"))
                try await local.connect(readerClient)
                guard let reader = local.connected, reader.readOnly, !reader.canSend,
                      reader.current.id == recoveryID, reader.draft.isEmpty else { throw BotError.storage }
                try reader.create("Should never appear")
                guard !reader.transmitting else { throw BotError.storage }
                try await capture("read-only")
                try Data().write(to: fixture.appending(path: "revoke-reader"), options: .withoutOverwriting)
                try await waitFor("revoked device") { local.connected == nil }
                guard local.draft == "Only on my Mac" else { throw BotError.storage }
                try await local.connect(writerClient)
                guard let restored = local.connected, restored.current.id == recoveryID,
                      restored.draft == "Keep my next question", restored.canSend else { throw BotError.storage }
                restored.disconnect()
                print("PASS native read-only device, independent revocation and same-workspace draft recovery")
            }
            try await recoveryCheck()
            exit(EXIT_SUCCESS)
        } catch {
            print("Router interface check failed: \(error.localizedDescription)")
            exit(1)
        }
    }
}
#endif
