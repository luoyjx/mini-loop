#if os(macOS)
import Foundation

/// Only a local Router's explicit opt-in enables a file picker. Paths are
/// private to that Mac. The wire protocol continues to accept aliases only.
public struct RouterProjectFiles: Sendable {
    public struct Entry: Identifiable, Sendable, Equatable {
        public let id: String
        public let file: URL
    }

    public enum Failure: LocalizedError {
        case unsafeList, alias, taken, file, capacity, changed
        public var errorDescription: String? {
            switch self {
            case .unsafeList: "The private project file list couldn’t be verified. No changes were made."
            case .alias: "Start with a letter or number. Use up to 64 letters, numbers, hyphens or underscores."
            case .taken: "This name is already in use. Choose a different name."
            case .file: "Choose a readable .md or .txt file up to 256 KB. Links aren’t supported."
            case .capacity: "The project file list is full. Remove a file before adding another."
            case .changed: "The list changed. Reopen Router connection and try again."
            }
        }
    }

    let setup: URL
    let client: WorkspaceRouter
    private var file: RouterPrivateFile<Failure> {
        RouterPrivateFile(setup: setup, client: client, name: "sources.json",
                          unsafe: .unsafeList, changed: .changed)
    }

    public func entries() throws -> [Entry] {
        rows(try decode(file.read()))
    }

    public func add(_ file: URL, as alias: String, reserved: [String]) throws -> [Entry] {
        guard Self.valid(alias) else { throw Failure.alias }
        guard file.isFileURL, Self.isProjectPath(file.path),
              file.resolvingSymlinksInPath().path == file.path,
              let info = try? FileManager.default.attributesOfItem(atPath: file.path),
              info[.type] as? FileAttributeType == .typeRegular,
              (info[.referenceCount] as? NSNumber)?.intValue == 1,
              let size = (info[.size] as? NSNumber)?.intValue, size <= 256 * 1024,
              FileManager.default.isReadableFile(atPath: file.path) else { throw Failure.file }
        return try change { list in
            guard !(reserved + Array(list.keys)).contains(where: { $0.lowercased() == alias.lowercased() })
            else { throw Failure.taken }
            list[alias] = file.path
        }
    }

    public func remove(_ entry: Entry) throws -> [Entry] {
        try change { list in
            guard list[entry.id] == entry.file.path else { throw Failure.changed }
            list.removeValue(forKey: entry.id)
        }
    }

    private static func valid(_ alias: String) -> Bool {
        alias.wholeMatch(of: /[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}/) != nil
    }

    private static func isProjectPath(_ path: String) -> Bool {
        path.hasPrefix("/") && !path.contains("\0") &&
            URL(fileURLWithPath: path).standardizedFileURL.path == path &&
            ["md", "txt"].contains((path as NSString).pathExtension.lowercased())
    }

    private func rows(_ list: [String: String]) -> [Entry] {
        list.map { Entry(id: $0.key, file: URL(fileURLWithPath: $0.value)) }
            .sorted { $0.id.localizedStandardCompare($1.id) == .orderedAscending }
    }

    // Keep missing project files removable. Never rewrite a foreign file,
    // an indirect path, an unrecognized schema or a list with colliding keys.
    private func decode(_ data: Data?) throws -> [String: String] {
        guard let bytes = data else { return [:] }
        guard let list = try? JSONDecoder().decode([String: String].self, from: bytes),
              list.count <= 64, Set(list.keys.map { $0.lowercased() }).count == list.count,
              list.allSatisfy({ Self.valid($0.key) && Self.isProjectPath($0.value) }),
              try encode(list) == bytes else { throw Failure.unsafeList }
        return list
    }

    // Only rewrite our own canonical representation. This also rejects JSON
    // with duplicate keys that a standard decoder would silently collapse.
    private func encode(_ list: [String: String]) throws -> Data {
        try JSONSerialization.data(withJSONObject: list, options: [.sortedKeys, .withoutEscapingSlashes])
    }

    private func change(_ edit: (inout [String: String]) throws -> Void) throws -> [Entry] {
        let original = try file.read()
        var next = try decode(original)
        try edit(&next)
        let bytes = try encode(next)
        guard next.count <= 64, bytes.count <= 65536 else { throw Failure.capacity }
        try file.replace(bytes, expecting: original)
        return rows(next)
    }
}
#endif
