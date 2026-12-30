import SwiftUI
import ProactiveDomain
#if os(macOS)
import WebKit
import UniformTypeIdentifiers
#endif

/// Actions refer to the displayed version, never to the most recent item
/// with a similar title. Terminal receipts remain readable without buttons.
struct RouterControlLine: View {
    @Environment(BotStore.self) private var store
    let botID: String
    let item: RouterControl

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if item.isStreaming, let partial = store.partialReplies[item.id], !partial.isEmpty {
                Text(verbatim: partial)
                    #if os(macOS)
                    .font(.system(size: 15.5))
                    #else
                    .font(.body)
                    #endif
                    .lineSpacing(3).fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 15).padding(.vertical, 11)
                    .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 17))
                    .frame(maxWidth: 545, alignment: .leading)
                    .padding(.top, 10)
            }
            HStack(spacing: 6) {
                if item.isStreaming { ProgressView().controlSize(.small) }
                Text(verbatim: item.label).font(.callout).foregroundStyle(.secondary)
            }
            if !item.actions.isEmpty {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) { buttons }.fixedSize()
                    VStack(alignment: .leading, spacing: 5) { buttons }
                }
            }
        }
        .disabled(store.transmitting || store.readOnly)
    }

    private var buttons: some View {
        ForEach(item.actions, id: \.key) { choice in
            Button { store.act(choice.key, on: item, in: botID) } label: {
                Text(verbatim: choice.label).font(.callout.weight(.medium))
                    .foregroundStyle(Color.accentColor).padding(.horizontal, 11)
                    #if os(macOS)
                    .frame(minHeight: 30)
                    #else
                    .frame(minHeight: 44)
                    #endif
                    .background(Color.accentColor.opacity(0.085), in: Capsule())
                    .contentShape(Rectangle())
            }
            .interactive(.pill)
        }
    }
}

struct RouterReceiptLine: View {
    let receipt: RouterReceipt

    var body: some View {
        DisclosureGroup("Receipt") {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 5) {
                row("Completed", time(receipt.completedAt))
                row("Job", receipt.jobID)
                row("Attempt", String(receipt.attempt))
                if let source = receipt.source {
                    row("Source", source.id)
                    row("Updated", time(source.updatedAt))
                    row("Version", source.version, shorten: true)
                }
                row("Inputs", receipt.inputs, shorten: true)
                row("Result", receipt.result, shorten: true)
            }
            .font(.callout).textSelection(.enabled).padding(.vertical, 5)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.callout.weight(.medium)).frame(maxWidth: 500, alignment: .leading)
    }

    private func time(_ seconds: Double) -> String {
        Date(timeIntervalSince1970: seconds).formatted(date: .abbreviated, time: .standard)
    }

    private func row(_ label: String, _ value: String, shorten: Bool = false) -> some View {
        GridRow {
            Text(label).foregroundStyle(.secondary)
            Text(verbatim: shorten ? String(value.prefix(12)) : value)
                .monospacedDigit().fixedSize(horizontal: false, vertical: true)
                .help(value).accessibilityLabel(Text(verbatim: value))
        }
    }
}

struct RouterForm: View {
    @Environment(BotStore.self) private var store
    @ViewState private var address = ""
    @ViewState private var token = ""
    @ViewState private var issue: String?
    @ViewState private var connecting: Task<Void, Never>?
    #if os(macOS)
    @ViewState private var onMac = true
    #else
    private let onMac = false
    #endif

    var body: some View {
        Group {
            if let models = store.models, store.modelOptionsOpen {
                RouterModelOptions(models: models)
            } else {
                connection
            }
        }
    }

    private var accessLabel: String {
        switch store.access {
        case .owner: "Workspace owner"
        case .chat: "Chat access"
        case .read: "Read-only access"
        }
    }

