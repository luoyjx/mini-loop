import Foundation

/// One local follow-up. The first reply is its stable ID. Only the most recent
/// reply has controls, even after a delivery, snooze and second delivery.
public struct BotFollowUp: Identifiable, Equatable, Sendable {
    public enum State: String, Sendable {
        case offered, scheduled, delivered, dismissed, canceled, done, unchanged
    }
    public enum Action: String, Equatable, Sendable {
        case hour, tomorrow, dismiss, cancel, snooze, done
    }
    public let id: Int64
    public let botID: String
    public let messageID: Int64
    public let state: State
    public let title: String
    public let due: Date?
    public let isBrief: Bool
    /// The visible summary at scheduling time, only while a conditional
    /// brief is pending. Moving the date never resets the comparison.
    public let baseline: String?
    public internal(set) var routerVersion: Int?


    enum ActionError: LocalizedError {
        case stale
        var errorDescription: String? { "This follow-up has changed. Check the latest message in this chat." }
    }

    func transition(_ action: Action, now: Date) throws -> (State, Date?) {
        switch (state, action) {
        case (.offered, .hour), (.scheduled, .hour): return (.scheduled, now.addingTimeInterval(3_600))
        case (.offered, .tomorrow), (.scheduled, .tomorrow):
            guard let morning = FollowUpCommand.localTime(tomorrow: true, hour: 9, minute: 0, now: now)
            else { throw BotError.input }
            return (.scheduled, morning)
        case (.offered, .dismiss): return (.dismissed, nil)
        case (.scheduled, .cancel): return (.canceled, due)
        case (.delivered, .snooze): return (.scheduled, now.addingTimeInterval(900))
        case (.delivered, .done): return (.done, due)
        default: throw ActionError.stale
        }
    }
}

/// Match only a newly submitted, single-line turn. Imported messages, notes,
/// bot replies and previously saved text never run through this interpreter.
enum FollowUpCommand {
    case offer(String)
    case schedule(title: String, due: Date, isBrief: Bool, ifChanged: Bool = false)
    case brief(String)
    case list
    case usage(String)

    private static let reminderHelp = """
        No reminder set. Try “Remind me in 15 minutes to check the draft” or \
        “Remind me tomorrow at 9:30 AM to call Legal.” Use a future time within 365 days.
        """
    private static let briefHelp = """
        No brief scheduled. Try “Brief me on Atlas” or “Brief me on Atlas in 5 minutes.”
        """

