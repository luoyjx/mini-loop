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
