import SwiftUI
import ProactiveDomain

private struct CompactInboxKey: EnvironmentKey {
    static let defaultValue = true
}

extension EnvironmentValues {
    var compactInbox: Bool {
        get { self[CompactInboxKey.self] }
        set { self[CompactInboxKey.self] = newValue }
    }
}

struct WorkspaceView: View {
    @Environment(InboxStore.self) private var store
    @Environment(\.scenePhase) private var phase
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduced
    private var tint: Color { scheme == .dark ? .iris : .violet }

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            if let warning = store.syncError ?? (store.session == nil ? store.storageWarning : nil) {
                HStack {
                    Label(warning, systemImage: "exclamationmark.triangle")
                    if store.session != nil {
                        Button("Refresh") { Task { await store.sync(manual: true) } }.interactive(.pill)
                        Button("Settings") { store.panel = .router }.interactive(.pill)
                    }
                }.font(.callout).padding(9).frame(maxWidth: .infinity).background(.orange.opacity(0.12))
            }
            #if os(macOS)
            GeometryReader { geo in
                HStack(spacing: 0) {
                    if geo.size.width >= 1070 {
                        Sidebar().frame(width: geo.size.width >= 1220 ? 208 : 184)
                        Divider()
                    } else {
                        CompactSidebar().frame(width: 58)
                        Divider()
                    }
                    if store.destination == .chat {
                        ChatView()
                    } else if store.destination == .inbox {
                        if store.showList {
                            ThreadList().frame(width: min(365, max(298, geo.size.width * 0.27)))
                                .transition(.move(edge: .leading).combined(with: .opacity))
                            Divider()
                        }
                        if let item = store.current {
                            ConversationView(item: item).id(item.id)
                                .environment(\.compactInbox, geo.size.height < 715 || geo.size.width < 1110)
                        } else {
                            ContentUnavailableView("No thread selected", systemImage: "tray",
                                description: Text("Choose a thread in your inbox."))
                                .overlay(alignment: .topLeading) {
                                    if !store.showList {
                                        IconButton("sidebar.left", "Show inbox") { store.showList = true }.padding()
                                    }
                                }
                        }
                    } else {
                        LibraryView()
                    }
                }.animation(reduced ? nil : .smooth(duration: 0.18), value: store.showList)
            }
            #else
            TabView(selection: $store.destination) {
                if store.chat != nil {
                    ChatView().tag(Destination.chat).tabItem {
                        Label("Chat", systemImage: Destination.chat.symbol)
                    }.badge(store.newChat ? 1 : 0)
                }
                NavigationStack(path: $store.path) {
                    ThreadList().navigationTitle("Inbox").navigationBarTitleDisplayMode(.inline)
                        .toolbar { ToolbarItem(placement: .topBarTrailing) { routerButton } }
                        .navigationDestination(for: String.self) { id in
                            if let item = store.inbox.thread(id) {
                                ConversationView(item: item).id(item.id).toolbar(.hidden, for: .tabBar)
                                    .navigationTitle(store.inbox.workflow(item.workflowID)?.name ?? "Thread")
                                    .navigationBarTitleDisplayMode(.inline)
                            }
                        }
                }.tag(Destination.inbox).tabItem { Label("Inbox", systemImage: "tray") }.badge(store.reviewCount)
                ForEach([Destination.workflows, .connectors]) { page in
                    NavigationStack {
                        LibraryView(section: page).navigationTitle(page.rawValue)
                            .toolbar { ToolbarItem(placement: .topBarTrailing) { routerButton } }
                    }.tag(page).tabItem { Label(page.rawValue, systemImage: page.symbol) }
                }
            }
            #endif
        }
        .background(Color.paper)
        .notice(store.panel == nil ? store.toast : nil)
        .sheet(item: $store.panel) { panel in
            PanelView(panel: panel).environment(store).tint(tint).accentColor(tint)
        }
        .tint(tint).accentColor(tint)
        .onChange(of: phase, initial: true) { _, phase in store.active = phase == .active }
        .task(id: phase) {
            #if os(iOS)
            guard phase == .active else { return }
            #endif
            while !Task.isCancelled {
                if store.session != nil { await store.sync() }
                else { store.advanceLocal() }
                do { try await Task.sleep(for: .seconds(store.session == nil ? 1 : 2)) } catch { return }
            }
        }
    }

    private var routerButton: some View {
        Button { store.panel = .router } label: { Brand(size: 28) }.accessibilityLabel("Router settings")
    }
}

