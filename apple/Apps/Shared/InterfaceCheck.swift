#if os(macOS) && DEBUG
import AppKit
import ProactiveDomain

// Launch a debug build with --ui-check. The app uses a temporary workspace.
@MainActor
func runInterfaceCheck(_ space: InboxStore) {
    Task {
        let fm = FileManager.default
        let destination = fm.temporaryDirectory.appendingPathComponent("Proactive-Check-\(UUID().uuidString)")
        do {
            try fm.createDirectory(at: destination, withIntermediateDirectories: true)
            print("Screenshots: \(destination.path)")
            try await Task.sleep(for: .milliseconds(800))
            guard let main = NSApp.windows.first(where: { $0.isVisible && $0.canBecomeMain }) else {
                throw CocoaError(.fileReadUnknown)
            }
            main.setContentSize(NSSize(width: 1280, height: 820))
            @MainActor func capture(_ name: String, sheet: Bool = false) async throws {
                try await Task.sleep(for: .milliseconds(480))
                let window = sheet ? main.attachedSheet : main
                guard let view = window?.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)
                else { throw CocoaError(.fileReadUnknown) }
                view.cacheDisplay(in: view.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])?.write(to: destination.appendingPathComponent(name + ".png"))
                print("Captured \(name)")
            }
            guard space.destination == .chat, space.chat?.messages.last?.offer == .pending else { throw InboxError.invalid }
            try await capture("chat")
            space.panel = .reminder
            try await capture("reminder", sheet: true)
            space.panel = .delegate
            try await capture("delegate", sheet: true)
            space.panel = nil
            guard await space.submit(.init(.acceptHelp, "offer-launch", revision: space.inbox.revision)),
                  let localJob = space.chat?.running.first, !space.busy else { throw InboxError.invalid }
            guard await space.submit(.init(.cancelJob, localJob.id, revision: space.inbox.revision)),
                  space.chat?.running.isEmpty == true else { throw InboxError.invalid }
            space.advanceLocal(at: Date.now.addingTimeInterval(95))
            precondition(space.chat?.messages.last?.id == "offer-launch-qa-followup")
            space.reset()
            space.toast = nil
            space.destination = .inbox
            try await capture("mac")
            guard let item = space.current, item.id == "launch" else { throw InboxError.invalid }
            space.panel = .sources(item)
            try await capture("sources", sheet: true)
            space.panel = .review(item, space.inbox.revision)
            try await capture("review", sheet: true)
            space.panel = nil
            @MainActor func issue(_ kind: InboxCommand.Kind, _ target: String = "launch", text: String? = nil,
                                  enabled: Bool? = nil) async throws {
                let command = InboxCommand(kind, target, revision: space.inbox.revision, text: text, enabled: enabled)
                guard await space.submit(command) else { throw InboxError.invalid }
                space.toast = nil
            }
            try await issue(.reply, text: "What changed on GitHub?")
            precondition(space.current?.messages.last?.role == .router)
            try await capture("reply")
            try await issue(.snooze)
            precondition(space.filter == .snoozed && space.current?.status == .snoozed)
            try await issue(.resume)
            try await issue(.approve, text: "Wait for checkout checks.")
            precondition(space.current?.messages.last?.role == .receipt && space.current?.status == .done)
            try await capture("receipt")
            space.destination = .connectors
            try await issue(.connector, "drive", enabled: false)
            precondition(!space.inbox.available("renewals"))
            try await capture("connectors")
            space.destination = .workflows
            try await capture("workflows")
            space.reset()
            space.toast = nil
            main.setContentSize(NSSize(width: 860, height: 620))
            try await capture("compact")
            main.setContentSize(NSSize(width: 1280, height: 820))
            main.appearance = NSAppearance(named: .darkAqua)
            try await capture("dark")
            main.appearance = NSAppearance(named: .aqua)
            space.panel = .router
            try await capture("router", sheet: true)
            space.panel = nil
            if CommandLine.arguments.contains("--router-check") {
                guard let port = UInt16(ProcessInfo.processInfo.environment["PROACTIVE_TEST_PORT"] ?? "")
                else { throw InboxError.invalid }
                let client = try RouterClient(address: "http://127.0.0.1:\(port)")
                try await space.connect(client)
                guard space.inbox.sandbox else { throw InboxError.invalid }
                space.toast = nil
                let initial = space.inbox.revision
                let stale = InboxCommand(.approve, "launch", revision: initial, text: "Outdated")
                try await issue(.refresh, "release")
                precondition(space.current?.sources.contains(where: { $0.id == "launch-qa-followup" }) == true)
                let accepted = await space.submit(stale)
                precondition(!accepted && space.current?.status == .review)
                space.toast = nil
                space.destination = .chat
                try await capture("signal")
                try await issue(.acceptHelp, "offer-launch-qa-followup")
                guard let job = space.chat?.running.first, !space.busy else { throw InboxError.invalid }
                try await issue(.chat, "main", text: "When is the board meeting?")
                guard space.chat?.messages.last?.text.contains("1 PM PT") == true,
                      space.chat?.running.first?.id == job.id else { throw InboxError.invalid }
                try await capture("working")
                let timer = InboxCommand(.schedule, "main", revision: space.inbox.revision,
                                         text: "Review launch notes", dueAt: Int(Date.now.timeIntervalSince1970) + 3)
                guard await space.submit(timer) else { throw InboxError.invalid }
                space.panel = .activity
                try await capture("activity", sheet: true)
                space.panel = nil
                for _ in 0..<36 {
                    try await Task.sleep(for: .milliseconds(500))
                    await space.sync()
                    if space.chat?.running.isEmpty == true && space.chat?.scheduled.isEmpty == true { break }
                }
                guard let messages = space.chat?.messages,
                      messages.filter({ $0.role == .reminder && $0.reminderID == timer.id }).count == 1,
                      messages.filter({ $0.role == .result && $0.jobID == job.id }).count == 1,
                      space.current?.status == .review else { throw InboxError.invalid }
                try await capture("report")
                print("PASS: independent agent, concurrent conversation, reminder and specialist result")
                space.destination = .inbox
                try await issue(.reply, text: "Why now?")
                try await issue(.approve, text: "Check with QA before Friday.")
                guard space.current?.messages.last?.role == .receipt else { throw InboxError.invalid }
                try await capture("mcp")
                space.disconnect()
                space.toast = nil
                precondition(space.current?.status == .review)
                print("PASS: Router sync, MCP update and receipt, sample isolation")
            }
            if CommandLine.arguments.contains("--phone-preview") {
                space.preview.start()
                space.panel = .preview
                try await Task.sleep(for: .milliseconds(900))
                try await capture("phone", sheet: true)
                guard let address = space.preview.url else {
                    print(space.preview.error ?? "No LAN listener")
                    throw CocoaError(.fileReadUnknown)
                }
                print("Preview URL \(address)")
                let config = URLSessionConfiguration.ephemeral
                config.timeoutIntervalForRequest = 4
                let http = URLSession(configuration: config)
                let (data, _) = try await http.data(from: address)
                precondition(String(decoding: data, as: UTF8.self).contains("Proactive"))
                let (_, unavailable) = try await http.data(from: address.deletingLastPathComponent().appendingPathComponent("office-v1.json"))
                precondition((unavailable as? HTTPURLResponse)?.statusCode == 404)
                let base = address.deletingLastPathComponent()
                let bundled = Bundle.main.resourceURL!.appendingPathComponent("Phone")
                let names = try fm.contentsOfDirectory(atPath: bundled.path)
                precondition(names.count == 7)
                for name in names {
                    let expected = try Data(contentsOf: bundled.appendingPathComponent(name))
                    let (loaded, response) = try await http.data(from: base.appendingPathComponent(name))
                    precondition((response as? HTTPURLResponse)?.statusCode == 200 && loaded == expected)
                }
                var request = URLRequest(url: address)
                request.httpMethod = "POST"
                let (_, refused) = try await http.data(for: request)
                precondition((refused as? HTTPURLResponse)?.statusCode == 405)
                space.preview.stop()
                try await capture("offline", sheet: true)
                print("PASS: loopback preview, 7 static assets, POST rejection and private snapshot exclusion")
            }
            space.panel = nil
            try await Task.sleep(for: .milliseconds(450))
            let folder = destination.appendingPathComponent("restore")
            let local = InboxStore(directory: folder, sample: space.inbox)
            let saved = await local.submit(InboxCommand(.snooze, "launch", revision: local.inbox.revision))
            precondition(saved && local.storageWarning == nil)
            let reopened = InboxStore(directory: folder, sample: space.inbox)
            precondition(reopened.inbox.thread("launch")?.status == .snoozed)
            let file = folder.appendingPathComponent("office-v1.json")
            let damaged = Data("{".utf8)
            try damaged.write(to: file)
            let fallback = InboxStore(directory: folder, sample: space.inbox)
            fallback.reset()
            let original = try Data(contentsOf: file)
            precondition(fallback.storageWarning != nil && original == damaged)
            print("PASS: inbox interactions, sample persistence and recovery")
            exit(EXIT_SUCCESS)
        } catch {
            print("Interface check failed: \(error)")
            exit(1)
        }
    }
}
#endif
