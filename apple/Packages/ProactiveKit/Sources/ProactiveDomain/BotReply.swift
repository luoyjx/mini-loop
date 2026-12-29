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
        default: dateQuestion(text) != nil || correction(text) != nil ? .notes : .none
        }
    }

    public static func isNote(_ text: String) -> Bool {
        note(text) != nil
    }

    public static func answer(to text: String, botName: String, previous: [String]) -> String {
        response(to: text, botName: botName, previous: previous, context: context(for: text)).text
    }

    /// Only accepted corrections enter the notes index. Historical chat and
    /// unsuccessful corrections must not become instructions on a later read.
    static func response(to text: String, botName: String, previous: [String],
                         context: Context) -> (text: String, corrected: Bool) {
        guard context == .notes else {
            return (chat(text, botName: botName, previous: previous, context: context), false)
        }
        let memory = Memory(previous)
        if let change = correction(text) {
            guard memory.dates[change.key] != nil else {
                return ("I don’t have that date saved here. To save it, say “Remember that \(change.detail)”", false)
            }
            return ("Updated. I’ll use \(change.value) for \(change.subject).", true)
        }
        if let key = dateQuestion(text) {
            return (memory.answer(for: key)?.text ?? "I don’t have that date saved here.", false)
        }
        if memory.notes.isEmpty {
            return (normalized(text) == "你记得什么" ? "你还没有让我记住什么。" :
                    "You haven’t asked me to remember anything in this chat yet.", false)
        }
        return (memory.notes.map { "• \($0)" }.joined(separator: "\n"), false)
    }

    private static func chat(_ text: String, botName: String, previous: [String], context: Context) -> String {
        let message = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let words = normalized(message)
        switch context {
        case .first:
            return previous.first.map { "Your first message was “\($0)”" } ?? "This is your first message here."
        case .last where isFollowUp(words):
            guard let last = previous.last else { return "What would you like to think through?" }
            let topic = excerpt(note(last) ?? last)
            return "For “\(topic)”, I’d start with one concrete outcome. What would count as a good result?"
        case .last:
            return previous.last.map { "You said “\($0)”" } ?? "This is your first message here."
        case .none, .notes:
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

    /// Fold the selected bot's indexed messages in sequence order. Keep
    /// unrelated notes verbatim and leave every original turn in the archive.
    struct Memory {
        private(set) var notes: [String] = []
        private(set) var dates: [String: (slot: Int, source: Int)] = [:]

        init(_ previous: [String] = []) {
            for (index, text) in previous.enumerated() { add(text, at: index) }
        }

        mutating func add(_ text: String, at index: Int) {
            let explicit = note(text)
            if let fact = explicit.flatMap(NamedDate.init) ?? correction(text) {
                if let slot = dates[fact.key]?.slot {
                    notes[slot] = fact.detail
                    dates[fact.key] = (slot, index)
                    return
                }
                guard explicit != nil else { return }
                dates[fact.key] = (notes.count, index)
            }
            if let explicit { notes.append(explicit) }
        }

        func answer(for key: String) -> (text: String, source: Int)? {
            guard let date = dates[key] else { return nil }
            let detail = notes[date.slot]
            return (detail.prefix(1).uppercased() + detail.dropFirst(), date.source)
        }
    }

    // A single named date with a full US month. Do not guess from fragments,
    // numeric dates, multiple clauses, or notes that merely mention a date.
    private struct NamedDate {
        let subject: String
        let value: String
        let detail: String
        var key: String { dateKey(subject) }

        init?(_ detail: String) {
            guard let match = detail.wholeMatch(of: #/(?i)([a-z0-9][a-z0-9 -]* date) is (?:now )?(([a-z]+) ([0-9]{1,2})(?:, ([0-9]{4}))?)\.?/#),
                  let month = Self.months.firstIndex(of: match.3.lowercased()),
                  let day = Int(match.4) else { return nil }
            let year = match.5.flatMap { Int($0) } ?? 2000
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
            let days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
            guard year > 0, (1...days[month]).contains(day) else { return nil }
            subject = String(match.1)
            value = String(match.2)
            self.detail = "\(subject) is \(value)."
        }

        private static let months = ["january", "february", "march", "april", "may", "june",
                                     "july", "august", "september", "october", "november", "december"]
    }

    private static func dateKey(_ subject: String) -> String {
        let key = subject.lowercased().split(separator: " ").joined(separator: " ")
        return key.hasPrefix("the ") ? String(key.dropFirst(4)) : key
    }

    static func dateQuestion(_ text: String) -> String? {
        let words = normalized(text)
        guard let match = words.wholeMatch(of: #/(?:what is|what's|when is) ([a-z0-9][a-z0-9 -]* date)/#) else { return nil }
        return dateKey(String(match.1))
    }

    private static func correction(_ text: String) -> NamedDate? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        for prefix in ["actually, ", "correction: "] where text.lowercased().hasPrefix(prefix) {
            return NamedDate(String(text.dropFirst(prefix.count)))
        }
        return nil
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
