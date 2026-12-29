import Foundation
import Observation
import ProactiveDomain
import UserNotifications

/// Explicit device opt-in. Never put workspace text, titles or addresses on the lock screen.
@MainActor @Observable
final class LocalAlerts {
    private let key = "assistant-alerts"
    private(set) var enabled = false
    private(set) var requesting = false
    private(set) var error: String?
    private var planned: [String: Int] = [:]

    init() {
        #if DEBUG
        if CommandLine.arguments.contains("--ui-check") { return }
        #endif
        enabled = UserDefaults.standard.bool(forKey: key)
    }

    func toggle() async {
        guard !requesting else { return }
        error = nil
        if enabled {
            enabled = false
            UNUserNotificationCenter.current().removeAllPendingNotificationRequests()
            planned.removeAll()
        } else {
            requesting = true
            defer { requesting = false }
            do {
                enabled = try await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])
                if !enabled { error = "Allow notifications for Proactive in System Settings to enable alerts." }
            } catch { self.error = "Unable to enable notifications on this device." }
        }
        UserDefaults.standard.set(enabled, forKey: key)
    }

    func schedule(_ timers: [AgentReminder], replacing: Bool = false) {
        guard enabled else { return }
        let center = UNUserNotificationCenter.current()
        if replacing {
            center.removeAllPendingNotificationRequests()
            planned.removeAll()
        }
        let current = Dictionary(uniqueKeysWithValues: timers.map { ($0.id, $0.dueAt) })
        let cancelled = planned.keys.filter { current[$0] == nil }
        if !cancelled.isEmpty { center.removePendingNotificationRequests(withIdentifiers: cancelled) }
        for timer in timers where planned[timer.id] != timer.dueAt {
            let delay = Double(timer.dueAt) - Date.now.timeIntervalSince1970
            if delay > 0 { add("Your reminder is due.", id: timer.id, delay: delay) }
        }
        planned = current
    }

    func announce(_ message: AgentLine) {
        guard enabled, message.role == .alert || message.role == .result else { return }
        add(message.role == .alert ? "An important update needs your attention." : "Your brief is ready.",
            id: "message-" + message.id)
    }

    private func add(_ body: String, id: String, delay: TimeInterval? = nil) {
        let content = UNMutableNotificationContent()
        content.title = "Proactive"
        content.body = body
        content.sound = .default
        let trigger = delay.map { UNTimeIntervalNotificationTrigger(timeInterval: max(1, $0), repeats: false) }
        let request = UNNotificationRequest(identifier: id, content: content, trigger: trigger)
        UNUserNotificationCenter.current().add(request) { [weak self] failure in
            if failure != nil {
                Task { @MainActor in self?.error = "An alert couldn’t be scheduled. Check Chat for updates." }
            }
        }
    }
}
