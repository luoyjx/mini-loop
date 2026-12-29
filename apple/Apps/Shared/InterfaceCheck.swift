#if os(macOS) && DEBUG
import AppKit
import ProactiveDomain

// Launch a debug build with --ui-check. The app uses a temporary workspace.
@MainActor
func runInterfaceCheck(_ space: Workspace) {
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
            main.setContentSize(NSSize(width: 1200, height: 800))
            @MainActor func capture(_ name: String, sheet: Bool = false) async throws {
                try await Task.sleep(for: .milliseconds(480))
                let window = sheet ? main.attachedSheet : main
                guard let view = window?.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)
                else { throw CocoaError(.fileReadUnknown) }
                view.cacheDisplay(in: view.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])?.write(to: destination.appendingPathComponent(name + ".png"))
                print("Captured \(name)")
            }
            try await capture("mac")
            let initialCount = space.state.messages.count
            space.draft = "东京机票进展怎么样"
            space.send(space.draft)
            precondition(space.draft.isEmpty && space.state.messages.count == initialCount + 2)
            precondition(space.state.messages.last?.user == false)
            try await capture("reply")
            space.update(.reset)
            space.go(.chat)
            precondition(InputForm.budget("¥1,700") == 1700 && InputForm.budget(" ￥1，700 元 ") == 1700)
            for invalid in ["99", "100000", "12,34", "¥", "1,700.50", "-1700"] {
                precondition(InputForm.budget(invalid) == nil)
            }
            space.go(.chat, thread: "brief")
            precondition(space.current?.id == "brief")
            space.go(.chat)
            precondition(space.current?.id == "fare")
            space.setPaused("fare", true)
            precondition(space.trackingCount == 2 && space.current?.paused == true)
            try await capture("paused")
            space.setPaused("fare", false)
            space.setMuted("fare", true)
            precondition(space.current?.muted == true && space.trackingCount == 3)
            space.setMuted("fare", false)
            let target = space.current?.log.last?.id
            space.panel = .history("fare", target)
            precondition(space.toast == nil)
            try await capture("history", sheet: true)
            space.panel = nil
            space.update(.reset)
            space.go(.chat)
            space.showInspector = false
            try await capture("collapsed")
            space.showInspector = true
            main.appearance = NSAppearance(named: .darkAqua)
            try await capture("dark")
            main.appearance = nil
            main.setContentSize(NSSize(width: 860, height: 620))
            try await capture("narrow")
            main.setContentSize(NSSize(width: 1200, height: 800))
            print("PASS: navigation, history, budget, pause and mute feedback")
            if CommandLine.arguments.contains("--phone-preview") {
                space.panel = .phone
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
                let (_, unavailable) = try await http.data(from: address.deletingLastPathComponent().appendingPathComponent("workspace-v1.json"))
                precondition((unavailable as? HTTPURLResponse)?.statusCode == 404)
                let base = address.deletingLastPathComponent()
                let bundled = Bundle.main.resourceURL!.appendingPathComponent("Phone")
                let names = try fm.contentsOfDirectory(atPath: bundled.path)
                precondition(names.count == 13)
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
                print("PASS: loopback preview, 13 static assets, POST rejection and private snapshot exclusion")
            }
            space.panel = .task("fare")
            try await capture("task", sheet: true)
            space.panel = .budget
            try await capture("budget", sheet: true)
            space.panel = nil
            space.changeBudget(1700)
            precondition(space.toast?.kind == .success && space.current?.limit == 1700)
            let before = space.state.messages.count
            space.run("fare", advance: true)
            precondition(space.state.messages.count == before)
            space.run("fare", advance: true)
            precondition(space.state.messages.last?.price == 1660)
            space.toast = nil
            try await capture("new-price")
            space.run("meeting", advance: true)
            space.update(.answer("视觉方向"))
            space.panel = .review
            try await capture("review", sheet: true)
            space.reviewDraft(approve: true)
            precondition(space.state.outbox.count == 1 && space.page == .files && space.toast?.kind == .success)
            try await capture("files")
            space.go(.chat)
            space.send("每天 9 点帮我跟进客户验收")
            if let last = space.state.messages.last, last.kind == .suggest {
                space.update(.confirm(last.id, last.hour))
            }
            guard let custom = space.state.tasks.last, space.state.tasks.count == 4 else {
                throw CocoaError(.validationMissingMandatoryProperty)
            }
            space.update(.clue(custom.id, "验收时间提前"))
            space.run(custom.id, advance: true)
            space.go(.chat, thread: custom.id)
            try await capture("custom")
            space.draft = "继续验收"
            space.go(.chat)
            precondition(space.draft.isEmpty)
            space.go(.chat, thread: custom.id)
            precondition(space.draft == "继续验收")
            space.send("东京机票进度怎么样")
            precondition(space.thread == "fare" && space.draft.isEmpty)
            precondition(space.storageWarning == nil)
            let folder = destination.appendingPathComponent("test")
            let local = Workspace(folder: folder)
            local.update(.create("存档检查", 14))
            precondition(Workspace(folder: folder).state == local.state)
            let file = folder.appendingPathComponent("dev.miniloop.proactive/workspace-v1.json")
            let damaged = Data("{".utf8)
            try damaged.write(to: file)
            let recovery = Workspace(folder: folder)
            precondition(recovery.storageWarning != nil)
            recovery.update(.reset)
            recovery.setPaused("fare", true)
            precondition(recovery.toast?.kind == .warning)
            let original = try Data(contentsOf: file)
            precondition(original == damaged)
            print("PASS: workspace persistence, recovery and interface flow")
            NSApp.terminate(nil)
        } catch {
            print("Interface check failed: \(error)")
            exit(1)
        }
    }
}
#endif
