import SwiftUI
import ProactiveDomain

struct ReviewForm: View {
    let thread: WorkThread
    let revision: Int
    let action: WorkDraft
    @ViewState private var text: String
    @FocusState private var editing: Bool
    @Environment(InboxStore.self) private var store

    init(thread: WorkThread, revision: Int, action: WorkDraft) {
        self.thread = thread
        self.revision = revision
        self.action = action
        _text = State(initialValue: action.body)
    }

    var body: some View {
        let app = store.inbox.connector(action.connectorID)
        let stale = revision != store.inbox.revision
        let available = store.inbox.available(thread.workflowID)
        let valid = InboxCommand.accepts(text)
        HStack(spacing: 11) {
            ConnectorIcon(id: action.connectorID, size: 32)
            VStack(alignment: .leading, spacing: 4) {
                Text((app?.name ?? action.connectorID) + " · " + action.verb).foregroundStyle(.secondary)
                Text(action.destination).font(.headline).textSelection(.enabled)
            }
        }
        TextField("Message", text: $text, axis: .vertical)
            .textFieldStyle(.plain).lineLimit(6...12).focused($editing)
            .padding(14).background(Color.surface, in: RoundedRectangle(cornerRadius: 12))
            .fieldOutline($editing, invalid: !valid)
        VStack(alignment: .leading, spacing: 5) {
            Text("Connector scope").font(.headline)
            Text(app?.scope ?? "Unavailable").foregroundStyle(.secondary)
        }
        if stale || store.syncError != nil {
            Label(stale ? InboxError.stale.localizedDescription : store.syncError ?? "",
                  systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
        } else if !available {
            Label(InboxError.unavailable.localizedDescription, systemImage: "pause.circle").foregroundStyle(.orange)
        } else if !valid {
            Text(InboxError.input.localizedDescription).foregroundStyle(.red)
        } else {
            Label(store.inbox.sandbox ? "Approve once in the sandbox. No external message will be sent." :
                    "Approving authorizes this Router to dispatch the text above to the displayed destination.",
                  systemImage: "lock").font(.callout).foregroundStyle(.secondary)
        }
        HStack(spacing: 10) {
            Chip("Decline") {
                Task { await store.submit(InboxCommand(.decline, thread.id, revision: revision)) }
            }
            Spacer(minLength: 0)
            Chip(store.inbox.sandbox ? "Approve in sandbox" : "Approve once", prominent: true) {
                let command = InboxCommand(.approve, thread.id, revision: revision, text: text)
                Task { await store.submit(command) }
            }.disabled(!valid || !available)
        }.disabled(!store.canAct || stale)
    }
}

struct RouterSettings: View {
    @Environment(InboxStore.self) private var store
    @ViewState private var address = "http://127.0.0.1:48761"
    @ViewState private var token = ""
    @ViewState private var failure: String?
    @FocusState private var typingURL: Bool
    @FocusState private var typingToken: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Brand()
                Text(store.inbox.workspace).font(.title2.bold())
                Spacer()
                Text(store.mode).foregroundStyle(.secondary).font(.callout)
            }
            if let client = store.session {
                Text(client.endpoint.absoluteString).textSelection(.enabled)
                Text("This inbox and its token are kept in memory until you disconnect or quit.")
                    .foregroundStyle(.secondary)
            } else {
                Text("Local sample data stays on this device. No accounts are connected.")
                    .foregroundStyle(.secondary)
            }
        }
        Divider()
        if store.session == nil {
            Text("Connect a workspace agent").font(.headline)
            Text("The agent watches connected sources, answers questions and delegates briefs. Only connect to a server you trust. Your local sample stays separate.")
                .foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 8) {
                Text("Agent address").fontWeight(.medium)
                TextField("https://router.example.com", text: $address).textFieldStyle(.plain)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .keyboardType(.URL).textInputAutocapitalization(.never)
                    #endif
                    .focused($typingURL).padding(11).background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
                    .fieldOutline($typingURL, radius: 10)
                SecureField("Session token · optional, HTTPS only", text: $token)
                    .textFieldStyle(.plain).focused($typingToken).padding(11)
                    .background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
                    .fieldOutline($typingToken, radius: 10)
            }
            if let failure { Text(failure).foregroundStyle(.red).font(.callout) }
            HStack {
                Chip("Restore sample") { store.panel = .reset }
                Spacer()
                Chip(store.busy ? "Connecting…" : "Connect", prominent: true) {
                    do {
                        let client = try RouterClient(address: address, token: token)
                        failure = nil
                        Task {
                            do { try await store.connect(client) }
                            catch { failure = error.localizedDescription }
                        }
                    } catch { failure = error.localizedDescription }
                }
            }.disabled(store.busy)
        } else {
            Text("The agent checks your sources. This app checks for new messages every two seconds while running. On iPhone, updates resume when you reopen the app.")
            if let error = store.syncError { Text(error).foregroundStyle(.orange) }
            HStack {
                Chip("Disconnect") { store.disconnect() }
                Spacer()
                Chip("Refresh", "arrow.clockwise", prominent: true) { Task { await store.sync(manual: true) } }
            }
        }
    }
}
