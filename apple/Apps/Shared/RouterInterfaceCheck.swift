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
            try space.create("Atlas review")
            try await waitFor("create") { !space.transmitting && space.current.id != original }
            let atlas = space.current.id
            @MainActor func say(_ text: String) async throws {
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
                guard let watch = space.controls.values.joined().first(where: { $0.label.hasPrefix("Watching ") })
                else { throw BotError.storage }
                try await capture("watch")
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
            reopened.chooseProvider("inherit")
            try await waitFor("return to workspace default") {
                !reopened.transmitting && reopened.provider == "inherit" && reopened.effectiveProvider == "local"
            }
            let removed = try settings.apply(.removeKey(provider: "openai"), to: updated)
            guard removed.configured.isEmpty, reopened.messages.filter({ $0.modelInfo != nil }).count == 1
            else { throw BotError.storage }
            print("PASS native model settings, private key removal, provider selection, streamed reply, interleaved local question, usage, draft and stop")
            exit(EXIT_SUCCESS)
        } catch {
            print("Router interface check failed: \(error.localizedDescription)")
            exit(1)
        }
    }
}
#endif
