import Foundation
import SQLite3

enum BotValue {
    case string(String), number(Int64), date(Date), null
}

struct BotRow {
    fileprivate let statement: OpaquePointer
    func integer(_ index: Int32) -> Int64 { sqlite3_column_int64(statement, index) }
    func date(_ index: Int32) -> Date { Date(timeIntervalSince1970: sqlite3_column_double(statement, index)) }
    func optional(_ index: Int32) -> String? {
        guard let bytes = sqlite3_column_text(statement, index) else { return nil }
        let count = Int(sqlite3_column_bytes(statement, index))
        return String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self)
    }
    func text(_ index: Int32) -> String { optional(index) ?? "" }
}

/// Single-owner connection to the system SQLite library. Every statement is
/// finalized on success and failure. User content is bound, including NULs.
final class BotDatabase {
    private let handle: OpaquePointer

    init(file: URL, readOnly: Bool = false) throws {
        var database: OpaquePointer?
        let flags = readOnly ? SQLITE_OPEN_READONLY : (SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE)
        let status = sqlite3_open_v2(file.path, &database, flags, nil)
        guard status == SQLITE_OK, let database else {
            sqlite3_close(database)
            throw BotError.storage
        }
        handle = database
        sqlite3_busy_timeout(handle, 250)
        if readOnly {
            // A superseded search can stop even when no row matches. Never
            // interrupt the UI's separate write connection or its transactions.
            sqlite3_progress_handler(handle, 1_000, { _ in Task.isCancelled ? 1 : 0 }, nil)
        }
    }
    deinit { sqlite3_close(handle) }

    var updated: Bool { sqlite3_changes(handle) > 0 }

    func transaction<T>(_ operation: () throws -> T) throws -> T {
        try run("BEGIN IMMEDIATE")
        do {
            let result = try operation()
            try run("COMMIT")
            return result
        } catch {
            try? run("ROLLBACK")
            throw error
        }
    }

    func run(_ sql: String, _ values: [BotValue] = []) throws {
        _ = try read(sql, values) { _ in () }
    }

    func read<T>(_ sql: String, _ values: [BotValue] = [], _ transform: (BotRow) -> T) throws -> [T] {
        var raw: OpaquePointer?
        guard sqlite3_prepare_v2(handle, sql, -1, &raw, nil) == SQLITE_OK, let statement = raw else {
            throw BotError.storage
        }
        defer { sqlite3_finalize(statement) }
        for (offset, value) in values.enumerated() {
            let i = Int32(offset + 1)
            let status: Int32
            switch value {
            case .string(let string):
                let copy = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
                status = sqlite3_bind_text(statement, i, string, Int32(string.utf8.count), copy)
            case .number(let number): status = sqlite3_bind_int64(statement, i, number)
            case .date(let date): status = sqlite3_bind_double(statement, i, date.timeIntervalSince1970)
            case .null: status = sqlite3_bind_null(statement, i)
            }
            guard status == SQLITE_OK else { throw BotError.storage }
        }
        var results: [T] = []
        while true {
            switch sqlite3_step(statement) {
            case SQLITE_ROW: results.append(transform(BotRow(statement: statement)))
            case SQLITE_DONE: return results
            case SQLITE_INTERRUPT:
                try Task.checkCancellation()
                throw BotError.storage
            default: throw BotError.storage
            }
        }
    }
}
