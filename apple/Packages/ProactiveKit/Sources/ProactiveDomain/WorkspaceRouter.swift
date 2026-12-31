import Foundation

public enum WorkspaceError: LocalizedError {
    case address, localSetup, unauthorized, forbidden, disconnected, invalid, workspaceChanged, stale, rejected(String)
    public var errorDescription: String? {
        switch self {
        case .address: "Enter an HTTPS address and a valid access token."
        case .localSetup: "Start the Router on this Mac, then reconnect."
        case .forbidden: "This device has read-only access. You can still browse conversations."
        case .unauthorized: "Check your Router access token and reconnect."
        case .disconnected: "Can’t reach the Router. Check the connection and try again."
        case .invalid: "This Router returned an unreadable conversation."
        case .workspaceChanged: "The Router workspace changed. Disconnect and reconnect."
        case .stale: "This item changed. Check the latest message before trying again."
        case .rejected(let text): text
        }
    }
}

public enum RouterAccess: String, Decodable, Sendable {
    case read, chat, owner
}

public struct RouterControl: Decodable, Equatable, Identifiable, Sendable {
    public struct Action: Decodable, Equatable, Sendable {
        public let key, label: String
    }
    public let id: String
    public let messageID, version: Int
    public let label: String
    public let actions: [Action]
    public let card: RouterTaskCard?
}

public struct RouterReceipt: Decodable, Sendable, Equatable {
    public struct Source: Decodable, Sendable, Equatable {
        public let id, version: String
        public let updatedAt: Double
    }
    public let jobID, botID, inputs, result: String
    public let attempt: Int
    public let completedAt: Double
    public let source: Source?
}

public struct RouterSnapshot: Decodable, Sendable {
    struct Message: Decodable, Sendable {
        let role, text: String
        let at: Double
        let briefSources: [Int]?
        let receipt: RouterReceipt?
        let modelInfo: RouterModelInfo?
        let inReplyToText, requestID: String?
    }
    struct Reminder: Decodable, Sendable {
        let id, messageID, version: Int
        let botID, state, title: String
        let isBrief: Bool
        let due: Double?
    }
    struct Project: Decodable, Sendable {
        let id, version: Int
        let previousID, progressID: Int?
        let topic, person, status: String
        let zh: Bool
        let noteIDs: [Int]

        var draft: CheckInDraft { CheckInDraft(recipient: person, topic: topic, chinese: zh) }

        // Validate against the merged messages, since both a previous draft
        // and an earlier update may be outside the incoming delta.
        func valid(in messages: [Message], offers: Set<Int>) -> Bool {
            func request(_ index: Int) -> ProjectRequest? {
                guard messages.indices.contains(index), messages[index].role == "user",
                      let input = ProjectRequest.parse(messages[index].text),
                      draft.projectKey == input.draft.projectKey else { return nil }
                return input
            }
            func draftAt(_ index: Int) -> CheckInDraft? {
                guard index > 0, messages.indices.contains(index), messages[index].role == "bot",
                      messages[index].briefSources != nil, let input = request(index - 1),
                      input.kind.createsDraft, messages[index].text.hasPrefix(input.draft.opening + "\n\n")
                else { return nil }
                return input.draft
            }
            guard offers.contains(id), draftAt(id) == draft, version >= id,
                  messages.indices.contains(version), messages[version].role == "bot",
                  let event = request(version - 1) else { return false }
            switch status {
            case "draft": guard version == id else { return false }
            case "waiting": guard event.kind == .sent else { return false }
            case "done": guard event.kind == .finish else { return false }
            default: return false
            }
            if let previousID, previousID >= id || draftAt(previousID) == nil { return false }
            if let progressID, progressID >= id || request(progressID)?.progress == nil { return false }
            guard noteIDs.count <= 3 else { return false }
            var before = messages.count
            for index in noteIDs {
                guard index >= 0, index < before, messages[index].role == "user" else { return false }
                before = index
            }
            return true
        }
    }
    struct Conversation: Decodable, Sendable {
        let id, name: String
        var messages: [Message]
        let messageStart, messageCount: Int?
        let followUps: [Reminder]?
        let projects: [Project]?
        let controls: [RouterControl]?
        let provider: String?
    }
    // Wire data is never passed to the UI until every suffix and reference
    // has been checked against the exact snapshot used to request it.
    private struct Wire: Decodable, Sendable {
        let workspaceID: String
        let revision: Int
        let baseRevision: Int?
        let timeZone: String?
        var selectedID: String?
        var bots: [Conversation]
        let sources: [String]
        let models: RouterModels?
        let capabilities: [String]?
        let access: RouterAccess?
        let execution: RouterExecution?
    }

