import SwiftUI
import ProactiveDomain
#if os(macOS)
import AppKit
#endif

/// Keep the original card when another device edits it. A revision arriving
/// while this sheet is open must never change the target of a confirmation.
enum TaskSheet: Identifiable {
    case compose(String)
    case edit(String, RouterControl)
    case send(String, RouterControl)
    #if os(macOS)
    case textEdit(String, RouterControl)
    #endif

    var id: String {
        switch self {
        case let .compose(bot): "compose-" + bot
        case let .edit(_, item): "edit-" + item.id
        case let .send(_, item): "send-" + item.id
        #if os(macOS)
        case let .textEdit(_, item): "copy-" + item.id
        #endif
        }
    }
}

struct BotNameEditor: Identifiable {
    let bot: Bot?
    var id: String? { bot?.id }
    static let create = BotNameEditor(bot: nil)
}

struct ProjectSheet: Identifiable {
    enum Page {
        case list
        case create
        case detail(BotProject)
    }
    let id: String // Bot shown when the panel opened.
    let page: Page
}

// Both workspaces page the same conversation view. This read interface
// intentionally has no send, control, or scheduler methods.
private protocol ChatHistory {
    func bots() throws -> [Bot]
    func selectedID() throws -> String
    func select(_ id: String) throws
    func saveDraft(_ text: String, for id: String) throws
    func saveReadingPosition(_ position: Int64?, for id: String) throws
    func readingPositions() throws -> [String: Int64]
    func followUps(for id: String) throws -> [BotFollowUp]
    func projects(for id: String) throws -> [BotProject]
    func messagePage(for id: String, around anchor: Int64?, limit: Int) throws -> BotArchive.MessagePage
    func messages(for id: String, before cursor: Int64, limit: Int) throws -> [BotMessage]
    func messages(for id: String, after cursor: Int64, limit: Int) throws -> [BotMessage]
    func matchingMessages(for id: String, containing text: String) throws -> @Sendable () throws -> [Int64]
}

extension RouterHistory: ChatHistory {}
extension BotArchive: ChatHistory {
    fileprivate func matchingMessages(for id: String, containing text: String) -> @Sendable () throws -> [Int64] {
        let reader = messageSearch
        return { try reader.matchingMessageIDs(for: id, containing: text) }
    }
}

@MainActor @Observable
final class BotStore {
    private let archive: any ChatHistory
    private let directory: URL
    private var router: RouterHistory? { archive as? RouterHistory }
    private var local: BotArchive? { archive as? BotArchive }
    private(set) var connected: BotStore?
    private weak var parent: BotStore?
    var active: BotStore { connected ?? self }
    var isConnected: Bool { router != nil }
    var connectionOpen = false
    private(set) var syncIssue: String?
    private(set) var commandIssue: String?
    private(set) var transmitting = false
    private(set) var controls: [Int64: [RouterControl]] = [:]
    private(set) var sources: [String] = []
    private(set) var capabilities: Set<String> = []
    private(set) var access = RouterAccess.chat
    private(set) var execution: RouterExecution?
    var taskSheet: TaskSheet?
    var computerSheet: ComputerPanel?
    var computers: [RouterComputer] {
        guard isConnected, !readOnly else { return [] }
        return execution?.computers?.filter { $0.botIDs.contains(current.id) } ?? []
    }

    func openComputers(for id: String) {
        guard id == current.id, !computers.isEmpty, let router, parent?.connected === self,
              !transmitting, syncIssue == nil, taskSheet == nil, computerSheet == nil else { return }
        computerSheet = ComputerPanel(botID: id, client: router.client.computerClient(
            workspaceID: router.snapshot.workspaceID, botID: id))
    }

    func closeComputers() {
        computerSheet?.stop()
        computerSheet = nil
    }
    var readOnly: Bool { access == .read }
    var canCreateBot: Bool { !readOnly && execution?.scoped != true }
    var canProposeTask: Bool { !readOnly && execution?.permissions.contains("dispatch") == true }
    private(set) var taskCards: [RouterControl] = []
    private(set) var taskReferences: [Int64: RouterControl] = [:]
    @ObservationIgnored private var bufferedDrafts: [String: [String: String]] = [:]
    private(set) var unconfirmedProvider: String?
    var retryNeedsEdit: Bool { unconfirmedProvider.map { $0 != effectiveProvider } ?? false }
    #if DEBUG && os(macOS)
    private(set) var incrementalPolls = 0
    private(set) var incrementalCommands = 0
    #endif
    private(set) var models: RouterModels?
    private(set) var provider = "inherit"
    private(set) var effectiveProvider = "local"
    private(set) var partialReplies: [String: String] = [:]
    @ObservationIgnored private var streaming: Task<Void, Never>?
    @ObservationIgnored private var streamingBot: String?
    var modelOptionsOpen = false
    var replyProviderLabel: String {
        guard let models else { return "Router" }
        let desired = provider == "inherit" ? models.defaultProvider : provider
        if desired != "local" && effectiveProvider == "local" { return "Model unavailable" }
        return models.name(of: effectiveProvider)
    }
    @ObservationIgnored private var polling: Task<Void, Never>?
    @ObservationIgnored private var sending: Task<Void, Never>?
    @ObservationIgnored private var edits: [String: UUID] = [:]

