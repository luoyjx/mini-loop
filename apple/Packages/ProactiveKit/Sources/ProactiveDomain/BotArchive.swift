import Foundation

public struct Bot: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public var draft: String
    public let lastMessage: String?
    public let updatedAt: Date

    public static let originalID = "proactive"

    public static func cleanName(_ raw: String) -> String? {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name.utf16.count <= 48,
              name.rangeOfCharacter(from: .controlCharacters.union(.newlines)) == nil else { return nil }
        return name
    }

    public static func key(_ name: String) -> String {
        name.precomposedStringWithCanonicalMapping.folding(options: .caseInsensitive, locale: Locale(identifier: "en_US_POSIX"))
    }
}

public struct BotMessage: Identifiable, Equatable, Sendable {
    public let id: Int64
    public let botID: String
    public let isUser: Bool
    public let text: String
    public let time: Date
    public let originalStamp: String?

    /// A read-only excerpt of the note used at this turn, never a new message.
    public struct Source: Equatable, Sendable {
        public let id: Int64
        public let text: String
        public let time: Date
        public let originalStamp: String?
    }
    public fileprivate(set) var sources: [Source] = []
    public var source: Source? { sources.count == 1 ? sources.first : nil }
}

public enum BotError: LocalizedError {
    case storage, name, duplicate, missing, input
    public var errorDescription: String? {
        switch self {
        case .storage: "Couldn’t access local conversations. Check device storage and try again."
        case .name: "Choose a name of up to 48 characters."
        case .duplicate: "A bot already has this name."
        case .missing: "This bot is unavailable."
        case .input: "Enter a message of up to 4,000 characters."
        }
    }
}

/// One owner per UI store. No server, session reset, topic split, or retention limit.
/// The message sequence is the cursor, even for imported or equal timestamps.
public final class BotArchive {
    private let db: BotDatabase
    public let messageSearch: MessageSearch
    public private(set) var importWarning = false
    public static let filename = "bots-v1.sqlite"
    /// Applies to outgoing messages, never to saved drafts.
    public static let messageLimitUTF16 = 4_000
    public static let greeting = "Hi, I’m Proactive. What are we working on?"

