import SwiftUI
import ProactiveDomain

struct LibraryView: View {
    @Environment(Workspace.self) private var space
    let page: Page

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 16) {
                header
                switch page {
                case .tasks:
                    ForEach(space.state.tasks) { task in
                        LibraryRow(icon: task.symbol, tone: task.tone, title: task.title, detail: task.summary) {
                            space.panel = .task(task.id)
                        }
                    }
                case .files:
                    ForEach(space.state.artifacts.sorted { $0.at > $1.at }) { file in
                        LibraryRow(icon: "doc.text", tone: .milo, title: file.title,
                                   detail: "第 \(file.version) 版 · " + file.at.stamp) {
                            space.panel = .document(file)
                        }
                    }
                    if !space.state.outbox.isEmpty {
                        Text("本地发件箱").font(.headline).padding(.top)
                        ForEach(space.state.outbox.indices, id: \.self) { i in
                            Text(space.state.outbox[i]).lineSpacing(5).textSelection(.enabled).padding(15).tile()
                        }
                    }
                case .memory:
                    Text("可以随时修改或删除。试试把旅行偏好改成「每天一个景点」，再打开东京行程。")
                        .foregroundStyle(.secondary)
                    ForEach(space.state.memories) { item in
                        LibraryRow(icon: "sparkles", tone: .milo, title: item.text, detail: "本机记忆") {
                            space.panel = .memory(item)
                        }
                    }
                case .log:
                    let events = space.state.tasks.flatMap { task in
                        task.log.map { (owner: task.id, event: $0) }
                    }.sorted { $0.event.at > $1.event.at }
                    ForEach(events, id: \.event.id) { row in
                        if let task = space.state.task(row.owner) {
                            let event = row.event
                            LibraryRow(icon: task.symbol, tone: task.tone, title: event.text,
                                       detail: task.title + " · " + event.at.stamp + (event.quiet ? " · 静默" : "")) {
                                space.panel = .history(task.id, event.id)
                            }
                        }
                    }
                case .chat: EmptyView()
                }
            }.padding(20).frame(maxWidth: 765).frame(maxWidth: .infinity)
        }.id(page)
    }

    private var header: some View {
        HStack {
            Text(space.state.currentTime().stamp + " · 演示时间").foregroundStyle(.secondary)
            Spacer()
            switch page {
            case .tasks: Chip("新建跟进", "plus") { space.panel = .create }
            case .memory: Chip("新增记忆", "plus") { space.panel = .memory(nil) }
            default: EmptyView()
            }
        }
    }
}

struct LibraryRow: View {
    let icon: String
    let tone: Color
    let title: String
    let detail: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 13) {
                Image(systemName: icon).font(.system(size: 17)).foregroundStyle(tone)
                    .frame(width: 40, height: 40).background(tone.opacity(0.1), in: RoundedRectangle(cornerRadius: 12))
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.system(size: 15, weight: .medium)).lineSpacing(3)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(detail).font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                DisclosureMark(tint: tone)
            }.multilineTextAlignment(.leading).padding(14).contentShape(Rectangle()).tile()
        }.interactive(.row, tint: tone)
    }
}

struct SearchView: View {
    @Environment(Workspace.self) private var space
    @ViewState private var query = ""
    @FocusState private var typing: Bool
    var body: some View {
        VStack(alignment: .leading, spacing: 15) {
            HStack(spacing: 9) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("搜索任务、对话、成果和记忆", text: $query)
                    .textFieldStyle(.plain).focused($typing).onAppear { typing = true }
                if !query.isEmpty {
                    IconButton("xmark.circle.fill", "清空搜索") { query = ""; typing = true }
                }
            }
            .padding(.horizontal, 13).frame(minHeight: 46)
            .background(Color.surface, in: RoundedRectangle(cornerRadius: 12))
            .fieldOutline($typing)
            let state = space.state
            let tasks = state.tasks.filter { query.isEmpty || match($0.title + $0.goal) }
            let files = state.artifacts.filter { match($0.title + $0.body) }
            let memories = state.memories.filter { match($0.text) }
            let messages = state.messages.reversed().filter { match($0.text) }
            if tasks.isEmpty && files.isEmpty && memories.isEmpty && messages.isEmpty {
                ContentUnavailableView.search(text: query)
            }
            ForEach(tasks) { task in
                LibraryRow(icon: task.symbol, tone: task.tone, title: task.title, detail: task.summary) {
                    space.go(.chat, thread: task.id)
                }
            }
            ForEach(files) { file in
                LibraryRow(icon: "doc.text", tone: .milo, title: file.title, detail: "成果库") {
                    space.panel = .document(file)
                }
            }
            ForEach(memories) { item in
                LibraryRow(icon: "sparkles", tone: .milo, title: item.text, detail: "记忆") {
                    space.panel = .memory(item)
                }
            }
            ForEach(messages) { message in
                LibraryRow(icon: "bubble.left", tone: .secondary, title: message.text, detail: message.at.stamp) {
                    space.go(.chat, thread: message.taskID)
                    space.jumpTo = message.id
                }
            }
        }
    }
    private func match(_ text: String) -> Bool {
        !query.isEmpty && text.localizedCaseInsensitiveContains(query)
    }
}
