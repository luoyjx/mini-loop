import SwiftUI
import ProactiveDomain

struct ConversationView: View {
    let item: WorkThread
    @Environment(InboxStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduced
    @ViewState private var reasonOverride: Bool?
    @Environment(\.compactInbox) private var compact
    private var showReason: Bool { reasonOverride ?? (!compact && item.messages.isEmpty) }
    @FocusState private var writing: Bool
    private var flowName: String { store.inbox.workflow(item.workflowID)?.name ?? "Workflow" }
    private var enabled: Bool { store.inbox.available(item.workflowID) }

    var body: some View {
        VStack(spacing: 0) {
            #if os(macOS)
            HStack(spacing: 10) {
                IconButton("sidebar.left", store.showList ? "Hide inbox" : "Show inbox") { store.showList.toggle() }
                Divider().frame(height: 16)
                FlowIcon(id: item.workflowID, size: 18, plain: true)
                Text(flowName).fontWeight(.medium)
                Spacer()
                later
            }.padding(.horizontal, 21).frame(height: 62)
            Divider()
            #endif
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: compact ? 14 : 22) {
                        heading
                        summary
                        if !enabled && item.status != .done {
                            Label("Workflow paused or connector unavailable. Check Workflows to resume.", systemImage: "pause.circle")
                                .font(.callout).foregroundStyle(.orange)
                        }
                        if let action = item.action {
                            DraftCard(item: item, action: action)
                        }
                        ForEach(item.messages) { message in MessageRow(message: message) }
                        Color.clear.frame(height: 1).id("last")
                    }.frame(maxWidth: 670, alignment: .leading)
                        .frame(maxWidth: .infinity)
                        .padding(.horizontal, inset).padding(.top, compact ? 14 : 22)
                }
                .scrollDismissesKeyboard(.interactively)
                .task(id: item.messages.last?.id) {
                    guard !item.messages.isEmpty else { return }
                    await Task.yield()
                    guard !Task.isCancelled else { return }
                    proxy.scrollTo("last", anchor: .bottom)
                }
            }
            if item.status == .active || item.status == .review {
                composer.frame(maxWidth: 670).padding(.horizontal, inset).padding(.top, 9).padding(.bottom, 15)
            } else if item.status == .snoozed {
                Chip("Move back to Open", "tray.and.arrow.down", prominent: true) {
                    store.perform(.resume, item.id)
                }.disabled(!store.canAct).padding()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onChange(of: store.updates.contains(item.id), initial: true) { _, updated in
            if updated { store.read(item.id) }
        }
        #if os(iOS)
        .toolbar { ToolbarItem(placement: .topBarTrailing) { later } }
        #endif
    }

    private var inset: CGFloat {
        #if os(macOS)
        31
        #else
        18
        #endif
    }

    @ViewBuilder private var later: some View {
        if item.status != .done && item.status != .snoozed {
            Button { store.perform(.snooze, item.id) } label: {
                HStack(spacing: 6) {
                    Image(systemName: "clock")
                    Text("Later")
                }.font(.body.weight(.medium)).padding(8)
            }.interactive(.link).help("Set aside until you resume this thread").disabled(!store.canAct)
        }
    }

