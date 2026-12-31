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
    public internal(set) var receipt: RouterReceipt?
    public internal(set) var modelInfo: RouterModelInfo?
    public internal(set) var inReplyToText: String?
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
        } else {
            try upgradeFollowUpsIfNeeded()
            try indexExistingCheckIns()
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
        try hasTable("reading_positions")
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
        try attachBriefSources(to: &page, for: id)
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
    @discardableResult public func send(_ raw: String, to id: String, now: Date = .now) throws -> [BotMessage] {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, raw.utf16.count <= Self.messageLimitUTF16 else { throw BotError.input }
        let request = ProjectRequest.parse(text)
        let command = request == nil ? FollowUpCommand.parse(text, now: now) : nil
        return try db.transaction {
            guard let name = try db.read("SELECT name FROM bots WHERE id=?", [.string(id)], { $0.text(0) }).first
            else { throw BotError.missing }
            let current = try request.flatMap { try projects(for: id, matching: $0.draft.projectKey).first }
            let issue = try request.flatMap { try projectIssue($0, current: current) }
            let response: Reply
            if let issue {
                response = (issue, false, [])
            } else if let request {
                response = try projectReply(request, current: current, bot: id)
            } else if ProjectRequest.hasDetails(text) {
                response = (text.hasPrefix("跟进") || text.hasPrefix("帮我") ? "请打开项目，选择“记录进展”后重试。" :
                            "Open the project and choose Add update to try again.", false, [])
            } else {
                response = try reply(to: text, command: command, bot: id, name: name)
            }
            try append(text, to: id, user: true, at: now, corrected: response.corrected)
            try append(response.text, to: id, user: false, at: now)
            try db.run("UPDATE bots SET draft='', updated=? WHERE id=?", [.date(now), .string(id)])
            try saveReadingPosition(nil, for: id)
            // The response already identified the exact notes for this turn.
            // Only a later history read needs to reconstruct its citations.
            var pair = try rows(for: id, before: .max, limit: 2)
            guard pair.count == 2 else { throw BotError.storage }
            pair[1].sources = response.sources
            if let request, issue == nil {
                try saveProject(request, current: current, prompt: pair[0], answer: pair[1])
            }
            switch command {
            case .offer(let title):
                try saveFollowUp(for: pair[1], title: title, due: nil, isBrief: false)
            case .schedule(let title, let due, let isBrief, let ifChanged):
                let baseline = ifChanged ? try briefWriter(for: id)(title).text : nil
                try saveFollowUp(for: pair[1], title: title, due: due, isBrief: isBrief, baseline: baseline)
            case .brief:
                try saveBriefSources(for: pair[1])
            default: break
            }
            return pair
        }
    }

    private typealias Reply = (text: String, corrected: Bool, sources: [BotMessage.Source])

    private func reply(to text: String, command: FollowUpCommand?, bot id: String, name: String) throws -> Reply {
        switch command {
        case .offer:
            return ("Want me to remind you to follow up?", false, [])
        case .schedule(let title, let due, let isBrief, let ifChanged):
            if ifChanged {
                return ("I’ll check the latest \(title) notes in this chat on \(FollowUpCommand.displayTime(due)) " +
                        "or when you reopen the app. I’ll only post a brief if the summary changes.", false, [])
            }
            let subject = isBrief ? "\(title) brief scheduled" : "Reminder set"
            return ("\(subject) for \(FollowUpCommand.displayTime(due)). " +
                    "I’ll post it in this chat, or when you reopen the app if it’s closed.", false, [])
        case .list:
            let pending = try scheduled(for: id)
            guard !pending.isEmpty else { return ("No reminders scheduled in this chat.", false, []) }
            return (pending.joined(separator: "\n"), false, [])
        case .brief(let topic): return try briefWriter(for: id)(topic)
        case .usage(let help): return (help, false, [])
        case nil: break
        }
        if let summary = try projectSummary(for: text, bot: id) { return (summary, false, []) }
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
        return (response.text, response.corrected, response.sources.map { sources[$0] })
    }

    private func append(_ text: String, to id: String, user: Bool, at date: Date,
                        stamp: String? = nil, corrected: Bool = false) throws {
        try db.run("INSERT INTO messages(bot,is_user,body,sent,original_stamp,note) VALUES (?,?,?,?,?,?)",
                   [.string(id), .number(user ? 1 : 0), .string(text), .date(date),
                    stamp.map(BotValue.string) ?? .null, .number(user && (corrected || BotReply.isNote(text)) ? 1 : 0)])
    }
}

