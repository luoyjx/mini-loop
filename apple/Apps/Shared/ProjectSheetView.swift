import SwiftUI
import ProactiveDomain

extension BotStore {
    var usesChineseForProjects: Bool {
        projects.first?.chinese ?? (Locale.preferredLanguages.first?.hasPrefix("zh") == true)
    }

    func projectIssue(chinese: Bool) -> String? {
        if !supportsProjects { return chinese ? "当前 Router 不支持项目。" : "This Router doesn’t support projects." }
        if readOnly { return chinese ? "这台设备只能查看。" : "This device has read-only access." }
        if let syncIssue { return syncIssue }
        if unconfirmedProvider != nil || !draft.isEmpty {
            return chinese ? "输入框里已有草稿，请先处理后再更新项目。" :
                "Finish the message in the composer before updating a project."
        }
        return nil
    }
}

private extension BotProject {
    var closed: Bool { status == "done" }
    var hasChanges: Bool { !closed && changed }
    var title: String { topic + " · " + person }

    var stage: String {
        if closed { return chinese ? "已完成" : "Finished" }
        if status == "waiting" { return chinese ? "等待回复" : "Waiting for reply" }
        return chinese ? "草稿待确认" : "Draft ready"
    }

    var stageColor: Color {
        if closed { return .success }
        return status == "waiting" ? .caution : .brand
    }
}

/// Keep the next project in reach even when its draft is outside the loaded page.
struct ProjectStrip: View {
    @Environment(BotStore.self) private var store
    let botID: String

    var body: some View {
        let projects = store.projects
        if let next = projects.first(where: \.hasChanges) ?? projects.first(where: { !$0.closed }) ?? projects.first {
            let zh = next.chinese
            HStack(spacing: 8) {
                Button { store.openProjects(projects.count == 1 ? .detail(next) : .list, in: botID) } label: {
                    HStack(spacing: 9) {
                        Label(zh ? "项目 \(projects.count)" : "Projects \(projects.count)", systemImage: "folder")
                            .font(.callout.weight(.semibold)).foregroundStyle(Color.brand)
                            .fixedSize(horizontal: true, vertical: false)
                        Text(verbatim: next.title).lineLimit(1)
                        Spacer(minLength: 0)
                        Text(next.hasChanges ? (zh ? "笔记有变化" : "Notes changed") : next.stage)
                            .font(.callout).foregroundStyle(next.hasChanges ? Color.caution : next.stageColor)
                            .lineLimit(1).layoutPriority(1)
                        Image(systemName: "chevron.right").foregroundStyle(Color.muted).font(.caption)
                    }
                    .padding(.horizontal, 8)
                    #if os(iOS)
                    .frame(minHeight: 44)
                    #else
                    .frame(minHeight: 32)
                    #endif
                    .contentShape(Rectangle())
                }.interactive(.link)
                if !store.readOnly {
                    IconButton("plus", zh ? "跟进新项目" : "Start a project") {
                        store.openProjects(.create, in: botID)
                    }.foregroundStyle(Color.brand)
                }
            }
        }
    }
}

struct ProjectLink: View {
    @Environment(BotStore.self) private var store
    let project: BotProject

    var body: some View {
        Button { store.openProjects(.detail(project), in: project.botID) } label: {
            let text = project.chinese ? (project.closed ? "查看项目" : "继续跟进") :
                (project.closed ? "View project" : "Continue project")
            Label(text, systemImage: "folder").followUpLabel()
        }.interactive(.pill)
    }
}