    #if os(macOS)
    var localSetupFile: URL { directory.appending(path: "Router/connection.json") }
    var routerPreviewURL: URL? { router?.client.phonePreview }
    var projectFiles: RouterProjectFiles? { router?.client.projectFiles }
    var modelSettings: RouterModelSettings? { router?.client.modelSettings }
    var routerPreviewOpen = false
    #endif
    private(set) var bots: [Bot]
    private(set) var current: Bot
    private(set) var messages: [BotMessage]
    private(set) var draft: String
    private(set) var hasEarlier: Bool
    private(set) var hasLater: Bool
    enum ScrollRequest: Equatable {
        case latest(UUID)
        case earlier(Int64)
        case later(Int64)
        case search(Int64, UUID)
    }
    private(set) var scrollRequest: ScrollRequest?
    var latestRequest: UUID? {
        guard case let .latest(request) = scrollRequest else { return nil }
        return request
    }
    private(set) var expandedSourceID: Int64?
    struct SourceVisit: Equatable {
        // A second click on the same quote still needs to scroll to it.
        private let request = UUID()
        let sourceID: Int64
        let answerID: Int64
    }
    private(set) var sourceVisit: SourceVisit?
    // Search is transient. The results are ordered message IDs, not a second transcript.
    private(set) var findRequest: UUID?
    private(set) var findText = ""
    private(set) var findMessage = ""
    private(set) var findSelection: Int64?
    private(set) var findCount = 0
    @ObservationIgnored private var matches: [Int64] = []
    @ObservationIgnored private var matchIndex = 0
    @ObservationIgnored private var searchTask: Task<Void, Never>?

    private(set) var followUps: [Int64: BotFollowUp] = [:]
    private(set) var projects: [BotProject] = []
    var projectSheet: ProjectSheet?
    var supportsProjects: Bool { !isConnected || capabilities.contains("projects") }
    var canChangeProjects: Bool {
        supportsProjects && draft.isEmpty && !transmitting && !readOnly && syncIssue == nil && unconfirmedProvider == nil
    }
    private(set) var pendingReminders: [BotFollowUp] = []
    private(set) var arrived: Set<String> = []
    @ObservationIgnored private var wake: Task<Void, Never>?
    @ObservationIgnored private var nextWake: Date?

    private static let pageSize = 60
    private static let windowSize = 3 * pageSize
    // Only the active bot can have an unsaved reading position.
    @ObservationIgnored private var reading: [String: Int64]
    @ObservationIgnored private var readingSave: Task<Void, Never>?

    var nameEditor: BotNameEditor? { didSet { commandIssue = nil } }
    var path: [String] = []
    var toast: Notice?
    @ObservationIgnored private var dismissal: Task<Void, Never>?
    #if os(macOS)
    let preview = PhonePreview()
    var previewOpen = false
    #endif

    static func start() throws -> BotStore {
        var directory = URL.applicationSupportDirectory.appendingPathComponent("dev.miniloop.proactive")
        #if DEBUG && os(macOS)
        if CommandLine.arguments.contains("--ui-check") || CommandLine.arguments.contains("--router-check") {
            directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        }
        #endif
        return try BotStore(directory: directory)
    }

    convenience init(directory: URL) throws {
        try self.init(directory: directory, history: BotArchive(directory: directory))
    }

    private init(directory: URL, history db: any ChatHistory) throws {
        self.directory = directory
        let local = db as? BotArchive
        // An older archive must remain readable if a due write fails.
        let caughtUp = (try? local?.deliverDue()) ?? []
        let all = try db.bots()
        let id = try db.selectedID()
        guard let selected = all.first(where: { $0.id == id }) else { throw BotError.storage }
        // A missing position in an older archive simply opens the latest page.
        let positions = (try? db.readingPositions()) ?? [:]
        let page = try db.messagePage(for: id, around: positions[id], limit: Self.pageSize)
        reading = positions
        archive = db
        bots = all
        current = selected
        draft = selected.draft
        messages = page.lines
        hasEarlier = page.hasEarlier
        hasLater = page.hasLater
        path = [id]
        arrived = Set(caughtUp.map(\.botID)).subtracting([id])
        reloadFollowUps()
        if local?.importWarning == true { notify("The previous sample couldn’t be imported. Its file is unchanged.", warning: true) }
    }

