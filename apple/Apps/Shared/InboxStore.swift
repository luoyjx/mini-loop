import SwiftUI
import ProactiveDomain

enum Destination: String, CaseIterable, Identifiable {
    case chat = "Chat", inbox = "Inbox", workflows = "Workflows", connectors = "Connectors"
    var id: String { rawValue }
    var symbol: String {
        switch self {
        case .chat: "bubble.left.and.bubble.right"
        case .inbox: "tray"
        case .workflows: "point.3.connected.trianglepath.dotted"
        case .connectors: "square.grid.2x2"
        }
    }
}

enum InboxFilter: String, CaseIterable, Identifiable {
    case open = "Open", review = "Review", snoozed = "Later", done = "Done"
    var id: String { rawValue }
    func includes(_ thread: WorkThread) -> Bool {
        switch self {
        case .open: [.review, .active].contains(thread.status)
        case .review: thread.status == .review
        case .snoozed: thread.status == .snoozed
        case .done: thread.status == .done
        }
    }
}

enum InboxPanel: Identifiable {
    case review(WorkThread, Int)
    case router, preview, reset, reminder, delegate, activity
    case sources(WorkThread)
    var id: String {
        switch self {
        case .review(let item, _): "review-" + item.id
        case .sources(let item): "sources-" + item.id
        case .reminder: "reminder"
        case .delegate: "delegate"
        case .activity: "activity"
        case .router: "router"
        case .preview: "preview"
        case .reset: "reset"
        }
    }
}

@MainActor @Observable
final class InboxStore {
    private let seed: Inbox
    private let file: URL
    private var offline: Inbox
    private(set) var inbox: Inbox
    private(set) var storageWarning: String?
    private(set) var session: RouterClient?
    private(set) var syncError: String?
    private(set) var busy = false
    private var fetching = false
    private var generation = 0
    var destination = Destination.chat {
        didSet { if destination == .chat { newChat = false } }
    }
    var draft = ""
    var newChat = false
    var active = true
    let alerts = LocalAlerts()
    private var nextCheck = Date.now.addingTimeInterval(90)
    var chat: AssistantChat? { inbox.assistant }
    var pages: [Destination] { Destination.allCases.filter { $0 != .chat || chat != nil } }
    var activityCount: Int { (chat?.running.count ?? 0) + (chat?.scheduled.count ?? 0) }
    var selection: String?
    private(set) var updates: Set<String> = []
    func read(_ id: String) { updates.remove(id) }
    var filter = InboxFilter.open
    var query = ""
    var searchFocus = false
    var panel: InboxPanel?
    var replies: [String: String] = [:]
    var toast: Notice?
    var showList = true
    var path: [String] = []
    @ObservationIgnored private var dismissal: Task<Void, Never>?
    #if os(macOS)
    let preview = PhonePreview()
    #endif

