import Foundation

public enum WorkspaceError: LocalizedError {
    case address, localSetup, unauthorized, disconnected, invalid, workspaceChanged, stale, rejected(String)
    public var errorDescription: String? {
        switch self {
        case .address: "Enter an HTTPS address and a valid access token."
        case .localSetup: "Start the Router on this Mac, then reconnect."
        case .unauthorized: "Check your Router access token and reconnect."
        case .disconnected: "Can’t reach the Router. Check the connection and try again."
        case .invalid: "This Router returned an unreadable conversation."
        case .workspaceChanged: "The Router workspace changed. Disconnect and reconnect."
        case .stale: "This item changed. Check the latest message before trying again."
        case .rejected(let text): text
        }
    }
}

public struct RouterControl: Decodable, Equatable, Identifiable, Sendable {
    public struct Action: Decodable, Equatable, Sendable {
        public let key, label: String
    }
    public let id: String
    public let messageID, version: Int
    public let label: String
    public let actions: [Action]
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
        let inReplyToText: String?
    }
    struct Reminder: Decodable, Sendable {
        let id, messageID, version: Int
        let botID, state, title: String
        let isBrief: Bool
        let due: Double?
    }
    struct Conversation: Decodable, Sendable {
        let id, name: String
        let messages: [Message]
        let followUps: [Reminder]?
        let controls: [RouterControl]?
        let provider: String?
    }
    public let workspaceID: String
    public let revision: Int
    public let timeZone: String?
    public let selectedID: String?
    let bots: [Conversation]
    public let sources: [String]
    public let models: RouterModels?

    static func decode(_ data: Data) throws -> Self {
        guard let input = try? JSONDecoder().decode(Self.self, from: data),
              input.models?.isValid != false,
              !input.workspaceID.isEmpty, input.revision >= 0, !input.bots.isEmpty,
              Set(input.bots.map(\.id)).count == input.bots.count else { throw WorkspaceError.invalid }
        for bot in input.bots {
            guard !bot.id.isEmpty, Bot.cleanName(bot.name) == bot.name else { throw WorkspaceError.invalid }
            for (index, row) in bot.messages.enumerated() {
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
            var controls = Set<String>()
            for item in bot.controls ?? [] {
                // A pending model turn belongs to the user message that initiated it.
                let validTarget = item.isStreaming
                    ? bot.messages.indices.contains(item.messageID) && bot.messages[item.messageID].role == "user"
                    : isAnswer(item.messageID)
                guard validTarget, !item.id.isEmpty, controls.insert(item.id).inserted, item.version >= 0,
                      Set(item.actions.map(\.key)).count == item.actions.count else { throw WorkspaceError.invalid }
            }
        }
        return input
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
    case control(botID: String, item: RouterControl, action: String)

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
        case .control(let id, let item, let action):
            guard item.actions.contains(where: { $0.key == action }) else { throw WorkspaceError.stale }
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

    public func streams() async throws -> RouterStreams {
        let url = endpoint.appending(path: "v1/streams")
        guard let bytes = try await perform(url, body: nil, limit: 1_048_576),
              let frame = try? JSONDecoder().decode(RouterStreams.self, from: bytes)
        else { throw WorkspaceError.invalid }
        return frame
    }

    public func submit(_ command: RouterRequest) async throws -> RouterSnapshot {
        guard let result = try await perform(endpoint.appending(path: "v1/commands"), body: command.body)
        else { throw WorkspaceError.invalid }
        return try RouterSnapshot.decode(result)
    }

    private func perform(_ url: URL, body: Data?, limit: Int = 32 * 1024 * 1024) async throws -> Data? {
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
            case 401, 403: throw WorkspaceError.unauthorized
            case 409: throw WorkspaceError.stale
            case 200, 400, 404, 429: break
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
