import SwiftUI
import ProactiveDomain

struct DeviceTaskAccess: View {
    let execution: RouterExecution

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Label {
                Text(verbatim: execution.device + (execution.scoped ? " · Assigned bots only" : " · All bots"))
            } icon: {
                Image(systemName: "laptopcomputer.and.iphone")
            }
            let names = [("dispatch", "Dispatch"), ("cloud", "Remote workers"), ("stop", "Stop"), ("send", "Send email")]
                .compactMap { execution.permissions.contains($0.0) ? $0.1 : nil }
            Text(verbatim: names.isEmpty ? "No task permissions" : names.joined(separator: " · "))
        }
        .font(.callout).foregroundStyle(Color.muted)
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// Keep the actions with the original bot message. The result may also be
/// referenced later in the transcript, without a second set of controls.
struct TaskCardView: View {
    @Environment(BotStore.self) private var store
    let botID: String
    let item: RouterControl
    let card: RouterTaskCard

    private var tone: Color {
        switch card.phase {
        case "review", "unknown", "blocked", "stopping": .caution
        case "failed": .danger
        case "draft", "sent", "kept": .success
        default: .brand
        }
    }

    private var hostReady: Bool {
        guard let execution = store.execution,
              let host = execution.hosts.first(where: { $0.id == card.hostID }) else { return false }
        return host.remote == card.remote && execution.canDispatch(to: host, for: botID)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                Image(systemName: card.kind == .email ? "envelope" : "doc.text")
                    .foregroundStyle(Color.brand)
                    .frame(width: 36, height: 36).background(Color.selection, in: .rect(cornerRadius: Corner.control))
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: item.label).font(.headline).foregroundStyle(tone)
                    Text(verbatim: card.host + (card.remote ? " · Remote worker" : " · Local worker"))
                        .font(.callout).foregroundStyle(Color.muted)
                }
                if ["queued", "running", "stopping", "checking", "sending"].contains(card.phase) {
                    ProgressView().controlSize(.small).accessibilityLabel(Text(verbatim: item.label))
                }
            }
            Text(verbatim: card.detail).font(.callout)
            if card.phase == "proposed" {
                Text(verbatim: card.instruction).textSelection(.enabled)
                if !hostReady && item.actions.contains(where: { $0.key == "start" }) {
                    Text("This host is unavailable.").foregroundStyle(Color.caution)
                }
            }
            if card.kind == .email {
                TaskMailFields(card: card)
            } else if !card.body.isEmpty {
                Text(verbatim: card.body).textSelection(.enabled)
                Text("Version \(card.revision)").font(.callout.monospacedDigit()).foregroundStyle(Color.muted)
            }
            if let receipt = card.receipt, !receipt.isEmpty {
                Text(verbatim: "Receipt · " + receipt).font(.callout.monospacedDigit())
                    .foregroundStyle(Color.muted).textSelection(.enabled)
            }
            if let expiry = card.expiresAt, card.phase == "review" {
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    let date = Date(timeIntervalSince1970: expiry)
                    VStack(alignment: .leading, spacing: 10) {
                        if date > context.date {
                            Text("Review expires \(date.formatted(date: .abbreviated, time: .standard))")
                                .font(.callout).foregroundStyle(Color.caution)
                        } else {
                            Text("Review expired. Refreshing permissions…")
                                .font(.callout).foregroundStyle(Color.caution)
                        }
                        actionRow(at: context.date)
                    }
                }
            } else {
                actionRow(at: Date())
            }
            #if os(macOS)
            if canOpenCopy {
                Button {
                    store.openTask(.textEdit(botID, item))
                } label: {
                    Label("Open a copy in TextEdit…", systemImage: "doc.on.doc")
                        .font(.callout).foregroundStyle(Color.brand).padding(.vertical, 6)
                }
                .interactive(.link)
                .disabled(store.transmitting || store.syncIssue != nil)
            }
            #endif
            DisclosureGroup("Task details") {
                VStack(alignment: .leading, spacing: 6) {
                    if !store.computers.isEmpty {
                        Button { store.openComputers(for: botID) } label: {
                            Label("Remote computer…", systemImage: "desktopcomputer").foregroundStyle(Color.brand)
                        }
                        .interactive(.link)
                        .disabled(store.transmitting || store.syncIssue != nil)
                    }
                    Text(verbatim: "Task · " + item.id).textSelection(.enabled)
                    Text("Updated \(Date(timeIntervalSince1970: card.updatedAt).formatted(date: .abbreviated, time: .standard))")
                    if card.phase != "proposed" {
                        Text("Original text").fontWeight(.semibold)
                        Text(verbatim: card.instruction).textSelection(.enabled)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 4)
            }.font(.callout).foregroundStyle(Color.muted)
        }
        .foregroundStyle(Color.ink)
        .fixedSize(horizontal: false, vertical: true)
        .padding(14).frame(maxWidth: 530, alignment: .leading).tile()
    }

    #if os(macOS)
    private var canOpenCopy: Bool {
        store.access == .owner && store.routerPreviewURL != nil && !card.remote &&
            card.kind == .email && !card.body.isEmpty && card.phase == "handoff" &&
            card.copyID == nil && item.actions.contains(where: { $0.key == "resume" })
    }
    #endif

    @ViewBuilder private func actionRow(at date: Date) -> some View {
        if !item.actions.isEmpty && !store.readOnly {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { buttons(at: date) }.fixedSize()
                VStack(alignment: .leading, spacing: 6) { buttons(at: date) }
            }
            .disabled(store.transmitting || store.syncIssue != nil)
        }
    }

    private func buttons(at date: Date) -> some View {
        ForEach(item.actions, id: \.key) { action in
            Chip(action.label, prominent: ["start", "review", "send", "check"].contains(action.key)) {
                switch action.key {
                case "edit": store.openTask(.edit(botID, item))
                case "send": store.openTask(.send(botID, item))
                default: store.act(action.key, on: item, in: botID)
                }
            }
            .disabled((action.key == "send" && !card.canSend(at: date)) || (action.key == "start" && !hostReady))
        }
    }
}

struct TaskMailFields: View {
    let card: RouterTaskCard

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let from = card.from, !from.isEmpty { field("From", from) }
            if let to = card.to { field("To", to) }
            if let subject = card.subject { field("Subject", subject) }
            if !card.body.isEmpty {
                Divider().padding(.vertical, 4)
                Text(verbatim: card.body).textSelection(.enabled)
                Text("Version \(card.revision)").font(.callout.monospacedDigit()).foregroundStyle(Color.muted)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
    }

    private func field(_ name: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: name).foregroundStyle(Color.muted)
            Text(verbatim: value).textSelection(.enabled)
        }
        .font(.callout)
    }
}