    private var value: Wire
    public var workspaceID: String { value.workspaceID }
    public var revision: Int { value.revision }
    public var timeZone: String? { value.timeZone }
    public var selectedID: String? { value.selectedID }
    var bots: [Conversation] { value.bots }
    public var sources: [String] { value.sources }
    public var models: RouterModels? { value.models }
    public var execution: RouterExecution? { value.execution }
    public var access: RouterAccess { value.access ?? .chat }
    public var capabilities: Set<String> { Set(value.capabilities ?? []) }
    public var isIncremental: Bool { value.baseRevision != nil }

    var baseHeader: String? {
        guard capabilities.contains("delta"), workspaceID.utf8.count <= 128,
              workspaceID.utf8.allSatisfy({
                  (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) ||
                  $0 == 45 || $0 == 46 || $0 == 95
              }) else { return nil }
        return "\(workspaceID):\(revision)"
    }

    public init(from decoder: any Decoder) throws {
        try self.init(Wire(from: decoder), after: nil)
    }

    static func decode(_ data: Data, after base: Self? = nil) throws -> Self {
        guard let frame = try? JSONDecoder().decode(Wire.self, from: data) else { throw WorkspaceError.invalid }
        return try Self(frame, after: base)
    }

    private init(_ frame: Wire, after base: Self?) throws {
        guard frame.models?.isValid != false, frame.execution?.isValid != false, !frame.workspaceID.isEmpty,
              frame.revision >= 0, !frame.bots.isEmpty else { throw WorkspaceError.invalid }
        let ids = Set(frame.bots.map(\.id))
        guard ids.count == frame.bots.count, frame.selectedID.map(ids.contains) != false else {
            throw WorkspaceError.invalid
        }
        if let base {
            guard frame.workspaceID == base.workspaceID else { throw WorkspaceError.workspaceChanged }
            guard frame.revision >= base.revision, base.bots.allSatisfy({ ids.contains($0.id) })
            else { throw WorkspaceError.invalid }
        }
        let old = Dictionary(uniqueKeysWithValues: (base?.bots ?? []).map { ($0.id, $0) })
        if let revision = frame.baseRevision {
            guard base?.revision == revision, frame.revision >= revision,
                  frame.revision != revision || ids.count == old.count else { throw WorkspaceError.invalid }
        }
        value = frame
        for i in frame.bots.indices {
            let patch = frame.bots[i]
            let prior = old[patch.id]?.messages ?? []
            var start = 0
            if let revision = frame.baseRevision {
                guard patch.messageStart == prior.count, let total = patch.messageCount, total >= prior.count,
                      total - prior.count == patch.messages.count,
                      frame.revision != revision || patch.messages.isEmpty else { throw WorkspaceError.invalid }
                start = prior.count
                if start > 0 {
                    // Metadata-only changes share the existing array without copying it.
                    value.bots[i].messages = patch.messages.isEmpty ? prior : prior + patch.messages
                }
            } else {
                guard patch.messageStart == nil, patch.messageCount == nil,
                      patch.messages.count >= prior.count else { throw WorkspaceError.invalid }
            }
            let bot = value.bots[i]
            guard !bot.id.isEmpty, Bot.cleanName(bot.name) == bot.name else { throw WorkspaceError.invalid }
            for index in start..<bot.messages.count {
                let row = bot.messages[index]
                guard ["user", "bot"].contains(row.role), row.at.isFinite,
                      abs(row.at) < 8_640_000_000_000 else { throw WorkspaceError.invalid }
                if let model = row.modelInfo {
                    guard row.role == "bot", !model.provider.isEmpty, !model.model.isEmpty,
                          (model.inputTokens ?? 0) >= 0, (model.outputTokens ?? 0) >= 0,
                          (model.firstTokenMs ?? 0) >= 0, (model.costUSD ?? 0) >= 0
                    else { throw WorkspaceError.invalid }
                }
                if let receipt = row.receipt {
                    guard row.role == "bot", receipt.botID == bot.id, receipt.attempt > 0,
                          abs(receipt.completedAt) < 8_640_000_000_000,
                          receipt.source.map({ abs($0.updatedAt) < 8_640_000_000_000 }) != false
                    else { throw WorkspaceError.invalid }
                }
                if let refs = row.briefSources {
                    guard row.role == "bot", Set(refs).count == refs.count,
                          refs.allSatisfy({ (0..<index).contains($0) && bot.messages[$0].role == "user" })
                    else { throw WorkspaceError.invalid }
                }
            }
            func isAnswer(_ index: Int) -> Bool {
                bot.messages.indices.contains(index) && bot.messages[index].role == "bot"
            }
            var buttons = Set<Int>()
            for item in bot.followUps ?? [] {
                guard item.botID == bot.id, item.version >= 0, isAnswer(item.id),
                      item.messageID >= item.id, isAnswer(item.messageID), buttons.insert(item.messageID).inserted,
                      let state = BotFollowUp.State(rawValue: item.state),
                      state != .scheduled || item.due != nil,
                      item.due.map({ abs($0) < 8_640_000_000_000 }) != false else { throw WorkspaceError.invalid }
            }
            if let projects = bot.projects {
                var seen = Set<String>()
                let offers = Set((bot.followUps ?? []).filter { !$0.isBrief }.map(\.id))
                for project in projects {
                    guard project.valid(in: bot.messages, offers: offers),
                          seen.insert(project.draft.projectKey).inserted else { throw WorkspaceError.invalid }
                }
            }
            var controls = Set<String>()
            for item in bot.controls ?? [] {
                // A pending model turn belongs to the user message that initiated it.
                let validTarget = item.isStreaming
                    ? bot.messages.indices.contains(item.messageID) && bot.messages[item.messageID].role == "user"
                    : isAnswer(item.messageID)
                guard validTarget, item.card?.valid(for: item, isAnswer: isAnswer) != false,
                      !item.id.isEmpty, controls.insert(item.id).inserted, item.version >= 0,
                      Set(item.actions.map(\.key)).count == item.actions.count else { throw WorkspaceError.invalid }
            }
        }
    }