struct ProjectSheetView: View {
    @Environment(BotStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @ViewState private var page: ProjectSheet.Page
    @ViewState private var carriedProgress = ""
    private let botID: String

    init(sheet: ProjectSheet) {
        botID = sheet.id
        _page = ViewState(initialValue: sheet.page)
    }

    private var zh: Bool {
        if case let .detail(project) = page { return project.chinese }
        return store.usesChineseForProjects
    }

    private var title: String {
        switch page {
        case .list: zh ? "项目" : "Projects"
        case .create: zh ? "跟进新项目" : "Start a project"
        case let .detail(project): project.title
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                if case .list = page {
                    Image(systemName: "folder.fill").foregroundStyle(Color.brand)
                } else if !store.projects.isEmpty {
                    IconButton("chevron.left", zh ? "项目列表" : "All projects") { carriedProgress = ""; page = .list }
                }
                Text(verbatim: title).font(.title3.bold()).lineLimit(2).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                if case .list = page, !store.readOnly {
                    IconButton("plus", zh ? "跟进新项目" : "Start a project") { page = .create }
                        .foregroundStyle(Color.brand)
                }
                IconButton("xmark", zh ? "关闭" : "Close") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }.padding(.horizontal, 18).padding(.vertical, 12)
            Color.rule.frame(height: 1)
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    switch page {
                    case .list:
                        projectList
                    case .create:
                        ProjectForm(botID: botID, chinese: zh) { project, text in
                            carriedProgress = text
                            page = .detail(project)
                        }
                    case let .detail(project):
                        ProjectDetail(project: project, initial: carriedProgress)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(20)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(Color.paper).foregroundStyle(Color.ink)
        #if os(macOS)
        .frame(width: 516, height: 532)
        #endif
    }

    private var projectList: some View {
        let active = store.projects.filter { !$0.closed }
        let finished = store.projects.filter(\.closed)
        return LazyVStack(alignment: .leading, spacing: 10) {
            group(zh ? "跟进中" : "In progress", projects: active)
            group(zh ? "已完成" : "Finished", projects: finished)
        }
    }

    @ViewBuilder private func group(_ label: String, projects: [BotProject]) -> some View {
        if !projects.isEmpty {
            Text(verbatim: "\(label) · \(projects.count)")
                .font(.callout.weight(.semibold)).foregroundStyle(Color.muted).accessibilityAddTraits(.isHeader)
            ForEach(projects) { project in
                Button { page = .detail(project) } label: {
                    HStack(spacing: 10) {
                        VStack(alignment: .leading, spacing: 6) {
                            Text(verbatim: project.title).font(.headline).lineLimit(2)
                            HStack(spacing: 8) {
                                Text(project.stage).foregroundStyle(project.stageColor)
                                if project.hasChanges {
                                    Label(project.chinese ? "笔记有变化" : "Notes changed", systemImage: "arrow.triangle.2.circlepath")
                                        .foregroundStyle(Color.caution)
                                }
                            }.font(.callout)
                            if let progress = project.progress {
                                Text(verbatim: progress).foregroundStyle(Color.muted).lineLimit(2)
                            }
                        }
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.right").foregroundStyle(Color.muted)
                    }
                    .multilineTextAlignment(.leading).padding(14)
                    .background(Color.surface, in: .rect(cornerRadius: Corner.row))
                }.interactive(.row)
            }
        }
    }
}

private struct ProjectForm: View {
    @Environment(BotStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @ViewState private var topic = ""
    @ViewState private var person = ""
    @ViewState private var progress = ""
    @ViewState private var chinese: Bool
    let botID: String
    let open: (BotProject, String) -> Void

    init(botID: String, chinese: Bool, open: @escaping (BotProject, String) -> Void) {
        self.botID = botID
        _chinese = ViewState(initialValue: chinese)
        self.open = open
    }

    var body: some View {
        let request = BotProject.start(topic: topic, person: person, chinese: chinese, update: progress)
        let existing = store.projects.first { $0.matches(topic: topic, person: person) }
        VStack(alignment: .leading, spacing: 14) {
            Text(chinese ? "告诉我你在等谁推进什么。我会准备一份消息草稿，之后可以在这里接着跟进。" :
                "Tell me who you’re waiting on. I’ll draft a message and keep the next step here.")
                .foregroundStyle(Color.muted)
            Picker(chinese ? "草稿语言" : "Draft language", selection: $chinese) {
                Text("中文").tag(true)
                Text("English").tag(false)
            }.pickerStyle(.segmented)
            VStack(alignment: .leading, spacing: 6) {
                Text(chinese ? "项目" : "Project").font(.headline)
                TextField("Atlas", text: $topic)
                    .accessibilityLabel(chinese ? "项目" : "Project")
                    .routerField(autofocus: true)
            }
            VStack(alignment: .leading, spacing: 6) {
                Text(chinese ? "联系人" : "Contact").font(.headline)
                TextField(chinese ? "小陈" : "Maya", text: $person)
                    .accessibilityLabel(chinese ? "联系人" : "Contact").routerField()
            }
            if let existing {
                Text(chinese ? "这个项目和联系人已在当前对话里。" : "This project and contact are already in the chat.")
                if !progress.isEmpty {
                    ProgressField(text: $progress, chinese: chinese, isNew: false)
                    if existing.closed {
                        ProjectWarning(text: chinese ? "项目已结束。重新开启前，请先保留刚才填写的进展。" :
                            "This project is closed. Keep your update before reopening it.")
                    }
                }
                Chip(chinese ? "查看项目" : "View project", "folder", prominent: true) { open(existing, progress) }
                    .disabled(existing.closed && !progress.isEmpty)
            } else {
                ProgressField(text: $progress, chinese: chinese, isNew: true)
                if let issue = store.projectIssue(chinese: chinese) {
                    ProjectWarning(text: issue)
                } else if request == nil && !topic.isEmpty && !person.isEmpty {
                    let validNames = BotProject.start(topic: topic, person: person, chinese: chinese) != nil
                    if validNames {
                        ProjectWarning(text: chinese ? "内容太长，请缩短进展。" : "Shorten the project update.")
                    } else {
                        ProjectWarning(text: chinese ? "名称以字母、汉字或数字开头，最多 64 个字符。请简化名称。" :
                            "Start each name with a letter or number. Keep names simple and up to 64 characters.")
                    }
                }
                Chip(chinese ? "在对话里起草" : "Draft in chat", "square.and.pencil", prominent: true) {
                    if let request, store.submitProject(request, in: botID) { dismiss() }
                }.disabled(request == nil || !store.canChangeProjects)
            }
        }
    }
}

private struct ProjectWarning: View {
    let text: String
    var body: some View {
        Label(text, systemImage: "exclamationmark.circle")
            .font(.callout).foregroundStyle(Color.caution)
    }
}

private struct ProgressField: View {
    @Environment(BotStore.self) private var store
    @Binding var text: String
    let chinese: Bool
    let isNew: Bool

    private var hint: String {
        if store.isConnected {
            return chinese ? "进展会保留在共享对话里。草稿不会发给联系人。" :
                "Updates stay in the shared chat. Nothing goes to your contact."
        }
        return chinese ? "进展会保留在本地对话里。草稿不会发给联系人。" :
            "Updates stay in this local chat. Nothing goes to your contact."
    }

    var body: some View {
        let label = chinese ? (isNew ? "当前进展（选填）" : "收到回复或有新进展？") :
            (isNew ? "Current progress (optional)" : "Any reply or new progress?")
        VStack(alignment: .leading, spacing: 6) {
            Text(label).font(.headline)
            TextField(chinese ? "例如，法务已确认，等待排期" : "e.g. Legal approved it. Waiting for a date.",
                      text: $text, axis: .vertical)
                .lineLimit(1...5).accessibilityLabel(label).routerField()
            Text(hint).font(.callout).foregroundStyle(Color.muted)
        }
    }
}

private struct ProjectDetail: View {
    @Environment(BotStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @ViewState private var update = ""
    @ViewState private var editing = false
    let project: BotProject

    init(project: BotProject, initial: String) {
        self.project = project
        _update = ViewState(initialValue: initial)
    }

    private var zh: Bool { project.chinese }
    private var reminder: BotFollowUp? { store.followUps.values.first { $0.id == project.id } }
    private var current: Bool { store.projects.contains(project) }
    private var canAct: Bool { store.canChangeProjects && current }
    private var hasInput: Bool { !update.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    private var next: String {
        if project.closed { return zh ? "需要继续时，可以重新开启并起草。" : "Reopen to prepare a new draft." }
        if project.hasChanges { return zh ? "项目笔记有变化，先核对再更新草稿。" : "Notes changed. Review them before refreshing." }
        if project.status == "waiting" {
            return zh ? "等 \(project.person) 回复后，把进展告诉我。" : "Add an update when \(project.person) replies."
        }
        return zh ? "确认草稿，自行发出后在这里标记。" : "Review the draft. Mark it sent after you send it yourself."
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(project.stage).font(.callout.bold()).foregroundStyle(project.stageColor)
            Text(next).font(.headline)
            if !current {
                ProjectWarning(text: zh ? "项目已变化，请返回列表查看最新内容。" :
                    "This project changed. Return to the list for the latest version.")
            } else if let issue = store.projectIssue(chinese: zh) {
                ProjectWarning(text: issue)
            }
            if let progress = project.progress {
                Text(verbatim: progress).foregroundStyle(Color.muted).textSelection(.enabled)
                    .padding(.leading, 10).overlay(alignment: .leading) { Capsule().fill(Color.edge).frame(width: 3) }
            }
            if current, reminder?.state == .scheduled, !store.readOnly {
                ProjectWarning(text: zh ? "更新草稿或完成项目会取消这份草稿的提醒。" :
                    "Refreshing the draft or finishing cancels this draft’s reminder.")
            }
            if current && project.hasChanges { changes }
            drafts
            if !store.readOnly {
                if project.closed {
                    Chip(zh ? "重新开启并起草" : "Reopen & draft", "arrow.clockwise", prominent: true) {
                        submit("reopen")
                    }.disabled(!canAct)
                } else {
                    actions
                }
            }
        }
        .sheet(isPresented: $editing) {
            CheckInEditor(original: project.draft.text, chinese: zh)
        }
    }

    private var changes: some View {
        VStack(alignment: .leading, spacing: 9) {
            if project.notes.isEmpty {
                Text(zh ? "现在没有匹配的笔记。" : "No matching notes remain.").foregroundStyle(Color.muted)
            } else {
                Text(zh ? "当前笔记" : "Current notes").font(.callout.bold())
                ForEach(project.notes, id: \.id) { source in
                    let added = !project.draft.sources.contains { $0.id == source.id }
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Image(systemName: added ? "plus.circle.fill" : "doc.text")
                            .foregroundStyle(added ? Color.brand : .muted)
                            .accessibilityLabel(added ? (zh ? "新增" : "New") : (zh ? "原有" : "Existing"))
                        Text(verbatim: source.text).textSelection(.enabled)
                    }
                }
            }
            if !store.readOnly {
                Chip(zh ? "根据笔记更新草稿" : "Refresh from notes", "arrow.clockwise") { submit("refresh") }
                    .disabled(!canAct || hasInput)
            }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.surface, in: .rect(cornerRadius: Corner.row))
    }

    private var drafts: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text(zh ? "当前草稿" : "Current draft").font(.callout.bold()).foregroundStyle(Color.muted)
                Spacer(minLength: 0)
                Button(zh ? "在对话里查看" : "View in chat") {
                    store.showDraft(for: project)
                    dismiss()
                }
                .interactive(.link).foregroundStyle(Color.brand).disabled(!current)
            }
            Text(verbatim: project.draft.text).font(.messageBody).lineSpacing(2).textSelection(.enabled)
            if let previous = project.previous {
                if previous.text == project.draft.text {
                    Text(zh ? "措辞和上一版相同" : "Wording unchanged from the last draft")
                        .font(.callout).foregroundStyle(Color.muted)
                } else {
                    DisclosureGroup(zh ? "对照上一版" : "Compare previous draft") {
                        Text(verbatim: previous.text).frame(maxWidth: .infinity, alignment: .leading)
                            .foregroundStyle(Color.muted).textSelection(.enabled).padding(.top, 6)
                    }
                }
            }
            ViewThatFits(in: .horizontal) {
                HStack { draftButtons }.fixedSize()
                VStack(alignment: .leading) { draftButtons }
            }
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.outgoing, in: .rect(cornerRadius: Corner.row))
    }

