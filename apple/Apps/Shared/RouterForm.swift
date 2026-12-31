import SwiftUI
import ProactiveDomain
#if os(macOS)
import WebKit
import UniformTypeIdentifiers
#endif

/// Keep field layout and focus feedback identical in the connection, key and budget forms.
private struct RouterFieldStyle: ViewModifier {
    let autofocus: Bool
    @FocusState private var focused: Bool

    func body(content: Content) -> some View {
        content
            .textFieldStyle(.plain)
            .focused($focused)
            .padding(.horizontal, 12)
            #if os(macOS)
            .frame(minHeight: 36)
            #else
            .frame(minHeight: 44)
            #endif
            .background(Color.surface, in: RoundedRectangle(cornerRadius: Corner.control))
            .fieldOutline($focused, radius: Corner.control)
            .onAppear { if autofocus { focused = true } }
    }
}

extension View {
    func routerField(autofocus: Bool = false) -> some View {
        modifier(RouterFieldStyle(autofocus: autofocus))
    }
}

struct RouterSectionTitle: View {
    let title: String
    let symbol: String

    var body: some View {
        Label {
            Text(verbatim: title).foregroundStyle(Color.ink)
        } icon: {
            Image(systemName: symbol).foregroundStyle(Color.brand)
        }
        .font(.headline)
        .accessibilityAddTraits(.isHeader)
    }
}

/// Actions refer to the displayed version, never to the most recent item
/// with a similar title. Terminal receipts remain readable without buttons.
struct RouterControlLine: View {
    @Environment(BotStore.self) private var store
    let botID: String
    let item: RouterControl

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if item.isStreaming, let partial = store.partialReplies[item.id], !partial.isEmpty {
                Text(verbatim: partial)
                    .font(.messageBody).foregroundStyle(Color.ink)
                    .lineSpacing(3).fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 580, alignment: .leading)
                    .padding(.top, 10)
            }
            HStack(spacing: 6) {
                if item.isStreaming { ProgressView().controlSize(.small) }
                Text(verbatim: item.label).font(.callout).foregroundStyle(Color.muted)
                    .fixedSize(horizontal: false, vertical: true)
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
                Text(verbatim: choice.label).followUpLabel(destructive: choice.key == "confirmForget")
            }
            .interactive(.pill, tint: choice.key == "confirmForget" ? .danger : .brand)
        }
    }
}

struct RouterReceiptLine: View {
    let receipt: RouterReceipt

    var body: some View {
        DisclosureGroup {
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
            .font(.callout).foregroundStyle(Color.ink).textSelection(.enabled).padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            Text("Receipt").foregroundStyle(Color.brand)
        }
        .font(.callout.weight(.medium)).frame(maxWidth: 500, alignment: .leading)
    }

    private func time(_ seconds: Double) -> String {
        Date(timeIntervalSince1970: seconds).formatted(date: .abbreviated, time: .standard)
    }

    private func row(_ label: String, _ value: String, shorten: Bool = false) -> some View {
        GridRow {
            Text(label).foregroundStyle(Color.muted)
            Text(verbatim: shorten ? String(value.prefix(12)) : value)
                .monospacedDigit().fixedSize(horizontal: false, vertical: true)
                .help(value).accessibilityLabel(Text(verbatim: value))
        }
    }
}

struct RouterForm: View {
    @Environment(BotStore.self) private var store
    @Environment(\.dynamicTypeSize) private var typeSize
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
        #if os(macOS)
        connectionContent.frame(width: 460)
        #else
        ScrollView {
            connectionContent
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(Color.paper)
        .presentationDetents([.medium, .large])
        #endif
    }

