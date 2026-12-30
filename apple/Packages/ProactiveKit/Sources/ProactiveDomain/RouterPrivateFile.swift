#if os(macOS)
import Foundation
import Darwin

/// A private Router list may be edited from more than one window. Compare
/// the exact bytes again under a lock before publishing a 0600 replacement.
struct RouterPrivateFile<Failure: Error>: Sendable {
    let setup: URL
    let client: WorkspaceRouter
    let name: String
    let unsafe, changed: Failure

    private var directory: URL { setup.deletingLastPathComponent() }
    private var file: URL { directory.appending(path: name) }

    func read() throws -> Data? {
        try client.checkSetup(setup)
        var dir = stat()
        guard lstat(directory.path, &dir) == 0, dir.st_mode & mode_t(S_IFMT) == mode_t(S_IFDIR),
              dir.st_uid == getuid(), dir.st_mode & 0o077 == 0 else { throw unsafe }
        let fd = open(file.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK)
        if fd < 0, errno == ENOENT { return nil }
        guard fd >= 0 else { throw unsafe }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        defer { try? handle.close() }
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG),
              info.st_mode & 0o777 == 0o600, info.st_nlink == 1, info.st_uid == getuid(),
              info.st_size > 0, info.st_size <= 65536,
              let bytes = try handle.read(upToCount: 65537), bytes.count == info.st_size else { throw unsafe }
        return bytes
    }

    func replace(_ bytes: Data, expecting previous: Data?) throws {
        guard !bytes.isEmpty, bytes.count <= 65536 else { throw unsafe }
        let lock = open(setup.path, O_RDONLY | O_NOFOLLOW | O_EXLOCK | O_NONBLOCK)
        guard lock >= 0 else { throw changed }
        defer { close(lock) }
        guard try read() == previous else { throw changed }
        let temp = directory.appending(path: ".\(name)-\(UUID().uuidString)")
        let fd = open(temp.path, O_WRONLY | O_CREAT | O_EXCL, mode_t(0o600))
        guard fd >= 0 else { throw unsafe }
        defer { try? FileManager.default.removeItem(at: temp) }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        try handle.write(contentsOf: bytes)
        try handle.synchronize()
        try handle.close()
        guard try read() == previous else { throw changed }
        if previous == nil {
            guard renamex_np(temp.path, file.path, UInt32(RENAME_EXCL)) == 0 else { throw changed }
        } else {
            guard rename(temp.path, file.path) == 0 else { throw changed }
        }
    }
}
#endif