    var draftOverflow: Int { max(0, draft.utf16.count - BotArchive.messageLimitUTF16) }
    var canSend: Bool {
        !transmitting && syncIssue == nil && !readOnly && !retryNeedsEdit && draftOverflow == 0 &&
            !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func create(_ name: String) throws {
        guard canCreateBot else { return }
        if isConnected { return submit(.create(name)) }
        guard let local else { throw BotError.storage }
        let id = try local.create(named: name)
        bots = try archive.bots()
        guard let bot = bots.first(where: { $0.id == id }) else { throw BotError.missing }
        show(bot)
        nameEditor = nil
    }

    func rename(_ id: String, to name: String) throws {
        guard id == current.id else { throw BotError.missing }
        if isConnected {
            let old = nameEditor?.bot?.name ?? current.name
            return submit(.rename(botID: id, name: name, previousName: old))
        }
        guard let local else { throw BotError.storage }
        try local.rename(id, to: name)
        // Keep the current timeline in place, including any older pages already loaded.
        let updated = try archive.bots()
        guard let bot = updated.first(where: { $0.id == id }) else { throw BotError.missing }
        bots = updated
        current = bot
        nameEditor = nil
        // The original welcome includes the current bot name.
        if id == Bot.originalID, findRequest != nil { find(findText, in: id) }
    }

    func openFind() { findRequest = UUID() }

    func closeFind() {
        findRequest = nil
        resetFind()
    }

    private func resetFind() {
        searchTask?.cancel()
        searchTask = nil
        matches = []
        findCount = 0
        findSelection = nil
        findText = ""
        findMessage = ""
    }

    func find(_ text: String, in id: String) {
        guard current.id == id, findRequest != nil else { return }
        resetFind()
        findText = text
        let query = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return }
        findMessage = "Searching…"
        guard let search = try? archive.matchingMessages(for: id, containing: query) else {
            findMessage = "Search failed"
            return
        }
        searchTask = Task { [weak self] in
            do {
                try await Task.sleep(for: .milliseconds(110))
                let worker = Task.detached(priority: .userInitiated) {
                    try search()
                }
                let results = try await withTaskCancellationHandler {
                    try await worker.value
                } onCancel: { worker.cancel() }
                guard !Task.isCancelled, let self, current.id == id else { return }
                matches = results
                findCount = results.count
                if results.isEmpty { findMessage = "No matches" }
                else { showMatch(at: results.count - 1) }
            } catch {
                guard !Task.isCancelled, let self, current.id == id else { return }
                findMessage = "Search failed"
            }
        }
    }

    func nextMatch(older: Bool) {
        guard !matches.isEmpty else { return }
        showMatch(at: (matchIndex + matches.count + (older ? -1 : 1)) % matches.count)
    }

    private func showMatch(at index: Int) {
        let target = matches[index]
        do {
            try reveal(target)
            sourceVisit = nil
            expandedSourceID = nil
            matchIndex = index
            findSelection = target
            findMessage = "\(matches.count - index) of \(matches.count)"
            scrollRequest = .search(target, UUID())
        } catch {
            findMessage = "Can’t open match"
            findSelection = nil
        }
    }

    func toggleSource(for answer: BotMessage) {
        guard answer.botID == current.id, !answer.sources.isEmpty,
              messages.contains(where: { $0.id == answer.id }) else { return }
        closeFind()
        scrollRequest = nil
        sourceVisit = nil
        expandedSourceID = expandedSourceID == answer.id ? nil : answer.id
    }

    func viewInChat(_ source: BotMessage.Source, from answer: BotMessage) {
        guard answer.botID == current.id, expandedSourceID == answer.id,
              let reply = messages.last(where: { $0.id == answer.id }),
              reply.sources.contains(source) else { return }
        do {
            try reveal(source.id)
            closeFind()
            sourceVisit = SourceVisit(sourceID: source.id, answerID: answer.id)
        } catch { notify("Couldn’t open the original message.", warning: true) }
    }

    func viewOriginal(for item: BotFollowUp) {
        guard item.botID == current.id, followUps[item.messageID] == item,
              item.id != item.messageID else { return }
        do {
            try reveal(item.id)
            closeFind()
            sourceVisit = SourceVisit(sourceID: item.id, answerID: item.messageID)
        } catch { notify("Couldn’t open the original message.", warning: true) }
    }

    func backToAnswer(_ visit: SourceVisit) {
        guard sourceVisit == visit else { return }
        do {
            try reveal(visit.answerID)
            closeFind()
            sourceVisit = nil
        } catch { notify("Couldn’t return to the answer.", warning: true) }
    }

    private func reveal(_ message: Int64) throws {
        scrollRequest = nil
        // For an in-page jump the viewport owns the reading position. On a
        // short chat both the quote and the answer may already be visible.
        guard !messages.contains(where: { $0.id == message }) else { return }
        display(try archive.messagePage(for: current.id, around: message, limit: Self.pageSize))
        // A replaced page needs a valid anchor even if we close before layout.
        markReading(message, for: current.id)
    }

    func readingPosition(for id: String) -> Int64? { reading[id] }

