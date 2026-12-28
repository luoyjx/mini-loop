import Foundation

/// A local prototype intent. There is deliberately no external send or purchase intent.
public enum Action: Codable, Equatable, Sendable {
    case tick, advance(String), check(String)
    case changeLimit(Int), setPaused(String, Bool), setMuted(String, Bool), muteAll(Bool), finish(String)
    case answer(String), review(Bool)
    case send(String, String?), create(String, Int), confirm(String, Int), dismiss(String)
    case clue(String, String), edit(String, String, Int)
    case saveMemory(String?, String), deleteMemory(String)
    case reset
}

public enum MessageKind: String, Codable, Sendable {
    case text, fare, trip, choice, draft, daily, suggest, custom, clue, memory
}

public struct ChatMessage: Identifiable, Codable, Equatable, Sendable {
    public let id: String
    public internal(set) var taskID: String?
    public let at: Date
    public let user: Bool
    public let text: String
    public let kind: MessageKind
    public let price: Int?
    public let limit: Int?
    public let proactive: Bool
    public let goal: String?
    public let hour: Int
    public internal(set) var responded = false
    let replyTo: String?
    let quoteID: String?
    let conditionVersion: Int?
}

public struct Artifact: Identifiable, Codable, Equatable, Sendable {
    public let id: String
    public let taskID: String
    public let title: String
    public let at: Date
    public let price: Int?
    public let body: String
    public let version: Int
}

public struct Preference: Identifiable, Codable, Equatable, Sendable {
    public let id: String
    public internal(set) var text: String
}

public struct Activity: Identifiable, Codable, Equatable, Sendable {
    public let id: String
    public let at: Date
    public let text: String
    public let quiet: Bool
}

public struct Quote: Identifiable, Codable, Equatable, Sendable {
    public let id: String
    public let at: Date
    public let price: Int
}

public struct FollowUp: Identifiable, Codable, Equatable, Sendable {
    public let id: String
    public internal(set) var title: String
    public internal(set) var goal: String
    public let created: Date
    public internal(set) var next: Date?
    public internal(set) var hour: Int
    public internal(set) var limit = 0
    public internal(set) var best: Int?
    public internal(set) var prices: [Quote] = []
    public internal(set) var log: [Activity] = []
    public internal(set) var paused = false
    public internal(set) var muted = false
    public internal(set) var done = false
    public internal(set) var waiting = false
    public internal(set) var draft: String?
    public internal(set) var clue: String?
    var conditionVersion = 1

    public var symbol: String {
        switch id {
        case "fare": "airplane"
        case "meeting": "calendar"
        case "brief": "newspaper"
        default: "flag"
        }
    }

    public var status: String {
        if done { return "已结束" }
        if paused { return "已暂停" }
        if draft != nil { return "等你审阅" }
        if waiting { return "等你回答" }
        if muted { return "静音跟进中" }
        return "跟进中"
    }

    public var rule: String {
        switch id {
        case "fare": "每天 09:41 和 20:00 查价，低于 ¥\(limit) 且出现新低时提醒。"
        case "meeting": "会前一小时确认议程，开会时撤下未处理的草稿。"
        case "brief": "每天 \(hour):00 更新晨报。"
        default: "每天 \(hour):00 检查你补充的线索。"
        }
    }

    mutating func record(_ text: String, at: Date, quiet: Bool = false) {
        log.insert(Activity(id: UUID().uuidString, at: at, text: text, quiet: quiet), at: 0)
        if log.count > 300 { log.removeLast(log.count - 300) }
    }

    mutating func close(_ text: String, at: Date) {
        done = true
        next = nil
        waiting = false
        paused = false
        draft = nil
        clue = nil
        record(text, at: at)
    }
}