    private var connection: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label(store.isConnected ? "Router connection" : "Connect to Router", systemImage: "link")
                .font(.title2.bold())
            if store.isConnected {
                Label(accessLabel, systemImage: store.readOnly ? "lock" : "person.crop.circle")
                    .font(.headline)
                Text("Your draft stays on this device. Switching back won’t stop the Router’s reminders or delegated work.")
                if let zone = store.routerTimeZone {
                    Label("Reminders use \(zone)", systemImage: "clock").foregroundStyle(.secondary)
                }
                if let problem = store.syncIssue { warning(problem) }
                if store.models != nil {
                    Button { store.modelOptionsOpen = true } label: {
                        HStack(spacing: 10) {
                            Label("Models & usage", systemImage: "sparkles").font(.headline)
                            Spacer()
                            Text(verbatim: store.replyProviderLabel).lineLimit(1).foregroundStyle(.secondary)
                            Image(systemName: "chevron.right").foregroundStyle(.secondary)
                        }
                        .padding(.horizontal, 12).frame(minHeight: 44)
                        .background(Color.accentColor.opacity(0.06), in: RoundedRectangle(cornerRadius: 11))
                        .contentShape(Rectangle())
                    }
                    .interactive(.link)
                }
                #if os(macOS)
                if !store.readOnly, let grants = store.projectFiles {
                    Divider()
                    ProjectFilePicker(grants: grants, sources: store.sources)
                    Divider()
                }
                #endif
                HStack {
                    Chip("Switch to local") { store.disconnect() }.disabled(store.transmitting)
                    Spacer()
                    Chip("Done", prominent: true) { store.connectionOpen = false }.keyboardShortcut(.cancelAction)
                }
            } else {
                Text("Open a separate, shared conversation space. Your local chats, drafts and reminders stay here. The Router runs checks and prepares briefs while you’re away.")
                    .foregroundStyle(.secondary)
                #if os(macOS)
                Picker("Router", selection: $onMac) {
                    Text("This Mac").tag(true)
                    Text("HTTPS").tag(false)
                }.pickerStyle(.segmented).labelsHidden()
                    .onChange(of: onMac) { issue = nil }
                    .disabled(connecting != nil)
                #endif
                if onMac {
                    Label("Use the local Router’s private connection file.", systemImage: "lock")
                        .font(.callout)
                } else {
                    credentials.disabled(connecting != nil)
                }
                if let issue { warning(issue) }
                HStack {
                    if connecting != nil { ProgressView().controlSize(.small) }
                    Spacer()
                    Chip("Cancel") {
                        connecting?.cancel()
                        store.connectionOpen = false
                    }.keyboardShortcut(.cancelAction)
                    Chip("Connect", prominent: true, action: connect)
                        .disabled(connecting != nil || (!onMac && (address.isEmpty || token.isEmpty)))
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(24)
        .background(Color.paper)
        .onDisappear { connecting?.cancel() }
        #if os(macOS)
        .frame(width: 440)
        #else
        .presentationDetents([.medium, .large])
        #endif
    }

    private var credentials: some View {
        VStack(alignment: .leading, spacing: 10) {
            TextField("https://router.example.com", text: $address)
                .accessibilityLabel("Router address")
                #if os(iOS)
                .keyboardType(.URL).textInputAutocapitalization(.never)
                #endif
                .padding(10).background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
            SecureField("Access token", text: $token)
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .padding(10).background(Color.surface, in: RoundedRectangle(cornerRadius: 10))
            Text("Only connect to a Router you trust. Your token stays in memory until you disconnect.")
                .font(.callout).foregroundStyle(.secondary)
        }.textFieldStyle(.plain).autocorrectionDisabled()
    }

    private func warning(_ text: String) -> some View {
        Text(verbatim: text).font(.callout).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
    }

    private func connect() {
        guard connecting == nil else { return }
        issue = nil
        connecting = Task {
            defer { connecting = nil }
            do {
                #if os(macOS)
                let client = try onMac ? WorkspaceRouter.onMac(file: store.localSetupFile)
                    : WorkspaceRouter(address: address, token: token)
                #else
                let client = try WorkspaceRouter(address: address, token: token)
                #endif
                try await store.connect(client)
            } catch {
                if !Task.isCancelled { issue = error.localizedDescription }
            }
        }
    }
}

#if os(macOS)
private struct ProjectFilePicker: View {
    let grants: RouterProjectFiles
    let sources: [String]
    @ViewState private var files: [RouterProjectFiles.Entry] = []
    @ViewState private var removing: RouterProjectFiles.Entry?
    @ViewState private var selection: URL?
    @ViewState private var alias = ""
    @ViewState private var notice: String?
    @ViewState private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let file = selection {
                Label(file.lastPathComponent, systemImage: "doc.text").font(.headline)
                    .lineLimit(1).truncationMode(.middle).help(file.path)
                TextField("Short name, e.g. Legal", text: $alias)
                    .textFieldStyle(.roundedBorder).accessibilityLabel("Source name")
                    .onChange(of: alias) { if alias.count > 64 { alias = String(alias.prefix(64)) } }
                Text("Devices with chat access can ask the Router to read this file. All connected devices can see excerpts in chat. To start checking for changes, send “Watch \(alias.isEmpty ? "Legal" : alias)” in a chat.")
                    .fixedSize(horizontal: false, vertical: true)
                    .font(.callout).foregroundStyle(.secondary)
                HStack {
                    Button("Cancel") { selection = nil; error = nil }
                    Button("Allow read-only access") { add(file) }
                        .buttonStyle(.borderedProminent).disabled(alias.isEmpty)
                }
            } else {
                HStack {
                    Label("Project files", systemImage: "doc.text").font(.headline)
                    Spacer()
                    Button("Choose project file…", action: choose)
                }
                Text("Choose a .md or .txt file on this Mac. Sharing is read only. Send “Watch” with its name in a chat to start.")
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if !files.isEmpty {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(files) { row in
                                HStack {
                                    Text(verbatim: row.id).fontWeight(.medium)
                                    Text(verbatim: row.file.lastPathComponent)
                                        .foregroundStyle(.secondary).truncationMode(.middle)
                                    Spacer()
                                    Button("Remove") { removing = row }
                                        .accessibilityLabel("Remove \(row.id)")
                                }
                                .lineLimit(1).help(row.file.path)
                            }
                        }.padding(.trailing, 4)
                    }.frame(height: CGFloat(min(files.count, 3)) * 30)
                }
                if let notice {
                    Text(verbatim: notice).font(.callout).foregroundStyle(.secondary)
                }
            }
            if let error {
                Text(verbatim: error).font(.callout).foregroundStyle(.red)
            }
        }
        .onAppear {
            do { files = try grants.entries() }
            catch { self.error = error.localizedDescription }
        }
        .alert("Remove access to \(removing?.id ?? "this file")?",
               isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
               presenting: removing) { row in
            Button("Remove access", role: .destructive) { remove(row) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("The Router will stop watching this file across all chats. The file and past messages will stay in place.")
        }
    }

    private func choose() {
        let picker = NSOpenPanel()
        picker.title = "Choose project notes"
        picker.prompt = "Choose"
        picker.allowedContentTypes = ["md", "txt"].compactMap { UTType(filenameExtension: $0) }
        picker.allowsMultipleSelection = false
        picker.canChooseDirectories = false
        picker.resolvesAliases = false
        guard let window = NSApp.keyWindow else { return }
        picker.beginSheetModal(for: window) { response in
            guard response == .OK, let file = picker.url else { return }
            selection = file
            let name = file.deletingPathExtension().lastPathComponent
                .replacingOccurrences(of: "[^a-zA-Z0-9_-]+", with: "-", options: .regularExpression)
                .trimmingCharacters(in: CharacterSet(charactersIn: "-_"))
            alias = String(name.prefix(64))
            notice = nil
            error = nil
        }
    }

    private func add(_ file: URL) {
        do {
            files = try grants.add(file, as: alias, reserved: sources)
            notice = "Send “Watch \(alias)” in the chat where you’d like updates."
            selection = nil
            error = nil
        } catch { self.error = error.localizedDescription }
    }

    private func remove(_ entry: RouterProjectFiles.Entry) {
        do {
            files = try grants.remove(entry)
            notice = "Removed \(entry.id) from the shared file list."
            error = nil
        } catch { self.error = error.localizedDescription }
    }
}