    func markReading(_ position: Int64?, for id: String) {
        guard id == current.id, reading[id] != position else { return }
        reading[id] = position
        readingSave?.cancel()
        // Coalesce geometry changes during a scroll. Reaching the end clears immediately.
        if position == nil {
            saveReadingPosition()
        } else {
            readingSave = Task { [weak self] in
                do { try await Task.sleep(for: .milliseconds(180)) } catch { return }
                self?.flushReadingPosition()
            }
        }
    }

    func flushReadingPosition() {
        guard readingSave != nil else { return }
        readingSave?.cancel()
        saveReadingPosition()
    }

    private func saveReadingPosition() {
        readingSave = nil
        let id = current.id
        do { try archive.saveReadingPosition(reading[id], for: id) }
        catch { notify("Couldn’t save your place in this chat.", warning: true) }
    }

    func open(_ bot: Bot) {
        guard let bot = bots.first(where: { $0.id == bot.id }) else { return }
        if bot.id == current.id {
            arrived.remove(bot.id)
            if path.isEmpty { path = [bot.id] }
            return
        }
        do {
            let page = try archive.messagePage(for: bot.id, around: reading[bot.id], limit: Self.pageSize)
            try archive.select(bot.id)
            show(bot, page: page)
        } catch { notify(error.localizedDescription, warning: true) }
    }

    private func show(_ bot: Bot, page: BotArchive.MessagePage? = nil) {
        flushReadingPosition()
        projectSheet = nil
        closeFind()
        scrollRequest = nil
        current = bot
        sourceVisit = nil
        expandedSourceID = nil
        draft = bot.draft
        display(page)
        arrived.remove(bot.id)
        reloadFollowUps()
        path = [bot.id]
        toast = nil
    }

    private func display(_ page: BotArchive.MessagePage?) {
        messages = page?.lines ?? []
        hasEarlier = page?.hasEarlier ?? false
        hasLater = page?.hasLater ?? false
    }

    func loadEarlier() {
        guard hasEarlier, let first = messages.first else { return }
        do {
            let older = try archive.messages(for: current.id, before: first.id, limit: Self.pageSize + 1)
            let page = older.suffix(Self.pageSize)
            closeFind()
            trimWindow(to: messages.prefix(Self.windowSize - page.count))
            messages.insert(contentsOf: page, at: 0)
            hasEarlier = older.count > Self.pageSize
            scrollRequest = .earlier(first.id)
        } catch { notify(error.localizedDescription, warning: true) }
    }

    func loadLater() {
        guard hasLater, let last = messages.last else { return }
        do {
            let newer = try archive.messages(for: current.id, after: last.id, limit: Self.pageSize + 1)
            let page = newer.prefix(Self.pageSize)
            closeFind()
            trimWindow(to: messages.suffix(Self.windowSize - page.count))
            messages.append(contentsOf: page)
            hasLater = newer.count > Self.pageSize
            scrollRequest = .later(last.id)
        } catch { notify(error.localizedDescription, warning: true) }
    }

    func jumpToLatest() {
        do {
            if hasLater {
                display(try archive.messagePage(for: current.id, around: nil, limit: Self.pageSize))
                expandedSourceID = nil
            } else {
                trimWindow(to: messages.suffix(Self.pageSize))
            }
            closeFind()
            if sourceVisit != nil { expandedSourceID = nil }
            sourceVisit = nil
            markReading(nil, for: current.id)
            scrollRequest = .latest(UUID())
        } catch { notify(error.localizedDescription, warning: true) }
    }

    // Copy the retained slice so discarded rows can be released. Never remove
    // the edge we are reading across. SQLite can refill the opposite edge.
    private func trimWindow(to kept: ArraySlice<BotMessage>) {
        guard kept.count < messages.count else { return }
        if kept.startIndex > messages.startIndex { hasEarlier = true }
        if kept.endIndex < messages.endIndex { hasLater = true }
        messages = Array(kept)
        // A live return link needs its answer even when we read past the quote.
        if sourceVisit == nil, let expandedSourceID, !messages.contains(where: { $0.id == expandedSourceID }) {
            self.expandedSourceID = nil
        }
    }

    func updateDraft(_ value: String, for id: String) {
        guard current.id == id, draft != value else { return }
        draft = value
        if isConnected { edits[id] = UUID() }
        do { try archive.saveDraft(value, for: id) }
        catch {
            notify("Couldn’t save the draft on this device.", warning: true)
            if !isConnected { return }
        }
        if let router { unconfirmedProvider = router.unconfirmedProvider(for: id) }
        if let i = bots.firstIndex(where: { $0.id == id }) {
            bots[i].draft = value
            current.draft = value
        }
    }

