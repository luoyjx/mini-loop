import Foundation

/// Deterministic local demo. The caller supplies only this bot's earlier
/// user messages, oldest first, excluding the message being answered.
public enum BotReply {
    public enum Context: Sendable, Equatable {
        case none, first, last, notes
    }

    /// Allows the caller to fetch just the history needed for this response.
    public static func context(for text: String) -> Context {
        switch normalized(text) {
        case "what was my first message", "what did i say first": .first
        case "what did i say", "what did i say last", "what was my last message": .last
        case "what do you remember", "你记得什么": .notes
        case let words where isFollowUp(words): .last
        default: .none
        }
    }

    public static func isNote(_ text: String) -> Bool {
        note(text) != nil
    }

    public static func answer(to text: String, botName: String, previous: [String]) -> String {
        let message = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let words = normalized(message)
        switch context(for: message) {
        case .first:
            return previous.first.map { "Your first message was “\($0)”" } ?? "This is your first message here."
        case .last where isFollowUp(words):
            guard let last = previous.last else { return "What would you like to think through?" }
            let topic = excerpt(note(last) ?? last)
            return "For “\(topic)”, I’d start with one concrete outcome. What would count as a good result?"
        case .last:
            return previous.last.map { "You said “\($0)”" } ?? "This is your first message here."
        case .notes:
            let notes = previous.compactMap(note)
            guard !notes.isEmpty else {
                if words == "你记得什么" { return "你还没有让我记住什么。" }
                return "You haven’t asked me to remember anything in this chat yet."
            }
            return notes.map { "• \($0)" }.joined(separator: "\n")
        case .none:
            break
        }

        switch words {
        case "hi", "hello", "hey", "good morning", "good afternoon", "good evening",
             "hi \(botName.lowercased())", "hello \(botName.lowercased())":
            return "Hi! I’m \(botName). What’s on your mind?"
        case "who are you", "what's your name", "what is your name":
            return "I’m \(botName), a local demo bot. I can refer back to what you’ve said in this chat."
        case "你好", "你是谁", "你叫什么名字":
            return "你好，我是 \(botName)。今天想聊什么？"
        case "thanks", "thank you":
            return "You’re welcome!"
        case "":
            return "What’s on your mind?"
        default:
            if let detail = note(message) {
                if message.hasPrefix("记住") { return "我会在这段对话里记住「\(detail)」。" }
                return "I’ll remember “\(detail)” in this chat."
            }
            if message.hasSuffix("?") {
                return "Let’s take your question one step at a time. What have you tried so far?"
            }
            return "You mentioned “\(excerpt(message))”. Which part would you like to explore first?"
        }
    }

    private static func normalized(_ text: String) -> String {
        text.lowercased().replacingOccurrences(of: "’", with: "'")
            .trimmingCharacters(in: .whitespacesAndNewlines.union(CharacterSet(charactersIn: ".,!?。，！？")))
    }

    private static func isFollowUp(_ words: String) -> Bool {
        ["what do you think", "how should i start", "what should i do next", "tell me more"].contains(words)
    }

    private static func note(_ text: String) -> String? {
        let message = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = message.lowercased()
        for prefix in ["remember that ", "记住：", "记住:"] where lower.hasPrefix(prefix) {
            let detail = message.dropFirst(prefix.count).trimmingCharacters(in: .whitespacesAndNewlines)
            return detail.isEmpty ? nil : detail
        }
        return nil
    }

    private static func excerpt(_ text: String) -> String {
        let start = text.prefix(120)
        return start.endIndex == text.endIndex ? text : String(start) + "…"
    }
}
