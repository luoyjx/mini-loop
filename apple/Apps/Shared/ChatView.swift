import SwiftUI
import ProactiveDomain

struct ChatView: View {
    @Environment(InboxStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduced
    @ViewState private var anchored = true
    @ViewState private var pending = false
    #if os(macOS)
    private let margin: CGFloat = 32
    #else
    private let margin: CGFloat = 15
    #endif

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 26) {
                        if store.chat?.messages.first?.id == "start-watch" {
                            HStack(spacing: 16) {
                                Color.rule.frame(height: 1)
                                Text("Today").font(.callout.weight(.medium)).foregroundStyle(.secondary)
                                Color.rule.frame(height: 1)
                            }
                        }
                        if let chat = store.chat, chat.messages.isEmpty {
                            Text("What can I help with?").font(.title2.bold())
                        }
                        ForEach(store.chat?.messages ?? []) { message in
                            ChatRow(line: message)
                        }
                        Color.clear.frame(height: 1).id("conversation-end")
                            .onGeometryChange(for: Bool.self) { geo in
                                guard let bounds = geo.bounds(of: .scrollView) else { return true }
                                return bounds.maxY >= -30
                            } action: { visible in
                                anchored = visible
                                if visible { pending = false }
                            }
                    }
                    .frame(maxWidth: 700, alignment: .leading)
                    .padding(.horizontal, margin).padding(.top, 27)
                    .frame(maxWidth: .infinity)
                }
                .scrollDismissesKeyboard(.interactively)
                .overlay(alignment: .bottom) {
                    if pending {
                        Chip("New message", "arrow.down") { proxy.scrollTo("conversation-end", anchor: .bottom); pending = false }
                            .padding(.bottom, 8)
                    }
                }
                .onChange(of: store.chat?.messages.last?.id, initial: true) { previous, latest in
                    let recent = store.chat?.messages.suffix(2) ?? []
                    if previous == latest || anchored || recent.first?.role == .user || recent.last?.role == .router {
                        withAnimation(reduced || previous == latest ? nil : .easeOut(duration: 0.2)) {
                            proxy.scrollTo("conversation-end", anchor: .bottom)
                        }
                    } else { pending = true }
                }
            }
            ChatComposer().frame(maxWidth: 720).padding(.horizontal, margin)
                #if os(macOS)
                .padding(.bottom, 23).padding(.top, 10)
                #else
                .padding(.bottom, 8)
                #endif
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            #if os(iOS)
            Button { store.panel = .router } label: { Brand(size: 36).frame(width: 44, height: 44) }
                .accessibilityLabel("Agent settings")
            #endif
            VStack(alignment: .leading, spacing: 4) {
                Text("Proactive").font(.system(size: 18, weight: .semibold))
                HStack(spacing: 6) {
                    Circle().fill(store.syncError == nil ? Color.success : .orange).frame(width: 7, height: 7)
                    Text(store.syncError == nil ? store.inbox.workspace + " · " + store.mode : "Sync paused").font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer()
            Button { store.panel = .activity } label: {
                HStack(spacing: 8) {
                    Image(systemName: "clock.arrow.circlepath")
                    Text("Activity")
                    if store.activityCount > 0 {
                        Text(store.activityCount, format: .number).font(.caption.bold())
                            .padding(.horizontal, 6).frame(height: 19)
                            .foregroundStyle(.white).background(Color.violet, in: Capsule())
                    }
                }.font(.body.weight(.medium)).padding(.horizontal, 12)
                #if os(macOS)
                .frame(minHeight: 34)
                #else
                .frame(minHeight: 44)
                #endif
                .tile(9)
            }.interactive(.pill).help("View tasks, reminders and notifications")
        }.padding(.horizontal, margin)
        #if os(macOS)
        .frame(height: 75)
        #else
        .padding(.vertical, 7)
        #endif
    }
}

