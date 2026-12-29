import SwiftUI
import ProactiveDomain

@main
struct ProactiveApp: App {
    @ViewState private var store = try? InboxStore.start()

    var body: some Scene {
        #if os(macOS)
        Window("Proactive", id: "main") {
            root.frame(minWidth: 860, minHeight: 620)
                .onAppear {
                    NSApplication.shared.activate(ignoringOtherApps: true)
                    #if DEBUG
                    if let store, CommandLine.arguments.contains("--ui-check") { runInterfaceCheck(store) }
                    #endif
                }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1280, height: 820)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("Search Inbox") { store?.destination = .inbox; store?.showList = true; store?.searchFocus = true }
                    .keyboardShortcut("f")
                Button("Review Draft") {
                    if let store, let item = store.current { store.panel = .review(item, store.inbox.revision) }
                }.keyboardShortcut("r", modifiers: [.command, .shift])
                    .disabled(store?.current?.status != .review || store?.destination != .inbox || store?.panel != nil)
                Button("Refresh Inbox") {
                    Task { await store?.sync(manual: true) }
                }.keyboardShortcut("r").disabled(store?.session == nil)
            }
            CommandMenu("Navigate") {
                Button("Chat") { store?.destination = .chat }.keyboardShortcut("1").disabled(store?.chat == nil)
                Button("Inbox") { store?.destination = .inbox }.keyboardShortcut("2")
                Button("Workflows") { store?.destination = .workflows }.keyboardShortcut("3")
                Button("Connectors") { store?.destination = .connectors }.keyboardShortcut("4")
                Divider()
                Button("Next Thread") { store?.move(1) }.keyboardShortcut(.downArrow).disabled(store?.destination != .inbox)
                Button("Previous Thread") { store?.move(-1) }.keyboardShortcut(.upArrow).disabled(store?.destination != .inbox)
                Button("iPhone Preview") { store?.panel = .preview }
            }
            CommandGroup(replacing: .appSettings) {
                Button("Router Settings…") { store?.panel = .router }.keyboardShortcut(",")
            }
        }
        #else
        WindowGroup { root }
        #endif
    }

    @ViewBuilder private var root: some View {
        if let store {
            WorkspaceView().environment(store)
        } else {
            ContentUnavailableView("Inbox unavailable", systemImage: "tray",
                                   description: Text("Reinstall the app to restore the bundled sample."))
        }
    }
}