// MARK: - In-chat follow-ups

extension BotArchive {
    private func hasTable(_ table: String) throws -> Bool {
        let sql = "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?"
        return try db.read(sql, [.string(table)]) { _ in true }.first == true
    }

    // Pre-release archives may already contain reminders. Older released
    // archives have no follow-up table and leave this path without a write.
    private func upgradeFollowUpsIfNeeded() throws {
        func needsColumn() throws -> Bool {
            let columns = try db.read("PRAGMA table_info(bot_follow_ups)") { $0.text(1) }
            return !columns.isEmpty && !columns.contains("baseline")
        }
        guard try needsColumn() else { return }
        try db.transaction {
            if try needsColumn() {
                try db.run("ALTER TABLE bot_follow_ups ADD COLUMN baseline TEXT")
            }
        }
    }

    private func saveFollowUp(for message: BotMessage, title: String, due: Date?, isBrief: Bool,
                              baseline: String? = nil) throws {
        try db.run("""
            CREATE TABLE IF NOT EXISTS bot_follow_ups (
              id INTEGER PRIMARY KEY REFERENCES messages(seq),
              bot TEXT NOT NULL REFERENCES bots(id),
              message INTEGER UNIQUE NOT NULL REFERENCES messages(seq),
              state TEXT NOT NULL, title TEXT NOT NULL, due REAL, brief INTEGER NOT NULL, baseline TEXT,
              CHECK (state IN ('offered','dismissed') OR due IS NOT NULL)
            )
            """)
        try db.run("CREATE INDEX IF NOT EXISTS bot_follow_up_history ON bot_follow_ups(bot,due,id)")
        try db.run("CREATE INDEX IF NOT EXISTS bot_follow_up_due ON bot_follow_ups(due,id) WHERE state='scheduled'")
        let state: BotFollowUp.State = due == nil ? .offered : .scheduled
        try db.run("""
            INSERT INTO bot_follow_ups(id,bot,message,state,title,due,brief,baseline) VALUES (?,?,?,?,?,?,?,?)
            """, [.number(message.id), .string(message.botID), .number(message.id),
                  .string(state.rawValue), .string(title), due.map(BotValue.date) ?? .null,
                  .number(isBrief ? 1 : 0), baseline.map(BotValue.string) ?? .null])
    }

    private func followUps(where predicate: String, _ values: [BotValue]) throws -> [BotFollowUp] {
        guard try hasTable("bot_follow_ups") else { return [] }
        return try db.read("""
            SELECT id,bot,message,state,title,due,brief,baseline FROM bot_follow_ups
            WHERE \(predicate) ORDER BY due,id
            """, values) { row -> BotFollowUp? in
                guard let state = BotFollowUp.State(rawValue: row.text(3)) else { return nil }
                let due = state == .offered || state == .dismissed ? nil : row.date(5)
                return BotFollowUp(id: row.integer(0), botID: row.text(1), messageID: row.integer(2),
                                   state: state, title: row.text(4), due: due,
                                   isBrief: row.integer(6) == 1, baseline: row.optional(7))
            }.map { item in
                guard let item else { throw BotError.storage }
                return item
            }
    }

    public func followUps(for id: String) throws -> [BotFollowUp] {
        try followUps(where: "bot=?", [.string(id)])
    }