    func send(to id: String) {
        guard current.id == id, canSend else { return }
        if isConnected { return submit(.send(botID: id, text: draft)) }
        guard let local else { return }
        do {
            // Avoid splicing a detached historical page onto a new turn.
            // Read the tail first so a failed send leaves the visible page intact.
            let tail = hasLater ? try archive.messagePage(for: id, around: nil, limit: Self.pageSize - 2) : nil
            let pair = try local.send(draft, to: id)
            closeFind()
            draft = ""
            // The archive cleared this position in the send transaction.
            readingSave?.cancel()
            readingSave = nil
            reading[id] = nil
            sourceVisit = nil
            expandedSourceID = nil
            if let tail { display(tail) }
            else { trimWindow(to: messages.suffix(Self.pageSize - pair.count)) }
            messages.append(contentsOf: pair)
            scrollRequest = .latest(UUID())
            bots = try archive.bots()
            if let updated = bots.first(where: { $0.id == id }) { current = updated }
            reloadFollowUps()
        } catch { notify(error.localizedDescription, warning: true) }
    }

    // The deadline is absolute. A bounded sleep also recovers from wall clock
    // changes while the app stays open. No polling with an empty schedule.
    private func arm(_ date: Date?) {
        guard date != nextWake else { return }
        wake?.cancel()
        wake = nil
        nextWake = date
        guard let date else { return }
        let delay = min(60, max(0.05, date.timeIntervalSinceNow))
        wake = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(delay)) } catch { return }
            guard let self, !Task.isCancelled else { return }
            nextWake = nil
            catchUp()
        }
    }

    private func reloadFollowUps() {
        do {
            let items = try archive.followUps(for: current.id)
            followUps = Dictionary(uniqueKeysWithValues: items.map { ($0.messageID, $0) })
            pendingReminders = items.filter { $0.state == .scheduled }
            if let router {
                controls = router.controls(for: current.id)
                taskCards = controls.values.joined().filter { $0.card != nil }.sorted { $0.messageID > $1.messageID }
                taskReferences = [:]
                for task in taskCards {
                    if let result = task.card?.resultMessageID { taskReferences[Int64(result) + 1] = task }
                }
                sources = router.sources
                capabilities = router.snapshot.capabilities
                access = router.snapshot.access
                execution = router.snapshot.execution
                if let sheet = computerSheet, sheet.botID != current.id || computers.isEmpty ||
                    sheet.target.map({ !computers.contains($0) }) == true {
                    closeComputers()
                }
                unconfirmedProvider = router.unconfirmedProvider(for: current.id)
                models = router.models
                provider = router.provider(for: current.id)
                effectiveProvider = router.effectiveProvider(for: current.id)
                updateStreams()
            } else if let local { arm(try local.nextFollowUpDate()) }
        } catch {
            followUps = [:]
            pendingReminders = []
            retryFollowUps()
        }
        do {
            let currentProjects = supportsProjects ? try archive.projects(for: current.id) : []
            if projects != currentProjects { projects = currentProjects }
        } catch {
            projects = []
            notify("Couldn’t load projects in this chat.", warning: true)
        }
    }

    func openProjects(_ page: ProjectSheet.Page, in id: String) {
        guard current.id == id, supportsProjects else { return }
        if case .detail(let project) = page, !projects.contains(project) { return }
        if case .create = page, readOnly { return }
        projectSheet = ProjectSheet(id: id, page: page)
    }

    /// Project buttons submit a normal turn to this bot. Keep the exact text in
    /// the composer for retry on failure, and never replace an unrelated draft.
    @discardableResult
    func submitProject(_ text: String, in id: String, matching project: BotProject? = nil) -> Bool {
        guard id == current.id, canChangeProjects, !text.isEmpty,
              text.utf16.count <= BotArchive.messageLimitUTF16 else { return false }
        if let project, !projects.contains(project) { return false }
        updateDraft(text, for: id)
        send(to: id)
        return true
    }

    func showDraft(for project: BotProject) {
        guard current.id == project.botID, projects.contains(project) else { return }
        do {
            try reveal(project.id)
            closeFind()
            sourceVisit = nil
            expandedSourceID = nil
            scrollRequest = .later(project.id)
        } catch { notify("Couldn’t open this draft.", warning: true) }
    }

    private func retryFollowUps() {
        notify("Couldn’t check reminders. I’ll retry in a minute.", warning: true)
        arm(Date.now.addingTimeInterval(60))
    }

    func catchUp() {
        guard let archive = local else { return }
        do {
            let incoming = try archive.deliverDue()
            guard !incoming.isEmpty else {
                // A conditional brief can finish quietly. Its original
                // message still needs to show the result of the check.
                if let due = pendingReminders.first?.due, due <= .now { reloadFollowUps() }
                else { arm(try archive.nextFollowUpDate()) }
                return
            }
            let id = current.id
            let here = incoming.filter { $0.botID == id }
            arrived.formUnion(incoming.map(\.botID).filter { $0 != id || path.isEmpty })
            if !here.isEmpty {
                if hasLater || reading[id] != nil || findRequest != nil || sourceVisit != nil || expandedSourceID != nil {
                    // Never tear down an active search or the reader's historical page.
                    hasLater = true
                } else {
                    messages.append(contentsOf: here)
                    trimWindow(to: messages.suffix(Self.windowSize))
                    scrollRequest = .latest(UUID())
                }
            }
            reloadFollowUps()
            bots = try archive.bots()
            if let bot = bots.first(where: { $0.id == id }) { current = bot }
        } catch { retryFollowUps() }
    }

    func act(_ action: BotFollowUp.Action, on item: BotFollowUp) {
        guard current.id == item.botID, followUps[item.messageID] == item else { return }
        if isConnected { return submit(.act(item, action)) }
        guard let local else { return }
        do { _ = try local.act(on: item, action: action) }
        catch { notify(error.localizedDescription, warning: true) }
        reloadFollowUps()
    }

    func showReminder(_ item: BotFollowUp) {
        guard current.id == item.botID, followUps[item.messageID] == item else { return }
        do {
            try reveal(item.messageID)
            closeFind()
            sourceVisit = nil
            expandedSourceID = nil
            scrollRequest = .later(item.messageID)
        } catch { notify("Couldn’t open this reminder.", warning: true) }
    }

    func notify(_ text: String, warning: Bool = false) {
        dismissal?.cancel()
        toast = Notice(text: text, kind: warning ? .warning : .info)
        dismissal = Task { [weak self] in
            try? await Task.sleep(for: .seconds(4))
            if !Task.isCancelled { self?.toast = nil }
        }
    }
}