    // Never repeat a mutation if the Router accepted it but its delta did not
    // fit. Read one complete snapshot, preserving any create receipt by ID.
    static func reconcile(_ data: Data, after base: Self?,
                          reload: () async throws -> Data) async throws -> Self {
        do { return try decode(data, after: base) }
        catch WorkspaceError.invalid {
            guard let base, base.baseHeader != nil else { throw WorkspaceError.invalid }
            struct Receipt: Decodable {
                let workspaceID: String
                let selectedID: String?
                let revision: Int
            }
            let receipt = try? JSONDecoder().decode(Receipt.self, from: data)
            if let receipt, receipt.workspaceID != base.workspaceID { throw WorkspaceError.workspaceChanged }
            try Task.checkCancellation()
            var full = try decode(await reload())
            guard full.workspaceID == base.workspaceID else { throw WorkspaceError.workspaceChanged }
            guard let receipt, full.revision >= max(base.revision, receipt.revision) else { throw WorkspaceError.invalid }
            if let selected = receipt.selectedID {
                guard full.bots.contains(where: { $0.id == selected }) else { throw WorkspaceError.invalid }
                full.value.selectedID = selected
            }
            return full
        }
    }
}

/// Only these typed actions can leave the native client. In particular there
/// is no way to submit the local transcript, a draft list, or a scheduler tick.
public enum RouterOperation: Sendable, Equatable {
    case create(String)
    case rename(botID: String, name: String, previousName: String)
    case send(botID: String, text: String)
    case model(botID: String, provider: String, previousProvider: String)
    case act(BotFollowUp, BotFollowUp.Action)
    case dispatch(botID: String, task: RouterDispatch)
    #if os(macOS)
    case macCopy(botID: String, item: RouterControl, action: MacTaskAction)
    #endif
    case control(botID: String, item: RouterControl, action: String, editedBody: String? = nil)