    static func parse(_ text: String, now: Date) -> Self? {
        let lower = text.lowercased()
        if ["what are my reminders?", "what are my reminders", "list reminders", "list reminders."].contains(lower) {
            return .list
        }
        if lower == "remind me" || lower.hasPrefix("remind me ") {
            if let match = text.wholeMatch(of: #/(?i)remind me in ([0-9]+) (seconds?|minutes?|hours?|days?) to (.+)/#),
               let due = relativeTime(match.1, match.2, now: now), let title = task(match.3) {
                return .schedule(title: title, due: due, isBrief: false)
            }
            if let match = text.wholeMatch(of: #/(?i)remind me (today|tomorrow) at (0?[1-9]|1[0-2])(?::([0-5][0-9]))? (am|pm) to (.+)/#),
               let hour = Int(match.2), let title = task(match.5),
               let due = localTime(tomorrow: match.1.lowercased() == "tomorrow",
                                   hour: hour % 12 + (match.4.lowercased() == "pm" ? 12 : 0),
                                   minute: Int(match.3 ?? "00") ?? 0, now: now) {
                return .schedule(title: title, due: due, isBrief: false)
            }
            return .usage(reminderHelp)
        }
        if lower == "brief me on" || lower.hasPrefix("brief me on ") {
            if let match = text.wholeMatch(of: #/(?i)brief me on (.+) in ([0-9]+) (seconds?|minutes?|hours?|days?)( if anything changes)?\.?/#),
               let topic = topic(match.1), let due = relativeTime(match.2, match.3, now: now) {
                return .schedule(title: topic, due: due, isBrief: true, ifChanged: match.4 != nil)
            }
            if let match = text.wholeMatch(of: #/(?i)brief me on (.+?)\.?/#), let topic = topic(match.1) {
                return .brief(topic)
            }
            return .usage(briefHelp)
        }
        guard lower.hasPrefix("i'm waiting for ") || lower.hasPrefix("i’m waiting for "),
              let match = text.wholeMatch(of: #/(?i)i['’]m waiting for ([\p{L}\p{N}][\p{L}\p{N} '&’\-]*)\.?/#),
              match.1.firstMatch(of: #/(?i)\b(no|not|never|nothing|nobody|without|but|unless|except)\b|n['’]t\b/#) == nil
        else { return nil }
        return .offer("Follow up with \(match.1.trimmingCharacters(in: .whitespaces))")
    }

    private static func task(_ value: Substring) -> String? {
        let title = value.trimmingCharacters(in: .whitespaces)
        guard title.rangeOfCharacter(from: .alphanumerics) != nil,
              title.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
        return title
    }

    private static func topic(_ value: Substring) -> String? {
        // A malformed delay must not fall through to an immediate brief.
        guard value.wholeMatch(of: #/[\p{L}\p{N}][\p{L}\p{N} '&’\-]*/#) != nil,
              value.firstMatch(of: #/(?i)\b(in|at|today|tomorrow|if)\b/#) == nil else { return nil }
        return value.trimmingCharacters(in: .whitespaces)
    }

    private static func relativeTime(_ amount: Substring, _ unit: Substring, now: Date) -> Date? {
        let factors = ["s": 1, "m": 60, "h": 3_600, "d": 86_400]
        guard let factor = factors[String(unit.prefix(1)).lowercased()],
              let count = Int(amount), (1...(365 * 86_400 / factor)).contains(count) else { return nil }
        return now.addingTimeInterval(TimeInterval(count * factor))
    }

    static func localTime(tomorrow: Bool, hour: Int, minute: Int, now: Date) -> Date? {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        guard let day = calendar.date(byAdding: .day, value: tomorrow ? 1 : 0, to: now),
              let date = calendar.date(bySettingHour: hour, minute: minute, second: 0, of: day,
                                       matchingPolicy: .strict),
              calendar.isDate(date, inSameDayAs: day), date > now else { return nil }
        return date
    }

    static func displayTime(_ date: Date) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = "MMM d, yyyy 'at' h:mm:ss a"
        return format.string(from: date)
    }
}

/// Project drafts have no authority to contact a recipient.
public struct CheckInDraft: Equatable, Sendable {
    let recipient: String
    let topic: String
    public let chinese: Bool

    static func parse(_ text: String) -> Self? {
        let prefix = text.prefix(16).lowercased()
        guard prefix.hasPrefix("check in with ") || prefix.hasPrefix("follow up with ") ||
              text.hasPrefix("帮我跟进") || text.hasPrefix("跟进") else { return nil }
        if let parts = text.wholeMatch(of: #/(?i)(?:check in|follow up) with ([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63}?) about ([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63})[.。]?/#) {
            return Self(recipient: parts.1.trimmingCharacters(in: .whitespaces),
                        topic: parts.2.trimmingCharacters(in: .whitespaces), chinese: false)
        }
        if let parts = text.wholeMatch(of: #/(?:帮我)?跟进 *([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63}?) *[，,] *问问 *([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63})[.。]?/#) {
            return Self(recipient: parts.2.trimmingCharacters(in: .whitespaces),
                        topic: parts.1.trimmingCharacters(in: .whitespaces), chinese: true)
        }
        return nil
    }

    var title: String {
        chinese ? "跟进 \(topic)，联系 \(recipient)" : "Check in with \(recipient) about \(topic)"
    }

    /// Identify the original reply without adding flags to stored messages.
    public static func resolve(_ line: BotMessage, after prompt: BotMessage?) -> Self? {
        guard !line.isUser, let prompt, prompt.isUser, prompt.botID == line.botID,
              prompt.id < line.id, let request = ProjectRequest.parse(prompt.text), request.kind.createsDraft,
              line.text.hasPrefix(request.draft.opening + "\n\n") else { return nil }
        return request.draft
    }

    /// The editor receives a request for the Router's normal one-time preview.
    /// No notes or edits from the private copy sheet are included.
    public var refinePrompt: String {
        let goal = chinese ? "帮我给\(recipient)起草一条简短的中文跟进消息，询问下一步。不要透露内部细节。"
            : "Draft a short check-in for \(recipient) asking about the next step. Omit private details."
        return "Use \(topic) notes once: \(goal)"
    }

    var opening: String {
        chinese ? "\(recipient)，你好！想跟进一下 \(topic) 的进展。"
            : "Hi \(recipient), could you share a quick update on \(topic)?"
    }

    // The freshest explicit evidence determines the question. Never splice
    // raw notes or a pasted reply into text intended for someone else.
    func message(evidence: String?) -> String {
        let text = evidence ?? ""
        let unresolved = text.contains(#/(?i)\b(?:not (?:yet|approved|resolved|confirmed)|still (?:waiting|blocked))\b|还没|尚未|未通过|未确认|待确认|未解决|未完成/#)
        let cleared = text.contains(#/(?i)\b(?:unblocked|(?:no longer|not) (?:blocked|waiting|pending|delayed))\b|已解除|不再(?:等待|卡住|阻塞|延期)|解除阻塞/#)
        let question: String
        if unresolved || !cleared && text.contains(#/(?i)\b(?:blocked|blocker|waiting|pending|delayed)\b|卡住|阻塞|等待|延期/#) {
            question = chinese ? "之前卡住的地方解决了吗？还需要什么支持？"
                : "Is anything still blocking progress? What would help move it forward?"
        } else if cleared || text.contains(#/(?i)\b(?:approved|confirmed|resolved|completed)\b|已通过|已确认|已解决|通过了|已解除|已完成|搞定/#) {
            question = chinese ? "谢谢你的更新！接下来由谁接手，预计什么时候完成？"
                : "Thanks for the update. Who will take the next step, and when?"
        } else if text.contains(#/(?i)\b(?:date|deadline|due|schedule|tomorrow|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b|日期|截止|排期|周[一二三四五六日天]|明天|本周|时间|推迟/#) {
            question = chinese ? "目前还能按计划推进吗？如果排期有变化，麻烦告诉我。"
                : "Is the current timeline still on track? Please flag any changes."
        } else if evidence != nil {
            question = chinese ? "上次同步后有什么变化？接下来打算怎么推进？"
                : "What has changed since our last update, and what comes next?"
        } else {
            question = chinese ? "下一步准备怎么做？有需要我配合的地方吗？"
                : "What’s the next step, and is there anything I can help with?"
        }
        return opening + "\n\n" + question
    }
}