    private var connectionContent: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                Brand(size: 32)
                Text(store.isConnected ? "Router connection" : "Connect to Router")
                    .font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader)
            }
            if store.isConnected {
                VStack(alignment: .leading, spacing: 8) {
                    RouterSectionTitle(title: accessLabel, symbol: store.readOnly ? "lock" : "person.crop.circle")
                    Text("Your draft stays on this device. Switching back won’t stop the Router’s reminders or delegated work.")
                        .foregroundStyle(Color.muted).fixedSize(horizontal: false, vertical: true)
                    if let execution = store.execution {
                        DeviceTaskAccess(execution: execution)
                    }
                    if let zone = store.routerTimeZone {
                        Label("Reminders use \(zone)", systemImage: "clock")
                            .font(.callout).foregroundStyle(Color.muted)
                    }
                }
                if let problem = store.syncIssue { warning(problem) }
                if store.models != nil {
                    Button { store.modelOptionsOpen = true } label: {
                        HStack(spacing: 10) {
                            Label("Models & usage", systemImage: "sparkles").font(.headline)
                                .foregroundStyle(Color.brand)
                            Spacer(minLength: 0)
                            Text(verbatim: store.replyProviderLabel).font(.callout)
                                .lineLimit(1).foregroundStyle(Color.muted)
                            DisclosureMark()
                        }
                        .padding(.horizontal, 12).padding(.vertical, 8).frame(minHeight: 46)
                        .background(Color.surface, in: RoundedRectangle(cornerRadius: Corner.row))
                        .contentShape(Rectangle())
                    }
                    .interactive(.row)
                }
                #if os(macOS)
                if !store.readOnly, let grants = store.projectFiles {
                    Divider()
                    ProjectFilePicker(grants: grants, sources: store.sources)
                    Divider()
                }
                #endif
                buttonLayout {
                    Chip("Switch to local") { store.disconnect() }.disabled(store.transmitting)
                    if !typeSize.isAccessibilitySize { Spacer(minLength: 0) }
                    Chip("Done", prominent: true) { store.connectionOpen = false }.keyboardShortcut(.cancelAction)
                }
            } else {
                Text("Open a separate, shared conversation space. Your local chats, drafts and reminders stay here. The Router runs checks and prepares briefs while you’re away.")
                    .foregroundStyle(Color.muted).fixedSize(horizontal: false, vertical: true)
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
                        .font(.callout).foregroundStyle(Color.muted)
                } else {
                    credentials.disabled(connecting != nil)
                }
                if let issue { warning(issue) }
                buttonLayout {
                    if connecting != nil { ProgressView().controlSize(.small) }
                    if !typeSize.isAccessibilitySize { Spacer(minLength: 0) }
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
        .frame(maxWidth: .infinity, alignment: .leading)
        .foregroundStyle(Color.ink)
        .padding(24)
        .background(Color.paper)
        .onDisappear { connecting?.cancel() }
    }

    private var buttonLayout: AnyLayout {
        typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8))
            : AnyLayout(HStackLayout(spacing: 8))
    }

    private var credentials: some View {
        VStack(alignment: .leading, spacing: 10) {
            TextField("https://router.example.com", text: $address)
                .accessibilityLabel("Router address")
                #if os(iOS)
                .keyboardType(.URL).textInputAutocapitalization(.never)
                #endif
                .routerField()
            SecureField("Access token", text: $token)
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .routerField()
            Text("Only connect to a Router you trust. Your token stays in memory until you disconnect.")
                .font(.callout).foregroundStyle(Color.muted)
        }.autocorrectionDisabled()
    }

    private func warning(_ text: String) -> some View {
        Label(text, systemImage: "exclamationmark.circle")
            .font(.callout).foregroundStyle(Color.danger).fixedSize(horizontal: false, vertical: true)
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
                    .routerField().accessibilityLabel("Source name")
                    .onChange(of: alias) { if alias.count > 64 { alias = String(alias.prefix(64)) } }
                Text("Devices with chat access can ask the Router to read this file. All connected devices can see excerpts in chat. To start checking for changes, send “Watch \(alias.isEmpty ? "Legal" : alias)” in a chat.")
                    .fixedSize(horizontal: false, vertical: true)
                    .font(.callout).foregroundStyle(Color.muted)
                HStack {
                    Chip("Cancel") { selection = nil; error = nil }
                    Chip("Allow read-only access", prominent: true) { add(file) }
                        .disabled(alias.isEmpty)
                }
            } else {
                HStack {
                    RouterSectionTitle(title: "Project files", symbol: "doc.text")
                    Spacer()
                    Chip("Choose project file…", action: choose)
                }
                Text("Choose a .md or .txt file on this Mac. Sharing is read only. Send “Watch” with its name in a chat to start.")
                    .font(.callout).foregroundStyle(Color.muted).fixedSize(horizontal: false, vertical: true)
                if !files.isEmpty {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(files) { row in
                                HStack {
                                    Text(verbatim: row.id).fontWeight(.medium)
                                    Text(verbatim: row.file.lastPathComponent)
                                        .foregroundStyle(Color.muted).truncationMode(.middle)
                                    Spacer()
                                    Button("Remove") { removing = row }
                                        .foregroundStyle(Color.danger)
                                        .interactive(.link, tint: .danger)
                                        .accessibilityLabel("Remove \(row.id)")
                                }
                                .lineLimit(1).help(row.file.path)
                            }
                        }.padding(.trailing, 4)
                    }.frame(height: CGFloat(min(files.count, 3)) * 30)
                }
                if let notice {
                    Label(notice, systemImage: "checkmark.circle").font(.callout).foregroundStyle(Color.success)
                }
            }
            if let error {
                Label(error, systemImage: "exclamationmark.circle").font(.callout).foregroundStyle(Color.danger)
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