    func payload(workspaceID: String, requestID: String, expectedProvider: String) throws -> Data {
        var body: [String: Any] = ["workspaceID": workspaceID, "requestID": requestID]
        switch self {
        case .create(let name):
            body["type"] = "create"
            body["name"] = name
        case .rename(let id, let name, let previous):
            body["type"] = "rename"
            body["botID"] = id
            body["name"] = name
            body["previousName"] = previous
        case .send(let id, let text):
            body["type"] = "send"
            body["botID"] = id
            body["text"] = text
            body["expectedProvider"] = expectedProvider
        case .model(let id, let choice, let old):
            body["type"] = "model"
            body["botID"] = id
            body["provider"] = choice
            body["previousProvider"] = old
        case .act(let item, let action):
            guard let version = item.routerVersion else { throw WorkspaceError.stale }
            body["type"] = "act"
            body["botID"] = item.botID
            body["id"] = item.id - 1
            body["messageID"] = item.messageID - 1
            body["version"] = version
            body["action"] = action.rawValue
        case .dispatch(let id, let task):
            if let issue = task.issue { throw WorkspaceError.rejected(issue) }
            body["type"] = "dispatch"
            body["botID"] = id
            body["hostID"] = task.hostID
            body["kind"] = task.kind.rawValue
            body["instruction"] = task.instruction
            if task.kind == .email {
                body["to"] = task.to
                body["subject"] = task.subject
            }
        #if os(macOS)
        case .macCopy(let id, let item, let action):
            guard let card = item.card, !card.remote, card.kind == .email,
                  card.phase == "handoff", !card.body.isEmpty else { throw WorkspaceError.stale }
            if action == .openCopy {
                guard card.copyID == nil, item.actions.contains(where: { $0.key == "resume" })
                else { throw WorkspaceError.stale }
            } else {
                guard let copyID = card.copyID, !copyID.isEmpty else { throw WorkspaceError.stale }
                body["copyID"] = copyID
            }
            body["type"] = "control"
            body["botID"] = id
            body["id"] = item.id
            body["version"] = item.version
            body["action"] = action.rawValue
        #endif
        case .control(let id, let item, let action, let editedBody):
            guard item.actions.contains(where: { $0.key == action }) else { throw WorkspaceError.stale }
            if action == "edit", item.card != nil {
                guard let editedBody, editedBody.utf16.count <= 4000,
                      !editedBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                else { throw WorkspaceError.rejected("Enter a draft of up to 4,000 characters.") }
                body["body"] = editedBody
            } else if editedBody != nil {
                throw WorkspaceError.stale
            }
            if action == "start", let card = item.card {
                body["hostID"] = card.hostID
            }
            if action == "send" {
                guard let card = item.card, let decisionID = card.decisionID, card.canSend(at: Date())
                else { throw WorkspaceError.stale }
                body["decisionID"] = decisionID
            }
            body["type"] = "control"
            body["botID"] = id
            body["id"] = item.id
            body["version"] = item.version
            body["action"] = action
        }
        return try JSONSerialization.data(withJSONObject: body, options: [.sortedKeys])
    }
}

public struct RouterRequest: Sendable {
    public var requestID: String { id }
    let body: Data
    let key: String
    let id: String
}

/// This transport is distinct from the unauthenticated historical inbox
/// sample. Only a private local setup file can select a cleartext endpoint.
public struct WorkspaceRouter: Sendable {
    public let endpoint: URL
    private let token: String
    private let local: Bool

    // A device grant must not reopen another credential’s drafts or retry IDs.
    // The file name contains only the digest of this key.
    func profileKey(for snapshot: RouterSnapshot) -> Data {
        var identity = endpoint.absoluteString + "\n" + snapshot.workspaceID
        if snapshot.access != .owner { identity += "\n" + token }
        return Data(identity.utf8)
    }
    #if os(macOS)
    private var managedSetup: URL?
    private var modelSetup: URL?
    #endif

    public init(address: String, token: String) throws {
        try self.init(address: address, token: token, local: false)
    }

