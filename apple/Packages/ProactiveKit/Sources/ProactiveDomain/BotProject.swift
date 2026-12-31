import Foundation

/// A bot's current project view. Drafts keep their original citations, even
/// as the notes available to the next check-in change.
public struct BotProject: Identifiable, Equatable, Sendable {
    public var id: Int64 { draft.id }
    public var botID: String { draft.botID }
    public var topic: String { checkIn.topic }
    public var person: String { checkIn.recipient }
    public var chinese: Bool { checkIn.chinese }
    public let checkIn: CheckInDraft
    public let status: String
    public let draft: BotMessage
    public let previous: BotMessage?
    public let progress: String?
    public let notes: [BotMessage.Source]
    public var changed: Bool { notes.map(\.id) != draft.sources.map(\.id) }

    // Use the authority's raw event identifier in the next command. A Router
    // index is zero-based even though its displayed message has a one-based ID.
    public let version: Int64
    let progressID: Int64?

    /// Round-trip the pair to avoid accidentally changing its identity when
    /// a person or a project name contains part of the command grammar.
    public static func start(topic: String, person: String, chinese: Bool, update: String = "") -> String? {
        let draft = CheckInDraft(recipient: person.trimmingCharacters(in: .whitespacesAndNewlines),
                                 topic: topic.trimmingCharacters(in: .whitespacesAndNewlines), chinese: chinese)
        guard CheckInDraft.parse(draft.header) == draft else { return nil }
        let value = update.trimmingCharacters(in: .whitespacesAndNewlines)
        let text = draft.header + (value.isEmpty ? "" : "\n" + draft.updatePrefix + value)
        return text.utf16.count <= BotArchive.messageLimitUTF16 ? text : nil
    }

    public func matches(topic: String, person: String) -> Bool {
        checkIn.projectKey == CheckInDraft(recipient: person.trimmingCharacters(in: .whitespacesAndNewlines),
                                          topic: topic.trimmingCharacters(in: .whitespacesAndNewlines),
                                          chinese: chinese).projectKey
    }

    public func command(_ action: String, update: String = "") -> String {
        guard let kind = ProjectRequest.Kind(rawValue: action), kind != .start else { return "" }
        let label = kind == .update
            ? checkIn.updatePrefix + update.trimmingCharacters(in: .whitespacesAndNewlines)
            : kind.label(chinese)
        return "\(checkIn.header)\n#\(version) \(label)"
    }
}

extension CheckInDraft {
    var header: String {
        chinese ? "帮我跟进 \(topic)，问问\(recipient)" : "Check in with \(recipient) about \(topic)"
    }

    var updatePrefix: String { chinese ? "进展：" : "Update: " }

    // Neither field can contain a newline, so the separator is unambiguous.
    var projectKey: String {
        [topic, recipient].map {
            $0.precomposedStringWithCanonicalMapping.lowercased().split(separator: " ").joined(separator: " ")
        }.joined(separator: "\n")
    }
}

/// Only the second line may introduce an action. Everything after an update
/// marker is evidence for this project and is never interpreted as a command.
struct ProjectRequest {
    enum Kind: String {
        case start, sent, update, refresh, finish, reopen

        var createsDraft: Bool { self != .sent && self != .finish }

        func label(_ chinese: Bool) -> String {
            switch self {
            case .sent: chinese ? "已发出" : "Sent"
            case .finish: chinese ? "结束跟进" : "Finish"
            case .refresh: chinese ? "更新草稿" : "Refresh"
            case .reopen: chinese ? "重新开启" : "Reopen"
            case .start, .update: ""
            }
        }
    }

    let draft: CheckInDraft
    let kind: Kind
    let version: Int64?
    let progress: String?

    static func hasDetails(_ text: String) -> Bool {
        let prefix = text.prefix(16).lowercased()
        return (prefix.hasPrefix("check in with ") || prefix.hasPrefix("follow up with ") ||
                prefix.hasPrefix("跟进") || prefix.hasPrefix("帮我跟进")) && text.contains("\n")
    }

    static func parse(_ text: String) -> Self? {
        let lines = text.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: false)
        guard let first = lines.first, let draft = CheckInDraft.parse(String(first)) else { return nil }
        guard lines.count == 2 else { return Self(draft: draft, kind: .start, version: nil, progress: nil) }
        var value = lines[1]
        var version: Int64?
        if value.hasPrefix("#") {
            guard let separator = value.firstIndex(of: " "),
                  let parsed = Int64(value[value.index(after: value.startIndex)..<separator]),
                  parsed > 0, value.hasPrefix("#\(parsed) ") else { return nil }
            version = parsed
            value = value[value.index(after: separator)...]
        }
        if value.hasPrefix(draft.updatePrefix) {
            let detail = value.dropFirst(draft.updatePrefix.count).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !detail.isEmpty else { return nil }
            return Self(draft: draft, kind: version == nil ? .start : .update, version: version, progress: detail)
        }
        guard version != nil, let action = [Kind.sent, .finish, .refresh, .reopen].first(where: {
            $0.label(draft.chinese) == value
        }) else { return nil }
        return Self(draft: draft, kind: action, version: version, progress: nil)
    }

    func accepts(_ current: BotProject?) -> Bool {
        if kind == .start { return true }
        guard let current, current.version == version else { return false }
        switch kind {
        case .start: return true
        case .sent: return current.status == "draft"
        case .reopen: return current.status == "done"
        case .finish, .update, .refresh: return current.status != "done"
        }
    }
}
