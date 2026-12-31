import Foundation

/// Capabilities belong to one authenticated device. Missing fields on older
/// Routers never grant a task action.
public struct RouterExecution: Decodable, Sendable, Equatable {
    public struct Host: Decodable, Sendable, Equatable, Identifiable {
        public let id, label: String
        public let online, remote: Bool
        public let botIDs: [String]?
    }

    public let computers: [RouterComputer]?
    public let hosts: [Host]
    public let permissions: Set<String>
    public let mailFrom: String?
    public let device: String
    public let scoped: Bool

    var isValid: Bool {
        let targets = computers ?? []
        return Set(targets.map(\.id)).count == targets.count && targets.allSatisfy(\.valid) &&
            !device.isEmpty && Set(hosts.map(\.id)).count == hosts.count &&
            hosts.allSatisfy { !$0.id.isEmpty && !$0.label.isEmpty }
    }

    public func canDispatch(to host: Host, for botID: String) -> Bool {
        permissions.contains("dispatch") && (!host.remote || permissions.contains("cloud")) &&
            host.online && hosts.contains(host) && host.botIDs?.contains(botID) != false
    }
}

public enum RouterTaskKind: String, Decodable, Sendable {
    case brief, email
}

/// Only explicitly entered text is sent for preparation. Empty email fields
/// on a brief are omitted on the wire, even after switching the task type.
public struct RouterDispatch: Equatable, Sendable {
    public let hostID: String
    public let kind: RouterTaskKind
    public let instruction, to, subject: String

    public init(hostID: String, kind: RouterTaskKind, instruction: String, to: String = "", subject: String = "") {
        self.hostID = hostID
        self.kind = kind
        self.instruction = instruction
        self.to = to
        self.subject = subject
    }

    public var issue: String? {
        guard !hostID.isEmpty else { return "Choose a connected computer." }
        guard !instruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              instruction.utf16.count <= 2000 else { return "Enter up to 2,000 characters." }
        if kind == .email {
            guard to.utf16.count <= 254, to.split(separator: "@", omittingEmptySubsequences: false).count == 2,
                  !to.hasPrefix("@"), !to.hasSuffix("@"),
                  to.rangeOfCharacter(from: .whitespacesAndNewlines.union(.init(charactersIn: ",;<>"))) == nil
            else { return "Enter one recipient’s email address." }
            guard !subject.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  subject.utf16.count <= 160, subject.rangeOfCharacter(from: .newlines) == nil
            else { return "Enter a one-line subject up to 160 characters." }
        }
        return nil
    }
}

public struct RouterTaskCard: Decodable, Sendable, Equatable {
    public let kind: RouterTaskKind
    public let phase, hostID, host: String
    public let remote: Bool
    public let instruction, body: String
    public let revision: Int
    public let to, subject, from: String?
    public let expiresAt: Double?
    public let receipt, requestID, decisionID, copyID: String?
    public let detail: String
    public let resultMessageID: Int?
    public let updatedAt: Double

    public var reviewComplete: Bool {
        kind == .email && phase == "review" && expiresAt != nil &&
            decisionID.flatMap({ UUID(uuidString: $0) }) != nil &&
            from?.isEmpty == false && to?.isEmpty == false && subject?.isEmpty == false &&
            !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    public func canSend(at date: Date) -> Bool {
        reviewComplete && date.timeIntervalSince1970 < (expiresAt ?? 0)
    }

    func valid(for control: RouterControl, isAnswer: (Int) -> Bool) -> Bool {
        guard !phase.isEmpty, !hostID.isEmpty, !host.isEmpty, revision >= 0,
              abs(updatedAt) < 8_640_000_000_000,
              expiresAt.map({ abs($0) < 8_640_000_000_000 }) != false,
              resultMessageID.map({ $0 > control.messageID && isAnswer($0) }) != false,
              control.actions.allSatisfy({ ["start", "stop", "dismiss", "edit", "review", "keep", "send", "check", "handoff", "resume"].contains($0.key) && !$0.label.isEmpty })
        else { return false }
        return !control.actions.contains { $0.key == "send" } || reviewComplete
    }
}

#if os(macOS)
public enum MacTaskAction: String, Sendable {
    case openCopy, opened, openFailed
}

/// Local handoff never accepts an application, path or file name from the network.
public enum PrivateTaskCopy {
    public static func make(_ body: String) throws -> URL {
        let directory = FileManager.default.temporaryDirectory.appending(path: "Proactive-" + UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false,
                                                attributes: [.posixPermissions: 0o700])
        let file = directory.appending(path: "Draft.txt")
        do {
            try Data(body.utf8).write(to: file, options: .withoutOverwriting)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
            return file
        } catch {
            try? FileManager.default.removeItem(at: directory)
            throw error
        }
    }
}
#endif