    private init(address: String, token: String, local: Bool) throws {
        let auth = token.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: address.trimmingCharacters(in: .whitespacesAndNewlines),
                            encodingInvalidCharacters: false),
              let host = url.host, !host.isEmpty, url.user == nil, url.password == nil,
              url.query == nil, url.fragment == nil, !auth.isEmpty, auth.utf8.count <= 4096,
              auth.unicodeScalars.allSatisfy({ (33...126).contains($0.value) }),
              local ? (url.scheme == "http" && host == "127.0.0.1" && url.port != nil && ["", "/"].contains(url.path))
                    : url.scheme == "https" else { throw WorkspaceError.address }
        endpoint = url
        self.token = auth
        self.local = local
    }

    #if os(macOS)
    public static func onMac(file: URL) throws -> WorkspaceRouter {
        struct Setup: Decodable {
            let url, token: String
            let managedSources: Bool?
            let managedModels: Bool?
        }
        let keys = try? FileManager.default.attributesOfItem(atPath: file.path)
        guard keys?[.type] as? FileAttributeType == .typeRegular,
              (keys?[.ownerAccountID] as? NSNumber)?.uint32Value == getuid(),
              let mode = (keys?[.posixPermissions] as? NSNumber)?.uint16Value, mode & 0o077 == 0,
              let size = (keys?[.size] as? NSNumber)?.intValue, size > 0, size <= 8192,
              let setup = try? JSONDecoder().decode(Setup.self, from: Data(contentsOf: file)),
              var result = try? WorkspaceRouter(address: setup.url, token: setup.token, local: true)
        else { throw WorkspaceError.localSetup }
        if setup.managedSources == true, file.lastPathComponent == "connection.json" {
            result.managedSetup = file
        }
        if setup.managedModels == true, file.lastPathComponent == "connection.json" {
            result.modelSetup = file
        }
        return result
    }

    public var modelSettings: RouterModelSettings? {
        modelSetup.map { RouterModelSettings(setup: $0, client: self) }
    }

    public var projectFiles: RouterProjectFiles? {
        managedSetup.map { RouterProjectFiles(setup: $0, client: self) }
    }

    func checkSetup(_ file: URL) throws {
        let current = try Self.onMac(file: file)
        guard current.managedSetup == managedSetup, current.modelSetup == modelSetup,
              current.endpoint == endpoint,
              current.token == token else { throw WorkspaceError.workspaceChanged }
    }

    public var phonePreview: URL? {
        guard local, var parts = URLComponents(url: endpoint, resolvingAgainstBaseURL: false) else { return nil }
        parts.path = "/connected/phone.html"
        parts.percentEncodedFragment = "token=" + (token.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")
        return parts.url
    }
    #endif

    public func fetch(since: Int? = nil) async throws -> RouterSnapshot? {
        var url = endpoint.appending(path: "v1/workspace")
        if let since { url = url.appending(queryItems: [URLQueryItem(name: "since", value: String(since))]) }
        guard let bytes = try await perform(url, body: nil) else { return nil }
        return try RouterSnapshot.decode(bytes)
    }

    public func fetch(updating base: RouterSnapshot) async throws -> RouterSnapshot? {
        let url = endpoint.appending(path: "v1/workspace")
            .appending(queryItems: [URLQueryItem(name: "since", value: String(base.revision))])
        guard let data = try await perform(url, body: nil, base: base) else { return nil }
        return try await resolve(data, updating: base)
    }

    private func resolve(_ data: Data, updating base: RouterSnapshot?) async throws -> RouterSnapshot {
        try await RouterSnapshot.reconcile(data, after: base) {
            guard let full = try await perform(endpoint.appending(path: "v1/workspace"), body: nil)
            else { throw WorkspaceError.invalid }
            return full
        }
    }

    public func computerClient(workspaceID: String, botID: String) -> ComputerClient {
        ComputerClient(url: endpoint.appending(path: "v1/computers"), token: token,
                       workspaceID: workspaceID, botID: botID)
    }

    public func streams() async throws -> RouterStreams {
        let url = endpoint.appending(path: "v1/streams")
        guard let bytes = try await perform(url, body: nil, limit: 1_048_576),
              let frame = try? JSONDecoder().decode(RouterStreams.self, from: bytes)
        else { throw WorkspaceError.invalid }
        return frame
    }

    public func submit(_ command: RouterRequest, updating base: RouterSnapshot? = nil) async throws -> RouterSnapshot {
        guard let result = try await perform(endpoint.appending(path: "v1/commands"), body: command.body, base: base)
        else { throw WorkspaceError.invalid }
        return try await resolve(result, updating: base)
    }

    private func perform(_ url: URL, body: Data?, base: RouterSnapshot? = nil, limit: Int = 32 * 1024 * 1024) async throws -> Data? {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.urlCredentialStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 10
        config.timeoutIntervalForResource = 20
        let session = URLSession(configuration: config, delegate: RefuseRedirect(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        var request = URLRequest(url: url)
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        if let header = base?.baseHeader { request.setValue(header, forHTTPHeaderField: "X-Proactive-Base") }
        if let body {
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = body
        }
        do {
            let (bytes, response) = try await session.bytes(for: request)
            guard let http = response as? HTTPURLResponse else { throw WorkspaceError.disconnected }
            switch http.statusCode {
            case 204 where body == nil: return nil
            case 401: throw WorkspaceError.unauthorized
            case 403: throw WorkspaceError.forbidden
            case 409: throw WorkspaceError.stale
            case 200, 400, 404, 422, 429: break
            default: throw WorkspaceError.disconnected
            }
            let limit = http.statusCode == 200 ? limit : 8192
            guard http.mimeType == "application/json", response.expectedContentLength <= limit
            else { throw WorkspaceError.invalid }
            var data = Data()
            for try await byte in bytes {
                guard data.count < limit else { throw WorkspaceError.invalid }
                data.append(byte)
            }
            if http.statusCode != 200 {
                struct Failure: Decodable { let error: String }
                let reason = try? JSONDecoder().decode(Failure.self, from: data).error
                throw WorkspaceError.rejected(String((reason ?? "The Router declined this request.").prefix(175)))
            }
            return data
        } catch let error as WorkspaceError { throw error }
        catch { throw WorkspaceError.disconnected }
    }
}
