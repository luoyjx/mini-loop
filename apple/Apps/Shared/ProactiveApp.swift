import SwiftUI
import ProactiveDomain

enum Page: String, CaseIterable, Identifiable {
    case chat = "主对话", tasks = "跟进任务", files = "成果库", memory = "记忆", log = "活动记录"
    var id: String { rawValue }
    var icon: String {
        switch self {
        case .chat: "bubble.left"
        case .tasks: "square.3.layers.3d"
        case .files: "folder"
        case .memory: "sparkles"
        case .log: "waveform.path.ecg"
        }
    }
}

enum Panel: Identifiable {
    case directory, search, task(String), document(Artifact), budget, create, edit(String)
    case history(String, String?)
    case clue(String), memory(Preference?), settings, review, phone, advance
    var id: String {
        switch self {
        case .history(let id, let entry): "history" + id + (entry ?? "")
        case .task(let id): "task" + id
        case .document(let file): "file" + file.id + String(file.version)
        case .edit(let id): "edit" + id
        case .clue(let id): "clue" + id
        case .memory(let record): "memory" + (record?.id ?? "new")
        default: String(describing: self)
        }
    }
}

@MainActor @Observable
final class Workspace {
    private(set) var state: DemoState
    private let file: URL?
    var page: Page = .chat
    var selected = "fare"
    var thread: String?
    var panel: Panel? {
        didSet {
            if panel?.id != oldValue?.id, panel != nil {
                toastTask?.cancel()
                toast = nil
            }
        }
    }
    private var drafts: [String: String] = [:]
    var draft: String {
        get { drafts[thread ?? "main"] ?? "" }
        set { drafts[thread ?? "main"] = newValue.isEmpty ? nil : newValue }
    }
    var toast: Notice?
    var storageWarning: String?
    var showSidebar = true
    var showInspector = true
    var jumpTo: String?
    var scrollToEnd = 0
    var focusComposer = false
    @ObservationIgnored private var toastTask: Task<Void, Never>?
    #if os(macOS)
    let preview = PhonePreview()
    #endif