private struct ChatRow: View {
    @Environment(InboxStore.self) private var store
    @Environment(\.colorScheme) private var scheme
    let line: AgentLine
    private var job: DelegatedWork? { store.chat?.jobs.first { $0.id == line.jobID } }
    private var reminder: AgentReminder? { store.chat?.reminders.first { $0.id == line.reminderID } }
    private var thread: WorkThread? { line.threadID.flatMap(store.inbox.thread) }
    private var heading: String {
        switch line.role {
        case .alert: "Important update"
        case .reminder: "Reminder"
        case .result: job?.title ?? "Brief ready"
        default: "Proactive"
        }
    }
    private var timestamp: String {
        if let stamp = line.stamp { return stamp }
        guard let at = line.at else { return "" }
        let date = Date(timeIntervalSince1970: TimeInterval(at))
        return date.formatted(date: Calendar.current.isDateInToday(date) ? .omitted : .abbreviated, time: .shortened)
    }

    var body: some View {
        if line.role == .user {
            HStack(spacing: 0) {
                Spacer(minLength: 36)
                message.padding(.horizontal, 16).padding(.vertical, 12)
                    .background(Color.accentColor.opacity(0.105), in: RoundedRectangle(cornerRadius: 18))
                    .frame(maxWidth: 510, alignment: .trailing)
            }
        } else {
            HStack(alignment: .top, spacing: 12) {
                #if os(macOS)
                Brand(size: 30)
                #endif
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 8) {
                        #if os(iOS)
                        Brand(size: 22)
                        #endif
                        if line.role == .alert || line.role == .reminder {
                            Image(systemName: line.role == .alert ? "bell.badge.fill" : "alarm")
                                .foregroundStyle(line.role == .alert ? Color.orange : .accentColor)
                        } else if line.role == .result {
                            Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.success)
                        }
                        Text(heading).font(.headline)
                            .foregroundStyle(line.role == .alert ? (scheme == .dark ? Color.orange : Color(red: 0.65, green: 0.30, blue: 0.02)) : .primary)
                        Text(timestamp).font(.caption).foregroundStyle(.secondary)
                    }
                    if line.role == .result {
                        BriefBody(report: line.text)
                    } else { message }
                    if line.role == .router {
                        if let job, job.status == .running { TaskRow(job: job) }
                        if let reminder, reminder.status == .scheduled { TaskRow(timer: reminder) }
                    }
                    if let thread, [.alert, .result].contains(line.role) || (line.role == .router && line.jobID == nil && line.reminderID == nil) {
                        sources(thread)
                        if line.offer == .pending && store.inbox.canDelegate(thread) {
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 9) { actions }.fixedSize()
                                VStack(alignment: .leading) { actions }
                            }.disabled(!store.canAct)
                        } else if line.role == .result, thread.status == .review {
                            Chip("Review draft", "doc.text") { store.panel = .review(thread, store.inbox.revision) }
                        }
                    }
                }.frame(maxWidth: .infinity, alignment: .leading)
            }.frame(maxWidth: 645, alignment: .leading)
        }
    }

    private var message: some View {
        Text(verbatim: line.text)
            #if os(macOS)
            .font(.system(size: 16))
            #else
            .font(.body)
            #endif
            .lineSpacing(4).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
    }

    @ViewBuilder private var actions: some View {
        Chip("Prepare brief", "doc.text", prominent: true) { store.perform(.acceptHelp, line.id) }
        Chip("Not now") { store.perform(.dismissHelp, line.id) }
    }

    private func sources(_ item: WorkThread) -> some View {
        Button { store.panel = .sources(item) } label: {
            HStack(spacing: 9) {
                HStack(spacing: -3) {
                    ForEach(item.sources.prefix(3)) { source in
                        ConnectorIcon(id: source.connectorID, size: 19)
                            .padding(1).background(Color.paper, in: RoundedRectangle(cornerRadius: 5))
                    }
                }
                #if os(macOS)
                if line.role == .alert {
                    Text("Why now?").fontWeight(.semibold)
                    Text(item.sources.prefix(3).compactMap { store.inbox.connector($0.connectorID)?.name }.joined(separator: ", "))
                        .foregroundStyle(.secondary).lineLimit(1)
                } else {
                    Text("\(item.sources.count) sources").foregroundStyle(.secondary)
                }
                #else
                Text((line.role == .alert ? "Why now · " : "") + "\(item.sources.count) sources")
                    .foregroundStyle(.secondary)
                #endif
                DisclosureMark()
            }.font(.callout.weight(.medium)).padding(.horizontal, 5)
            #if os(macOS)
            .frame(minHeight: 30)
            #else
            .frame(minHeight: 44)
            #endif
            .contentShape(Rectangle())
        }.interactive(.link).help("Read the supporting evidence")
    }
}

