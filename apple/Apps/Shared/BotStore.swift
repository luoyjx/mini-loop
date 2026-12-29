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
    private static let pageSize = 60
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

    var canSend: Bool { !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && draft.utf16.count <= 4000 }

    func create(_ name: String) throws {
        let id = try archive.create(named: name)
        bots = try archive.bots()
        guard let bot = bots.first(where: { $0.id == id }) else { throw BotError.missing }
        show(bot, recent: [])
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

    func open(_ bot: Bot) {
        guard let bot = bots.first(where: { $0.id == bot.id }) else { return }
        do {
            let recent = try archive.messages(for: bot.id, limit: Self.pageSize + 1)
            try archive.select(bot.id)
            show(bot, recent: recent)
        } catch { notify(error.localizedDescription, warning: true) }
    }

    private func show(_ bot: Bot, recent: [BotMessage]) {
        current = bot
        draft = bot.draft
        messages = Array(recent.suffix(Self.pageSize))
        hasEarlier = recent.count > Self.pageSize
        path = [bot.id]
        toast = nil
    }

    func loadEarlier() {
        guard hasEarlier, let first = messages.first else { return }
        do {
            let older = try archive.messages(for: current.id, before: first.id, limit: Self.pageSize + 1)
            messages.insert(contentsOf: older.suffix(Self.pageSize), at: 0)
            hasEarlier = older.count > Self.pageSize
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