// Each connected workspace gets its own Store. Disconnect reveals the
// original local Store, including its timer and draft, without any migration.
extension BotStore {
    var routerTimeZone: String? { router?.timeZone }

    func connect(_ client: WorkspaceRouter) async throws {
        guard local != nil, connected == nil, let snapshot = try await client.fetch() else {
            throw WorkspaceError.invalid
        }
        try Task.checkCancellation()
        guard connected == nil else { return }
        flushReadingPosition()
        let history = try RouterHistory(directory: directory, client: client, snapshot: snapshot)
        if let buffered = bufferedDrafts[history.draftNamespace] {
            for (botID, text) in buffered { try? history.saveDraft(text, for: botID) }
        }
        let other = try BotStore(directory: directory, history: history)
        bufferedDrafts[history.draftNamespace] = nil
        if !history.unsavedDrafts.isEmpty {
            other.notify("A draft is in memory only. Check device storage before quitting.", warning: true)
        }
        other.parent = self
        connectionOpen = false
        connected = other
        other.setPolling(true)
    }

    func disconnect() {
        guard let parent, parent.connected === self else { return }
        flushReadingPosition()
        if let router, !router.unsavedDrafts.isEmpty {
            parent.bufferedDrafts[router.draftNamespace] = router.unsavedDrafts
        }
        closeComputers()
        setPolling(false)
        sending?.cancel()
        sending = nil
        connectionOpen = false
        self.parent = nil
        parent.connected = nil
        parent.catchUp()
    }

    func setPolling(_ enabled: Bool) {
        polling?.cancel()
        polling = nil
        guard enabled, isConnected else { updateStreams(); return }
        polling = Task { [weak self] in
            while !Task.isCancelled {
                guard let attempt = await self?.refreshRouter() else { return }
                do { try await Task.sleep(for: .seconds(attempt ? 2 : 6)) } catch { return }
            }
        }
        updateStreams()
    }

    func chooseProvider(_ id: String) {
        guard let models, !transmitting, !readOnly, provider != id,
              id == "local" || id == "inherit" || models.providers.contains(where: { $0.configured && $0.id == id })
        else { return }
        submit(.model(botID: current.id, provider: id, previousProvider: provider))
    }

    // Idle chats use only the existing revision check. While a visible bot
    // has a live reply, request just its transient text at a faster cadence.
    private func updateStreams() {
        let active = Set(controls.values.joined().filter(\.isStreaming).map(\.id))
        let target = polling == nil || active.isEmpty ? nil : current.id
        if target == streamingBot {
            if !partialReplies.keys.allSatisfy(active.contains) {
                partialReplies = partialReplies.filter { active.contains($0.key) }
            }
            return
        }
        streaming?.cancel()
        streaming = nil
        streamingBot = target
        partialReplies = [:]
        guard let target else { return }
        streaming = Task { [weak self] in
            while !Task.isCancelled {
                guard let ready = await self?.readStreams(for: target) else { return }
                do { try await Task.sleep(for: .milliseconds(ready ? 200 : 1_000)) } catch { return }
            }
        }
    }

    private func readStreams(for botID: String) async -> Bool {
        guard let router else { return false }
        do {
            let frame = try await router.client.streams()
            guard !Task.isCancelled, current.id == botID, parent?.connected === self else { return false }
            if frame.revision > router.revision { return await refreshRouter() }
            guard frame.revision == router.revision else { return true }
            let visible = try router.partialReplies(frame, for: botID)
            if visible != partialReplies { partialReplies = visible }
            return true
        } catch {
            // The regular snapshot poll will still recover the final message.
            return false
        }
    }

