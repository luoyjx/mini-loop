import Foundation
import CryptoKit

/// All messages and schedule decisions come from the Router. Only local UI
/// state and opaque retry identifiers survive disconnection on this device.
public final class RouterHistory {
    private struct PendingSend: Codable, Equatable {
        let key, botID, provider: String
        var clearDraft: Bool
    }

    private struct Profile: Codable {
        var selectedID: String?
        var drafts: [String: String] = [:]
        var positions: [String: Int64] = [:]
        var requests: [String: String] = [:]
        // Optional so a 0.7 profile can still be opened. Never store a
        // second copy of the message text, model context or credentials.
        var pending: [String: PendingSend]?
    }

    public let client: WorkspaceRouter
    public private(set) var snapshot: RouterSnapshot
    private var profile: Profile
    private let file: URL
    // Keep an edit available in memory even if the device temporarily runs
    // out of storage. The parent only uses this key for the same workspace.
    public private(set) var unsavedDrafts: [String: String] = [:]
    public var draftNamespace: String { file.lastPathComponent }

    public var timeZone: String? { snapshot.timeZone }
    public var revision: Int { snapshot.revision }
    public var sources: [String] { snapshot.sources }
    public var models: RouterModels? { snapshot.models }

    public func provider(for botID: String) -> String {
        (try? conversation(botID).provider) ?? "inherit"
    }

    public func effectiveProvider(for botID: String) -> String {
        guard let models else { return "local" }
        let choice = provider(for: botID)
        let id = choice == "inherit" ? models.defaultProvider : choice
        guard models.providers.contains(where: { $0.id == id && $0.configured }) else { return "local" }
        return id
    }

    /// Match live text against the authoritative command and its exact row.
    /// Frames are disposable. They never enter the transcript or draft file.
    public func partialReplies(_ frame: RouterStreams, for botID: String) throws -> [String: String] {
        guard frame.workspaceID == snapshot.workspaceID else { throw WorkspaceError.workspaceChanged }
        guard frame.revision == snapshot.revision else { throw WorkspaceError.stale }
        let controls = try conversation(botID).controls ?? []
        var result = [String: String]()
        for reply in frame.replies where reply.botID == botID {
            guard reply.text.utf16.count <= 16_000,
                  controls.contains(where: {
                      $0.id == reply.id && $0.messageID == reply.messageID && $0.isStreaming
                  }) else { continue }
            result[reply.id] = reply.text
        }
        return result
    }

