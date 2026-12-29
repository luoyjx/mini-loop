import SwiftUI
import ProactiveDomain
import UniformTypeIdentifiers

extension Panel {
    var title: String {
        switch self {
        case .directory: "Proactive"
        case .search: "搜索"
        case .task: "跟进详情"
        case .history: "跟进记录"
        case .document(let file): file.title
        case .budget: "调整提醒价"
        case .create: "新建跟进"
        case .edit: "编辑跟进"
        case .clue: "添加本地线索"
        case .memory(let preference): preference == nil ? "新增记忆" : "编辑记忆"
        case .settings: "设置与演示说明"
        case .review: "审阅开场说明"
        case .phone: "在 iPhone 上预览"
        case .advance: "推进演示"
        }
    }
}

struct PanelView: View {
    @Environment(Workspace.self) private var space
    let panel: Panel
    var body: some View {
        #if os(macOS)
        let phone = panel.id == Panel.phone.id
        let available = (NSScreen.main?.visibleFrame.height ?? 800) - 140
        #endif
        VStack(spacing: 0) {
            HStack {
                Text(panel.title).font(.system(size: 18, weight: .semibold)).lineLimit(1)
                Spacer()
                IconButton("xmark.circle.fill", "关闭") { space.panel = nil }
                    .foregroundStyle(.secondary)
                    #if os(macOS)
                    .keyboardShortcut(.cancelAction)
                    #endif
            }.padding(.horizontal, 20).frame(height: 58)
            Divider()
            if case .directory = panel {
                DirectoryView()
            } else if case .phone = panel {
                #if os(macOS)
                PhoneView()
                #endif
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 18) {
                            contents
                        }.lineSpacing(4).frame(maxWidth: .infinity, alignment: .leading).padding(21)
                    }
                    .onAppear {
                        if case .history(_, let entry?) = panel { proxy.scrollTo(entry, anchor: .center) }
                    }
                }.id(panel.id)
            }
        }
        .background(Color.paper)
        .overlay(alignment: .top) {
            NoticeView(notice: space.toast).padding(.horizontal).padding(.top, 62).allowsHitTesting(false)
        }
        #if os(macOS)
        .frame(width: phone ? 748 : 490, height: phone ? min(933, max(510, available)) : 565)
        #endif
    }

    @ViewBuilder var contents: some View {
        switch panel {
        case .directory: EmptyView()
        case .search: SearchView()
        case .task(let id):
            if let task = space.state.task(id) { TaskDetails(task: task) }
        case .history(let id, let entry):
            if let item = space.state.task(id) {
                HStack {
                    TaskSymbol(task: item)
                    Text(item.title).font(.headline)
                    Spacer()
                    Chip("管理跟进") { space.panel = .task(id) }
                }
                ActivityRows(task: item, highlighted: entry)
            }
        case .document(let file): DocumentView(file: file)
        case .budget, .memory, .create, .clue, .edit:
            InputForm(panel: panel, state: space.state)
        case .settings: SettingsView()
        case .review:
            if let task = space.state.task("meeting"), !task.done, !task.paused, let draft = task.draft {
                Text("首页设计评审").font(.headline)
                Text(draft).textSelection(.enabled).padding(16).tile()
                Text("确认后仅存入成果库的本地发件箱。会议开始后，未处理的草稿会自动撤下。")
                    .foregroundStyle(.secondary)
                HStack {
                    Chip("存入发件箱", "tray", prominent: true) {
                        space.reviewDraft(approve: true)
                    }
                    Chip("放弃这份草稿") {
                        space.reviewDraft(approve: false)
                    }
                }
            } else { Text("草稿已撤下或暂停。") }
        case .phone: EmptyView()
        case .advance:
            Text(space.state.currentTime().stamp).font(.title2.weight(.semibold))
            Text("选择一项，跳到它的下个时间点。其他到期的跟进也会一起检查。所有数据来自本机演示。")
                .foregroundStyle(.secondary)
            let tasks = space.ongoing.filter { !$0.paused }
            if tasks.isEmpty { Text("没有可推进的任务，可以新建或恢复跟进。") }
            ForEach(tasks) { task in
                let hint = task.waiting ? "会议开始，撤下待处理请求" : task.rule
                let at = task.next ?? space.state.meetingAt
                LibraryRow(icon: task.symbol, tone: task.tone, title: task.title, detail: at.stamp + "\n" + hint) {
                    space.run(task.id, advance: true)
                }
            }
            Button("演示设置与重置") { space.panel = .settings }.interactive(.link).foregroundStyle(Color.milo)
        }
    }
}

private struct TaskDetails: View {
    @Environment(Workspace.self) private var space
    let task: FollowUp
    @ViewState private var ending = false