    init(folder: URL? = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first) {
        let base = folder?.appendingPathComponent("dev.miniloop.proactive", isDirectory: true)
        file = base?.appendingPathComponent("workspace-v1.json")
        state = .seed()
        guard let base, let file else {
            storageWarning = "无法打开应用目录，进度暂存于内存。"
            return
        }
        do {
            try FileManager.default.createDirectory(at: base, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            if FileManager.default.fileExists(atPath: file.path) {
                let saved = try Data(contentsOf: file)
                state = try JSONDecoder().decode(DemoState.self, from: saved)
                update(.tick)
                selected = state.messages.last?.taskID ?? "fare"
            } else {
                try persist()
            }
        } catch {
            storageWarning = "本机存档无法读取。已保留原文件，本次演示的修改仅在内存中。"
        }
    }

    private func persist() throws {
        guard let file else { return }
        let data = try JSONEncoder().encode(state)
        try data.write(to: file, options: .atomic)
    }

    @discardableResult
    func update(_ action: Action) -> Bool {
        let oldCount = state.messages.count
        if case .reset = action { drafts.removeAll() }
        guard state.apply(action) else { return false }
        if storageWarning == nil {
            do { try persist() }
            catch { storageWarning = "写入本机存档失败，新进度暂存于内存。" }
        }
        if state.messages.count != oldCount {
            jumpTo = nil
            scrollToEnd += 1
            if let taskID = state.messages.last?.taskID, thread == nil, draft.isEmpty {
                selected = taskID
            }
        }
        return true
    }

    var current: FollowUp? { state.task(thread ?? selected) }
    var trackingCount: Int { ongoing.filter { !$0.paused }.count }
    var ongoing: [FollowUp] { state.tasks.filter { !$0.done } }
    func go(_ newPage: Page, thread id: String? = nil) {
        panel = nil
        if newPage == .chat, id == nil, drafts["main"] == nil {
            selected = state.messages.last?.taskID ?? "fare"
        }
        page = newPage
        thread = id
        jumpTo = nil
        scrollToEnd += 1
    }

    func send(_ text: String) {
        let line = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !line.isEmpty else { return }
        guard line.count <= 2_000 else { notify("请把消息控制在 2,000 字以内。", kind: .warning); return }
        let count = state.messages.count
        if update(.send(line, thread ?? selected)) {
            draft = ""
            if thread == nil, let target = state.messages.dropFirst(count).first(where: { $0.user })?.taskID {
                selected = target
            }
            // If the user explicitly names a different topic, show where the reply went.
            if let thread, let target = state.messages.dropFirst(count).first(where: { $0.user })?.taskID,
               thread != target { go(.chat, thread: target) }
        } else { notify("这条消息暂时无法处理。", kind: .warning) }
    }

    func run(_ id: String, advance: Bool) {
        guard let task = state.task(id), !task.done, !task.paused, advance || !task.waiting else {
            notify("当前任务暂不接受检查。", kind: .warning)
            return
        }
        let old = state.messages.count
        update(advance ? .advance(id) : .check(id))
        panel = nil
        if state.messages.count > old { go(.chat) }
        else if let thread, thread != id { go(.chat, thread: id) }
        selected = id
        if let entry = state.task(id)?.log.first, entry.id != task.log.first?.id {
            let prefix = entry.quiet ? "已静默记录 · " : ""
            notify(prefix + String(entry.text.prefix(90)), kind: .success)
        } else { notify("暂无新的检查结果") }
    }

    func saved(_ message: String) {
        if storageWarning == nil { notify(message, kind: .success) }
        else { notify("本次更改仅保留在内存中", kind: .warning) }
    }

    func changeBudget(_ amount: Int) {
        let old = state.task("fare")?.limit
        update(.changeLimit(amount))
        guard let task = state.task("fare"), !task.done, task.limit == amount else {
            return notify("机票跟进已结束", kind: .warning)
        }
        if old == amount { notify("提醒价已是 " + yuan(amount)) }
        else { saved("提醒价已改为 " + yuan(amount)) }
    }

    func setPaused(_ id: String, _ paused: Bool) {
        update(.setPaused(id, paused))
        guard let task = state.task(id), !task.done, task.paused == paused else {
            return notify("这项跟进已结束")
        }
        saved(paused ? "已暂停 · " + task.title : "已恢复 · " + task.title)
    }

    func setMuted(_ id: String, _ muted: Bool) {
        update(.setMuted(id, muted))
        guard let task = state.task(id), !task.done, task.muted == muted else {
            return notify("这项跟进已结束")
        }
        if muted { saved("已静音，检查结果会保留在活动记录里") }
        else { saved(state.muted ? "已取消此任务静音，全局静音仍开启" : "已恢复提醒 · " + task.title) }
    }

    func reviewDraft(approve: Bool) {
        let count = state.outbox.count
        update(.review(approve))
        if approve && state.outbox.count > count {
            go(.files)
            saved("已存入本地发件箱")
        } else if !approve, state.task("meeting")?.done == true, state.currentTime() < state.meetingAt {
            go(.chat, thread: "meeting")
            saved("已放弃草稿，提纲保留在成果库")
        } else {
            notify("草稿已失效，请查看最新进度", kind: .warning)
        }
    }

    func notify(_ text: String, kind: Notice.Kind = .info) {
        toastTask?.cancel()
        toast = Notice(text: text, kind: kind)
        toastTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled else { return }
            self?.toast = nil
        }
    }
}

@main
struct ProactiveApp: App {
    #if os(macOS) && DEBUG
    @ViewState private var space = CommandLine.arguments.contains("--ui-check")
        ? Workspace(folder: FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString))
        : Workspace()
    #else
    @ViewState private var space = Workspace()
    #endif
    @Environment(\.scenePhase) private var phase
    var body: some Scene {
        #if os(macOS)
        Window("Proactive", id: "main") {
            content.frame(minWidth: 860, minHeight: 620)
                .onAppear {
                    NSApplication.shared.activate(ignoringOtherApps: true)
                    if CommandLine.arguments.contains("--phone-preview") { space.preview.start() }
                    #if DEBUG
                    if CommandLine.arguments.contains("--ui-check") { runInterfaceCheck(space) }
                    #endif
                }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1200, height: 800)
        .commands {
            CommandGroup(after: .newItem) {
                Button("新建跟进") { space.panel = .create }.keyboardShortcut("n")
                Button("搜索") { space.panel = .search }.keyboardShortcut("f")
                Button("回到主对话") { space.go(.chat) }.keyboardShortcut("1")
                Button("推进演示") { space.panel = .advance }.keyboardShortcut("j")
            }
            CommandGroup(replacing: .appSettings) {
                Button("设置…") { space.panel = .settings }.keyboardShortcut(",")
            }
        }
        #else
        WindowGroup { content }
        #endif
    }

    private var content: some View {
        WorkspaceView()
            .environment(space)
            .tint(.milo)
            .task {
                while !Task.isCancelled {
                    space.update(.tick)
                    do { try await Task.sleep(for: .seconds(30)) }
                    catch { return }
                }
            }
            .onChange(of: phase) { _, newPhase in
                if newPhase == .active { space.update(.tick) }
            }
    }
}