    @discardableResult
    func refreshRouter() async -> Bool {
        guard let router else { return false }
        do {
            let update = try await router.client.fetch(updating: router.snapshot)
            guard !Task.isCancelled, parent?.connected === self else { return false }
            if let update {
                try apply(update, to: router)
                #if DEBUG && os(macOS)
                if update.isIncremental { incrementalPolls += 1 }
                #endif
            }
            syncIssue = nil
            return true
        } catch {
            guard !Task.isCancelled, parent?.connected === self else { return false }
            if !endInvalidSession(error) { syncIssue = error.localizedDescription }
            return false
        }
    }

    // Transient failures keep the last conversation visible. A revoked
    // credential or a replacement workspace must end this session.
    private func endInvalidSession(_ error: Error) -> Bool {
        let reason: String
        switch error {
        case WorkspaceError.unauthorized: reason = "Router access ended."
        case WorkspaceError.workspaceChanged: reason = "The Router workspace changed."
        default: return false
        }
        let owner = parent
        disconnect()
        owner?.notify(reason + " You’re back in local chats. Connect again to continue.", warning: true)
        return true
    }

    func act(_ key: String, on item: RouterControl, in id: String) {
        guard id == current.id, controls[Int64(item.messageID) + 1]?.contains(item) == true else { return }
        submit(.control(botID: id, item: item, action: key))
    }

    func openTask(_ sheet: TaskSheet) {
        guard !transmitting, !readOnly, syncIssue == nil else { return }
        commandIssue = nil
        taskSheet = sheet
    }

    func showTask(_ item: RouterControl) {
        let line = Int64(item.messageID) + 1
        guard controls[line]?.contains(item) == true else { return }
        do {
            try reveal(line)
            closeFind()
            sourceVisit = nil
            expandedSourceID = nil
            scrollRequest = .later(line)
        } catch { notify("Couldn’t open this task.", warning: true) }
    }

    func propose(_ task: RouterDispatch, in id: String) {
        guard canProposeTask, current.id == id, syncIssue == nil else { return }
        submit(.dispatch(botID: id, task: task))
    }

    func editTask(_ body: String, on item: RouterControl, in id: String) {
        guard id == current.id, syncIssue == nil, controls[Int64(item.messageID) + 1]?.contains(item) == true else { return }
        submit(.control(botID: id, item: item, action: "edit", editedBody: body))
    }

    #if os(macOS)
    func acceptCopy(_ item: RouterControl, in id: String) {
        guard case let .textEdit(bot, selected) = taskSheet, selected == item, bot == id,
              current.id == id, access == .owner, syncIssue == nil, routerPreviewURL != nil else { return }
        submit(.macCopy(botID: id, item: item, action: .openCopy))
    }

    // The local owner must win the ticket for exactly the version just
    // confirmed. A poll, reconnect or pending ticket never launches an app.
    private func openCopy(_ original: RouterControl, botID: String, router: RouterHistory) async throws {
        guard case let .textEdit(bot, selected) = taskSheet, selected == original, bot == botID,
              current.id == botID, access == .owner, routerPreviewURL != nil,
              let claim = taskCards.first(where: { $0.id == original.id }),
              let card = claim.card, card.phase == "handoff", card.copyID?.isEmpty == false,
              card.kind == .email, !card.remote, card.hostID == original.card?.hostID,
              card.revision == original.card?.revision, card.body == original.card?.body
        else { throw WorkspaceError.stale }
        var outcome = MacTaskAction.openFailed
        do {
            let file = try PrivateTaskCopy.make(card.body)
            do {
                #if DEBUG
                if CommandLine.arguments.contains("--router-check") {
                    // Exercise the private file handoff without launching a
                    // real editor during the automated check.
                    guard try String(contentsOf: file, encoding: .utf8) == card.body else { throw BotError.storage }
                    try FileManager.default.removeItem(at: file.deletingLastPathComponent())
                } else {
                    try await launchTextEdit(file)
                }
                #else
                try await launchTextEdit(file)
                #endif
                outcome = .opened
            } catch {
                try? FileManager.default.removeItem(at: file.deletingLastPathComponent())
            }
        } catch { /* Return a failure receipt even if the private copy failed. */ }
        guard !Task.isCancelled, parent?.connected === self else { return }
        let receipt = try router.prepare(.macCopy(botID: botID, item: claim, action: outcome))
        let updated = try await router.client.submit(receipt, updating: router.snapshot)
        guard !Task.isCancelled, parent?.connected === self else { return }
        try apply(updated, to: router)
        try router.finish(receipt)
    }