    private func scheduled(for id: String) throws -> [String] {
        try followUps(where: "bot=? AND state='scheduled'", [.string(id)]).compactMap { item in
            guard let due = item.due else { return nil }
            let name = item.isBrief ? "\(item.title) brief" : item.title
            let condition = item.baseline == nil ? "" : " (only if changed)"
            return "• \(FollowUpCommand.displayTime(due)) — \(name)\(condition)"
        }
    }

    public func nextFollowUpDate() throws -> Date? {
        guard try hasTable("bot_follow_ups") else { return nil }
        return try db.read("""
            SELECT due FROM bot_follow_ups WHERE state='scheduled' ORDER BY due,id LIMIT 1
            """) { $0.date(0) }.first
    }

    /// Read and validate the displayed snapshot under the same writer lock as
    /// the transition. A second window or an old button cannot replay an action.
    @discardableResult public func act(on item: BotFollowUp, action: BotFollowUp.Action,
                                       now: Date = .now) throws -> BotFollowUp {
        try db.transaction {
            let key: [BotValue] = [.number(item.id), .string(item.botID)]
            guard try followUps(where: "id=? AND bot=?", key).first == item else { throw BotFollowUp.ActionError.stale }
            let (state, due) = try item.transition(action, now: now)
            let baseline = state == .scheduled ? item.baseline : nil
            try db.run("UPDATE bot_follow_ups SET state=?,due=?,baseline=? WHERE id=? AND bot=?",
                       [.string(state.rawValue), due.map(BotValue.date) ?? .null,
                        baseline.map(BotValue.string) ?? .null] + key)
            guard db.updated, let updated = try followUps(where: "id=? AND bot=?", key).first
            else { throw BotError.storage }
            return updated
        }
    }

    /// Replaying a wake-up is safe, including across two open archives. The
    /// message, latest controls and activity timestamp become visible together.
    @discardableResult public func deliverDue(now: Date = .now) throws -> [BotMessage] {
        guard let next = try nextFollowUpDate(), next.timeIntervalSince1970 <= now.timeIntervalSince1970 else { return [] }
        return try db.transaction {
            let due = try followUps(where: "state='scheduled' AND due<=?", [.date(now)])
            // Only bot messages are appended during this transaction. Overdue
            // briefs for the same bot can share one fold of its saved notes.
            var writers: [String: BriefWriter] = [:]
            return try due.compactMap { item -> BotMessage? in
                let answer: Reply
                if item.isBrief {
                    let write = try writers[item.botID] ?? briefWriter(for: item.botID)
                    writers[item.botID] = write
                    answer = try write(item.title)
                    // Compare what would be shown, including the three-note
                    // limit and overflow hint, never timestamps or source IDs.
                    if item.baseline == answer.text {
                        try db.run("UPDATE bot_follow_ups SET state='unchanged',baseline=NULL WHERE id=?",
                                   [.number(item.id)])
                        guard db.updated else { throw BotError.storage }
                        return nil
                    }
                } else {
                    answer = ("Reminder: \(item.title)", false, [])
                }
                try append(answer.text, to: item.botID, user: false, at: now)
                guard var line = try rows(for: item.botID, before: .max, limit: 1).first else { throw BotError.storage }
                line.sources = answer.sources
                try saveBriefSources(for: line)
                try db.run("UPDATE bot_follow_ups SET message=?,state='delivered',baseline=NULL WHERE id=?",
                           [.number(line.id), .number(item.id)])
                guard db.updated else { throw BotError.storage }
                try db.run("UPDATE bots SET updated=? WHERE id=?", [.date(now), .string(item.botID)])
                return line
            }
        }
    }

    private typealias BriefWriter = (String) throws -> Reply