    private var heading: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 15) {
                title.fixedSize()
                StatusLabel(status: item.status)
            }
            VStack(alignment: .leading, spacing: 11) {
                title
                StatusLabel(status: item.status)
            }
        }
    }

    private var title: some View {
        Text(item.title)
            #if os(macOS)
            .font(.system(size: compact ? 22 : 27, weight: .bold))
            #else
            .font(.title.bold())
            #endif
            .tracking(-0.4).fixedSize(horizontal: false, vertical: true)
    }

    private var summary: some View {
        VStack(alignment: .leading, spacing: compact ? 8 : 13) {
            HStack(spacing: 9) {
                Brand(size: 24)
                Text("Proactive").font(.headline)
                Text(item.stamp).font(.callout).foregroundStyle(.secondary)
            }
            Text(item.summary).font(.title3).lineSpacing(compact ? 3 : 5)
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            HStack(spacing: 12) {
                if !item.sources.isEmpty {
                    Button { store.panel = .sources(item) } label: {
                        HStack(spacing: 7) {
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 13) {
                                    ForEach(item.sources.prefix(3)) { source in
                                        HStack(spacing: 5) {
                                            ConnectorIcon(id: source.connectorID, size: 18)
                                            Text(store.inbox.connector(source.connectorID)?.name ?? source.connectorID)
                                        }
                                    }
                                    if item.sources.count > 3 { Text("+\(item.sources.count - 3)") }
                                }.fixedSize()
                                HStack(spacing: 4) {
                                    ForEach(item.sources.prefix(3)) { source in
                                        ConnectorIcon(id: source.connectorID, size: 18)
                                    }
                                    Text(item.sources.count == 1 ? "1 source" : "\(item.sources.count) sources")
                                }
                            }
                            DisclosureMark()
                        }.font(.callout.weight(.medium)).padding(.horizontal, 9).frame(minHeight: 33)
                            #if os(iOS)
                            .frame(minHeight: 44)
                            #endif
                            .background(Color.surface, in: RoundedRectangle(cornerRadius: 9))
                    }.interactive(.pill).accessibilityLabel("View \(item.sources.count) sources")
                }
                Button {
                    withAnimation(reduced ? nil : .easeOut(duration: 0.16)) { reasonOverride = !showReason }
                } label: {
                    HStack(spacing: 6) {
                        Text("Why now?").fixedSize()
                        Image(systemName: "chevron.down").font(.caption2).rotationEffect(.degrees(showReason ? 180 : 0))
                    }.padding(7).font(.callout.weight(.medium)).foregroundStyle(.secondary)
                }.interactive(.link)
            }
            if showReason {
                HStack(alignment: .top, spacing: 10) {
                    Image(systemName: "bolt.fill").foregroundStyle(Color.accentColor)
                    Text(item.reason).font(.body).lineSpacing(4).fixedSize(horizontal: false, vertical: true)
                }.padding(14).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.accentColor.opacity(0.055), in: RoundedRectangle(cornerRadius: 10))
            }
        }
    }

    private var composer: some View {
        let draft = Binding(get: { store.replies[item.id, default: ""] }, set: { store.replies[item.id] = $0 })
        let canSend = InboxCommand.accepts(draft.wrappedValue) && store.canAct && enabled
        func send() {
            guard canSend else { return }
            let text = draft.wrappedValue
            let command = InboxCommand(.reply, item.id, revision: store.inbox.revision, text: text)
            Task {
                if await store.submit(command), draft.wrappedValue == text { store.replies[item.id] = nil }
            }
        }
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 10) {
                TextField("Ask about this thread…", text: draft, axis: .vertical)
                    .font(.title3).textFieldStyle(.plain).lineLimit(1...5)
                    .focused($writing).padding(.vertical, 7)
                    #if os(macOS)
                    .onKeyPress(keys: [.return], phases: .down) { key in
                        guard key.modifiers.isEmpty else { return .ignored }
                        send()
                        return .handled
                    }
                    #endif
                Button(action: send) {
                    Image(systemName: "arrow.up").font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(.white).frame(width: 34, height: 34)
                        .background(canSend ? Color.violet : .secondary, in: Circle())
                        #if os(iOS)
                        .padding(5).contentShape(Rectangle())
                        #endif
                }.interactive(.send).disabled(!canSend).accessibilityLabel("Send to Router")
            }.padding(.leading, 16).padding(.trailing, 10).padding(.vertical, 10)
                .tile(16).fieldOutline($writing, radius: 16, invalid: draft.wrappedValue.utf16.count > 4000)
            if draft.wrappedValue.utf16.count > 4000 {
                Text("Use up to 4,000 characters.").font(.caption).foregroundStyle(.red)
            } else {
                Text(store.session == nil ? "Local sandbox · Answers use sample sources only." :
                        "Questions go to your Router. External actions require review.")
                    .font(.caption).foregroundStyle(.secondary).frame(maxWidth: .infinity)
            }
        }
    }
}

private struct DraftCard: View {
    let item: WorkThread
    let action: WorkDraft
    @Environment(InboxStore.self) private var store

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                ConnectorIcon(id: action.connectorID, size: 28)
                VStack(alignment: .leading, spacing: 2) {
                    Text(store.inbox.connector(action.connectorID)?.name ?? action.connectorID)
                        .font(.caption).foregroundStyle(.secondary)
                    Text(action.destination).font(.headline).textSelection(.enabled)
                }
                Spacer(minLength: 4)
                Label("Draft", systemImage: "square.and.pencil").font(.callout).foregroundStyle(.secondary)
            }.padding(.horizontal, 18).padding(.vertical, 14).background(Color.primary.opacity(0.022))
            Divider()
            Text(action.body).lineSpacing(5).font(.title3).fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled).padding(18)
            if item.status == .review {
                HStack {
                    if store.inbox.sandbox {
                        Label("Sandbox", systemImage: "lock").font(.callout).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 4)
                    Chip("Review draft", "arrow.up.right", prominent: true) {
                        store.panel = .review(item, store.inbox.revision)
                    }.disabled(!store.canAct)
                }.padding(.horizontal, 18).padding(.bottom, 16)
            }
        }.tile().clipShape(RoundedRectangle(cornerRadius: 14))
    }
}

private struct MessageRow: View {
    let message: WorkMessage
    var body: some View {
        switch message.role {
        case .user:
            HStack {
                Spacer(minLength: 40)
                Text(message.text).lineSpacing(4).textSelection(.enabled)
                    .padding(14).background(Color.accentColor.opacity(0.09), in: RoundedRectangle(cornerRadius: 13))
            }
        case .router:
            VStack(alignment: .leading, spacing: 10) {
                HStack { Brand(size: 23); Text("Proactive").font(.headline) }
                Text(message.text).lineSpacing(4).textSelection(.enabled)
            }
        case .receipt:
            Label(message.text, systemImage: "checkmark.circle.fill")
                .font(.body.weight(.medium)).foregroundStyle(Color.primary, Color.success)
                .padding(14).frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.success.opacity(0.09), in: RoundedRectangle(cornerRadius: 13))
        }
    }
}
