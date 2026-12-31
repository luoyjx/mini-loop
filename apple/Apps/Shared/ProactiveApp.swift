import SwiftUI
#if os(macOS)
import AppKit
#endif

@main
struct ProactiveApp: App {
    @Environment(\.scenePhase) private var scenePhase
    @ViewState private var store = try? BotStore.start()

    #if os(macOS) && DEBUG
    @ViewState private var didStartCheck = false
    #endif

    private var active: BotStore? { store?.active }

    var body: some Scene {
        #if os(macOS)
        Window("Proactive", id: "main") {
            root.frame(minWidth: 690, minHeight: 480)
                .onAppear {
                    NSApplication.shared.activate(ignoringOtherApps: true)
                    #if DEBUG
                    guard !didStartCheck else { return }
                    didStartCheck = true
                    if let store, CommandLine.arguments.contains("--ui-check") { runInterfaceCheck(store) }
                    if let store, CommandLine.arguments.contains("--router-check") { runRouterCheck(store) }
                    #endif
                }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1060, height: 730)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("New Bot…") { active?.nameEditor = .create }
                    .keyboardShortcut("n")
                    .disabled(active == nil || active?.canCreateBot != true || active?.computerSheet != nil || active?.taskSheet != nil || active?.projectSheet != nil || active?.nameEditor != nil || active?.previewOpen == true || active?.connectionOpen == true || active?.routerPreviewOpen == true)
            }
            CommandGroup(after: .windowList) {
                Button(active?.isConnected == true ? "Router Connection…" : "Connect to Router…") {
                    active?.connectionOpen = true
                }.disabled(active == nil || active?.computerSheet != nil || active?.taskSheet != nil || active?.projectSheet != nil || active?.nameEditor != nil || active?.previewOpen == true || active?.routerPreviewOpen == true)
                if active?.routerPreviewURL != nil {
                    Button("Connected iPhone Preview") { active?.routerPreviewOpen = true }
                        .disabled(active?.computerSheet != nil || active?.taskSheet != nil || active?.projectSheet != nil || active?.nameEditor != nil || active?.connectionOpen == true || active?.previewOpen == true)
                }
                Button("iPhone Preview") { active?.previewOpen = true }
                    .disabled(active == nil || active?.computerSheet != nil || active?.taskSheet != nil || active?.projectSheet != nil || active?.nameEditor != nil || active?.connectionOpen == true || active?.routerPreviewOpen == true)
            }
        }
        #else
        WindowGroup { root }
        #endif
    }

    @ViewBuilder private var root: some View {
        if let store {
            WorkspaceView().environment(store.active).id(ObjectIdentifier(store.active))
                .onChange(of: scenePhase) {
                    if scenePhase == .active { store.catchUp() }
                    else { store.active.flushReadingPosition() }
                    if scenePhase == .background { store.connected?.closeComputers() }
                    store.connected?.setPolling(scenePhase != .background)
                }
                .onDisappear { store.active.flushReadingPosition() }
                #if os(macOS)
                .onReceive(NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)) { _ in
                    store.active.flushReadingPosition()
                }
                #endif
        } else {
            ContentUnavailableView("Can’t open conversations", systemImage: "bubble.left.and.exclamationmark.bubble.right",
                                   description: Text("Check your device storage, then reopen Proactive."))
        }
    }
}
