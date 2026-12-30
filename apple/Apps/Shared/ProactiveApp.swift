import SwiftUI
#if os(macOS)
import AppKit
#endif

@main
struct ProactiveApp: App {
    @Environment(\.scenePhase) private var scenePhase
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
                .onChange(of: scenePhase) {
                    if scenePhase == .active { store.catchUp() }
                    else { store.flushReadingPosition() }
                }
                .onDisappear { store.flushReadingPosition() }
                #if os(macOS)
                .onReceive(NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)) { _ in
                    store.flushReadingPosition()
                }
                #endif
        } else {
            ContentUnavailableView("Can’t open conversations", systemImage: "bubble.left.and.exclamationmark.bubble.right",
                                   description: Text("Check your device storage, then reopen Proactive."))
        }
    }
}