    init(directory: URL, sample: Inbox) {
        seed = sample
        file = directory.appendingPathComponent("office-v1.json")
        var initial = sample
        var warning: String?
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                                    attributes: [.posixPermissions: 0o700])
            if FileManager.default.fileExists(atPath: file.path) {
                initial = try Inbox.decode(Data(contentsOf: file), local: true)
            }
        } catch { warning = "Unable to open the saved sandbox. Changes will stay in memory." }
        storageWarning = warning
        initial = initial.addingSampleChat(from: sample)
        offline = initial
        inbox = initial
        selection = initial.threads.first(where: InboxFilter.open.includes)?.id
        if initial.assistant == nil { destination = .inbox }
        alerts.schedule(initial.assistant?.scheduled ?? [], replacing: true)
    }

    static func start() throws -> InboxStore {
        let directory = URL.applicationSupportDirectory.appendingPathComponent("dev.miniloop.proactive")
        #if DEBUG && os(macOS)
        let base = CommandLine.arguments.contains("--ui-check")
            ? FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString) : directory
        #else
        let base = directory
        #endif
        guard let sampleURL = Bundle.main.url(forResource: "work-sample", withExtension: "js") else {
            throw InboxError.invalid
        }
        return try InboxStore(directory: base, sample: Inbox.sample(Data(contentsOf: sampleURL)))
    }

    var visible: [WorkThread] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return inbox.threads.filter { item in
            guard filter.includes(item) else { return false }
            guard !term.isEmpty else { return true }
            let labels = [item.title, item.summary, item.action?.destination ?? "",
                          inbox.workflow(item.workflowID)?.name ?? ""]
            let words = item.sources.map { $0.title + " " + $0.excerpt + " " + $0.connectorID }
            return (labels + words + item.messages.map(\.text)).contains { $0.localizedCaseInsensitiveContains(term) }
        }
    }
    var current: WorkThread? {
        if let selection, let item = inbox.thread(selection) { return item }
        return visible.first
    }
    var mode: String { session == nil ? "Local sandbox" : (inbox.sandbox ? "Router sandbox" : "Connected") }
    var reviewCount: Int { inbox.threads.filter { $0.status == .review }.count }
    var canAct: Bool { !busy && syncError == nil }

    func open(_ item: WorkThread) {
        destination = .inbox
        selection = item.id
        #if os(iOS)
        path = [item.id]
        #endif
    }
    func matchFilter() {
        if !visible.contains(where: { $0.id == selection }) { selection = visible.first?.id }
    }
    func move(_ distance: Int) {
        let list = visible
        guard !list.isEmpty else { return }
        let i = list.firstIndex { $0.id == selection } ?? 0
        open(list[min(max(0, i + distance), list.count - 1)])
    }

    func notify(_ text: String, kind: Notice.Kind = .info) {
        dismissal?.cancel()
        toast = Notice(text: text, kind: kind)
        dismissal = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            if !Task.isCancelled { self?.toast = nil }
        }
    }

    private func replace(_ value: Inbox, using client: RouterClient?) {
        generation += 1
        inbox = value
        session = client
        replies.removeAll()
        updates.removeAll()
        syncError = nil
        path = []
        panel = nil
        filter = .open
        query = ""
        selection = visible.first?.id
        draft = ""
        newChat = false
        destination = value.assistant == nil ? .inbox : .chat
        nextCheck = .now.addingTimeInterval(90)
        alerts.schedule(value.assistant?.scheduled ?? [], replacing: true)
        showList = true
    }

    func connect(_ client: RouterClient) async throws {
        guard !busy else { throw InboxError.unavailable }
        busy = true
        defer { busy = false }
        let snapshot = try await client.fetch()
        try Task.checkCancellation()
        replace(snapshot, using: client)
        notify("Connected to " + snapshot.workspace, kind: .success)
    }

    func disconnect() {
        guard !busy else { return }
        replace(offline, using: nil)
        notify("Back in the local sandbox")
    }

    func advanceLocal(at date: Date = .now) {
        guard session == nil, !busy else { return }
        let observe = date >= nextCheck
        if observe { nextCheck = date.addingTimeInterval(90) }
        guard let next = inbox.advancingSample(at: Int(date.timeIntervalSince1970), observe: observe) else { return }
        save(next)
    }

    private func display(_ next: Inbox) {
        let previous = inbox.assistant?.messages ?? []
        inbox = next
        alerts.schedule(next.assistant?.scheduled ?? [])
        let arrivals = (next.assistant?.messages ?? []).filter { line in
            [.alert, .reminder, .result].contains(line.role) && !previous.contains(where: { $0.id == line.id })
        }
        for line in arrivals {
            if !active { alerts.announce(line) }
            if let thread = line.threadID, line.role == .alert { updates.insert(thread) }
        }
        if !arrivals.isEmpty, destination != .chat {
            newChat = true
            notify("You have a new message in Chat")
        }
    }

    private func save(_ next: Inbox) {
        display(next)
        offline = next
        guard storageWarning == nil else { return }
        do {
            let data = try JSONEncoder().encode(next)
            guard data.count <= Inbox.maxBytes else { throw InboxError.invalid }
            try data.write(to: file, options: [.atomic, .completeFileProtection])
        } catch { storageWarning = "Couldn't save the sandbox. Changes will stay in memory." }
    }
    func reset() {
        guard session == nil, !busy else { return }
        replace(seed, using: nil)
        save(seed)
        notify("Sample inbox restored")
    }

    private func accept(_ next: Inbox) throws {
        guard next.workspace == inbox.workspace, next.sandbox == inbox.sandbox,
              next.revision >= inbox.revision, next.revision != inbox.revision || next == inbox
        else { throw InboxError.stale }
        if next != inbox {
            if next.assistant == nil && destination == .chat { destination = .inbox }
            display(next)
            if let selection, next.thread(selection) == nil {
                path = []
                self.selection = visible.first?.id
            }
        }
        syncError = nil
    }

    func sync(manual: Bool = false) async {
        guard let session, !busy, !fetching else { return }
        fetching = true
        defer { fetching = false }
        let start = generation
        do {
            let next = try await session.fetch()
            guard start == generation, !Task.isCancelled else { return }
            let previous = inbox
            try accept(next)
            if next.revision > previous.revision {
                let old = Dictionary(uniqueKeysWithValues: previous.threads.map { ($0.id, $0) })
                let fresh = next.threads.filter { old[$0.id] != $0 }
                updates.formUnion(fresh.map(\.id))
                updates.formIntersection(next.threads.map(\.id))
                if fresh.count == 1, let item = fresh.first, destination != .chat {
                    notify("Updated · " + item.title)
                } else if fresh.count > 1 && destination != .chat {
                    notify("New activity from the Router")
                }
                matchFilter()
            } else if manual { notify("Inbox up to date") }
        } catch {
            if start == generation && !Task.isCancelled { syncError = error.localizedDescription }
        }
    }

    @discardableResult
    func submit(_ command: InboxCommand) async -> Bool {
        guard canAct else { return false }
        guard command.revision == inbox.revision else {
            notify(InboxError.stale.localizedDescription, kind: .warning)
            return false
        }
        busy = true
        generation += 1
        let priorMessage = chat?.messages.last?.id
        defer { busy = false }
        do {
            if let session {
                let next = try await session.fetch(command)
                guard next.revision > command.revision else { throw InboxError.uncertain }
                if [.approve, .decline].contains(command.kind) {
                    guard let original = inbox.thread(command.targetID), let proposal = original.action,
                          let updated = next.thread(command.targetID), updated.status == .done,
                          updated.action?.connectorID == proposal.connectorID,
                          updated.action?.destination == proposal.destination,
                          command.kind == .decline || updated.action?.body == command.text,
                          let receipt = updated.messages.last, receipt.role == .receipt,
                          !original.messages.contains(where: { $0.id == receipt.id })
                    else { throw InboxError.uncertain }
                }
                try accept(next)
            } else {
                save(try inbox.preview(command))
            }
            let id = command.targetID
            switch command.kind {
            case .schedule, .delegate:
                panel = nil
                destination = .chat
            case .chat, .cancelReminder, .cancelJob, .dismissHelp, .acceptHelp: break
            case .approve, .decline:
                panel = nil
                filter = .done
                query = ""
                selection = id
                notify("Decision recorded", kind: .success)
            case .snooze, .resume:
                filter = command.kind == .snooze ? .snoozed : .open
                selection = id
                notify(command.kind == .snooze ? "Moved to Later" : "Moved to Open")
            case .workflow, .connector: notify("Workspace updated", kind: .success)
            case .refresh:
                if let line = chat?.messages.last, line.role == .alert, line.id != priorMessage {
                    destination = .chat
                    toast = nil
                } else if let checked = inbox.threads.first(where: {
                    $0.workflowID == id && [.active, .review].contains($0.status)
                }) {
                    query = ""
                    filter = .open
                    open(checked)
                    notify("Workflow checked", kind: .success)
                } else { notify("No open threads for this workflow") }
            case .reply: break
            }
            return true
        } catch {
            if session != nil { syncError = error.localizedDescription }
            notify(error.localizedDescription, kind: .warning)
            return false
        }
    }

    func perform(_ kind: InboxCommand.Kind, _ id: String, enabled: Bool? = nil) {
        let command = InboxCommand(kind, id, revision: inbox.revision, enabled: enabled)
        Task { await submit(command) }
    }
}
