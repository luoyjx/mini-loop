#if os(macOS)
import Foundation
import CryptoKit

/// Only a private loopback setup can produce this editor. The view receives
/// provider IDs and totals. Existing API keys are never returned to the UI.
public struct RouterModelSettings: Sendable {
    public struct Values: Equatable, Sendable {
        public let configured: Set<String>
        public let defaultProvider: String
        public let dailyBudgetUSD: Double
        public let maxOutputTokens: Int
        fileprivate let revision: Data
    }

    public enum Failure: LocalizedError {
        case file, changed, provider, key, limits
        public var errorDescription: String? {
            switch self {
            case .file: "This Mac can’t safely update models.json. Check its format and private permissions."
            case .changed: "Settings changed elsewhere. Reopen model settings and try again."
            case .provider: "Choose a provider with a saved key or select Local only."
            case .key: "Enter an API key with 8 to 512 characters and no spaces."
            case .limits: "Use a daily budget of $0 to $1,000 and an output limit of 64 to 2,048 tokens."
            }
        }
    }

    public enum Edit: Sendable {
        case setKey(provider: String, key: String)
        case removeKey(provider: String)
        case defaults(provider: String, dailyBudgetUSD: Double, maxOutputTokens: Int)
    }

    let setup: URL
    let client: WorkspaceRouter
    private var file: RouterPrivateFile<Failure> {
        RouterPrivateFile(setup: setup, client: client, name: "models.json", unsafe: .file, changed: .changed)
    }

    private static let choices = Set(["openai", "gemini", "deepseek", "qwen", "glm", "anthropic"])
    private struct Credential: Codable { let key: String }
    private struct Settings: Codable {
        var providers: [String: Credential] = [:]
        var defaultProvider = "local"
        var dailyBudgetUSD = 1.0
        var maxOutputTokens = 512

        func validate() throws {
            guard Set(providers.keys).isSubset(of: RouterModelSettings.choices),
                  defaultProvider == "local" || providers[defaultProvider] != nil else { throw Failure.provider }
            guard (0...1000).contains(dailyBudgetUSD), (64...2048).contains(maxOutputTokens)
            else { throw Failure.limits }
            guard providers.values.allSatisfy({
                (8...512).contains($0.key.utf8.count) && $0.key.utf8.allSatisfy { (33...126).contains($0) }
            }) else { throw Failure.key }
        }

        func encoded() throws -> Data {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
            return try encoder.encode(self)
        }

        func values(_ data: Data?) -> Values {
            Values(configured: Set(providers.keys), defaultProvider: defaultProvider,
                   dailyBudgetUSD: dailyBudgetUSD, maxOutputTokens: maxOutputTokens,
                   revision: Data(SHA256.hash(data: data ?? Data())))
        }
    }

    private func load(_ bytes: Data?) throws -> Settings {
        guard let bytes else { return Settings() }
        // Do not lose duplicate keys, operator options or unknown fields.
        guard let settings = try? JSONDecoder().decode(Settings.self, from: bytes),
              (try? settings.encoded()) == bytes else { throw Failure.file }
        try settings.validate()
        return settings
    }

    public func read() throws -> Values {
        let bytes = try file.read()
        return try load(bytes).values(bytes)
    }

    public func apply(_ edit: Edit, to original: Values) throws -> Values {
        let bytes = try file.read()
        var settings = try load(bytes)
        guard settings.values(bytes) == original else { throw Failure.changed }
        switch edit {
        case .setKey(let provider, let key):
            settings.providers[provider] = Credential(key: key)
        case .removeKey(let provider):
            guard settings.providers.removeValue(forKey: provider) != nil else { throw Failure.provider }
            if provider == settings.defaultProvider { settings.defaultProvider = "local" }
        case .defaults(let provider, let budget, let tokens):
            settings.defaultProvider = provider
            settings.dailyBudgetUSD = budget
            settings.maxOutputTokens = tokens
        }
        try settings.validate()
        let updated = try settings.encoded()
        try file.replace(updated, expecting: bytes)
        return settings.values(updated)
    }
}
#endif
