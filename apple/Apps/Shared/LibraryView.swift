import SwiftUI
import ProactiveDomain

struct LibraryView: View {
    @Environment(InboxStore.self) private var store
    var section: Destination?
    private var flows: Bool { (section ?? store.destination) == .workflows }
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                #if os(macOS)
                Text(flows ? "Workflows" : "Connectors").font(.largeTitle.bold()).tracking(-0.8)
                #endif
                HStack(spacing: 11) {
                    Brand(size: 32)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(store.inbox.workspace).font(.headline)
                        Text(store.mode).foregroundStyle(.secondary).font(.callout)
                    }
                    Spacer()
                    Chip("Router", "gearshape") { store.panel = .router }
                }.padding(15).background(Color.accentColor.opacity(0.066), in: RoundedRectangle(cornerRadius: 13))
                Text(flows ? "Pause a workflow to stop checks. You can still read its history." :
                        (store.session == nil ? "These are sample connectors. Connect a Router to use your workspace." :
                            "Access is managed by your Router. Disabling a connector pauses dependent workflows."))
                    .font(.body).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if flows {
                    ForEach(store.inbox.workflows) { flow in WorkflowCard(flow: flow) }
                } else {
                    ForEach(store.inbox.connectors) { connector in ConnectorRow(connector: connector) }
                }
            }.frame(maxWidth: 760, alignment: .leading).frame(maxWidth: .infinity)
                .padding(.horizontal, 20).padding(.vertical, 24)
        }
    }
}

private struct WorkflowCard: View {
    let flow: Workflow
    @Environment(InboxStore.self) private var store
    var body: some View {
        let missing = flow.connectorIDs.compactMap(store.inbox.connector).filter { !$0.enabled }
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 12) {
                FlowIcon(id: flow.id)
                Text(flow.name).font(.headline)
                Spacer()
                Toggle(flow.name, isOn: Binding(get: { flow.enabled }, set: { store.perform(.workflow, flow.id, enabled: $0) }))
                    .toggleStyle(.switch).labelsHidden().disabled(!store.canAct)
            }
            Text(flow.description).lineSpacing(3)
            Button { store.destination = .connectors } label: {
                HStack(spacing: 7) {
                    ForEach(flow.connectorIDs, id: \.self) { id in
                        ConnectorIcon(id: id, size: 20).opacity(store.inbox.connector(id)?.enabled == true ? 1 : 0.36)
                    }
                    Text(missing.isEmpty ? "Connectors" : "Needs " + missing.map(\.name).joined(separator: ", "))
                        .foregroundStyle(missing.isEmpty ? Color.secondary : .orange)
                    DisclosureMark()
                }.font(.callout).padding(5)
            }.interactive(.link)
            Divider()
            HStack {
                Label(flow.enabled ? (missing.isEmpty ? "Enabled" : "Blocked") : "Paused",
                      systemImage: flow.enabled && missing.isEmpty ? "checkmark.circle" : "pause.circle")
                    .foregroundStyle(.secondary).font(.callout)
                Spacer()
                Chip("Check now", "arrow.clockwise") { store.perform(.refresh, flow.id) }
                    .disabled(!store.canAct || !store.inbox.available(flow.id))
            }
        }.padding(18).tile()
    }
}

private struct ConnectorRow: View {
    let connector: WorkConnector
    @Environment(InboxStore.self) private var store
    var body: some View {
        let flows = store.inbox.workflows.filter { $0.connectorIDs.contains(connector.id) }
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                ConnectorIcon(id: connector.id, size: 30)
                Text(connector.name).font(.headline)
                Spacer()
                Toggle(connector.name, isOn: Binding(get: { connector.enabled }, set: {
                    store.perform(.connector, connector.id, enabled: $0)
                })).toggleStyle(.switch).labelsHidden().disabled(!store.canAct)
            }
            Text(connector.scope).lineSpacing(3)
            Text((connector.enabled ? "Used by " : "Paused for ") + flows.map(\.name).joined(separator: ", "))
                .font(.callout).foregroundStyle(.secondary)
        }.padding(18).tile()
    }
}
