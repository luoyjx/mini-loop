import SwiftUI
import ProactiveDomain

struct WorkspaceView: View {
    @Environment(Workspace.self) private var space
    @Environment(\.colorScheme) private var color
    var body: some View {
        @Bindable var space = space
        GeometryReader { geometry in
            HStack(spacing: 0) {
                #if os(macOS)
                if space.showSidebar {
                    DirectoryView()
                        .frame(width: 210)
                        .background(color == .dark ? Color.surface : Color(red: 0.975, green: 0.971, blue: 0.963))
                    Divider()
                }
                #endif
                VStack(spacing: 0) {
                    header(width: geometry.size.width)
                    Divider()
                    if let warning = space.storageWarning {
                        Text(warning).font(.caption).foregroundStyle(.orange).padding(6)
                    }
                    Group {
                        if space.page == .chat {
                            ConversationView()
                        } else {
                            LibraryView(page: space.page)
                        }
                    }.frame(maxWidth: .infinity, maxHeight: .infinity)
                    .notice(space.toast)
                }
                #if os(macOS)
                if space.showInspector && space.page == .chat && geometry.size.width >= 1040,
                   let task = space.current {
                    Divider()
                    Inspector(task: task).frame(width: 285)
                }
                #endif
            }.background(Color.paper)
        }
        .sheet(item: $space.panel) { panel in
            PanelView(panel: panel).environment(space).tint(.milo)
        }
    }

    private func header(width: CGFloat) -> some View {
        HStack(spacing: 8) {
            #if os(macOS)
            IconButton("sidebar.left", "切换侧栏") { space.showSidebar.toggle() }
            #else
            IconButton("sidebar.left","导航与任务") { space.panel = .directory }
            #endif
            if let thread = space.thread, let task = space.state.task(thread) {
                IconButton("chevron.backward","回到主对话") { space.go(.chat) }
                Button(task.title) { space.panel = .task(thread) }
                    .font(.headline).buttonStyle(.plain).lineLimit(1)
            } else {
                #if os(iOS)
                if space.page == .chat {
                    Button { space.go(.log) } label: {
                        HStack(spacing: 6) {
                            Face(size: 31)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Milo").font(.headline)
                                Text("演示 · 跟进 \(space.ongoing.count) 件事")
                                    .font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                    }.buttonStyle(.plain)
                } else { Text(space.page.rawValue).font(.headline) }
                #else
                Text(space.page.rawValue).font(.system(size: 17, weight: .semibold))
                Text("本机演示").tagStyle(.secondary)
                #endif
            }
            Spacer(minLength: 0)
            if space.state.muted { Image(systemName: "bell.slash.fill").foregroundStyle(.secondary) }
            #if os(macOS)
            Chip("推进演示", "forward.end") { space.panel = .advance }
            IconButton("magnifyingglass", "搜索") { space.panel = .search }
            if space.page == .chat {
                IconButton("sidebar.right", "任务详情") {
                    if width >= 1040 { space.showInspector.toggle() }
                    else if let id = space.current?.id { space.panel = .task(id) }
                }
            }
            #else
            HStack(spacing: 0) {
                IconButton("forward.end", "推进演示") { space.panel = .advance }
                IconButton("magnifyingglass", "搜索") { space.panel = .search }
                if space.page == .chat {
                    IconButton("sidebar.right","任务详情") {
                        if let id = space.current?.id { space.panel = .task(id) }
                    }
                }
            }
            #endif
        }
        #if os(macOS)
        .padding(.horizontal, 19).frame(height: 62)
        #else
        .padding(.horizontal, 8).frame(minHeight: 54)
        #endif
    }
}

struct DirectoryView: View {
    @Environment(Workspace.self) var space
    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 4) {
                    Button { space.go(.log) } label: {
                        VStack(spacing: 6) {
                            Face(size: 86).shadow(color: .milo.opacity(0.13), radius: 14, y: 7)
                            Text("Milo").font(.system(size: 21, weight: .bold))
                            HStack(spacing: 5) {
                                Circle().fill(space.ongoing.isEmpty ? .secondary : Color.jade).frame(width: 7, height: 7)
                                Text("正在跟进 \(space.ongoing.count) 件事").foregroundStyle(.secondary)
                                Image(systemName: "chevron.right").foregroundStyle(.tertiary)
                            }.font(.caption)
                        }
                        .padding(.top, 24).padding(.bottom, 20).frame(maxWidth: .infinity)
                    }.buttonStyle(.plain)
                    ForEach(Page.allCases) { page in
                        navRow(page.icon, page.rawValue, active: space.page == page && space.thread == nil) {
                            space.go(page)
                        }
                    }
                    Divider().padding(.vertical, 10)
                    HStack {
                        Text("进行中").font(.caption.weight(.medium)).foregroundStyle(.secondary)
                        Spacer()
                        IconButton("plus", "新建任务") { space.panel = .create }
                    }.padding(.leading, 10)
                    ForEach(space.ongoing) { task in
                        navRow(task.symbol, task.title, active: task.id == space.thread, more: task.waiting) {
                            space.go(.chat, thread: task.id)
                        }
                    }
                }.padding(.horizontal, 13)
            }
            VStack(spacing: 4) {
                #if os(macOS)
                navRow("iphone", space.preview.url == nil ? "在 iPhone 上预览" : "手机预览已开启", active: false) {
                    space.panel = .phone
                }
                #endif
                navRow("gearshape", "设置与演示说明", active: false) { space.panel = .settings }
            }.padding(13)
        }
    }

    func navRow(_ icon: String, _ name: String, active: Bool, more: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 11) {
                Image(systemName: icon).frame(width: 19)
                Text(name).lineLimit(1)
                Spacer(minLength: 1)
                if more { Circle().fill(Color.milo).frame(width: 7, height: 7) }
            }
            #if os(macOS)
            .font(.system(size: 14, weight: active ? .semibold : .regular)).frame(height: 39)
            #else
            .frame(minHeight: 46)
            #endif
            .foregroundStyle(active ? Color.milo : Color.primary.opacity(0.79))
            .padding(.horizontal, 12).contentShape(Rectangle())
            .background(active ? Color.milo.opacity(0.11) : .clear, in: RoundedRectangle(cornerRadius: 11))
        }.buttonStyle(.plain)
    }
}

