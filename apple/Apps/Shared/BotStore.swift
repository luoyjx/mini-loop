import SwiftUI
import ProactiveDomain

struct BotNameEditor: Identifiable {
    let bot: Bot?
    var id: String? { bot?.id }
    static let create = BotNameEditor(bot: nil)
}

@MainActor @Observable
final class BotStore {
    private let archive: BotArchive
    private(set) var bots: [Bot]
    private(set) var current: Bot
    private(set) var messages: [BotMessage]
    private(set) var draft: String
    private(set) var hasEarlier: Bool
    private(set) var hasLater: Bool
    private(set) var latestRequest: UUID?
    private(set) var expandedSourceID: Int64?
    struct SourceVisit: Equatable {
        // A second click on the same quote still needs to scroll to it.
        private let request = UUID()
        let sourceID: Int64
        let answerID: Int64
    }
    private(set) var sourceVisit: SourceVisit?
    private static let pageSize = 60
    // Only the active bot can have an unsaved reading position.
    @ObservationIgnored private var reading: [String: Int64]
    @ObservationIgnored private var readingSave: Task<Void, Never>?

    var nameEditor: BotNameEditor?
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
        if CommandLine.arguments.contains("--ui-check") {
            directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        }
        #endif
        return try BotStore(directory: directory)
    }

    init(directory: URL) throws {
        let db = try BotArchive(directory: directory)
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
        if db.importWarning { notify("The previous sample couldn’t be imported. Its file is unchanged.", warning: true) }
    }

    var draftOverflow: Int { max(0, draft.utf16.count - BotArchive.messageLimitUTF16) }
    var canSend: Bool { draftOverflow == 0 && !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    func create(_ name: String) throws {
        let id = try archive.create(named: name)
        bots = try archive.bots()
        guard let bot = bots.first(where: { $0.id == id }) else { throw BotError.missing }
        show(bot)
        nameEditor = nil
    }

    func rename(_ id: String, to name: String) throws {
        guard id == current.id else { throw BotError.missing }
        try archive.rename(id, to: name)
        // Keep the current timeline in place, including any older pages already loaded.
        let updated = try archive.bots()
        guard let bot = updated.first(where: { $0.id == id }) else { throw BotError.missing }
        bots = updated
        current = bot
        nameEditor = nil
    }

    func toggleSource(for answer: BotMessage) {
        guard answer.botID == current.id, !answer.sources.isEmpty,
              messages.contains(where: { $0.id == answer.id }) else { return }
        latestRequest = nil
        sourceVisit = nil
        expandedSourceID = expandedSourceID == answer.id ? nil : answer.id
    }

    func viewInChat(_ source: BotMessage.Source, from answer: BotMessage) {
        guard answer.botID == current.id, expandedSourceID == answer.id,
              let reply = messages.last(where: { $0.id == answer.id }),
              reply.sources.contains(source) else { return }
        do {
            try reveal(source.id)
            sourceVisit = SourceVisit(sourceID: source.id, answerID: answer.id)
        } catch { notify("Couldn’t open the original message.", warning: true) }
    }

    func backToAnswer(_ visit: SourceVisit) {
        guard sourceVisit == visit else { return }
        do {
            try reveal(visit.answerID)
            sourceVisit = nil
        } catch { notify("Couldn’t return to the answer.", warning: true) }
    }

    private func reveal(_ message: Int64) throws {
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
        latestRequest = nil
        current = bot
        sourceVisit = nil
        expandedSourceID = nil
        draft = bot.draft
        display(page)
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
        latestRequest = nil
        do {
            let older = try archive.messages(for: current.id, before: first.id, limit: Self.pageSize + 1)
            messages.insert(contentsOf: older.suffix(Self.pageSize), at: 0)
            hasEarlier = older.count > Self.pageSize
        } catch { notify(error.localizedDescription, warning: true) }
    }

    func loadLater() {
        guard hasLater, let last = messages.last else { return }
        do {
            let newer = try archive.messages(for: current.id, after: last.id, limit: Self.pageSize + 1)
            messages.append(contentsOf: newer.prefix(Self.pageSize))
            hasLater = newer.count > Self.pageSize
        } catch { notify(error.localizedDescription, warning: true) }
    }

    func jumpToLatest() {
        do {
            if hasLater {
                display(try archive.messagePage(for: current.id, limit: Self.pageSize))
                expandedSourceID = nil
            }
            sourceVisit = nil
            markReading(nil, for: current.id)
            latestRequest = UUID()
        } catch { notify(error.localizedDescription, warning: true) }
    }

    func updateDraft(_ value: String, for id: String) {
        guard current.id == id, draft != value else { return }
        draft = value
        do {
            try archive.saveDraft(value, for: id)
            if let i = bots.firstIndex(where: { $0.id == id }) {
                bots[i].draft = value
                current.draft = value
            }
        } catch { notify("Couldn’t save the draft on this device.", warning: true) }
    }

    func send(to id: String) {
        guard current.id == id, canSend else { return }
        do {
            // Avoid splicing a detached historical page onto a new turn.
            // Read the tail first so a failed send leaves the visible page intact.
            let tail = hasLater ? try archive.messagePage(for: id, limit: Self.pageSize - 2) : nil
            let pair = try archive.send(draft, to: id)
            draft = ""
            // The archive cleared this position in the send transaction.
            readingSave?.cancel()
            readingSave = nil
            reading[id] = nil
            sourceVisit = nil
            expandedSourceID = nil
            if let tail { display(tail) }
            messages.append(contentsOf: pair)
            latestRequest = UUID()
            bots = try archive.bots()
            if let updated = bots.first(where: { $0.id == id }) { current = updated }
        } catch { notify(error.localizedDescription, warning: true) }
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