    var body: some View {
        HStack {
            TaskSymbol(task: task)
            Text(task.title).font(.title3.bold())
            Spacer()
            Text(task.status).tagStyle(task.tone)
        }
        Text(task.goal).textSelection(.enabled)
        if !task.prices.isEmpty { PriceHistory(task: task) }
        if !task.done {
            Text(task.rule + (task.paused || task.next == nil ? "" : "\n" + task.summary))
                .foregroundStyle(.secondary)
            if let clue = task.clue { Text("下次检查\n" + clue).padding(12).tile() }
            if task.waiting && !task.paused { MeetingActions(task: task) }
            HStack {
                if task.id == "fare" {
                    Chip("调整提醒价", "slider.horizontal.3") { space.panel = .budget }
                } else if task.id != "meeting" {
                    Chip("编辑跟进", "pencil") { space.panel = .edit(task.id) }
                }
                if !["meeting", "brief", "fare"].contains(task.id) {
                    Chip("补充线索", "plus") { space.panel = .clue(task.id) }
                }
            }
            if !task.waiting && !task.paused {
                HStack {
                    Chip("立即检查", "arrow.clockwise", prominent: true) { space.run(task.id, advance: false) }
                    Chip("推进到下次", "forward.end") { space.run(task.id, advance: true) }
                }
            }
            Toggle("暂停跟进", isOn: Binding(get: { task.paused }, set: { space.setPaused(task.id, $0) }))
                .toggleStyle(.switch)
            Toggle("静音，继续记入活动记录", isOn: Binding(get: { task.muted }, set: { space.setMuted(task.id, $0) }))
                .toggleStyle(.switch)
        }
        ForEach(space.state.artifacts.filter { $0.taskID == task.id }) { file in
            LibraryRow(icon: "doc.text", tone: task.tone, title: file.title, detail: file.at.stamp) {
                space.panel = .document(file)
            }
        }
        HStack {
            Chip("进入对话", "bubble.left") { space.go(.chat, thread: task.id) }
            Spacer()
            if !task.done {
                Button("结束跟进", role: .destructive) { ending = true }
                    .confirmationDialog("结束后不再检查，历史记录仍保留。", isPresented: $ending, titleVisibility: .visible) {
                        Button("结束跟进", role: .destructive) { space.update(.finish(task.id)) }
                        Button("取消", role: .cancel) {}
                    }
            }
        }
        Divider()
        Text("跟进记录").font(.headline)
        ActivityRows(task: task)
    }
}

private struct TextFile: FileDocument {
    static let readableContentTypes = [UTType.plainText]
    var content: String
    init(_ text: String) { content = text }
    init(configuration: ReadConfiguration) throws {
        content = String(decoding: configuration.file.regularFileContents ?? Data(), as: UTF8.self)
    }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: Data(content.utf8))
    }
}

private struct DocumentView: View {
    @Environment(Workspace.self) private var space
    let file: Artifact
    @ViewState private var export = false
    var body: some View {
        Text("本地演示 · 第 \(file.version) 版 · " + file.at.stamp).font(.callout).foregroundStyle(.secondary)
        Text(file.body).font(.system(size: 16)).lineSpacing(6).textSelection(.enabled)
        Divider()
        HStack {
            Chip("导出文本", "square.and.arrow.up", prominent: true) { export = true }
            Chip("查看跟进", "arrow.right") { space.panel = .task(file.taskID) }
        }
        .fileExporter(isPresented: $export, document: TextFile(file.body), contentType: .plainText,
                      defaultFilename: file.title) { result in
            switch result {
            case .success: space.notify("已导出文本", kind: .success)
            case .failure(let error): space.notify(error.localizedDescription, kind: .warning)
            }
        }
    }
}

private struct SettingsView: View {
    @Environment(Workspace.self) private var space
    @ViewState private var reset = false
    var body: some View {
        HStack {
            Face(size: 59)
            VStack(alignment: .leading, spacing: 4) {
                Text("Proactive  0.1").font(.title2.bold())
                Text("本机演示 · " + space.state.currentTime().stamp).foregroundStyle(.secondary)
            }
        }
        Toggle("所有跟进静音", isOn: Binding(get: { space.state.muted }, set: { space.update(.muteAll($0)); space.saved($0 ? "所有跟进已静音" : "已关闭全局静音") }))
            .toggleStyle(.switch)
        Text("静音时继续记录进度和更新成果，主对话不再主动提醒。").foregroundStyle(.secondary)
        Divider()
        Text("试试这样交代给 Milo").font(.headline)
        ForEach(["每天 9 点帮我跟进客户验收", "记住旅行时每天一个景点", "东京机票低于 1700 元再提醒我"], id: \.self) { example in
            Button {
                space.go(.chat)
                if space.draft.isEmpty { space.draft = example }
                else { space.notify("已保留未发送的草稿") }
                space.focusComposer = true
            } label: {
                HStack {
                    Text(example)
                    Spacer()
                    Image(systemName: "arrow.up.left")
                }.padding(8).contentShape(Rectangle())
            }.interactive(.link).foregroundStyle(Color.milo).padding(-6)
        }
        Divider()
        Text("本机使用规则和示例数据，不访问真实航班、日历、邮箱或模型。运行期间定时检查，重新打开时补查。没有系统推送、跨设备同步、购买或对外发送。")
            .foregroundStyle(.secondary)
        Button("重置本机演示…", role: .destructive) { reset = true }
            .confirmationDialog("将清除本机新增的消息、跟进、成果和记忆，恢复初始示例。", isPresented: $reset, titleVisibility: .visible) {
                Button("重置演示", role: .destructive) {
                    space.update(.reset)
                    space.draft = ""
                    space.selected = "fare"
                    space.go(.chat)
                }
                Button("取消", role: .cancel) {}
            }
    }
}
