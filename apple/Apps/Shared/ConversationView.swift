import SwiftUI
import ProactiveDomain

struct ConversationView: View {
    @Environment(Workspace.self) private var space
    @FocusState private var typing: Bool
    var body: some View {
        let messages = space.state.messages.filter { space.thread == nil || $0.taskID == space.thread }
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 24) {
                        if let id = space.thread, let task = space.state.task(id) {
                            TaskIntroduction(task: task)
                        }
                        ForEach(messages) { message in
                            MessageView(message: message)
                        }
                        Color.clear.frame(height: 1).id("end")
                    }
                    .frame(maxWidth: 690)
                    .frame(maxWidth: .infinity)
                    .padding(.top, 20)
                    #if os(macOS)
                    .padding(.horizontal, 34)
                    #else
                    .padding(.horizontal, 16)
                    #endif
                }
                .scrollDismissesKeyboard(.interactively)
                .onAppear { proxy.scrollTo(space.jumpTo ?? "end", anchor: space.jumpTo == nil ? .bottom : .center) }
                .onChange(of: space.scrollToEnd) { _, _ in
                    proxy.scrollTo(space.jumpTo ?? "end", anchor: space.jumpTo == nil ? .bottom : .center)
                }
                .onChange(of: typing) { _, value in
                    if value { proxy.scrollTo("end", anchor: .bottom) }
                }
            }
            composer
        }
    }

    private var composer: some View {
        @Bindable var space = space
        let ready = !space.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return VStack(spacing: 9) {
            if let id = space.thread, let task = space.state.task(id) {
                Button { space.panel = .task(id) } label: {
                    HStack {
                        Image(systemName: task.symbol).foregroundStyle(task.tone)
                        Text(task.summary)
                        Image(systemName: "chevron.right").font(.caption2)
                    }.font(.caption).foregroundStyle(.secondary)
                }.buttonStyle(.plain)
            }
            HStack(spacing: 10) {
                IconButton("plus", "新建跟进任务") { space.panel = .create }
                    .background(Color.surface, in: Circle())
                TextField("给 Milo 发消息，或交代一件事…", text: $space.draft, axis: .vertical)
                    .lineLimit(1...5).font(.system(size: 15)).textFieldStyle(.plain)
                    .focused($typing).submitLabel(.send)
                    .onSubmit { space.send(space.draft) }
                    #if os(macOS)
                    .onKeyPress(.return, phases: .down) { key in
                        guard !key.modifiers.contains(.shift) else { return .ignored }
                        space.send(space.draft)
                        return .handled
                    }
                    #endif
                Button { space.send(space.draft) } label: {
                    Image(systemName: "arrow.up").font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(.white).frame(width: 36, height: 36)
                        .background(Color.milo, in: Circle())
                }.buttonStyle(.plain).disabled(!ready).accessibilityLabel("发送")
            }
            .padding(.horizontal, 12).padding(.vertical, 10).tile(25)
            .shadow(color: .black.opacity(0.035), radius: 13, y: 3)
            .frame(maxWidth: 720)
        }
        #if os(macOS)
        .padding(.horizontal, 29).padding(.bottom, 22).padding(.top, 10)
        #else
        .padding(.horizontal, 11).padding(.bottom, 7).padding(.top, 5)
        #endif
    }
}

private struct TaskIntroduction: View {
    let task: FollowUp
    @Environment(Workspace.self) private var space
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                TaskSymbol(task: task)
                Text(task.title).font(.headline)
                Spacer()
                Text(task.status).tagStyle(task.tone)
            }
            Text(task.goal).lineSpacing(4)
            Text(task.rule).foregroundStyle(.secondary)
            HStack {
                Chip("管理跟进", "slider.horizontal.3") { space.panel = .task(task.id) }
                if !task.done && !task.paused && !task.waiting {
                    Chip("推进演示", "forward.end") { space.run(task.id, advance: true) }
                }
            }
            if task.waiting && !task.paused { MeetingActions(task: task) }
        }.padding(17).tile()
    }
}

private struct MessageView: View {
    @Environment(Workspace.self) private var space
    let message: ChatMessage

