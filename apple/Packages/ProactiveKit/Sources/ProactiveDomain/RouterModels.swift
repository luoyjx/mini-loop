import Foundation

/// Public catalog and accounting only. Credentials never cross the Router API.
public struct RouterModels: Decodable, Equatable, Sendable {
    public struct Provider: Decodable, Equatable, Identifiable, Sendable {
        public let id, name, model, region: String
        public let configured: Bool
    }
    public struct Usage: Decodable, Equatable, Sendable {
        public let date: String
        public let requests, inputTokens, outputTokens: Int
        public let costUSD, reservedUSD: Double
        public let lastFirstTokenMs: Int?
        public let estimated: Int?
    }

    public let providers: [Provider]
    public let defaultProvider: String
    public let dailyBudgetUSD: Double
    public let maxOutputTokens: Int
    public let usage: Usage
    public let issue: String?

    var isValid: Bool {
        let ids = Set(providers.map(\.id))
        return ids.count == providers.count && ids.isDisjoint(with: ["", "inherit", "local"]) &&
            (defaultProvider == "local" || ids.contains(defaultProvider)) &&
            (0...1000).contains(dailyBudgetUSD) && (64...2048).contains(maxOutputTokens) &&
            usage.requests >= 0 && usage.inputTokens >= 0 && usage.outputTokens >= 0 &&
            usage.costUSD >= 0 && usage.reservedUSD >= 0 && (usage.lastFirstTokenMs ?? 0) >= 0
    }

    public func name(of provider: String) -> String {
        if provider == "inherit" { return "Workspace default" }
        if provider == "local" { return "Local only" }
        return providers.first { $0.id == provider }?.name ?? "Unavailable"
    }
}

public struct RouterModelInfo: Decodable, Equatable, Sendable {
    public let provider, model: String
    public let inputTokens, outputTokens, firstTokenMs: Int?
    public let costUSD: Double?
    public let estimated: Bool?
}

/// Only used while a stop control is on screen. A frame contains cumulative
/// text, so losing one response during a brief disconnect cannot lose tokens.
public struct RouterStreams: Decodable, Sendable {
    struct Reply: Decodable, Sendable {
        let botID, id, text: String
        let messageID: Int
    }
    let workspaceID: String
    public let revision: Int
    let replies: [Reply]
}

extension RouterControl {
    public var isStreaming: Bool { actions.count == 1 && actions[0].key == "stopReply" }
}