    @ViewBuilder private var draftButtons: some View {
        Chip(zh ? "编辑与复制" : "Edit & copy", "doc.on.doc") { editing = true }
        if !store.readOnly, project.status == "draft" {
            Chip(zh ? "我已发出" : "I sent it", "checkmark") { submit("sent") }
                .disabled(!canAct || hasInput)
                .help(zh ? "仅标记已发出，不会发送消息。" : "Record that you sent it yourself.")
        }
    }

    @ViewBuilder private var actions: some View {
        let overflow = project.command("update", update: update).utf16.count - BotArchive.messageLimitUTF16
        ProgressField(text: $update, chinese: zh, isNew: false)
        if overflow > 0 {
            ProjectWarning(text: zh ? "请缩短进展，已超出 \(overflow) 个字符。" : "Shorten the update by \(overflow) characters.")
        }
        ViewThatFits(in: .horizontal) {
            HStack { actionButtons(overflow: overflow) }.fixedSize()
            VStack(alignment: .leading) { actionButtons(overflow: overflow) }
        }
        if let reminder, [.offered, .delivered, .scheduled].contains(reminder.state) {
            FollowUpLine(item: reminder, checkIn: project.checkIn)
                .disabled(!current || store.transmitting || store.syncIssue != nil)
        }
    }

    @ViewBuilder private func actionButtons(overflow: Int) -> some View {
        Chip(zh ? "记录进展并起草" : "Update & draft", "square.and.pencil", prominent: true) {
            submit("update")
        }.disabled(!canAct || !hasInput || overflow > 0)
        Chip(zh ? "完成跟进" : "Finish", "checkmark.circle") { submit("finish") }
            .disabled(!canAct || hasInput)
    }

    private func submit(_ action: String) {
        guard canAct, hasInput == (action == "update") else { return }
        let turn = project.command(action, update: update)
        if store.submitProject(turn, in: project.botID, matching: project) { dismiss() }
    }
}