    private func briefWriter(for id: String) throws -> BriefWriter {
        let notes = try indexedNotes(for: id)
        let memory = BotReply.Memory(notes.map(\.text))
        return { topic in
            guard let key = BotReply.memoryQuestion("What do you remember about \(topic)?") else { throw BotError.input }
            let answer = memory.answer(for: key)
            return ("\(topic) brief\n\(answer?.text ?? key.missing)", false, answer?.sources.map { notes[$0] } ?? [])
        }
    }

    // A timed brief need not follow its original command. Store its source IDs
    // at delivery, never the note text, so replay and later snoozes stay distinct.
    private func saveBriefSources(for line: BotMessage) throws {
        guard !line.sources.isEmpty else { return }
        try db.run("""
            CREATE TABLE IF NOT EXISTS bot_brief_sources (
              message INTEGER NOT NULL REFERENCES messages(seq),
              position INTEGER NOT NULL, source INTEGER NOT NULL REFERENCES messages(seq),
              PRIMARY KEY(message,position)
            )
            """)
        for (position, source) in line.sources.enumerated() {
            try db.run("INSERT INTO bot_brief_sources(message,position,source) VALUES (?,?,?)",
                       [.number(line.id), .number(Int64(position)), .number(source.id)])
        }
    }

    private func attachBriefSources(to page: inout [BotMessage], for id: String) throws {
        guard let first = page.first, let last = page.last, try hasTable("bot_brief_sources") else { return }
        let citations = try db.read("""
            SELECT b.message,n.seq,n.body,n.sent,n.original_stamp
            FROM messages AS m JOIN bot_brief_sources AS b ON b.message=m.seq
            JOIN messages AS n ON n.seq=b.source AND n.bot=m.bot
            WHERE m.bot=? AND m.seq BETWEEN ? AND ? AND m.is_user=0
              AND n.seq<m.seq AND n.note=1 AND n.is_user=1
            ORDER BY b.message,b.position
            """, [.string(id), .number(first.id), .number(last.id)]) { row in
                (row.integer(0), BotMessage.Source(id: row.integer(1), text: row.text(2),
                                                    time: row.date(3), originalStamp: row.optional(4)))
            }
        guard !citations.isEmpty else { return }
        let indices = Dictionary(uniqueKeysWithValues: page.indices.map { (page[$0].id, $0) })
        for (message, source) in citations {
            if let index = indices[message] { page[index].sources.append(source) }
        }
    }
}

// MARK: - Project check-ins

extension BotArchive {
    // A single row per project and contact. Content and citations stay in
    // their original messages. The revision is the last accepted bot reply.
    private func createProjectIndex() throws {
        try db.run("""
            CREATE TABLE IF NOT EXISTS bot_projects (
              bot TEXT NOT NULL REFERENCES bots(id), pair TEXT NOT NULL,
              draft INTEGER NOT NULL REFERENCES messages(seq), previous INTEGER REFERENCES messages(seq),
              version INTEGER NOT NULL REFERENCES messages(seq), progress INTEGER REFERENCES messages(seq),
              status TEXT NOT NULL CHECK(status IN ('draft','waiting','done')), PRIMARY KEY(bot,pair)
            )
            """)
    }

    /// An existing check-in has an actual offer and its matching draft reply.
    /// Never turn imported chat text or a reminder title alone into a project.
    private func indexExistingCheckIns() throws {
        guard try hasTable("bot_follow_ups"), try !hasTable("bot_projects") else { return }
        try db.transaction {
            guard try !hasTable("bot_projects") else { return }
            let rows = try db.read("""
                SELECT f.bot,f.id,f.title,p.body,d.body FROM bot_follow_ups f
                JOIN messages d ON d.seq=f.id AND d.bot=f.bot AND d.is_user=0
                JOIN messages p ON p.seq=f.id-1 AND p.bot=f.bot AND p.is_user=1
                WHERE f.brief=0 AND (f.title LIKE 'Check in with %' OR f.title LIKE '跟进 %')
                ORDER BY f.id
                """) { ($0.text(0), $0.integer(1), $0.text(2), $0.text(3), $0.text(4)) }
            guard !rows.isEmpty else { return }
            try createProjectIndex()
            for (bot, seq, title, prompt, answer) in rows {
                guard let draft = CheckInDraft.parse(prompt), title == draft.title,
                      answer.hasPrefix(draft.opening + "\n\n") else { continue }
                try db.run("""
                    INSERT INTO bot_projects(bot,pair,draft,version,status) VALUES (?,?,?,?,'draft')
                    ON CONFLICT(bot,pair) DO UPDATE SET previous=draft,draft=excluded.draft,version=excluded.version
                    """, [.string(bot), .string(draft.projectKey), .number(seq), .number(seq)])
            }
        }
    }

