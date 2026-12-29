import Foundation

public struct RouterClient: Sendable {
    public let endpoint: URL
    private let token: String
    public init(address: String, token: String = "") throws {
        let input = address.trimmingCharacters(in: .whitespacesAndNewlines)
        let auth = token.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URL(string: input, encodingInvalidCharacters: false),
              url.user == nil, url.password == nil, url.fragment == nil, url.query == nil,
              let host = url.host, !host.isEmpty,
              url.scheme == "https" || (url.scheme == "http" && host == "127.0.0.1" && auth.isEmpty),
              auth.unicodeScalars.allSatisfy({ (33...126).contains($0.value) }) else {
            throw EndpointError()
        }
        endpoint = url
        self.token = auth
    }

    public struct EndpointError: LocalizedError {
        public var errorDescription: String? {
            "Enter an HTTPS base URL. HTTP is only available on 127.0.0.1 without a token."
        }
    }

    public func fetch(_ command: InboxCommand? = nil) async throws -> Inbox {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.urlCredentialStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 20
        let session = URLSession(configuration: config, delegate: RefuseRedirect(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let path = command == nil ? "v1/inbox" : "v1/commands"
        var request = URLRequest(url: endpoint.appendingPathComponent(path))
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if !token.isEmpty { request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization") }
        if let command {
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try JSONEncoder().encode(command)
        }
        do {
            let (bytes, response) = try await session.bytes(for: request)
            guard let http = response as? HTTPURLResponse else { throw InboxError.connection }
            switch http.statusCode {
            case 401, 403: throw InboxError.unauthorized
            case 409: throw InboxError.stale
            case 200: break
            default: throw InboxError.connection
            }
            guard http.mimeType == "application/json", response.expectedContentLength <= Inbox.maxBytes else {
                throw InboxError.invalid
            }
            var data = Data()
            for try await byte in bytes {
                guard data.count < Inbox.maxBytes else { throw InboxError.invalid }
                data.append(byte)
            }
            return try Inbox.decode(data)
        } catch InboxError.unauthorized { throw InboxError.unauthorized }
        catch InboxError.stale { throw InboxError.stale }
        catch {
            if command != nil { throw InboxError.uncertain }
            throw (error as? InboxError) ?? .connection
        }
    }
}

private final class RefuseRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest) async -> URLRequest? { nil }
}