// The sample reports include source excerpts as bullets. Keep the
// recommendation visible and make the full report available in place.
private struct BriefBody: View {
    let report: String
    var body: some View {
        let parts = report.components(separatedBy: "\n").filter { !$0.isEmpty }
        let evidence = parts.filter { $0.hasPrefix("• ") }
        let summary = parts.filter { !$0.hasPrefix("• ") }
        VStack(alignment: .leading, spacing: 9) {
            if !summary.isEmpty && !evidence.isEmpty {
                ForEach(summary.indices, id: \.self) { i in
                    Text(verbatim: summary[i]).fontWeight(i == 0 ? .medium : .regular)
                }
                DisclosureGroup("Supporting details") {
                    Text(verbatim: evidence.joined(separator: "\n\n")).padding(.top, 6)
                }.font(.body)
            } else {
                Text(verbatim: report)
            }
        }
        #if os(macOS)
        .font(.system(size: 16))
        #endif
        .lineSpacing(4).textSelection(.enabled).padding(15)
        .background(Color.success.opacity(0.055), in: RoundedRectangle(cornerRadius: 14))
    }
}

private struct ChatComposer: View {
    @Environment(InboxStore.self) private var store
    @FocusState private var writing: Bool

    private var ready: Bool { store.canAct && InboxCommand.accepts(store.draft) }
    private func send() {
        guard ready else { return }
        let text = store.draft
        let command = InboxCommand(.chat, "main", revision: store.inbox.revision, text: text)
        Task {
            if await store.submit(command), store.draft == text { store.draft = "" }
        }
    }

    var body: some View {
        @Bindable var store = store
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 4) {
                shortcut("Remind me", icon: "bell") { store.panel = .reminder }
                shortcut("Delegate", icon: "arrow.triangle.branch") { store.panel = .delegate }
                #if os(macOS)
                Spacer()
                if store.activityCount > 0 {
                    shortcut("\(store.activityCount) active", icon: "clock") { store.panel = .activity }
                }
                #endif
            }
            HStack(alignment: .bottom, spacing: 10) {
                TextField("Message Proactive…", text: $store.draft, axis: .vertical)
                    .font(.title3).textFieldStyle(.plain).lineLimit(1...6)
                    .focused($writing)
                    #if os(macOS)
                    .padding(.vertical, 8)
                    .onKeyPress(keys: [.return], phases: .down) { key in
                        guard key.modifiers.isEmpty else { return .ignored }
                        send()
                        return .handled
                    }
                    #else
                    .padding(.vertical, 11)
                    #endif
                Button(action: send) {
                    Image(systemName: "arrow.up").font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(.white).frame(width: 36, height: 36)
                        .background(ready ? Color.violet : Color.secondary, in: Circle())
                        #if os(iOS)
                        .padding(4).contentShape(Rectangle())
                        #endif
                }.interactive(.send).disabled(!ready).accessibilityLabel("Send message")
            }.padding(.leading, 17).padding(.trailing, 10).padding(.vertical, 10)
                .tile(19).fieldOutline($writing, radius: 19, invalid: store.draft.utf16.count > 4000)
                .shadow(color: .black.opacity(0.04), radius: 10, y: 3)
            if store.draft.utf16.count > 4000 {
                Text("Use up to 4,000 characters.").font(.caption).foregroundStyle(.red)
            }
        }
    }

    private func shortcut(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: icon).font(.callout.weight(.medium)).foregroundStyle(.secondary)
                .padding(.horizontal, 9)
                #if os(macOS)
                .frame(minHeight: 32)
                #else
                .frame(minHeight: 44)
                #endif
                .contentShape(Rectangle())
        }.interactive(.link)
    }
}
