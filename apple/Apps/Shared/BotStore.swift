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
    private(set) var expandedSourceID: Int64?
    struct SourceVisit: Equatable {
        // A second click on the same quote still needs to scroll to it.
        private let request = UUID()
        let sourceID: Int64
        let answerID: Int64
    }
    private(set) var sourceVisit: SourceVisit?
    private static let pageSize = 60
    // The viewport is local to this run. Save IDs only, never retain inactive transcripts.
    @ObservationIgnored private var reading: [String: Int64] = [:]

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
        let recent = try db.messages(for: id, limit: Self.pageSize + 1)
        archive = db
        bots = all
        current = selected
        draft = selected.draft
        messages = Array(recent.suffix(Self.pageSize))
        hasEarlier = recent.count > Self.pageSize
        path = [id]
        if db.importWarning { notify("The previous sample couldn’t be imported. Its file is unchanged.", warning: true) }
    }

    var draftOverflow: Int { max(0, draft.utf16.count - BotArchive.messageLimitUTF16) }
    var canSend: Bool { draftOverflow == 0 && !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    func create(_ name: String) throws {
        let id = try archive.create(named: name)
        bots = try archive.bots()
        guard let bot = bots.first(where: { $0.id == id }) else { throw BotError.missing }
        show(bot, history: [], hasEarlier: false)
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
        guard answer.botID == current.id, !answer.sources.isEmpty else { return }
        sourceVisit = nil
        expandedSourceID = expandedSourceID == answer.id ? nil : answer.id
    }

    func viewInChat(_ source: BotMessage.Source, from answer: BotMessage) {
        guard answer.botID == current.id, expandedSourceID == answer.id,
              let reply = messages.last(where: { $0.id == answer.id }),
              reply.sources.contains(source), let first = messages.first else { return }
        do {
            if source.id < first.id {
                // Publish older pages only after we prove the original is among them.
                let older = try history(for: current.id, before: first.id, through: source.id)
                guard older.lines.contains(where: { $0.id == source.id }) else { throw BotError.missing }
                messages.insert(contentsOf: older.lines, at: 0)
                hasEarlier = older.hasEarlier
            }
            sourceVisit = SourceVisit(sourceID: source.id, answerID: answer.id)
        } catch { notify("Couldn’t open the original message.", warning: true) }
    }

    func backToAnswer(_ visit: SourceVisit) {
        guard sourceVisit == visit else { return }
        sourceVisit = nil
    }

    func readingPosition(for id: String) -> Int64? { reading[id] }

    func markReading(_ position: Int64?, for id: String) {
        guard id == current.id else { return }
        reading[id] = position
    }

    // The sequence, not a timestamp or the message text, identifies a row.
    // Each query is scoped to this bot and moves strictly toward older rows.
    private func history(for id: String, before cursor: Int64 = .max, through anchor: Int64? = nil)
        throws -> (lines: [BotMessage], hasEarlier: Bool) {
        var page = try archive.messages(for: id, before: cursor, limit: Self.pageSize + 1)
        var pages = [page.suffix(Self.pageSize)]
        while let anchor, page.count > Self.pageSize, let first = pages.last?.first, anchor < first.id {
            page = try archive.messages(for: id, before: first.id, limit: Self.pageSize + 1)
            pages.append(page.suffix(Self.pageSize))
        }
        return (pages.reversed().flatMap { $0 }, page.count > Self.pageSize)
    }

    func open(_ bot: Bot) {
        guard let bot = bots.first(where: { $0.id == bot.id }) else { return }
        if bot.id == current.id {
            if path.isEmpty { path = [bot.id] }
            return
        }
        do {
            let page = try history(for: bot.id, through: reading[bot.id])
            try archive.select(bot.id)
            show(bot, history: page.lines, hasEarlier: page.hasEarlier)
        } catch { notify(error.localizedDescription, warning: true) }
    }

    private func show(_ bot: Bot, history: [BotMessage], hasEarlier: Bool) {
        current = bot
        sourceVisit = nil
        expandedSourceID = nil
        draft = bot.draft
        messages = history
        self.hasEarlier = hasEarlier
        path = [bot.id]
        toast = nil
    }

    func loadEarlier() {
        guard hasEarlier, let first = messages.first else { return }
        do {
            let older = try history(for: current.id, before: first.id)
            messages.insert(contentsOf: older.lines, at: 0)
            hasEarlier = older.hasEarlier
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
            let pair = try archive.send(draft, to: id)
            draft = ""
            reading[id] = nil
            sourceVisit = nil
            expandedSourceID = nil
            messages.append(contentsOf: pair)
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