struct Inspector: View {
    @Environment(Workspace.self) var space
    let task: FollowUp
    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("跟进详情").font(.headline)
                Spacer()
                IconButton("xmark", "隐藏详情") { space.showInspector = false }
            }.frame(height: 62).padding(.horizontal, 18)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 17) {
                    HStack {
                        TaskSymbol(task: task)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(task.title).font(.headline)
                            Text(task.status).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Text(task.goal).lineSpacing(4).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if !task.prices.isEmpty { PriceHistory(task: task) }
                    if let next = task.next, !task.paused {
                        HStack {
                            Image(systemName: "clock")
                            Text("下次检查")
                            Spacer()
                            Text(next.stamp).monospacedDigit()
                        }.font(.caption).foregroundStyle(.secondary)
                    }
                    Chip("管理跟进", "slider.horizontal.3") { space.panel = .task(task.id) }
                    Divider()
                    Text("最近活动").font(.headline)
                    ActivityRows(task: task, count: 4)
                    Button("查看全部记录") { space.panel = .task(task.id) }.buttonStyle(.plain).foregroundStyle(Color.milo)
                }.frame(maxWidth: .infinity, alignment: .leading).padding(19)
            }.id(task.id)
        }.background(Color.primary.opacity(0.012))
    }
}

struct ActivityRows: View {
    let task: FollowUp
    var count: Int = 300
    var body: some View {
        LazyVStack(alignment: .leading, spacing: 15) {
            ForEach(task.log.prefix(count)) { entry in
                HStack(alignment: .top, spacing: 10) {
                    Circle().fill(entry.quiet ? Color.secondary.opacity(0.28) : task.tone)
                        .frame(width: 7, height: 7).padding(.top, 4)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(entry.at.stamp + (entry.quiet ? " · 静默" : ""))
                            .font(.caption).foregroundStyle(.secondary)
                        Text(entry.text).lineSpacing(3).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
    }
}
