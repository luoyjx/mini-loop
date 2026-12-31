import Foundation
import ImageIO

public struct RouterComputer: Decodable, Identifiable, Equatable, Sendable {
    public enum Kind: String, Decodable, Sendable { case browser, desktop, vnc }
    public enum Transport: String, Decodable, Sendable { case web, vnc }
    public enum Access: String, Decodable, Sendable { case open, view, control }
    public let id, label, destination, version: String
    public let kind: Kind
    public let transport: Transport
    public let access: Access
    public let botIDs: [String]

    var valid: Bool {
        guard !id.isEmpty, !version.isEmpty, !label.isEmpty, !destination.isEmpty,
              !botIDs.isEmpty, botIDs.allSatisfy({ !$0.isEmpty }) else { return false }
        return transport == .web ? approvedURL(destination) != nil : access != .open
    }

    // Open only the exact destination shown in the current review. Neither
    // a server-supplied redirect nor an alternate scheme is a launch target.
    func approvedURL(_ value: String) -> URL? {
        guard transport == .web, access == .open, value.utf8.elementsEqual(destination.utf8),
              let url = URL(string: value, encodingInvalidCharacters: false),
              url.scheme == "https", url.host?.isEmpty == false,
              url.user == nil, url.password == nil, url.query == nil, url.fragment == nil,
              !value.contains("\\"), url.absoluteString == value else { return nil }
        return url
    }

    func permits(_ mode: Access, in botID: String) -> Bool {
        valid && botIDs.contains(botID) &&
        (access == mode || (access == .control && mode == .view))
    }
}

public struct ComputerDisplay: Decodable, Sendable {
    let sessionID: String
    public let width, height: Int
    public let mode: RouterComputer.Access
    public let expiresAt: Double

    func valid(for requested: RouterComputer.Access, now: Double) -> Bool {
        !sessionID.isEmpty && sessionID.utf8.count <= 256 && mode == requested && mode != .open &&
            (1...4096).contains(width) && (1...4096).contains(height) && width * height <= 8_400_000 &&
            expiresAt > now && expiresAt <= now + 960
    }

    // Map a gesture in an aspect-fit view back to a source pixel. Ignore
    // taps in the letterbox and clamp the trailing edge to the last pixel.
    public func pixel(at point: CGPoint, in box: CGSize) -> (x: Int, y: Int)? {
        let scale = min(box.width / CGFloat(width), box.height / CGFloat(height))
        guard scale.isFinite, scale > 0 else { return nil }
        let x = (point.x - box.width / 2) / scale + CGFloat(width) / 2
        let y = (point.y - box.height / 2) / scale + CGFloat(height) / 2
        guard x >= 0, y >= 0, x <= CGFloat(width), y <= CGFloat(height) else { return nil }
        return (min(Int(x), width - 1), min(Int(y), height - 1))
    }