    private func launchTextEdit(_ file: URL) async throws {
        let app = URL(fileURLWithPath: "/System/Applications/TextEdit.app")
        _ = try await NSWorkspace.shared.open([file], withApplicationAt: app, configuration: .init())
    }
    #endif

    private func submit(_ operation: RouterOperation) {
        guard let router, parent?.connected === self, !transmitting, !readOnly else { return }
        let request: RouterRequest
        do { request = try router.prepare(operation) }
        catch {
            let issue = (error as? WorkspaceError)?.localizedDescription ?? "Couldn’t save this request for retry. Check device storage."
            commandIssue = issue
            notify(issue, warning: true)
            return
        }
        let submittingSheet = taskSheet?.id
        let edit = edits[current.id]
        transmitting = true
        commandIssue = nil
        sending = Task { [weak self] in
            guard let self else { return }
            defer { transmitting = false; sending = nil }
            do {
                let updated = try await router.client.submit(request, updating: router.snapshot)
                guard !Task.isCancelled, parent?.connected === self else { return }
                try apply(updated, to: router)
                #if DEBUG && os(macOS)
                if updated.isIncremental { incrementalCommands += 1 }
                #endif
                syncIssue = nil
                switch operation {
                case .send(let id, let text):
                    let untouched = edits[id] == edit
                    try router.finish(request, sentDraft: untouched ? text : nil, botID: id)
                    if untouched {
                        if let i = bots.firstIndex(where: { $0.id == id }) { bots[i].draft = "" }
                        if current.id == id {
                            draft = ""
                            current.draft = ""
                            jumpToLatest()
                        }
                    }
                case .create:
                    guard let id = updated.selectedID, let new = bots.first(where: { $0.id == id })
                    else { throw WorkspaceError.invalid }
                    try router.finish(request)
                    open(new)
                    nameEditor = nil
                case .rename:
                    try router.finish(request)
                    nameEditor = nil
                #if os(macOS)
                case .macCopy(let id, let item, .openCopy):
                    try router.finish(request)
                    try await openCopy(item, botID: id, router: router)
                case .macCopy:
                    try router.finish(request)
                #endif
                case .dispatch(let id, _):
                    try router.finish(request)
                    if current.id == id {
                        if let card = taskCards.first(where: { $0.card?.requestID == request.requestID }) {
                            showTask(card)
                        } else { jumpToLatest() }
                    }
                case .act, .control, .model:
                    try router.finish(request)
                }
                if let submittingSheet, submittingSheet == taskSheet?.id { taskSheet = nil }
            } catch {
                guard !Task.isCancelled, parent?.connected === self, !endInvalidSession(error) else { return }
                #if os(macOS)
                if case .macCopy = operation {
                    taskSheet = nil
                    commandIssue = "Couldn’t confirm the TextEdit handoff. Check this Mac before requesting another copy."
                    notify(commandIssue ?? error.localizedDescription, warning: true)
                    await refreshRouter()
                    return
                }
                #endif
                // A concurrent read may already have observed the receipt.
                if case .send = operation, !router.isPending(request) { return }
                let issue: String
                switch error {
                case WorkspaceError.forbidden:
                    try? router.finish(request)
                    access = .read
                    issue = error.localizedDescription
                case WorkspaceError.stale, WorkspaceError.rejected:
                    try? router.finish(request)
                    issue = error.localizedDescription
                    if case WorkspaceError.stale = error { await refreshRouter() }
                default:
                    // The server could have saved the turn before a disconnect.
                    if case .control(_, let item, "send", _) = operation, item.card != nil {
                        issue = "Send status unknown. Check the task receipt before doing anything else."
                        taskSheet = nil
                        await refreshRouter()
                    } else {
                        issue = "Couldn’t confirm this request. Retry it unchanged to avoid duplicates."
                        if case WorkspaceError.disconnected = error { syncIssue = error.localizedDescription }
                    }
                }
                unconfirmedProvider = router.unconfirmedProvider(for: current.id)
                commandIssue = issue
                notify(issue, warning: true)
            }
        }
    }

    private func apply(_ snapshot: RouterSnapshot, to router: RouterHistory) throws {
        let id = current.id
        let pending = router.unconfirmedProvider(for: id)
        let changed = try router.accept(snapshot)
        let list = router.bots()
        guard let selected = list.first(where: { $0.id == id }) else { throw BotError.missing }
        if pending != nil, draft == current.draft, selected.draft.isEmpty,
           router.unconfirmedProvider(for: id) == nil {
            draft = ""
            commandIssue = nil
        }
        bots = list
        current = selected
        reloadFollowUps()
        arrived.formUnion(changed.filter { $0 != id || path.isEmpty })
        guard changed.contains(id) else { return }
        if !messages.isEmpty && (hasLater || reading[id] != nil || findRequest != nil || sourceVisit != nil || expandedSourceID != nil) {
            hasLater = true
        } else {
            display(try router.messagePage(for: id, limit: Self.pageSize))
            scrollRequest = .latest(UUID())
        }
    }
}