    private static func digest(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public init(directory: URL, client: WorkspaceRouter, snapshot: RouterSnapshot) throws {
        let container = directory.appendingPathComponent("RouterDrafts", isDirectory: true)
        try FileManager.default.createDirectory(at: container, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let key = Self.digest(client.profileKey(for: snapshot))
        file = container.appendingPathComponent(key + ".json")
        self.client = client
        self.snapshot = snapshot
        if FileManager.default.fileExists(atPath: file.path) {
            profile = try JSONDecoder().decode(Profile.self, from: Data(contentsOf: file))
        } else { profile = Profile() }
        try confirmSends(in: snapshot, since: [:])
    }

    private func save(_ next: Profile) throws {
        try JSONEncoder().encode(next).write(to: file, options: .atomic)
        profile = next
        unsavedDrafts.removeAll()
    }

    public func prepare(_ operation: RouterOperation) throws -> RouterRequest {
        guard snapshot.access != .read else { throw WorkspaceError.forbidden }
        switch operation {
        case .send(_, let text) where !snapshot.capabilities.contains("projects") &&
            ProjectRequest.hasDetails(text.trimmingCharacters(in: .whitespacesAndNewlines)):
            // An older Router might treat a private update as free-form model input.
            throw WorkspaceError.rejected("Update this Router before sharing project updates.")
        case .create where snapshot.execution?.scoped == true:
            throw WorkspaceError.rejected("This device can only use its assigned bots.")
        case .dispatch(let id, let task):
            _ = try conversation(id)
            guard let access = snapshot.execution,
                  let host = access.hosts.first(where: { $0.id == task.hostID }), access.canDispatch(to: host, for: id)
            else { throw WorkspaceError.rejected("This computer is unavailable for dispatch.") }
        #if os(macOS)
        case .macCopy(let id, let item, _):
            guard snapshot.access == .owner, client.phonePreview != nil,
                  let current = try conversation(id).controls, current.contains(item)
            else { throw WorkspaceError.stale }
        #endif
        case .control(let id, let item, _, _) where item.card != nil:
            guard let current = try conversation(id).controls, current.contains(item) else { throw WorkspaceError.stale }
        default: break
        }
        let expected: String
        if case .send(let botID, _) = operation { expected = effectiveProvider(for: botID) }
        else { expected = "local" }
        let key = Self.digest(try operation.payload(workspaceID: snapshot.workspaceID, requestID: "",
                                                    expectedProvider: expected))
        let id = profile.requests[key] ?? UUID().uuidString
        let payload = try operation.payload(workspaceID: snapshot.workspaceID, requestID: id,
                                            expectedProvider: expected)
        var next = profile
        next.requests[key] = id
        if case .send(let botID, let text) = operation {
            if next.pending == nil { next.pending = [:] }
            next.pending?[id] = PendingSend(key: key, botID: botID, provider: expected,
                                            clearDraft: next.drafts[botID] == text)
        }
        if profile.requests[key] == nil || next.pending != profile.pending { try save(next) }
        return RouterRequest(body: payload, key: key, id: id)
    }

    /// Retire exactly the request that received a definitive response.
    /// On an ambiguous failure keep its ID for an explicit retry after restart.
    public func finish(_ request: RouterRequest, sentDraft: String? = nil, botID: String? = nil) throws {
        guard profile.requests[request.key] == request.id else { return }
        var next = profile
        next.requests[request.key] = nil
        next.pending?[request.id] = nil
        if let botID, let sentDraft, next.drafts[botID] == sentDraft {
            next.drafts[botID] = nil
            next.positions[botID] = nil
        }
        try save(next)
    }

    public func unconfirmedProvider(for botID: String) -> String? {
        profile.pending?.values.first { $0.botID == botID && $0.clearDraft }?.provider
    }

    public func isPending(_ request: RouterRequest) -> Bool {
        profile.requests[request.key] == request.id
    }

    // Recover an accepted send if the HTTP reply was lost. Only the same
    // workspace, bot and exact request ID can acknowledge it. Editing the
    // draft (even editing back to the original text) detaches it immediately.
    private func confirmSends(in incoming: RouterSnapshot, since counts: [String: Int]) throws {
        guard let pending = profile.pending, !pending.isEmpty else { return }
        var next = profile
        let owners = Set(pending.values.map(\.botID))
        for bot in incoming.bots where owners.contains(bot.id) {
            for message in bot.messages.dropFirst(counts[bot.id] ?? 0) where message.role == "user" {
                guard let id = message.requestID, let request = pending[id], request.botID == bot.id,
                      next.requests[request.key] == id else { continue }
                if request.clearDraft {
                    guard next.drafts[bot.id]?.trimmingCharacters(in: .whitespacesAndNewlines) == message.text
                    else { continue }
                    next.drafts[bot.id] = nil
                }
                next.requests[request.key] = nil
                next.pending?[id] = nil
            }
        }
        if next.pending != profile.pending { try save(next) }
    }

    /// A delayed GET may arrive after a POST receipt. Never roll back a
    /// newer view, or interpret positions relative to a different workspace.
    @discardableResult
    public func accept(_ update: RouterSnapshot) throws -> Set<String> {
        guard update.workspaceID == snapshot.workspaceID else { throw WorkspaceError.workspaceChanged }
        guard update.revision > revision else { return [] }
        var changed = Set<String>()
        let incoming = Dictionary(uniqueKeysWithValues: update.bots.map { ($0.id, $0.messages.count) })
        for old in snapshot.bots {
            guard let count = incoming[old.id], count >= old.messages.count else { throw WorkspaceError.invalid }
            if count > old.messages.count { changed.insert(old.id) }
        }
        if profile.pending?.isEmpty == false {
            let counts = Dictionary(uniqueKeysWithValues: snapshot.bots.map { ($0.id, $0.messages.count) })
            try confirmSends(in: update, since: counts)
        }
        snapshot = update
        return changed
    }

    private func conversation(_ id: String) throws -> RouterSnapshot.Conversation {
        guard let bot = snapshot.bots.first(where: { $0.id == id }) else { throw BotError.missing }
        return bot
    }

    public func bots() -> [Bot] {
        snapshot.bots.map { bot in
            let last = bot.messages.last
            return Bot(id: bot.id, name: bot.name, draft: profile.drafts[bot.id] ?? "",
                       lastMessage: last.map { String($0.text.prefix(128)) },
                       updatedAt: Date(timeIntervalSince1970: last?.at ?? 0))
        }
    }

    public func selectedID() throws -> String {
        if let id = profile.selectedID, snapshot.bots.contains(where: { $0.id == id }) { return id }
        guard let first = snapshot.bots.first else { throw BotError.missing }
        return first.id
    }

    public func select(_ id: String) throws {
        _ = try conversation(id)
        var next = profile
        next.selectedID = id
        try save(next)
    }

    public func saveDraft(_ text: String, for id: String) throws {
        _ = try conversation(id)
        var next = profile
        if let pending = profile.pending, text != profile.drafts[id] {
            for (key, send) in pending where send.botID == id && send.clearDraft { next.pending?[key]?.clearDraft = false }
        }
        next.drafts[id] = text.isEmpty ? nil : text
        do { try save(next) }
        catch {
            profile = next
            unsavedDrafts[id] = text
            throw error
        }
    }

    public func readingPositions() -> [String: Int64] {
        profile.positions.filter { id, line in
            guard let bot = try? conversation(id) else { return false }
            return line > 0 && line <= bot.messages.count
        }
    }

    public func saveReadingPosition(_ position: Int64?, for id: String) throws {
        let bot = try conversation(id)
        if let position, position < 1 || position > bot.messages.count { throw BotError.missing }
        var next = profile
        next.positions[id] = position
        try save(next)
    }

    public func controls(for id: String) -> [Int64: [RouterControl]] {
        Dictionary(grouping: (try? conversation(id).controls) ?? []) { Int64($0.messageID) + 1 }
    }

    public func followUps(for id: String) throws -> [BotFollowUp] {
        let items = try conversation(id).followUps ?? []
        return try items.map { reminder -> BotFollowUp in
            guard let state = BotFollowUp.State(rawValue: reminder.state) else { throw WorkspaceError.invalid }
            return BotFollowUp(id: Int64(reminder.id + 1), botID: id, messageID: Int64(reminder.messageID + 1),
                               state: state, title: reminder.title,
                               due: reminder.due.map { Date(timeIntervalSince1970: $0) },
                               isBrief: reminder.isBrief, baseline: nil, routerVersion: reminder.version)
        }.sorted { ($0.due ?? .distantFuture) < ($1.due ?? .distantFuture) }
    }

    /// Current notes come from the Router. Rebuilding them from the visible
    /// transcript could surface a forgotten fact or a superseded correction.
    public func projects(for id: String) throws -> [BotProject] {
        let bot = try conversation(id)
        func message(_ index: Int) -> BotMessage {
            lines(bot, in: index..<(index + 1))[0]
        }
        return (bot.projects ?? []).map { row in
            let progress = row.progressID.flatMap { ProjectRequest.parse(bot.messages[$0].text)?.progress }
            return BotProject(checkIn: row.draft, status: row.status, draft: message(row.id),
                              previous: row.previousID.map(message), progress: progress,
                              notes: row.noteIDs.map { source(bot, at: $0) }, version: Int64(row.version),
                              progressID: row.progressID.map { Int64($0 + 1) })
        }
    }

    private func source(_ bot: RouterSnapshot.Conversation, at index: Int) -> BotMessage.Source {
        let ref = bot.messages[index]
        return BotMessage.Source(id: Int64(index + 1), text: ref.text,
                                 time: Date(timeIntervalSince1970: ref.at), originalStamp: nil)
    }

    // The Router projects this excerpt only for nonadjacent replies. Never
    // infer the prompt from the latest turn or an index in the visible page.
    private func replyPreview(_ message: RouterSnapshot.Message, at index: Int) -> String? {
        guard index >= 2, message.role == "bot", let raw = message.inReplyToText else { return nil }
        let text = raw.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return text.isEmpty ? nil : String(text.prefix(96))
    }

    private func lines(_ bot: RouterSnapshot.Conversation, in range: Range<Int>) -> [BotMessage] {
        range.map { i in
            let item = bot.messages[i]
            let sources = (item.briefSources ?? []).map { source(bot, at: $0) }
            return BotMessage(id: Int64(i + 1), botID: bot.id, isUser: item.role == "user", text: item.text,
                              time: Date(timeIntervalSince1970: item.at), originalStamp: nil, sources: sources,
                              receipt: item.receipt, modelInfo: item.modelInfo,
                              inReplyToText: replyPreview(item, at: i))
        }
    }

    public func messagePage(for id: String, around anchor: Int64? = nil, limit: Int = 60) throws -> BotArchive.MessagePage {
        let bot = try conversation(id)
        let count = bot.messages.count
        if let anchor, anchor <= 0 || anchor > count { throw BotError.missing }
        guard (1...500).contains(limit) else { throw BotError.input }
        let end = min(count, Int(anchor ?? Int64(count)) + limit / 2)
        let first = max(0, end - limit)
        return .init(lines: lines(bot, in: first..<end), hasEarlier: first > 0, hasLater: end < count)
    }

    public func messages(for id: String, before cursor: Int64, limit: Int) throws -> [BotMessage] {
        let bot = try conversation(id)
        guard (1...500).contains(limit), cursor > 0 else { throw BotError.input }
        let end = min(bot.messages.count, Int(cursor - 1))
        return lines(bot, in: max(0, end - limit)..<end)
    }

    public func messages(for id: String, after cursor: Int64, limit: Int) throws -> [BotMessage] {
        let bot = try conversation(id)
        guard (1...500).contains(limit), cursor >= 0 else { throw BotError.input }
        let start = min(bot.messages.count, Int(cursor))
        return lines(bot, in: start..<min(bot.messages.count, start + limit))
    }

    public func matchingMessages(for id: String, containing text: String) throws -> @Sendable () throws -> [Int64] {
        let bot = try conversation(id)
        return {
            var matches: [Int64] = []
            for (index, message) in bot.messages.enumerated() {
                try Task.checkCancellation()
                var body = message.text
                if index == 0, bot.id == Bot.originalID, message.role == "bot", body == BotArchive.greeting {
                    body = body.replacingOccurrences(of: "Proactive", with: bot.name)
                }
                if body.range(of: text, options: [.caseInsensitive, .literal]) != nil { matches.append(Int64(index + 1)) }
            }
            return matches
        }
    }
}
