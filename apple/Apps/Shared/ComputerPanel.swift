import SwiftUI
import ProactiveDomain

/// Owned by one sheet. No session, pixels or keystrokes enter conversation
/// history. Every async completion belongs to the original connection attempt.
@MainActor @Observable
final class ComputerPanel: Identifiable {
    let botID: String
    private let client: ComputerClient
    private(set) var target: RouterComputer?
    private(set) var display: ComputerDisplay?
    private(set) var image: CGImage?
    private(set) var browser: URL?
    private(set) var connecting = false
    private(set) var sending = false
    private(set) var issue: String?
    var control = false
    var text = ""
    var pointer = ComputerInput.Pointer.click

    @ObservationIgnored private var stream: Task<Void, Never>?
    @ObservationIgnored private var input: Task<Void, Never>?
    @ObservationIgnored private var expiry: Task<Void, Never>?
    @ObservationIgnored private var generation = UUID()

    init(botID: String, client: ComputerClient) {
        self.botID = botID
        self.client = client
    }

    func select(_ computer: RouterComputer?) {
        guard !connecting, display == nil else { return }
        stop()
        target = computer
    }

    func connect() {
        guard !connecting, let target, display == nil, browser == nil else { return }
        let mode: RouterComputer.Access = target.transport == .web ? .open : (control ? .control : .view)
        let attempt = UUID()
        generation = attempt
        issue = nil
        connecting = true
        stream = Task { [client] in
            do {
                if mode == .open {
                    let destination = try await client.open(target)
                    guard generation == attempt else { return }
                    browser = destination
                    connecting = false
                    return
                }
                let live = try await client.connect(target, mode: mode)
                guard generation == attempt else {
                    Task { await client.close(live) }
                    return
                }
                display = live
                connecting = false
                expiry = Task {
                    let remaining = max(0, live.expiresAt - Date.now.timeIntervalSince1970)
                    try? await Task.sleep(for: .seconds(remaining))
                    if generation == attempt { stop("Session expired. Review access before reconnecting.") }
                }
                while generation == attempt && !Task.isCancelled {
                    let frame = try await client.frame(live)
                    guard generation == attempt else { return }
                    if let frame { image = frame }
                    try await Task.sleep(for: .milliseconds(frame == nil ? 40 : 120))
                }
            } catch {
                if generation == attempt { fail(error) }
            }
        }
    }

    func send(_ event: ComputerInput) {
        guard let display, display.mode == .control, image != nil, !sending else { return }
        let attempt = generation
        sending = true
        input = Task {
            do {
                try await client.send(event, to: display)
                guard generation == attempt else { return }
                sending = false
            } catch {
                if generation == attempt { fail(error) }
            }
        }
    }

    private func fail(_ error: any Error) {
        switch error {
        case WorkspaceError.stale, WorkspaceError.forbidden:
            stop("Access changed or the session ended. Check your device access.")
        default:
            stop("Connection lost. Check the computer before sending any input again.")
        }
    }

    func stop(_ message: String? = nil) {
        generation = UUID()
        stream?.cancel()
        input?.cancel()
        expiry?.cancel()
        stream = nil
        input = nil
        expiry = nil
        image = nil
        browser = nil
        text = ""
        control = false
        pointer = .click
        connecting = false
        sending = false
        issue = message
        if let display {
            self.display = nil
            Task { [client] in await client.close(display) }
        }
    }
}
