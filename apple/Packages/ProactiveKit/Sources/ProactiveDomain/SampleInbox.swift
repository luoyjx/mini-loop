import Foundation

/// A deterministic offline presentation fixture. Never dispatches an external action.
extension Inbox {
    public func preview(_ command: InboxCommand, at now: Int = Int(Date.now.timeIntervalSince1970)) throws -> Self {
        guard sandbox, revision == command.revision else { throw InboxError.stale }
        var next = self
        let target = command.targetID
        let kind = command.kind
        switch kind {
        case .chat, .delegate, .acceptHelp, .dismissHelp, .schedule, .cancelJob, .cancelReminder:
            guard var agent = assistant else { throw InboxError.invalid }
            try agent.receive(command, in: self, at: now)
            next.assistant = agent
        case .connector:
            guard let i = connectors.firstIndex(where: { $0.id == target }), let value = command.enabled
            else { throw InboxError.invalid }
            next.connectors[i].enabled = value
        case .workflow:
            guard let i = workflows.firstIndex(where: { $0.id == target }), let value = command.enabled
            else { throw InboxError.invalid }
            next.workflows[i].enabled = value
        case .refresh:
            guard available(target) else { throw InboxError.unavailable }
            if let i = threads.firstIndex(where: { $0.workflowID == target && [.review, .active].contains($0.status) }) {
                if target == "release", next.observeRelease(at: now) {
                    next.threads[i].record(.receipt, "QA added a new result.")
                } else {
                    next.threads[i].record(.receipt, "Checked sample sources. Nothing has changed.")
                }
            }
        default:
            guard let i = threads.firstIndex(where: { $0.id == target }), threads[i].status != .done
            else { throw InboxError.stale }
            var item = threads[i]
            switch kind {
            case .approve, .decline:
                guard item.status == .review, let action = item.action else { throw InboxError.stale }
                if kind == .approve {
                    guard available(item.workflowID) else { throw InboxError.unavailable }
                    guard let body = command.text, InboxCommand.accepts(body) else { throw InboxError.input }
                    item.action?.body = body
                    item.record(.receipt, "Approved for \(action.destination) in the sandbox. Nothing was sent.")
                } else {
                    item.record(.receipt, "Declined. Nothing was sent.")
                }
                item.status = .done
            case .snooze:
                guard item.status != .snoozed else { throw InboxError.stale }
                item.status = .snoozed
            case .resume:
                guard item.status == .snoozed else { throw InboxError.stale }
                item.status = item.action == nil ? .active : .review
            case .reply:
                guard item.status != .snoozed, available(item.workflowID) else { throw InboxError.unavailable }
                guard let text = command.text, InboxCommand.accepts(text) else { throw InboxError.input }
                item.record(.user, text)
                let query = text.lowercased()
                let answer: String
                if query.contains("why") {
                    answer = item.reason
                } else if let source = item.sources.first(where: { source in
                    let hints = [source.connectorID, connector(source.connectorID)?.name ?? "", source.title]
                    return hints.contains { !$0.isEmpty && query.contains($0.lowercased()) }
                }) {
                    answer = source.excerpt
                } else {
                    answer = item.sources.map { $0.excerpt }.joined(separator: "\n\n")
                }
                item.record(.router, answer.isEmpty ? item.summary : answer)
            default: throw InboxError.invalid
            }
            next.threads[i] = item
        }
        var chat = next.assistant
        chat?.reconcile(with: next, at: now)
        next.assistant = chat
        next.revision += 1
        return next
    }
}

private extension WorkThread {
    mutating func record(_ role: WorkMessage.Role, _ text: String) {
        messages.append(WorkMessage(id: UUID().uuidString, role: role, text: text))
        if messages.count > 100 { messages.removeFirst(messages.count - 100) }
    }
}