#if os(macOS)
private struct CompactSidebar: View {
    @Environment(InboxStore.self) private var store
    var body: some View {
        VStack(spacing: 18) {
            Brand(size: 31).padding(.bottom, 10)
            ForEach(store.pages) { page in
                IconButton(page.symbol, page.rawValue) { store.destination = page }
                    .foregroundStyle(store.destination == page ? Color.accentColor : .secondary)
                    .background(Color.accentColor.opacity(store.destination == page ? 0.10 : 0),
                                in: RoundedRectangle(cornerRadius: 10))
            }
            Spacer()
            IconButton("iphone", "iPhone preview") { store.panel = .preview }
            IconButton("gearshape", "Router settings") { store.panel = .router }
        }.padding(.vertical, 20).frame(maxWidth: .infinity)
            .background(Color.accentColor.opacity(0.035).ignoresSafeArea())
    }
}

private struct Sidebar: View {
    @Environment(InboxStore.self) private var store
    @Namespace private var tabs
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Brand(size: 31)
                Text("Proactive").font(.system(size: 19, weight: .bold)).tracking(-0.5)
            }.padding(.horizontal, 9).padding(.top, 16).padding(.bottom, 29)
            ScrollView {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(store.pages) { page in
                        let selected = store.destination == page
                        Button { store.destination = page; store.showList = true } label: {
                            HStack(spacing: 11) {
                                Image(systemName: page.symbol).font(.system(size: 15)).frame(width: 18)
                                Text(page.rawValue)
                                Spacer()
                                if page == .chat && store.newChat {
                                    Circle().fill(Color.violet).frame(width: 8, height: 8)
                                }
                                if page == .inbox && store.reviewCount > 0 {
                                    Text("\(store.reviewCount)").monospacedDigit().font(.caption.bold())
                                        .foregroundStyle(.white).padding(.horizontal, 7).frame(height: 20)
                                        .background(Color.violet, in: Capsule())
                                }
                            }.font(.system(size: 14, weight: selected ? .semibold : .medium))
                                .foregroundStyle(selected ? Color.accentColor : Color.primary.opacity(0.76))
                                .padding(.horizontal, 11).frame(height: 39).contentShape(Rectangle())
                                .background {
                                    if selected {
                                        RoundedRectangle(cornerRadius: 10).fill(Color.accentColor.opacity(0.105))
                                            .matchedGeometryEffect(id: "page", in: tabs)
                                    }
                                }
                        }.interactive(.sidebar).accessibilityAddTraits(selected ? .isSelected : [])
                    }
                    Text("WORKFLOWS").font(.system(size: 10.5, weight: .semibold)).tracking(0.9)
                        .foregroundStyle(.secondary).padding(.leading, 12).padding(.top, 29).padding(.bottom, 8)
                    ForEach(store.inbox.workflows) { flow in
                        Button {
                            store.query = flow.name
                            store.destination = .inbox
                            store.filter = .open
                            store.showList = true
                            store.matchFilter()
                        } label: {
                            HStack(spacing: 10) {
                                FlowIcon(id: flow.id, size: 18, plain: true)
                                Text(flow.name).lineLimit(1)
                                Spacer(minLength: 0)
                                if !store.inbox.available(flow.id) {
                                    Image(systemName: "pause.fill").font(.caption2)
                                }
                            }.foregroundStyle(Color.primary.opacity(0.78)).padding(.horizontal, 11)
                                .frame(height: 33).contentShape(Rectangle())
                        }.interactive(.sidebar).help("Find open threads from " + flow.name)
                    }
                }.animation(reduced ? nil : .smooth(duration: 0.18), value: store.destination)
            }
            Spacer(minLength: 14)
            Button { store.panel = .preview } label: {
                HStack(spacing: 10) {
                    Image(systemName: "iphone").frame(width: 18)
                    Text(store.preview.url == nil ? "iPhone preview" : "Sharing preview")
                    Spacer()
                }.padding(10).foregroundStyle(.secondary).contentShape(Rectangle())
            }.interactive(.sidebar)
            Divider().padding(.vertical, 12)
            Button { store.panel = .router } label: {
                HStack(spacing: 9) {
                    Text(String(store.inbox.workspace.prefix(1)).uppercased()).font(.headline)
                        .frame(width: 30, height: 30).background(Color.primary.opacity(0.08), in: RoundedRectangle(cornerRadius: 9))
                    VStack(alignment: .leading, spacing: 3) {
                        Text(store.inbox.workspace).font(.body.weight(.semibold)).lineLimit(1)
                        Text(store.mode).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 1)
                    Image(systemName: "gearshape").foregroundStyle(.secondary)
                }.padding(8).contentShape(Rectangle())
            }.interactive(.sidebar).help("Router settings")
        }.padding(.horizontal, 12).padding(.bottom, 14)
            .background(Color.accentColor.opacity(0.036).ignoresSafeArea())
    }
}
#endif
