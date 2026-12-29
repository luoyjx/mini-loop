import Foundation

/// Conversation, delegation and timers are independent of the work inbox's
/// review state. A delegated job never grants permission to post a draft.
public struct AgentLine: Codable, Sendable, Identifiable, Equatable {
    public enum Role: String, Codable, Sendable { case user, router, alert, result, reminder }
    public enum Offer: String, Codable, Sendable { case pending, accepted, dismissed }
    public let id: String
    public let role: Role
    public let text: String
    public let threadID, jobID, reminderID: String?
    public let at: Int?
    public let stamp: String?
    public internal(set) var offer: Offer?
}

public struct DelegatedWork: Codable, Sendable, Identifiable, Equatable {
    public enum Status: String, Codable, Sendable { case running, completed, failed, cancelled }
    public let id, threadID, title, agent: String
    public internal(set) var status: Status
    public internal(set) var result: String?
    public let startedAt: Int
}

public struct AgentReminder: Codable, Sendable, Identifiable, Equatable {
    public enum Status: String, Codable, Sendable { case scheduled, delivered, cancelled }
    public let id, text: String
    public let dueAt: Int
    public internal(set) var status: Status
}

public struct AssistantChat: Codable, Sendable, Equatable {
    public internal(set) var messages: [AgentLine]
    public internal(set) var jobs: [DelegatedWork]
    public internal(set) var reminders: [AgentReminder]
    public var running: [DelegatedWork] { jobs.filter { $0.status == .running } }
    public var scheduled: [AgentReminder] {
        reminders.filter { $0.status == .scheduled }.sorted { $0.dueAt < $1.dueAt }
    }
}

extension Inbox {
    /// Leave old demo decisions intact when upgrading an office-v1 snapshot.
    public func addingSampleChat(from seed: Inbox) -> Inbox {
        guard sandbox, assistant == nil, seed.sandbox else { return self }
        var copy = self
        copy.assistant = seed.assistant
        copy.assistant?.messages.removeAll { message in
            guard let id = message.threadID else { return false }
            guard let item = thread(id) else { return true }
            return ![.active, .review].contains(item.status) || !available(item.workflowID)
        }
        return copy
    }
}