    public func projects(for id: String) throws -> [BotProject] {
        try projects(for: id, matching: nil)
    }

    private func projects(for id: String, matching key: String?) throws -> [BotProject] {
        guard try hasTable("bot_projects") else { return [] }
        let filter = key == nil ? "" : " AND p.pair=?"
        let arguments: [BotValue] = [.string(id)] + (key.map { [.string($0)] } ?? [])
        let records = try db.read("""
            SELECT p.draft,p.previous,p.version,p.status,p.progress,d.body,u.body FROM bot_projects p
            JOIN messages d ON d.bot=p.bot AND d.seq=p.draft-1 AND d.is_user=1
            LEFT JOIN messages u ON u.bot=p.bot AND u.seq=p.progress AND u.is_user=1
            WHERE p.bot=? \(filter) ORDER BY p.version DESC
            """, arguments) { row in
                (draft: row.integer(0), previous: row.integer(1), version: row.integer(2), status: row.text(3),
                 progressID: row.integer(4), prompt: row.text(5), update: row.optional(6))
            }
        guard !records.isEmpty else { return [] }
        let notes = try briefWriter(for: id)
        func message(_ seq: Int64) throws -> BotMessage {
            guard let line = try readMessages(for: id, before: seq + 1, limit: 1).first,
                  line.id == seq, !line.isUser else { throw BotError.storage }
            return line
        }
        return try records.map { record in
            guard let draft = ProjectRequest.parse(record.prompt)?.draft else { throw BotError.storage }
            let progress = record.update.flatMap { ProjectRequest.parse($0)?.progress }
            return try BotProject(checkIn: draft, status: record.status, draft: message(record.draft),
                                  previous: record.previous == 0 ? nil : message(record.previous),
                                  progress: progress, notes: notes(draft.topic).sources, version: record.version,
                                  progressID: record.progressID == 0 ? nil : record.progressID)
        }
    }

    /// Keep the overview readable in chat. Only the project, contact and
    /// suggested next step belong here. Evidence stays in the project view.
    private func projectSummary(for text: String, bot id: String) throws -> String? {
        let question = text.last.map { "?？。.".contains($0) } == true ? String(text.dropLast()) : text
        let chinese: Bool
        switch question.lowercased() {
        case "你在跟进什么", "我在跟进什么", "我有哪些项目": chinese = true
        case "what are my projects", "what are you working on", "list projects": chinese = false
        default: return nil
        }
        let active = try projects(for: id).filter { $0.status != "done" }
        guard !active.isEmpty else {
            return chinese ? "当前没有进行中的项目。点“开始跟进项目”交代一件新任务。" :
                "No open projects. Choose Start a project to begin."
        }
        let ordered = active.filter(\.changed) + active.filter { !$0.changed }
        var lines = [chinese ? "进行中 · \(active.count)" : "Open projects · \(active.count)"]
        for project in ordered.prefix(10) {
            let next: String
            if project.changed {
                next = chinese ? "笔记有变化，核对后更新草稿" : "Notes changed. Review and redraft."
            } else if project.status == "waiting" {
                next = chinese ? "等待回复，收到后记录进展" : "Waiting for reply. Add an update when it arrives."
            } else {
                next = chinese ? "核对草稿，发出后标记" : "Review the draft and mark it sent after sending."
            }
            lines.append("• \(project.topic) · \(project.person) — \(next)")
        }
        lines.append(chinese ? "打开项目列表可以继续跟进。" : "Open Projects to continue.")
        return lines.joined(separator: "\n")
    }