    public init(directory: URL) throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let file = directory.appendingPathComponent(Self.filename)
        messageSearch = MessageSearch(file: file)
        db = try BotDatabase(file: file)
        try db.run("PRAGMA foreign_keys = ON")
        let version = try db.read("PRAGMA user_version") { $0.integer(0) }.first
        guard version == 1 || version == 0 else { throw BotError.storage }
        try db.run("PRAGMA journal_mode = WAL")
        try db.run("PRAGMA synchronous = NORMAL")
        if version == 0 {
            let legacy = directory.appendingPathComponent("office-v1.json")
            let imported: [AgentLine]
            do { imported = try Self.readLegacy(legacy) }
            catch { imported = []; importWarning = true }
            try db.transaction {
                try db.run("""
                    CREATE TABLE bots (
                      id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, name_key TEXT UNIQUE NOT NULL,
                      draft TEXT NOT NULL DEFAULT '', updated REAL NOT NULL
                    )
                    """)
                try db.run("""
                    CREATE TABLE messages (
                      seq INTEGER PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots(id),
                      is_user INTEGER NOT NULL, body TEXT NOT NULL, sent REAL NOT NULL,
                      original_stamp TEXT, note INTEGER NOT NULL
                    )
                    """)
                try db.run("CREATE INDEX history ON messages(bot, seq)")
                try db.run("CREATE INDEX user_history ON messages(bot, seq) WHERE is_user = 1")
                try db.run("CREATE INDEX notes ON messages(bot, seq) WHERE note = 1")
                try db.run("CREATE TABLE focus (singleton INTEGER PRIMARY KEY CHECK(singleton = 1), bot TEXT NOT NULL REFERENCES bots(id))")
                let now = Date.now
                try insertBot(id: Bot.originalID, name: "Proactive", time: now)
                if imported.isEmpty {
                    try append(Self.greeting, to: Bot.originalID, user: false, at: now)
                } else {
                    for line in imported {
                        let date = line.at.map { Date(timeIntervalSince1970: Double($0)) } ?? now
                        try append(line.text, to: Bot.originalID, user: line.role == .user, at: date, stamp: line.stamp)
                    }
                }
                try db.run("PRAGMA user_version = 1")
            }
        }
    }

    /// Import only conversations with real participation, never timers, draft
    /// approvals or the automatic launch walkthrough. Both old files stay intact.
    private static func readLegacy(_ url: URL) throws -> [AgentLine] {
        guard FileManager.default.fileExists(atPath: url.path) else { return [] }
        let old = try Inbox.decode(Data(contentsOf: url), local: true)
        let lines = old.assistant?.messages ?? []
        let fixtures: Set<String> = ["start-watch", "watching", "offer-launch", "offer-launch-qa-followup"]
        return lines.contains(where: { !fixtures.contains($0.id) }) ? lines : []
    }

    public func bots() throws -> [Bot] {
        try db.read("""
            SELECT b.id, b.name, b.draft, b.updated,
                   (SELECT substr(body, 1, 128) FROM messages WHERE bot=b.id ORDER BY seq DESC LIMIT 1)
            FROM bots AS b ORDER BY b.updated DESC, b.rowid DESC
            """) { row in
                Bot(id: row.text(0), name: row.text(1), draft: row.text(2), lastMessage: row.optional(4),
                    updatedAt: row.date(3))
            }
    }

    public func selectedID() throws -> String {
        guard let id = try db.read("SELECT bot FROM focus WHERE singleton=1", [], { $0.text(0) }).first
        else { throw BotError.storage }
        return id
    }

    @discardableResult public func create(named raw: String) throws -> String {
        guard let name = Bot.cleanName(raw) else { throw BotError.name }
        let id = UUID().uuidString
        try db.transaction {
            try requireAvailable(name)
            try insertBot(id: id, name: name, time: .now)
        }
        return id
    }

    /// A rename changes only the display name and its unique lookup key.
    /// The conversation's activity timestamp and selection stay untouched.
    public func rename(_ id: String, to name: String) throws {
        guard let cleaned = Bot.cleanName(name) else { throw BotError.name }
        try db.transaction {
            let current = try db.read("SELECT name FROM bots WHERE id=?", [.string(id)]) { $0.text(0) }
            guard let existing = current.first else { throw BotError.missing }
            if existing == cleaned { return }
            try requireAvailable(cleaned, excluding: id)
            try db.run("UPDATE bots SET name=?, name_key=? WHERE id=?",
                       [.string(cleaned), .string(Bot.key(cleaned)), .string(id)])
        }
    }

    private func requireAvailable(_ name: String, excluding id: String? = nil) throws {
        let matching = try db.read("SELECT id FROM bots WHERE name_key=?", [.string(Bot.key(name))]) { $0.text(0) }
        if let owner = matching.first, owner != id { throw BotError.duplicate }
    }

    private func insertBot(id: String, name: String, time: Date) throws {
        try db.run("INSERT INTO bots(id,name,name_key,updated) VALUES (?,?,?,?)",
                   [.string(id), .string(name), .string(Bot.key(name)), .date(time)])
        try select(id)
    }

    public func select(_ id: String) throws {
        try db.run("""
            INSERT INTO focus(singleton,bot) SELECT 1, id FROM bots WHERE id=?
            ON CONFLICT(singleton) DO UPDATE SET bot=excluded.bot
            """, [.string(id)])
        guard db.updated else { throw BotError.missing }
    }

    public func saveDraft(_ text: String, for id: String) throws {
        try db.run("UPDATE bots SET draft=? WHERE id=?", [.string(text), .string(id)])
        guard db.updated else { throw BotError.missing }
    }

    // Keep the original v1 schema untouched until someone reads earlier messages.
    private func hasReadingPositions() throws -> Bool {
        let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name='reading_positions'"
        return try db.read(sql) { _ in true }.first == true
    }

    public func readingPositions() throws -> [String: Int64] {
        guard try hasReadingPositions() else { return [:] }
        let rows = try db.read("""
            SELECT p.bot, p.seq FROM reading_positions p
            JOIN messages m ON m.seq=p.seq AND m.bot=p.bot
            """) { ($0.text(0), $0.integer(1)) }
        return Dictionary(uniqueKeysWithValues: rows)
    }

    /// A missing position means open at the latest message. Reading never bumps activity.
    public func saveReadingPosition(_ position: Int64?, for id: String) throws {
        guard let position else {
            if try hasReadingPositions() {
                try db.run("DELETE FROM reading_positions WHERE bot=?", [.string(id)])
            }
            return
        }
        try db.transaction {
            try db.run("""
                CREATE TABLE IF NOT EXISTS reading_positions (
                  bot TEXT PRIMARY KEY NOT NULL REFERENCES bots(id),
                  seq INTEGER NOT NULL REFERENCES messages(seq)
                )
                """)
            try db.run("""
                INSERT INTO reading_positions(bot,seq) SELECT bot,seq FROM messages WHERE bot=? AND seq=?
                ON CONFLICT(bot) DO UPDATE SET seq=excluded.seq
                """, [.string(id), .number(position)])
            guard db.updated else { throw BotError.missing }
        }
    }

    /// Copy this value to a background task. Only the URL crosses isolation
    /// boundaries. Each search sees one committed snapshot through its own reader.
    public struct MessageSearch: Sendable {
        fileprivate let file: URL

        public func matchingMessageIDs(for id: String, containing query: String) throws -> [Int64] {
            let text = query.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { return [] }
            try Task.checkCancellation()
            let reader = try BotDatabase(file: file, readOnly: true)
            // instr treats punctuation literally. SQLite lower folds ASCII.
            // Mirror the chat's one personalized welcome, never user text.
            return try reader.read("""
                SELECT m.seq FROM messages AS m JOIN bots AS b ON b.id=m.bot
                WHERE m.bot=? AND instr(lower(CASE
                    WHEN m.seq=1 AND m.bot=? AND m.is_user=0 AND m.original_stamp IS NULL AND m.body=?
                    THEN replace(m.body, 'Proactive', b.name)
                    ELSE m.body END), lower(?)) > 0
                ORDER BY m.seq
                """, [.string(id), .string(Bot.originalID), .string(BotArchive.greeting), .string(text)]) {
                    $0.integer(0)
                }
        }
    }

    public func matchingMessageIDs(for id: String, containing query: String) throws -> [Int64] {
        try messageSearch.matchingMessageIDs(for: id, containing: query)
    }

    /// Seek by (bot, seq) first. The offset never grows with the distance from
    /// the end of the conversation. Sequence values may be interleaved across bots.
    private func upperBound(for id: String, after anchor: Int64, skipping count: Int) throws -> Int64? {
        try db.read("""
            SELECT seq FROM messages WHERE bot=? AND seq>? ORDER BY seq LIMIT 1 OFFSET ?
            """, [.string(id), .number(anchor), .number(Int64(count))]) { $0.integer(0) }.first
    }

    public struct MessagePage {
        public let lines: [BotMessage]
        public let hasEarlier: Bool
        public let hasLater: Bool
    }

    /// Open at the end, or leave room for context on both sides of a saved
    /// message. Only the selected page needs its original sources reconstructed.
    public func messagePage(for id: String, around anchor: Int64? = nil, limit: Int = 60) throws -> MessagePage {
        guard (1...500).contains(limit) else { throw BotError.input }
        let end = try anchor.flatMap { try upperBound(for: id, after: $0, skipping: limit / 2) }
        let page = try readMessages(for: id, before: end ?? .max, limit: limit + 1)
        let lines = Array(page.suffix(limit))
        if let anchor, !lines.contains(where: { $0.id == anchor }) { throw BotError.missing }
        return MessagePage(lines: lines, hasEarlier: page.count > limit, hasLater: end != nil)
    }

    public func messages(for id: String, after cursor: Int64, limit: Int = 60) throws -> [BotMessage] {
        guard (1...500).contains(limit) else { throw BotError.input }
        let end = try upperBound(for: id, after: cursor, skipping: limit)
        // Reuse the same look-behind and citation rules in both directions.
        // The final page may be shorter than the limit, so drop any overlap.
        return try readMessages(for: id, before: end ?? .max, limit: limit).filter { $0.id > cursor }
    }

    public func messages(for id: String, before cursor: Int64 = .max, limit: Int = 60) throws -> [BotMessage] {
        guard (1...500).contains(limit) else { throw BotError.input }
        return try readMessages(for: id, before: cursor, limit: limit)
    }

    private func readMessages(for id: String, before cursor: Int64, limit: Int) throws -> [BotMessage] {
        // One look-behind row covers a page starting with the bot's answer.
        var page = try rows(for: id, before: cursor, limit: limit + 1)
        try attachMemorySources(to: &page, for: id)
        if page.count > limit { page.removeFirst() }
        return page
    }

    private func rows(for id: String, before cursor: Int64, limit: Int) throws -> [BotMessage] {
        try db.read("""
            SELECT seq, is_user, body, sent, original_stamp FROM messages
            WHERE bot=? AND seq<? ORDER BY seq DESC LIMIT ?
            """, [.string(id), .number(cursor), .number(Int64(limit))]) { row in
                BotMessage(id: row.integer(0), botID: id, isUser: row.integer(1) == 1,
                           text: row.text(2), time: row.date(3), originalStamp: row.optional(4))
            }.reversed()
    }

    /// At most one indexed note scan per page. Advance only as far as each
    /// question so a later correction can never become an earlier answer's source.
    private func attachMemorySources(to page: inout [BotMessage], for id: String) throws {
        let questions: [(index: Int, key: BotReply.MemoryKey)] = page.indices.dropFirst().compactMap { index in
            let question = page[index - 1]
            guard question.isUser, !page[index].isUser, page[index].originalStamp == nil,
                  let key = BotReply.memoryQuestion(question.text) else { return nil }
            return (index, key)
        }
        guard let last = questions.last else { return }
        let notes = try indexedNotes(for: id, before: page[last.index - 1].id)
        var memory = BotReply.Memory()
        var cursor = 0
        for (index, key) in questions {
            while cursor < notes.count, notes[cursor].id < page[index - 1].id {
                memory.add(notes[cursor].text, at: cursor)
                cursor += 1
            }
            if let answer = memory.answer(for: key), answer.text == page[index].text {
                page[index].sources = answer.sources.map { notes[$0] }
            }
        }
    }

    private func indexedNotes(for id: String, before cursor: Int64 = .max) throws -> [BotMessage.Source] {
        try db.read("""
            SELECT seq, body, sent, original_stamp FROM messages
            WHERE bot=? AND note=1 AND is_user=1 AND seq<? ORDER BY seq
            """, [.string(id), .number(cursor)]) { row in
                BotMessage.Source(id: row.integer(0), text: row.text(1), time: row.date(2), originalStamp: row.optional(3))
            }
    }

    /// Commit both lines and clear only this bot's draft and reading position as one unit.
    @discardableResult public func send(_ raw: String, to id: String) throws -> [BotMessage] {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, raw.utf16.count <= Self.messageLimitUTF16 else { throw BotError.input }
        return try db.transaction {
            guard let name = try db.read("SELECT name FROM bots WHERE id=?", [.string(id)], { $0.text(0) }).first
            else { throw BotError.missing }
            let previous: [String]
            var sources: [BotMessage.Source] = []
            let context = BotReply.context(for: text)
            switch context {
            case .none: previous = []
            case .first, .last:
                let order = context == .first ? "ASC" : "DESC"
                previous = try db.read("SELECT body FROM messages WHERE bot=? AND is_user=1 ORDER BY seq \(order) LIMIT 1",
                                       [.string(id)]) { $0.text(0) }
            case .notes:
                sources = try indexedNotes(for: id)
                previous = sources.map(\.text)
            }
            let response = BotReply.response(to: text, botName: name, previous: previous, context: context)
            let now = Date.now
            try append(text, to: id, user: true, at: now, corrected: response.corrected)
            try append(response.text, to: id, user: false, at: now)
            try db.run("UPDATE bots SET draft='', updated=? WHERE id=?", [.date(now), .string(id)])
            try saveReadingPosition(nil, for: id)
            // The response already identified the exact notes for this turn.
            // Only a later history read needs to reconstruct its citations.
            var pair = try rows(for: id, before: .max, limit: 2)
            guard pair.count == 2 else { throw BotError.storage }
            pair[1].sources = response.sources.map { sources[$0] }
            return pair
        }
    }

    private func append(_ text: String, to id: String, user: Bool, at date: Date,
                        stamp: String? = nil, corrected: Bool = false) throws {
        try db.run("INSERT INTO messages(bot,is_user,body,sent,original_stamp,note) VALUES (?,?,?,?,?,?)",
                   [.string(id), .number(user ? 1 : 0), .string(text), .date(date),
                    stamp.map(BotValue.string) ?? .null, .number(user && (corrected || BotReply.isNote(text)) ? 1 : 0)])
    }
}
