import Foundation

/// The wire format is shared by the app, a fixture and the independent Router.
/// No model prompts, tool names or executable view descriptions cross this boundary.
public struct WorkConnector: Codable, Sendable, Identifiable, Equatable {
    public let id, name, scope: String
    public internal(set) var enabled: Bool
}

public struct Workflow: Codable, Sendable, Identifiable, Equatable {
    public let id, name, description: String
    public let connectorIDs: [String]
    public internal(set) var enabled: Bool
}

public struct WorkSource: Codable, Sendable, Identifiable, Equatable {
    public let id, connectorID, title, excerpt, stamp: String
}

public struct WorkDraft: Codable, Sendable, Equatable {
    public let connectorID, destination, verb: String
    public internal(set) var body: String
}

public struct WorkMessage: Codable, Sendable, Identifiable, Equatable {
    public enum Role: String, Codable, Sendable { case user, router, receipt }
    public let id: String
    public let role: Role
    public let text: String
}

public struct WorkThread: Codable, Sendable, Identifiable, Equatable {
    public enum Status: String, Codable, Sendable { case review, active, done, snoozed }
    public let id, workflowID, title, summary, stamp, reason: String
    public internal(set) var status: Status
    public internal(set) var sources: [WorkSource]
    public internal(set) var action: WorkDraft?
    public internal(set) var messages: [WorkMessage]
}

public enum InboxError: LocalizedError {
    case invalid, stale, unavailable, input, connection, unauthorized, uncertain
    public var errorDescription: String? {
        switch self {
        case .invalid: "This workspace doesn't match the Router v1 contract."
        case .stale: "The thread changed. Review the latest version before deciding."
        case .unavailable: "Check the workflow and its connectors before continuing."
        case .input: "Enter a message of up to 4,000 characters."
        case .connection: "Couldn't reach the Router. Check the address and try again."
        case .unauthorized: "This Router denied access. Check your session token."
        case .uncertain: "No confirmation received. Refresh the inbox before taking further action."
        }
    }
}

public struct InboxCommand: Codable, Sendable {
    public enum Kind: String, Codable, Sendable {
        case approve, decline, snooze, resume, reply, workflow, connector, refresh
        case chat, delegate, acceptHelp, dismissHelp, schedule, cancelJob, cancelReminder
    }
    public let id: String
    public let revision: Int
    public let kind: Kind
    public let targetID: String
    public let text: String?
    public let enabled: Bool?
    public let dueAt: Int?

    public init(_ kind: Kind, _ target: String, revision: Int, text: String? = nil, enabled: Bool? = nil, dueAt: Int? = nil) {
        id = UUID().uuidString
        self.revision = revision
        self.kind = kind
        targetID = target
        self.text = text
        self.enabled = enabled
        self.dueAt = dueAt
    }

    public static func accepts(_ value: String) -> Bool {
        !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && value.utf16.count <= 4000
    }
}

public struct Inbox: Codable, Sendable, Equatable {
    public let version: Int
    public internal(set) var revision: Int
    public let workspace: String
    public let sandbox: Bool
    public internal(set) var connectors: [WorkConnector]
    public internal(set) var workflows: [Workflow]
    public internal(set) var threads: [WorkThread]
    public internal(set) var assistant: AssistantChat?

    public static func sample(_ data: Data) throws -> Self {
        // The phone loads the same file as a script. Swift only decodes JSON.
        let prefix = Data("globalThis.proactiveSample = ".utf8)
        guard data.starts(with: prefix) else { throw InboxError.invalid }
        return try decode(Data(data.dropFirst(prefix.count)), local: true)
    }

    public func connector(_ id: String) -> WorkConnector? { connectors.first { $0.id == id } }
    public func workflow(_ id: String) -> Workflow? { workflows.first { $0.id == id } }
    public func thread(_ id: String) -> WorkThread? { threads.first { $0.id == id } }

    public func available(_ id: String) -> Bool {
        guard let flow = workflow(id), flow.enabled else { return false }
        return flow.connectorIDs.allSatisfy { connector($0)?.enabled == true }
    }

    public static let maxBytes = 2 * 1024 * 1024
    public static func decode(_ data: Data, local: Bool = false) throws -> Self {
        guard data.count <= maxBytes, let inbox = try? JSONDecoder().decode(Self.self, from: data),
              inbox.version == 1, inbox.revision >= 0, inbox.revision < Int.max - 1,
              !local || inbox.sandbox, !inbox.workspace.isEmpty else { throw InboxError.invalid }
        func unique(_ ids: [String]) -> Bool {
            ids.count == Set(ids).count && ids.allSatisfy { !$0.isEmpty && $0.utf8.count <= 256 }
        }
        guard unique(inbox.threads.map(\.id)), unique(inbox.connectors.map(\.id)),
              unique(inbox.workflows.map(\.id)) else { throw InboxError.invalid }
        let apps = Set(inbox.connectors.map(\.id))
        let flows = Dictionary(uniqueKeysWithValues: inbox.workflows.map { ($0.id, Set($0.connectorIDs)) })
        for flow in inbox.workflows {
            guard unique(flow.connectorIDs), Set(flow.connectorIDs).isSubset(of: apps) else { throw InboxError.invalid }
        }
        for item in inbox.threads {
            guard let allowed = flows[item.workflowID], unique(item.sources.map(\.id)),
                  unique(item.messages.map(\.id)), item.sources.allSatisfy({ allowed.contains($0.connectorID) }),
                  item.status != .review || item.action != nil else { throw InboxError.invalid }
            if let action = item.action {
                guard allowed.contains(action.connectorID), InboxCommand.accepts(action.body),
                      InboxCommand.accepts(action.destination), InboxCommand.accepts(action.verb) else { throw InboxError.invalid }
            }
        }
        if let chat = inbox.assistant {
            let ids = Set(inbox.threads.map(\.id))
            guard unique(chat.messages.map(\.id)), unique(chat.jobs.map(\.id)), unique(chat.reminders.map(\.id)),
                  chat.jobs.allSatisfy({ ids.contains($0.threadID) && $0.startedAt >= 0 }),
                  chat.reminders.allSatisfy({ (0...253402300799).contains($0.dueAt) && InboxCommand.accepts($0.text) }),
                  chat.messages.allSatisfy({ msg in
                      (msg.threadID.map(ids.contains) ?? true) && !msg.text.isEmpty &&
                      (msg.offer == nil || (msg.role == .alert && msg.threadID != nil))
                  }) else { throw InboxError.invalid }
        }
        return inbox
    }
}
