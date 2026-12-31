import SwiftUI
import ProactiveDomain

private extension RouterComputer {
    var title: String {
        switch kind {
        case .browser: "Remote browser"
        case .desktop: "Cloud computer"
        case .vnc: "VNC desktop"
        }
    }
    var symbol: String { kind == .browser ? "globe" : "desktopcomputer" }
    var summary: String {
        switch access {
        case .open: "Opens in browser"
        case .view: "VNC · View only"
        case .control: "VNC · Control available"
        }
    }
}

struct ComputerSheetView: View {
    @Environment(BotStore.self) private var store
    @Environment(\.openURL) private var openURL
    let panel: ComputerPanel

    private var valid: Bool {
        store.current.id == panel.botID && store.syncIssue == nil &&
        panel.target.map { store.computers.contains($0) } != false
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    RouterSectionTitle(title: panel.target?.label ?? "Remote computer",
                                       symbol: panel.target?.symbol ?? "desktopcomputer")
                    Text(verbatim: store.current.name).foregroundStyle(Color.muted).font(.callout)
                }
                Spacer()
                if panel.display != nil {
                    Chip("Disconnect", "xmark") { store.closeComputers() }.keyboardShortcut(.cancelAction)
                } else {
                    IconButton("xmark", "Close") { store.closeComputers() }.keyboardShortcut(.cancelAction)
                }
            }
            .padding(16)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    if let display = panel.display {
                        ComputerViewer(panel: panel, display: display)
                    } else if let target = panel.target {
                        ComputerReview(panel: panel, target: target)
                    } else {
                        Text("Choose a computer available to this bot.").foregroundStyle(Color.muted)
                        ForEach(store.computers) { computer in
                            Button { panel.select(computer) } label: {
                                HStack(spacing: 12) {
                                    Image(systemName: computer.symbol).font(.title3)
                                        .frame(width: 40, height: 40).foregroundStyle(Color.brand)
                                        .background(Color.selection, in: .rect(cornerRadius: Corner.control))
                                    VStack(alignment: .leading, spacing: 5) {
                                        Text(verbatim: computer.label).font(.headline)
                                        Text(verbatim: computer.title + " · " + computer.summary)
                                            .font(.callout).foregroundStyle(Color.muted)
                                    }
                                    Spacer()
                                    Image(systemName: "chevron.right").foregroundStyle(Color.muted)
                                }
                                .padding(12).tile()
                            }
                            .interactive(.row)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading).padding(16)
            }
        }
        .foregroundStyle(Color.ink).background(Color.paper)
        .privacySensitive()
        #if os(macOS)
        .frame(width: min(panel.display == nil ? 500 : 840, max(460, (NSScreen.main?.visibleFrame.width ?? 920) - 120)),
               height: min(preferredHeight, max(350, (NSScreen.main?.visibleFrame.height ?? 820) - 140)))
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didHideNotification)) { _ in
            store.closeComputers()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didMiniaturizeNotification)) { _ in
            store.closeComputers()
        }
        #else
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            store.closeComputers()
        }
        #endif
        .onDisappear { panel.stop() }
        .onChange(of: valid) { _, current in if !current { store.closeComputers() } }
        .onChange(of: panel.browser) { _, url in
            guard let url, valid, store.computerSheet === panel else { return }
            openURL(url) { opened in
                Task { @MainActor in
                    if panel.browser == url {
                        if opened { store.closeComputers() }
                        else { panel.stop("Couldn’t open your browser. Check your default browser.") }
                    }
                }
            }
        }
    }

    #if os(macOS)
    private var preferredHeight: CGFloat {
        if let display = panel.display { return display.mode == .control ? 780 : 640 }
        if let target = panel.target { return target.transport == .web ? 320 : 410 }
        return min(590, 130 + 79 * CGFloat(store.computers.count))
    }
    #endif
}

private struct ComputerReview: View {
    @Bindable var panel: ComputerPanel
    let target: RouterComputer

