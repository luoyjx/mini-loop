#if os(macOS)
import Foundation
import Darwin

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
    private var directory: URL { setup.deletingLastPathComponent() }
    private var listURL: URL { directory.appending(path: "sources.json") }

    public func entries() throws -> [Entry] {
        try client.checkSetup(setup)
        return rows(try read())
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
    private func read() throws -> [String: String] {
        var dir = stat()
        guard lstat(directory.path, &dir) == 0, dir.st_mode & mode_t(S_IFMT) == mode_t(S_IFDIR),
              dir.st_uid == getuid(), dir.st_mode & 0o077 == 0 else { throw Failure.unsafeList }
        let fd = open(listURL.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        if fd < 0, errno == ENOENT { return [:] }
        guard fd >= 0 else { throw Failure.unsafeList }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? handle.close() }
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG),
              info.st_mode & 0o777 == 0o600, info.st_nlink == 1, info.st_uid == getuid(),
              info.st_size > 0, info.st_size <= 65536,
              let bytes = try handle.read(upToCount: 65537), bytes.count == info.st_size,
              let list = try? JSONDecoder().decode([String: String].self, from: bytes),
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
        // Serialize concurrent native writers across windows and processes.
        let lock = open(setup.path, O_RDONLY | O_NOFOLLOW | O_EXLOCK | O_NONBLOCK)
        guard lock >= 0 else { throw Failure.changed }
        defer { close(lock) }
        try client.checkSetup(setup)
        let original = try read()
        var next = original
        try edit(&next)
        let bytes = try encode(next)
        guard next.count <= 64, bytes.count <= 65536 else { throw Failure.capacity }
        let temp = directory.appending(path: ".sources-\(UUID().uuidString)")
        let fd = open(temp.path, O_WRONLY | O_CREAT | O_EXCL, mode_t(0o600))
        guard fd >= 0 else { throw Failure.unsafeList }
        defer { try? FileManager.default.removeItem(at: temp) }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        try handle.write(contentsOf: bytes)
        try handle.close()
        try client.checkSetup(setup)
        guard try read() == original, rename(temp.path, listURL.path) == 0 else { throw Failure.changed }
        return rows(next)
    }
}
#endif
