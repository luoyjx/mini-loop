import SwiftUI

@main
struct ProactiveApp: App {
    @ViewState private var store = try? BotStore.start()

    var body: some Scene {
        #if os(macOS)
        Window("Proactive", id: "main") {
            root.frame(minWidth: 690, minHeight: 480)
                .onAppear {
                    NSApplication.shared.activate(ignoringOtherApps: true)
                    #if DEBUG
                    if let store, CommandLine.arguments.contains("--ui-check") { runInterfaceCheck(store) }
                    #endif
                }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1060, height: 730)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("New Bot…") { store?.nameEditor = .create }
                    .keyboardShortcut("n")
                    .disabled(store == nil || store?.nameEditor != nil || store?.previewOpen == true)
            }
            CommandGroup(after: .windowList) {
                Button("iPhone Preview") { store?.previewOpen = true }.disabled(store == nil || store?.nameEditor != nil)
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
            ContentUnavailableView("Can’t open conversations", systemImage: "bubble.left.and.exclamationmark.bubble.right",
                                   description: Text("Check your device storage, then reopen Proactive."))
        }
    }
}
