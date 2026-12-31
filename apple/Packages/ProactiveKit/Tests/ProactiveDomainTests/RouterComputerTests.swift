import Foundation
import Testing
@testable import ProactiveDomain

private func computer(_ destination: String = "https://display.example.org/desk") -> RouterComputer {
    RouterComputer(id: "desk", label: "Studio", destination: destination, version: "v1",
                   kind: .desktop, transport: .web, access: .open, botIDs: ["atlas"])
}

private func display(_ mode: RouterComputer.Access = .control, width: Int = 800,
                     height: Int = 480, seconds: Double = 100) -> ComputerDisplay {
    ComputerDisplay(sessionID: "test-session", width: width, height: height, mode: mode,
                    expiresAt: Date.now.timeIntervalSince1970 + seconds)
}

@Test func nativeComputerRequiresExactApprovedHTTPSDestination() {
    let desk = computer()
    #expect(desk.approvedURL(desk.destination)?.absoluteString == desk.destination)
    #expect(desk.approvedURL(desk.destination + "2") == nil)
    #expect(desk.approvedURL("https://another.example.org/desk") == nil)
    #expect(desk.permits(.open, in: "atlas"))
    #expect(!desk.permits(.control, in: "atlas"))
    #expect(!desk.permits(.open, in: "other"))
    for value in ["https://user:pass@example.org", "https://example.org/?token=no",
                  "https://example.org/#fragment", "http://example.org", "file:///private", "vnc://example.org"] {
        #expect(!computer(value).valid)
    }
}

@Test func nativeComputerGrantsAreScopedAndDoNotElevateTaskPermissions() throws {
    let row = """
    {"id":"studio","label":"Studio","destination":"Studio","version":"v1","kind":"vnc",
     "transport":"vnc","access":"view","botIDs":["atlas"]}
    """
    func decode(_ rows: String) throws -> RouterExecution {
        let wire = """
        {"device":"Phone","scoped":true,"permissions":[],"hosts":[],"computers":[\(rows)]}
        """
        return try JSONDecoder().decode(RouterExecution.self, from: Data(wire.utf8))
    }
    let execution = try decode(row)
    let target = try #require(execution.computers?.first)
    #expect(execution.isValid)
    #expect(execution.permissions.isEmpty)
    #expect(target.permits(.view, in: "atlas"))
    #expect(!target.permits(.control, in: "atlas"))
    #expect(!target.permits(.view, in: "other"))
    #expect(!target.permits(.open, in: "atlas"))
    #expect(try !decode(row + "," + row).isValid)
    #expect(try !decode(row.replacingOccurrences(of: "\"view\"", with: "\"open\"")).isValid)
}

@Test func nativeComputerDisplayChecksDimensionsModeAndExpiry() {
    let now = Date.now.timeIntervalSince1970
    #expect(display().valid(for: .control, now: now))
    #expect(!display(.view).valid(for: .control, now: now))
    #expect(!display().valid(for: .view, now: now))
    #expect(!display(seconds: -1).valid(for: .control, now: now))
    #expect(!display(seconds: 1000).valid(for: .control, now: now))
    #expect(!display(width: 0).valid(for: .control, now: now))
    #expect(!display(height: .max).valid(for: .control, now: now))
    #expect(!display(width: 4096, height: 4096).valid(for: .control, now: now))
    #expect(throws: WorkspaceError.self) { try display().decode(Data([0,1,2])) }
}

@Test func nativeComputerAspectFitClampsEdgesAndIgnoresMargins() throws {
    let target = display()
    let tall = CGSize(width: 400, height: 400)
    let wide = CGSize(width: 1000, height: 480)
    #expect(target.pixel(at: .zero, in: tall) == nil)
    #expect(target.pixel(at: .zero, in: wide) == nil)
    #expect(target.pixel(at: .zero, in: .zero) == nil)
    let last = try #require(target.pixel(at: CGPoint(x: 400, y: 320), in: tall))
    #expect(last.x == 799 && last.y == 479)
    let middle = try #require(target.pixel(at: CGPoint(x: 500, y: 240), in: wide))
    #expect(middle.x == 400 && middle.y == 240)
}

@Test func nativeComputerRejectsInputForExpiredAndViewOnlySessions() throws {
    let click = ComputerInput.pointer(.click, x: 4, y: 2)
    #expect(try click.fields(for: display())["x"] as? Int == 4)
    #expect(throws: WorkspaceError.self) { try click.fields(for: display(.view)) }
    #expect(throws: WorkspaceError.self) { try click.fields(for: display(seconds: -1)) }
    #expect(throws: WorkspaceError.self) { try ComputerInput.pointer(.rightClick, x: 800, y: 1).fields(for: display()) }
    #expect(try ComputerInput.key(.enter).fields(for: display())["key"] as? String == "Enter")
    for text in ["", "\n", "🖥", String(repeating: "a", count: 121)] {
        #expect(throws: WorkspaceError.self) { try ComputerInput.text(text).fields(for: display()) }
    }
}