/// The private fragment is consumed by the local page and never opened
/// in an external browser. Do not reuse the offline preview’s data store.
struct ConnectedPhonePage: NSViewRepresentable {
    let url: URL

    final class Coordinator: NSObject, WKNavigationDelegate {
        let origin: URL
        init(origin: URL) { self.origin = origin }

        #if DEBUG
        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            if CommandLine.arguments.contains("--router-check") {
                webView.identifier = NSUserInterfaceItemIdentifier("RouterPreviewLoaded")
            }
        }
        #endif

        func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction,
                     decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void) {
            guard let url = navigationAction.request.url, navigationAction.targetFrame?.isMainFrame == true,
                  url.scheme == origin.scheme, url.host == origin.host, url.port == origin.port,
                  url.path == origin.path, url.user == nil, url.password == nil else {
                decisionHandler(.cancel)
                return
            }
            decisionHandler(.allow)
        }
    }
    func makeCoordinator() -> Coordinator { Coordinator(origin: url) }

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.defaultWebpagePreferences.preferredContentMode = .mobile
        let page = WKWebView(frame: .zero, configuration: config)
        page.navigationDelegate = context.coordinator
        page.load(URLRequest(url: url))
        return page
    }
    func updateNSView(_ view: WKWebView, context: Context) {}
}
#endif
