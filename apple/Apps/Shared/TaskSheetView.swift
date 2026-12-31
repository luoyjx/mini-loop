import SwiftUI
import ProactiveDomain

struct TaskSheetView: View {
    @Environment(BotStore.self) private var store
    let sheet: TaskSheet

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                switch sheet {
                case let .compose(id):
                    if let execution = store.execution {
                        TaskComposer(botID: id, execution: execution)
                    }
                case let .edit(id, item):
                    TaskEditor(botID: id, item: item)
                case let .send(id, item):
                    TaskConfirmation(botID: id, item: item)
                #if os(macOS)
                case let .textEdit(id, item):
                    TaskCopyConfirmation(botID: id, item: item)
                #endif
                }
                if let problem = store.syncIssue ?? store.commandIssue {
                    Text(verbatim: problem).foregroundStyle(Color.danger)
                }
            }
            .padding(22).frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color.paper).foregroundStyle(Color.ink)
        .interactiveDismissDisabled(store.transmitting)
        #if os(macOS)
        .frame(width: 490, height: min(575, max(360, (NSScreen.main?.visibleFrame.height ?? 720) - 140)))
        #endif
    }
}

private struct SheetButtons: View {
    @Environment(BotStore.self) private var store
    let title: String
    let enabled: Bool
    let action: () -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack { Spacer(minLength: 0); buttons }
            VStack(alignment: .leading) { buttons }
        }
        .disabled(store.transmitting)
    }

    @ViewBuilder private var buttons: some View {
        if store.transmitting { ProgressView().controlSize(.small) }
        Chip("Cancel") { store.taskSheet = nil }.keyboardShortcut(.cancelAction)
        Chip(title, prominent: true, action: action)
            .disabled(!enabled || store.syncIssue != nil || store.readOnly)
    }
}

private struct TaskComposer: View {
    @Environment(BotStore.self) private var store
    @ViewState private var hostID = ""
    @ViewState private var kind = RouterTaskKind.brief
    @ViewState private var instruction = ""
    @ViewState private var to = ""
    @ViewState private var subject = ""
    let botID: String
    let execution: RouterExecution

    private var host: RouterExecution.Host? { execution.hosts.first { $0.id == hostID } }

    private var task: RouterDispatch {
        RouterDispatch(hostID: hostID, kind: kind, instruction: instruction,
                       to: to.trimmingCharacters(in: .whitespacesAndNewlines), subject: subject)
    }

    var body: some View {
        RouterSectionTitle(title: "Delegate a task", symbol: "arrow.up.forward.square")
        Text(verbatim: "Results return to " + store.current.name + ". You can keep chatting while the task runs.")
            .foregroundStyle(Color.muted)
        Picker("Run on", selection: $hostID) {
            if host == nil { Text("Choose a host").tag("") }
            ForEach(execution.hosts.filter { $0.botIDs?.contains(botID) != false }) { option in
                Text(verbatim: option.label + (option.remote ? " · Remote" : " · Local worker") +
                     (option.online ? "" : " · Offline"))
                    .tag(option.id)
                    .disabled(!execution.canDispatch(to: option, for: botID))
            }
        }.pickerStyle(.menu)
        .onAppear {
            // Never switch to a remote worker as a fallback.
            if let local = execution.hosts.first(where: { !$0.remote && execution.canDispatch(to: $0, for: botID) }) {
                hostID = local.id
            }
        }
        Picker("Task type", selection: $kind) {
            Text("Brief").tag(RouterTaskKind.brief)
            Text("Email draft").tag(RouterTaskKind.email)
        }.pickerStyle(.segmented)
        if kind == .email {
            TextField("Recipient’s email", text: $to)
                #if os(iOS)
                .keyboardType(.emailAddress).textInputAutocapitalization(.never)
                #endif
                .autocorrectionDisabled().routerField()
            TextField("Subject", text: $subject).routerField()
            if execution.mailFrom == nil || !execution.permissions.contains("send") {
                Text("You can prepare a draft. Sending is unavailable on this device.")
                    .font(.callout).foregroundStyle(Color.muted)
            }
        }
        TaskTextField(title: kind == .brief ? "Notes to organize" : "Text for the email",
                      text: $instruction, limit: 2000)
        Text("The Router keeps this proposal in the chat. Only the text above goes to the selected worker after you start. No model fees. Email requires a separate confirmation.")
            .font(.callout).foregroundStyle(Color.muted)
        if let host, !execution.canDispatch(to: host, for: botID) {
            Text("This computer is unavailable. Choose another or wait for it to reconnect.")
                .foregroundStyle(Color.caution)
        } else if !instruction.isEmpty, let issue = task.issue {
            Text(verbatim: issue).foregroundStyle(Color.caution)
        }
        SheetButtons(title: "Create proposal",
                     enabled: task.issue == nil && host.map({ execution.canDispatch(to: $0, for: botID) }) == true && botID == store.current.id) {
            store.propose(task, in: botID)
        }
    }
}