    private func projectIssue(_ request: ProjectRequest, current: BotProject?) throws -> String? {
        guard request.accepts(current) else {
            return request.draft.chinese ? "项目已变化，请从项目列表打开最新进展。" :
                "This project has changed. Open Projects to see the latest version."
        }
        if request.kind == .start, let current,
           try !followUps(where: "id=? AND bot=? AND state='scheduled'",
                           [.number(current.id), .string(current.botID)]).isEmpty {
            return request.draft.chinese ? "这个项目已有提醒。请从项目列表继续，原提醒已保留。" :
                "This project has a reminder. Open Projects to continue. I kept the original reminder."
        }
        return nil
    }

    private func projectReply(_ request: ProjectRequest, current: BotProject?, bot id: String) throws -> Reply {
        let draft = request.draft
        switch request.kind {
        case .sent:
            return (draft.chinese ? "已记录你发出的消息。等\(draft.recipient)回复后，点“记录进展”继续。" :
                    "Marked as sent by you. When \(draft.recipient) replies, choose Add update to continue.", false, [])
        case .finish:
            return (draft.chinese ? "\(draft.topic) 的这次跟进已结束。可以在项目列表中重新开启。" :
                    "Closed this check-in for \(draft.topic). You can reopen it in Projects.", false, [])
        default:
            let sources = try current?.notes ?? briefWriter(for: id)(draft.topic).sources
            var evidence = request.progress ?? sources.first?.text
            if request.kind == .refresh, let progressID = current?.progressID,
               progressID > (sources.first?.id ?? 0) {
                evidence = current?.progress
            }
            return (draft.message(evidence: evidence), false, sources)
        }
    }

    /// Runs inside the same write transaction as the new message pair, so
    /// replacing a draft cannot leave the old reminder active after a failure.
    private func saveProject(_ request: ProjectRequest, current: BotProject?,
                             prompt: BotMessage, answer: BotMessage) throws {
        let id = answer.botID
        try createProjectIndex()
        if let current, request.kind != .sent {
            try db.run("""
                UPDATE bot_follow_ups SET state=CASE state
                  WHEN 'offered' THEN 'dismissed' WHEN 'scheduled' THEN 'canceled' ELSE 'done' END
                WHERE id=? AND bot=? AND state IN ('scheduled','offered','delivered')
                """, [.number(current.id), .string(id)])
        }
        if request.kind.createsDraft {
            try saveBriefSources(for: answer)
            try saveFollowUp(for: answer, title: request.draft.title, due: nil, isBrief: false)
            let progress = request.kind == .refresh ? current?.progressID : (request.progress == nil ? nil : prompt.id)
            try db.run("""
                INSERT INTO bot_projects(bot,pair,draft,previous,version,progress,status)
                VALUES (?,?,?,?,?,?,'draft') ON CONFLICT(bot,pair) DO UPDATE SET draft=excluded.draft,
                previous=excluded.previous,version=excluded.version,progress=excluded.progress,status='draft'
                """, [.string(id), .string(request.draft.projectKey), .number(answer.id),
                      current.map { .number($0.id) } ?? .null, .number(answer.id),
                      progress.map(BotValue.number) ?? .null])
        } else {
            try db.run("""
                UPDATE bot_projects SET status=?,version=? WHERE bot=? AND pair=?
                """, [.string(request.kind == .sent ? "waiting" : "done"), .number(answer.id),
                      .string(id), .string(request.draft.projectKey)])
            guard db.updated else { throw BotError.storage }
        }
    }
}
