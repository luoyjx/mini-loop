import SwiftUI
import ProactiveDomain

struct WorkspaceView: View {
    @Environment(Workspace.self) private var space
    @Environment(\.colorScheme) private var color
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        @Bindable var space = space
        GeometryReader { geometry in
            HStack(spacing: 0) {
                #if os(macOS)
                if space.showSidebar {
                    DirectoryView()
                        .frame(width: 218)
                        .background(color == .dark ? Color.surface : Color(red: 0.975, green: 0.971, blue: 0.963))
                        .transition(.move(edge: .leading).combined(with: .opacity))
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
                                #if os(macOS)
                                .environment(\.compactChat, geometry.size.height < 730)
                                #endif
                        } else {
                            LibraryView(page: space.page)
                        }
                    }.frame(maxWidth: .infinity, maxHeight: .infinity)
                    .transition(.opacity)
                    .animation(reduced ? nil : .easeOut(duration: 0.14), value: space.page)
                    .notice(space.panel == nil ? space.toast : nil)
                }
                #if os(macOS)
                if space.showInspector && space.page == .chat && geometry.size.width >= 1040,
                   let task = space.current {
                    Divider()
                    Inspector(task: task).frame(width: 294)
                        .transition(.move(edge: .trailing).combined(with: .opacity))
                }
                #endif
            }.background(Color.paper)
            #if os(macOS)
            .animation(reduced ? nil : .smooth(duration: 0.22), value: space.showSidebar)
            .animation(reduced ? nil : .smooth(duration: 0.22), value: space.showInspector)
            #endif
        }
        .sheet(item: $space.panel) { panel in
            PanelView(panel: panel).environment(space).tint(.milo)
        }
    }

    private func header(width: CGFloat) -> some View {
        HStack(spacing: 8) {
            #if os(macOS)
            IconButton("sidebar.left", space.showSidebar ? "隐藏侧栏" : "显示侧栏") { space.showSidebar.toggle() }
            #else
            IconButton("sidebar.left","导航与任务") { space.panel = .directory }
            #endif
            if let thread = space.thread, let task = space.state.task(thread) {
                IconButton("chevron.backward","回到主对话") { space.go(.chat) }
                Button(task.title) { space.panel = .task(thread) }
                    .font(.headline).interactive(.link).lineLimit(1)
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
                IconButton("sidebar.right", width >= 1040 && space.showInspector ? "隐藏任务详情" : "显示任务详情") {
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
    @Environment(\.accessibilityReduceMotion) private var reduced
    @Namespace private var selection

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(spacing: 4) {
                    Button { space.go(.log) } label: {
                        IdentityLabel(count: space.trackingCount)
                    }.interactive(.avatar).help("查看 Milo 的活动记录")
                    ForEach(Page.allCases) { page in
                        navRow(page.icon, page.rawValue, active: space.page == page && space.thread == nil) {
                            space.go(page)
                        }
                    }
                    Divider().padding(.vertical, 10)
                    HStack {
                        Text("任务对话").font(.caption.weight(.medium)).foregroundStyle(.secondary)
                        Spacer()
                        IconButton("plus", "新建任务") { space.panel = .create }
                    }.padding(.leading, 10)
                    ForEach(space.ongoing) { task in
                        navRow(task.symbol, task.title, active: task.id == space.thread, task: task) {
                            space.go(.chat, thread: task.id)
                        }
                    }
                }.padding(.horizontal, 13)
                .animation(reduced ? nil : .smooth(duration: 0.2), value: space.thread ?? space.page.id)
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

    func navRow(_ icon: String, _ name: String, active: Bool, task: FollowUp? = nil, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 11) {
                Image(systemName: icon).frame(width: 19)
                Text(name).lineLimit(1)
                Spacer(minLength: 1)
                if let task {
                    if task.paused {
                        Image(systemName: "pause.fill").font(.caption).foregroundStyle(.secondary)
                    } else if task.waiting {
                        Circle().fill(Color.milo).frame(width: 7, height: 7)
                    } else if task.muted || space.state.muted {
                        Image(systemName: "bell.slash").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            #if os(macOS)
            .font(.system(size: 14, weight: active ? .semibold : .regular)).frame(height: 39)
            #else
            .frame(minHeight: 46)
            #endif
            .foregroundStyle(active ? Color.milo : Color.primary.opacity(0.79))
            .padding(.horizontal, 12).contentShape(Rectangle())
            .background {
                if active {
                    RoundedRectangle(cornerRadius: 11).fill(Color.milo.opacity(0.13))
                        .matchedGeometryEffect(id: "navigation", in: selection)
                }
            }
        }
        .interactive(.sidebar)
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityValue(task?.status ?? "")
        .help(task.map { $0.title + " · " + $0.summary } ?? name)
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
                    Button { space.panel = .task(task.id) } label: {
                        HStack {
                            TaskSymbol(task: task)
                            VStack(alignment: .leading, spacing: 4) {
                                Text(task.title).font(.headline)
                                Text(task.status).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            DisclosureMark(tint: task.tone)
                        }.padding(6).contentShape(Rectangle())
                    }.interactive(.sidebar, tint: task.tone).padding(-6).help("管理跟进")
                    Text(task.goal).lineSpacing(4).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if !task.prices.isEmpty { PriceHistory(task: task) }
                    if let next = task.next {
                        HStack {
                            Image(systemName: task.paused ? "pause.circle" : "clock")
                            if task.paused {
                                Text("恢复后继续检查")
                            } else {
                                Text("下次检查")
                                Spacer()
                                Text(next.stamp).monospacedDigit()
                            }
                        }.font(.caption).foregroundStyle(.secondary)
                    }
                    HStack(spacing: 8) {
                        Chip("管理跟进", "slider.horizontal.3") { space.panel = .task(task.id) }
                        Spacer()
                        if !task.done {
                            IconButton(task.paused ? "play.fill" : "pause", task.paused ? "恢复跟进" : "暂停跟进") {
                                space.setPaused(task.id, !task.paused)
                            }
                            .foregroundStyle(task.paused ? Color.milo : Color.primary)
                            IconButton(task.muted ? "bell.slash.fill" : "bell", task.muted ? "取消任务静音" : "静音此任务") {
                                space.setMuted(task.id, !task.muted)
                            }
                            .foregroundStyle(task.muted ? Color.milo : Color.primary)
                        }
                    }
                    Divider()
                    Text("最近活动").font(.headline)
                    ActivityRows(task: task, count: 4) { entry in
                        space.panel = .history(task.id, entry.id)
                    }
                    Button { space.panel = .history(task.id, nil) } label: {
                        HStack {
                            Text("查看全部记录")
                            Text(String(task.log.count)).monospacedDigit()
                            DisclosureMark()
                        }.padding(6)
                    }.interactive(.link).foregroundStyle(Color.milo).padding(-6)
                }.frame(maxWidth: .infinity, alignment: .leading).padding(19)
            }.id(task.id)
        }.background(Color.primary.opacity(0.012))
    }
}

struct ActivityRows: View {
    let task: FollowUp
    var count: Int = 300
    var highlighted: String?
    var open: ((Activity) -> Void)?

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 15) {
            ForEach(task.log.prefix(count)) { entry in
                Group {
                    if let open {
                        Button { open(entry) } label: {
                            row(entry).padding(6).contentShape(Rectangle())
                        }
                        .interactive(.link, tint: task.tone)
                        .padding(-6)
                        .help("在记录中定位这次检查")
                    } else {
                        row(entry)
                    }
                }
                .background {
                    if highlighted == entry.id {
                        RoundedRectangle(cornerRadius: 9).fill(task.tone.opacity(0.12)).padding(-6)
                    }
                }
                .id(entry.id)
            }
        }
    }
    private func row(_ entry: Activity) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Circle().fill(entry.quiet ? Color.secondary.opacity(0.28) : task.tone)
                .frame(width: 7, height: 7).padding(.top, 4)
            VStack(alignment: .leading, spacing: 4) {
                Text(entry.at.stamp + (entry.quiet ? " · 静默" : ""))
                    .font(.caption).foregroundStyle(.secondary)
                Text(entry.text).lineSpacing(3).fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct IdentityLabel: View {
    let count: Int
    @Environment(\.controlHighlighted) private var hot
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        VStack(spacing: 6) {
            Face(size: 86)
                .shadow(color: .milo.opacity(hot ? 0.30 : 0.13), radius: 13, y: 7)
                .scaleEffect(hot && !reduced ? 1.065 : 1)
                .rotationEffect(.degrees(hot && !reduced ? -5 : 0))
            Text("Milo").font(.system(size: 21, weight: .bold))
            HStack(spacing: 5) {
                Circle().fill(count == 0 ? Color.secondary : .jade).frame(width: 7, height: 7)
                Text(count == 0 ? "随时待命" : "正在跟进 \(count) 件事").foregroundStyle(.secondary)
                DisclosureMark()
            }.font(.system(size: 12))
        }
        .padding(.top, 22).padding(.bottom, 18).frame(maxWidth: .infinity)
    }
}
