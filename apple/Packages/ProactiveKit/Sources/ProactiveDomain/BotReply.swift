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
        default: memoryQuestion(text) != nil || correction(text) != nil ? .notes : .none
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
                         context: Context) -> (text: String, corrected: Bool, sources: [Int]) {
        guard context == .notes else {
            return (chat(text, botName: botName, previous: previous, context: context), false, [])
        }
        let memory = Memory(previous)
        if let change = correction(text) {
            guard memory.answer(for: change.key) != nil else {
                return ("\(change.key.missing) To save it, say “Remember that \(change.detail)”", false, [])
            }
            return (change.confirmation, true, [])
        }
        if let key = memoryQuestion(text) {
            guard let answer = memory.answer(for: key) else { return (key.missing, false, []) }
            return (answer.text, false, answer.sources)
        }
        if memory.notes.isEmpty {
            return (normalized(text) == "你记得什么" ? "你还没有让我记住什么。" :
                    "You haven’t asked me to remember anything in this chat yet.", false, [])
        }
        return (memory.notes.map { "• \($0.detail)" }.joined(separator: "\n"), false, [])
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
        struct Entry {
            let detail: String
            let source: Int
        }

        // Summary order is stable. Topic recall walks writes newest first,
        // skipping superseded slots and stopping at a fourth match.
        private let patterns = FactPatterns()
        private(set) var notes: [Entry] = []
        private var facts: [MemoryKey: Int] = [:]
        private var writes: [(slot: Int, source: Int)] = []

        init(_ previous: [String] = []) {
            for (index, text) in previous.enumerated() { add(text, at: index) }
        }

        mutating func add(_ text: String, at index: Int) {
            let explicit = note(text)
            let fact: Fact? = if let explicit {
                Fact(explicit, using: patterns)
            } else {
                correction(text, using: patterns)
            }
            if let fact, let slot = facts[fact.key] {
                notes[slot] = Entry(detail: fact.detail, source: index)
                writes.append((slot, index))
            } else if let explicit {
                if let fact { facts[fact.key] = notes.count }
                writes.append((notes.count, index))
                notes.append(Entry(detail: explicit, source: index))
            }
        }

        func answer(for key: MemoryKey) -> (text: String, sources: [Int])? {
            if case .topic(let phrase) = key {
                var hits: [Entry] = []
                for write in writes.reversed() {
                    let entry = notes[write.slot]
                    guard entry.source == write.source, topicWords(entry.detail).contains(phrase) else { continue }
                    hits.append(entry)
                    if hits.count == 4 { break }
                }
                guard let first = hits.first else { return nil }
                if hits.count == 1 { return (first.detail, [first.source]) }
                let shown = hits.prefix(3)
                let list = shown.map { "• \($0.detail)" }.joined(separator: "\n")
                let hint = hits.count > 3 ? "\n\nShowing the 3 most recent matches." : ""
                return (list + hint, shown.map(\.source))
            }
            guard let slot = facts[key] else { return nil }
            let entry = notes[slot]
            return (entry.detail.prefix(1).uppercased() + entry.detail.dropFirst(), [entry.source])
        }
    }

    // An owner and a date can have the same subject. Corrections only
    // supersede the same kind of fact within this bot.
    enum MemoryKey: Hashable {
        case date(String), owner(String), topic(String)

        var missing: String {
            switch self {
            case .date: "I don’t have that date saved here."
            case .owner: "I don’t have an owner saved for that yet."
            case .topic: "I don’t have any saved notes about that in this chat."
            }
        }
    }

    // Compile once per replay. Regex instances stay local to the caller.
    private struct FactPatterns {
        let owner = #/(\p{Lu}[\p{L}\p{M}'’-]*(?: \p{Lu}[\p{L}\p{M}'’-]*){0,2}) (?:(?:now )?owns|is (?:now )?responsible for) ([A-Za-z0-9][A-Za-z0-9 -]*?)\.?/#
        let date = #/(?i)([a-z0-9][a-z0-9 -]* date) is (?:now )?(([a-z]+) ([0-9]{1,2})(?:, ([0-9]{4}))?)\.?/#
    }

    private struct Fact {
        let key: MemoryKey
        let detail: String
        let confirmation: String

        init?(_ detail: String, using patterns: FactPatterns) {
            // Match one owner in an explicit statement. A reviewer or
            // approver is not necessarily the owner.
            // Most project notes contain neither a transfer nor a deadline.
            // Skip the full grammars only when a required phrase is absent.
            if detail.contains(" owns ") || detail.contains(" responsible for "),
               let match = detail.wholeMatch(of: patterns.owner) {
                let person = String(match.1)
                let subject = String(match.2)
                let excluded: Set<Substring> = ["i", "we", "he", "she", "they", "who", "nobody", "no",
                                                "someone", "anyone", "and", "or", "the"]
                guard excluded.isDisjoint(with: person.lowercased().split(separator: " ")),
                      let item = ownerSubject(subject) else { return nil }
                key = .owner(item)
                self.detail = "\(person) owns \(subject)."
                confirmation = "Got it. \(person) now owns \(subject)."
                return
            }
            // A single named date with a full US month.
            guard detail.range(of: " date is ", options: .caseInsensitive) != nil,
                  let match = detail.wholeMatch(of: patterns.date),
                  let month = Self.months.firstIndex(of: match.3.lowercased()),
                  let day = Int(match.4) else { return nil }
            let year = match.5.flatMap { Int($0) } ?? 2000
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
            let days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
            guard year > 0, (1...days[month]).contains(day) else { return nil }
            let subject = String(match.1)
            let value = String(match.2)
            guard !subject.lowercased().contains(" owns ") else { return nil }
            key = .date(subjectKey(subject))
            self.detail = "\(subject) is \(value)."
            confirmation = "Updated. I’ll use \(value) for \(subject)."
        }

        private static let months = ["january", "february", "march", "april", "may", "june",
                                     "july", "august", "september", "october", "november", "december"]
    }

    private static func subjectKey(_ subject: String) -> String {
        let key = subject.lowercased().split(separator: " ").joined(separator: " ")
        return key.hasPrefix("the ") ? String(key.dropFirst(4)) : key
    }

    private static func ownerSubject(_ subject: String) -> String? {
        let key = subjectKey(subject)
        let words = key.split(separator: " ")
        guard !["it", "this", "that", "them", "the"].contains(key),
              !words.contains(where: { ["and", "or", "owns", "but"].contains($0) }) else { return nil }
        return key
    }

    // Padding makes literal substring matching respect both word boundaries.
    private static func topicWords(_ text: String) -> String {
        let parts = text.lowercased().precomposedStringWithCanonicalMapping
            .components(separatedBy: CharacterSet.alphanumerics.inverted).filter { !$0.isEmpty }
        return parts.isEmpty ? "" : " " + parts.joined(separator: " ") + " "
    }

    static func memoryQuestion(_ text: String) -> MemoryKey? {
        let words = normalized(text)
        let prefix = "what do you remember about "
        if words.hasPrefix(prefix) {
            let phrase = topicWords(String(words.dropFirst(prefix.count)))
            return phrase.isEmpty ? nil : .topic(phrase)
        }
        if words.hasSuffix(" date"),
           let match = words.wholeMatch(of: #/(?:what is|what's|when is) ([a-z0-9][a-z0-9 -]* date)/#) {
            return .date(subjectKey(String(match.1)))
        }
        if words.hasPrefix("who"),
           let match = words.wholeMatch(of: #/(?:who owns|who(?: is|'s) (?:responsible for|the owner of)) ([a-z0-9][a-z0-9 -]*)/#),
           let subject = ownerSubject(String(match.1)) {
            return .owner(subject)
        }
        return nil
    }

    private static func correction(_ text: String, using patterns: FactPatterns? = nil) -> Fact? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        for prefix in ["actually, ", "correction: "] where text.lowercased().hasPrefix(prefix) {
            return Fact(String(text.dropFirst(prefix.count)), using: patterns ?? FactPatterns())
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