    var body: some View {
        VStack(spacing: 13) {
            Text(message.at.stamp).font(.caption).foregroundStyle(.secondary)
            if message.user {
                HStack {
                    Spacer(minLength: 46)
                    Text(message.text).font(.system(size: 16)).lineSpacing(5).textSelection(.enabled)
                        .padding(.horizontal, 16).padding(.vertical, 12)
                        .background(Color.surface, in: RoundedRectangle(cornerRadius: 18))
                        .frame(maxWidth: 485, alignment: .trailing)
                }
            } else {
                HStack(alignment: .top, spacing: 10) {
                    #if os(macOS)
                    Face(size: 37)
                    #endif
                    VStack(alignment: .leading, spacing: 13) {
                        author
                        Text(message.text).font(.system(size: 16)).lineSpacing(5)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                        actions
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    private var author: some View {
        HStack(spacing: 8) {
            #if os(iOS)
            Face(size: 30)
            #endif
            Text("Milo").font(.system(size: 15, weight: .semibold))
            if message.proactive { Text("主动更新").tagStyle() }
            if let id = message.taskID, let task = space.state.task(id) {
                Button { space.panel = .task(id) } label: {
                    HStack(spacing: 4) {
                        Text(task.title).lineLimit(1)
                        Image(systemName: "chevron.right").font(.caption2)
                    }.font(.caption).foregroundStyle(.secondary)
                }.buttonStyle(.plain)
            }
        }
    }

    @ViewBuilder private var actions: some View {
        switch message.kind {
        case .fare:
            FareCard(message: message)
        case .choice, .draft:
            if let item = space.state.task("meeting"), item.waiting, !item.paused,
               (message.kind == .draft) == (item.draft != nil) {
                MeetingActions(task: item)
            } else {
                Chip("查看评审进度", "calendar") { space.panel = .task("meeting") }
            }
        case .daily, .trip:
            let id = message.kind == .daily ? "daily" : "trip"
            if let file = space.state.artifacts.first(where: { $0.id == id }) {
                Chip(file.title, "doc.text") { space.panel = .document(file) }
            }
        case .memory, .suggest:
            if !message.responded {
                if let goal = message.goal {
                    Text(goal).font(.callout).padding(12).background(Color.surface, in: RoundedRectangle(cornerRadius: 12))
                }
                HStack {
                    Chip(message.kind == .memory ? "记住这条" : "确认跟进", "checkmark", prominent: true) {
                        space.update(.confirm(message.id, message.hour))
                        if message.kind == .suggest, let id = space.state.messages.first(where: { $0.id == message.id })?.taskID {
                            space.go(.chat, thread: id)
                        }
                    }
                    Chip("先不用") { space.update(.dismiss(message.id)) }
                }
            } else { Text("已处理").tagStyle(.secondary) }
        case .custom, .clue:
            if let id = message.taskID, let task = space.state.task(id), !task.done {
                HStack {
                    Chip("补充线索", "plus") { space.panel = .clue(id) }
                    Chip("查看跟进") { space.panel = .task(id) }
                }
            }
        case .text: EmptyView()
        }
    }
}

struct MeetingActions: View {
    @Environment(Workspace.self) private var space
    let task: FollowUp
    var body: some View {
        if task.draft != nil {
            Chip("审阅开场说明", "doc.text", prominent: true) { space.panel = .review }
        } else {
            Text("先讨论哪一项？").font(.callout).foregroundStyle(.secondary)
            HStack {
                ForEach(["信息层级", "视觉方向"], id: \.self) { option in
                    Chip(option) {
                        space.update(.answer(option))
                        space.go(.chat, thread: "meeting")
                    }
                }
            }
        }
    }
}

private struct FareCard: View {
    @Environment(Workspace.self) private var space
    let message: ChatMessage
    var body: some View {
        let active = space.state.isCurrentFare(message)
        let price = message.price ?? 0
        let limit = message.limit ?? price
        VStack(alignment: .leading, spacing: 14) {
            VStack(spacing: 0) {
                ZStack(alignment: .bottomLeading) {
                    Color.clear.overlay { Artwork.city.resizable().scaledToFill() }.clipped()
                    LinearGradient(colors: [.clear, .black.opacity(0.59)], startPoint: .center, endPoint: .bottom)
                    VStack(alignment: .leading, spacing: 6) {
                        Text("上海  ⇄  东京").font(.system(size: 24, weight: .bold))
                        Text("4 月 2 日 — 4 月 6 日  ·  直飞往返").font(.callout.weight(.medium))
                    }.foregroundStyle(.white).shadow(radius: 3).padding(17)
                }.frame(height: 158)
                HStack {
                    VStack(alignment: .leading, spacing: 5) {
                        HStack(alignment: .firstTextBaseline, spacing: 4) {
                            Text(yuan(price)).font(.system(size: 25, weight: .semibold)).monospacedDigit()
                            Text("/ 人").foregroundStyle(.secondary)
                        }
                        Text(active ? "↘  低于预算 " + yuan(limit - price) : "历史报价 · 模拟")
                            .font(.caption.weight(.medium)).foregroundStyle(active ? Color.jade : .secondary)
                    }
                    Spacer(minLength: 4)
                    if let file = space.state.artifacts.first(where: { $0.id == "trip" }) {
                        Chip(active ? "查看航班" : "最新行程", "arrow.up.right", prominent: true) {
                            space.panel = .document(file)
                        }
                    }
                }.padding(16)
            }.clipShape(RoundedRectangle(cornerRadius: 18)).tile(18)
            ViewThatFits(in: .horizontal) {
                chips.fixedSize(horizontal: true, vertical: false)
                ScrollView(.horizontal, showsIndicators: false) { chips.padding(1) }
            }
        }.frame(maxWidth: 550)
    }

    private var chips: some View {
        HStack(spacing: 9) {
            Chip("帮我排个行程") { space.update(.send("帮我排个东京行程", "fare")) }
            if space.state.isCurrentFare(message) {
                if (message.price ?? 0) > 1700 {
                    Chip("等到 ¥1,700 再说") { space.update(.changeLimit(1700)) }
                } else {
                    Chip("调整提醒价") { space.panel = .budget }
                }
            }
            Chip("看看价格走势") { space.panel = .task("fare") }
        }
    }
}
