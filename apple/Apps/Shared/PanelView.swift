import SwiftUI
import ProactiveDomain

struct PanelView: View {
    let panel: InboxPanel
    @Environment(InboxStore.self) private var store
    private var title: String {
        switch panel {
        case .reminder: "Set a reminder"
        case .delegate: "Delegate a brief"
        case .activity: "Activity"
        case .sources: "Sources"
        case .router: "Router settings"
        case .review: "Review draft"
        case .reset: "Restore sample inbox?"
        case .preview: "iPhone preview"
        }
    }
    private var preview: Bool {
        if case .preview = panel { return true }
        return false
    }

    private var height: CGFloat {
        switch panel {
        case .reminder: 375
        case .review: 470
        case .reset: 235
        case .router: 540
        default: 570
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(title).font(.title2.bold())
                Spacer()
                IconButton("xmark", "Close") { store.panel = nil }
                    .disabled(store.busy)
                    .keyboardShortcut(.cancelAction)
            }.padding(.horizontal, 20).padding(.vertical, 12)
            Divider()
            if preview {
                #if os(macOS)
                PhoneView()
                #endif
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        switch panel {
                        case .activity: ChatActivity()
                        case .reminder: ReminderForm()
                        case .delegate: DelegatePicker()
                        case .router: RouterSettings()
                        case .sources(let item): SourcesView(item: item)
                        case .review(let item, let revision):
                            if let action = item.action {
                                ReviewForm(thread: item, revision: revision, action: action)
                            }
                        case .reset:
                            Text("This clears local sample messages, reminders, tasks and decisions. Other workspaces and your previous personal prototype are unaffected.")
                            HStack {
                                Chip("Cancel") { store.panel = .router }
                                Spacer()
                                Chip("Restore sample", prominent: true) { store.reset() }
                            }
                        case .preview: EmptyView()
                        }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                        .padding(21).lineSpacing(3)
                }.id(panel.id)
            }
        }.background(Color.paper).interactiveDismissDisabled(store.busy)
            .notice(store.toast)
            #if os(macOS)
            .frame(width: preview ? 748 : 530,
                   height: preview ? min(933, max(520, (NSScreen.main?.visibleFrame.height ?? 820) - 140)) : height)
            #endif
    }
}

private struct SourcesView: View {
    let item: WorkThread
    @Environment(InboxStore.self) private var store

    var body: some View {
        Text(item.title).font(.title2.weight(.semibold))
        Text(item.reason).foregroundStyle(.secondary)
        ForEach(item.sources) { source in
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    ConnectorIcon(id: source.connectorID)
                    Text(store.inbox.connector(source.connectorID)?.name ?? source.connectorID).fontWeight(.medium)
                    Spacer()
                    Text(source.stamp).font(.callout).foregroundStyle(.secondary)
                }
                Text(source.title).font(.headline)
                Text(source.excerpt).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }.textSelection(.enabled).padding(15).tile()
        }
    }
}