private struct TaskTextField: View {
    let title: String
    @Binding var text: String
    let limit: Int
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: title).font(.headline)
                Spacer(minLength: 8)
                Text("\(text.utf16.count) / \(limit)").font(.callout.monospacedDigit())
                    .foregroundStyle(text.utf16.count > limit ? Color.danger : Color.muted)
            }
            TextEditor(text: $text)
                .accessibilityLabel(Text(verbatim: title))
                .scrollContentBackground(.hidden)
                .frame(minHeight: 116).padding(8).focused($focused)
                .background(Color.surface, in: .rect(cornerRadius: Corner.control))
                .fieldOutline($focused, radius: Corner.control, invalid: text.utf16.count > limit)
        }
    }
}

private struct TaskEditor: View {
    @Environment(BotStore.self) private var store
    let botID: String
    let item: RouterControl
    @ViewState private var draft: String

    init(botID: String, item: RouterControl) {
        self.botID = botID
        self.item = item
        _draft = ViewState(initialValue: item.card?.body ?? "")
    }

    var body: some View {
        let latest = store.controls[Int64(item.messageID) + 1]?.first { $0.id == item.id }
        let current = store.current.id == botID && latest == item
        RouterSectionTitle(title: "Edit draft", symbol: "pencil")
        if let to = item.card?.to { Text(verbatim: "To " + to).foregroundStyle(Color.muted) }
        TaskTextField(title: "Your draft", text: $draft, limit: 4000)
        if !current {
            Text("This task changed. Copy your edits before closing, then review the latest version.")
                .foregroundStyle(Color.caution)
            if let latest = latest?.card {
                DisclosureGroup("Latest version") {
                    Text(verbatim: latest.body).textSelection(.enabled)
                }
            }
        }
        SheetButtons(title: "Save draft", enabled: current && draft.utf16.count <= 4000 &&
                     !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && draft != item.card?.body) {
            store.editTask(draft, on: item, in: botID)
        }
    }
}

private struct TaskConfirmation: View {
    @Environment(BotStore.self) private var store
    let botID: String
    let item: RouterControl

    var body: some View {
        if let card = item.card, let expiry = card.expiresAt {
            RouterSectionTitle(title: "Confirm one email", symbol: "envelope")
            Text(verbatim: card.host + " · Only this version will be submitted.")
                .font(.callout).foregroundStyle(Color.muted)
            TaskMailFields(card: card)
            TimelineView(.periodic(from: .now, by: 1)) { context in
                let current = store.current.id == botID &&
                    store.controls[Int64(item.messageID) + 1]?.contains(item) == true
                let valid = current && card.canSend(at: context.date) && store.execution?.permissions.contains("send") == true
                VStack(alignment: .leading, spacing: 16) {
                    if valid {
                        Text("Review expires \(Date(timeIntervalSince1970: expiry).formatted(date: .abbreviated, time: .standard))")
                            .foregroundStyle(Color.caution)
                    } else {
                        Text("This review is no longer current. Close it to see the latest task.")
                            .foregroundStyle(Color.caution)
                    }
                    SheetButtons(title: "Send once", enabled: valid) {
                        guard card.canSend(at: Date()) else { return }
                        store.act("send", on: item, in: botID)
                    }
                }
            }
        }
    }
}

#if os(macOS)
private struct TaskCopyConfirmation: View {
    @Environment(BotStore.self) private var store
    let botID: String
    let item: RouterControl

    var body: some View {
        RouterSectionTitle(title: "Open in TextEdit?", symbol: "doc.on.doc")
        Text("Save a private temporary copy of this draft’s body on this Mac. TextEdit changes stay on your Mac. Nothing will be sent.")
            .foregroundStyle(Color.muted)
        if let card = item.card {
            Text(verbatim: card.body).textSelection(.enabled)
            let valid = store.current.id == botID && store.controls[Int64(item.messageID) + 1]?.contains(item) == true
            if !valid && !store.transmitting {
                Text("This handoff changed. Close it and check the latest task.").foregroundStyle(Color.caution)
            }
            SheetButtons(title: "Open copy", enabled: valid) { store.acceptCopy(item, in: botID) }
        }
    }
}
#endif