    private var web: Bool { target.transport == .web }
    private var action: String {
        if web { return "Open in browser" }
        return panel.control ? "Connect with control" : "View screen"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label(target.title, systemImage: target.symbol).font(.headline).foregroundStyle(Color.brand)
            Text(verbatim: target.destination).font(.body.monospaced())
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            if web {
                Text("Sign in directly with the provider. End the session there when you’re done. Closing Proactive won’t sign you out.")
                    .foregroundStyle(Color.muted)
            } else {
                if target.access == .control {
                    Toggle("Allow clicks and typing", isOn: $panel.control).toggleStyle(.switch)
                }
                Label(panel.control ? "Your input can change this computer." : "View only. No input will be sent.",
                      systemImage: panel.control ? "cursorarrow.click" : "eye")
                    .foregroundStyle(panel.control ? Color.caution : Color.success)
                Text("The Router relays the screen over VNC. The session lasts up to 15 minutes. Closing this window disconnects the viewer.")
                    .foregroundStyle(Color.muted)
            }
            if let issue = panel.issue {
                Text(verbatim: issue).foregroundStyle(Color.danger).accessibilityAddTraits(.isStaticText)
            }
            if panel.connecting {
                ProgressView("Connecting…")
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack { actions }.fixedSize()
                    VStack(alignment: .leading) { actions }
                }
            }
        }
        .padding(16).tile()
        .disabled(panel.connecting || panel.browser != nil)
    }

    @ViewBuilder private var actions: some View {
        Chip("Back") { panel.select(nil) }
        Chip(action, web ? "arrow.up.right.square" : "display", prominent: true) { panel.connect() }
    }
}

private struct ComputerViewer: View {
    @Bindable var panel: ComputerPanel
    let display: ComputerDisplay

    private var control: Bool { display.mode == .control }
    private var ratio: CGFloat { CGFloat(display.width) / CGFloat(display.height) }

    var body: some View {
        HStack {
            Label(control ? "Control" : "View only", systemImage: control ? "cursorarrow.click" : "eye")
                .foregroundStyle(control ? Color.caution : Color.success).fontWeight(.semibold)
            Spacer()
            Text("Ends at \(Date(timeIntervalSince1970: display.expiresAt).formatted(date: .omitted, time: .standard))")
                .foregroundStyle(Color.muted)
        }
        .font(.callout)
        // The geometry is the viewport, including any letterbox space.
        Color.black.aspectRatio(max(1, ratio), contentMode: .fit)
            .overlay {
                if let image = panel.image {
                    GeometryReader { geometry in
                        Image(decorative: image, scale: 1).resizable().scaledToFit()
                            .frame(width: geometry.size.width, height: geometry.size.height)
                            .contentShape(.rect)
                            .onTapGesture { point in
                                guard control, !panel.sending,
                                      let pixel = display.pixel(at: point, in: geometry.size) else { return }
                                panel.send(.pointer(panel.pointer, x: pixel.x, y: pixel.y))
                                panel.pointer = .click
                            }
                            .allowsHitTesting(control && !panel.sending)
                            .accessibilityElement().accessibilityLabel("Remote screen")
                    }
                } else {
                    ProgressView().tint(.white).accessibilityLabel("Loading screen")
                }
            }
            .clipShape(.rect(cornerRadius: Corner.control))
        if control {
            controls.disabled(panel.image == nil || panel.sending)
        }
    }

    @ViewBuilder private var controls: some View {
        HStack {
            Picker("Next tap", selection: $panel.pointer) {
                Text("Click").tag(ComputerInput.Pointer.click)
                Text("Right-click").tag(ComputerInput.Pointer.rightClick)
                Text("Scroll up").tag(ComputerInput.Pointer.scrollUp)
                Text("Scroll down").tag(ComputerInput.Pointer.scrollDown)
            }
            .pickerStyle(.menu)
            Spacer()
            Menu {
                ForEach(ComputerInput.Key.allCases, id: \.self) { key in
                    Button(key.rawValue) { panel.send(.key(key)) }
                }
            } label: { Label("Keys", systemImage: "keyboard") }
        }
        HStack {
            TextField("Type on the remote computer", text: $panel.text)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never).keyboardType(.asciiCapable)
                #endif
                .routerField().onSubmit(sendText)
            IconButton("arrow.up.circle.fill", "Send text", action: sendText)
                .disabled(!ComputerInput.accepts(panel.text))
        }
        if !panel.text.isEmpty && !ComputerInput.accepts(panel.text) {
            Text("Enter up to 120 printable ASCII characters.").foregroundStyle(Color.caution).font(.callout)
        }
    }

    private func sendText() {
        guard !panel.sending, ComputerInput.accepts(panel.text) else { return }
        panel.send(.text(panel.text))
        panel.text = ""
    }
}