    func decode(_ data: Data) throws -> CGImage {
        guard data.count <= 36 * 1024 * 1024,
              data.starts(with: [137,80,78,71,13,10,26,10]),
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              CGImageSourceGetCount(source) == 1,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              properties[kCGImagePropertyPixelWidth] as? Int == width,
              properties[kCGImagePropertyPixelHeight] as? Int == height,
              let image = CGImageSourceCreateImageAtIndex(source, 0,
                [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
        else { throw WorkspaceError.invalid }
        return image
    }
}

public enum ComputerInput: Sendable {
    public enum Pointer: String, CaseIterable, Sendable { case click, rightClick, scrollUp, scrollDown }
    public enum Key: String, CaseIterable, Sendable {
        case enter = "Enter", tab = "Tab", escape = "Escape", backspace = "Backspace", delete = "Delete"
        case left = "ArrowLeft", right = "ArrowRight", up = "ArrowUp", down = "ArrowDown"
        case home = "Home", end = "End", pageUp = "PageUp", pageDown = "PageDown"
    }
    case pointer(Pointer, x: Int, y: Int)
    case text(String)
    case key(Key)

    public static func accepts(_ text: String) -> Bool {
        (1...120).contains(text.utf8.count) && text.utf8.allSatisfy { (32...126).contains($0) }
    }

    func fields(for display: ComputerDisplay) throws -> [String: Any] {
        guard display.mode == .control, display.expiresAt > Date.now.timeIntervalSince1970
        else { throw WorkspaceError.stale }
        switch self {
        case let .pointer(action, x, y):
            guard (0..<display.width).contains(x), (0..<display.height).contains(y)
            else { throw WorkspaceError.invalid }
            return ["action": action.rawValue, "x": x, "y": y]
        case let .key(key):
            return ["action": "key", "key": key.rawValue]
        case let .text(text):
            guard Self.accepts(text) else { throw WorkspaceError.invalid }
            return ["action": "text", "text": text]
        }
    }
}

/// A short-lived transport separate from the chat and its durable retry queue.
public final class ComputerClient: Sendable {
    private let session: URLSession
    private let url: URL
    private let token, workspaceID, botID: String

    init(url: URL, token: String, workspaceID: String, botID: String) {
        self.url = url
        self.token = token
        self.workspaceID = workspaceID
        self.botID = botID
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.urlCredentialStorage = nil
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 12
        config.timeoutIntervalForResource = 20
        session = URLSession(configuration: config, delegate: RefuseRedirect(), delegateQueue: nil)
    }

    deinit { session.invalidateAndCancel() }

    public func open(_ computer: RouterComputer) async throws -> URL {
        struct Reply: Decodable { let url: String }
        let data = try await request(connection(computer, mode: .open))
        guard let result = try? JSONDecoder().decode(Reply.self, from: data),
              let url = computer.approvedURL(result.url) else { throw WorkspaceError.invalid }
        return url
    }

    private func connection(_ computer: RouterComputer, mode: RouterComputer.Access) throws -> [String: Any] {
        guard computer.permits(mode, in: botID) else { throw WorkspaceError.stale }
        return ["type": "connect", "id": computer.id, "version": computer.version, "mode": mode.rawValue]
    }

    public func connect(_ computer: RouterComputer, mode: RouterComputer.Access) async throws -> ComputerDisplay {
        guard mode != .open else { throw WorkspaceError.invalid }
        let data = try await request(connection(computer, mode: mode))
        let display = try JSONDecoder().decode(ComputerDisplay.self, from: data)
        guard display.valid(for: mode, now: Date.now.timeIntervalSince1970) else {
            await close(display)
            throw WorkspaceError.invalid
        }
        return display
    }

    public func frame(_ display: ComputerDisplay) async throws -> CGImage? {
        let data = try await request(["type": "frame", "sessionID": display.sessionID], frame: true)
        return data.isEmpty ? nil : try display.decode(data)
    }

    public func send(_ input: ComputerInput, to display: ComputerDisplay) async throws {
        struct Reply: Decodable { let ok: Bool }
        var body = try input.fields(for: display)
        body["sessionID"] = display.sessionID
        body["type"] = "input"
        let data = try await request(body)
        guard try JSONDecoder().decode(Reply.self, from: data).ok else { throw WorkspaceError.invalid }
    }

    public func close(_ display: ComputerDisplay) async {
        _ = try? await request(["type": "close", "sessionID": display.sessionID])
    }

    private func request(_ fields: [String: Any], frame: Bool = false) async throws -> Data {
        try Task.checkCancellation()
        var body = fields
        body["workspaceID"] = workspaceID
        body["botID"] = botID
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData)
        request.httpMethod = "POST"
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue(frame ? "image/png" : "application/json", forHTTPHeaderField: "Accept")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw WorkspaceError.invalid }
        switch http.statusCode {
        case 204 where frame: return Data()
        case 401, 403, 422: throw WorkspaceError.forbidden
        case 409: throw WorkspaceError.stale
        case 200 where http.mimeType == (frame ? "image/png" : "application/json") &&
                !data.isEmpty && (frame || data.count <= 8192): return data
        default: throw WorkspaceError.disconnected
        }
    }
}
