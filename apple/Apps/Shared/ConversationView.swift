import SwiftUI
import ProactiveDomain

private struct CompactChatKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var compactChat: Bool {
        get { self[CompactChatKey.self] }
        set { self[CompactChatKey.self] = newValue }
    }
}

struct ConversationView: View {
    @Environment(\.compactChat) private var compact
    @Environment(Workspace.self) private var space
    @FocusState private var typing: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        let messages = space.state.messages.filter { space.thread == nil || $0.taskID == space.thread }
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: compact ? 12 : 24) {
                        if let id = space.thread, let task = space.state.task(id) {
                            TaskIntroduction(task: task)
                        }
                        ForEach(messages) { message in
                            MessageView(message: message)
                                .background {
                                    RoundedRectangle(cornerRadius: 15)
                                        .fill(Color.milo.opacity(space.jumpTo == message.id ? 0.14 : 0))
                                        .padding(-8)
                                        .animation(reduced ? nil : .easeOut(duration: 0.26), value: space.jumpTo)
                                }
                                .id(message.id)
                        }
                        Color.clear.frame(height: 1).id("end")
                    }
                    .frame(maxWidth: 690)
                    .frame(maxWidth: .infinity)
                    .padding(.top, compact ? 10 : 20)
                    #if os(macOS)
                    .padding(.horizontal, 34)
                    #else
                    .padding(.horizontal, 16)
                    #endif
                }
                .scrollDismissesKeyboard(.interactively)
                .task(id: space.scrollToEnd) {
                    // A send appends both sides of the exchange. Let the stack lay
                    // out the reply before resolving the bottom anchor.
                    await Task.yield()
                    guard !Task.isCancelled else { return }
                    guard let target = space.jumpTo else {
                        proxy.scrollTo("end", anchor: .bottom)
                        return
                    }
                    withAnimation(reduced ? nil : .easeOut(duration: 0.2)) {
                        proxy.scrollTo(target, anchor: .center)
                    }
                    do { try await Task.sleep(for: .seconds(2.5)) } catch { return }
                    if target == space.jumpTo { space.jumpTo = nil }
                }
                .onChange(of: typing) { _, value in
                    if value && space.jumpTo == nil { proxy.scrollTo("end", anchor: .bottom) }
                }
                .onChange(of: space.focusComposer, initial: true) { _, requested in
                    if requested {
                        typing = true
                        space.focusComposer = false
                    }
                }
            }
            composer
        }
    }

    private var composer: some View {
        @Bindable var space = space
        let length = space.draft.trimmingCharacters(in: .whitespacesAndNewlines).count
        let ready = (1...2000).contains(length)
        return VStack(spacing: 9) {
            if let id = space.thread, let task = space.state.task(id) {
                Button { space.panel = .task(id) } label: {
                    HStack {
                        Image(systemName: task.symbol).foregroundStyle(task.tone)
                        Text(task.summary)
                        DisclosureMark()
                    }.font(.caption).foregroundStyle(.secondary)
                    .padding(.horizontal, 6).padding(.vertical, 4).contentShape(Rectangle())
                }.interactive(.link)
            }
            if length > 2000 {
                Text("消息超过 2,000 字，请缩短后发送").font(.caption).foregroundStyle(.red)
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
                Button {
                    space.send(space.draft)
                    typing = true
                } label: {
                    Image(systemName: "arrow.up").font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(.white).frame(width: 36, height: 36)
                        .background(ready ? Color.milo : Color.secondary, in: Circle())
                        .shadow(color: Color.milo.opacity(ready ? 0.23 : 0), radius: 6, y: 2)
                        .animation(reduced ? nil : .easeOut(duration: 0.15), value: ready)
                }.interactive(.send).disabled(!ready).accessibilityLabel("发送")
                    .help("发送消息 · Return，换行 · Shift + Return")
            }
            .padding(.horizontal, 12).padding(.vertical, 10).tile(25)
            .fieldOutline($typing, radius: 25, invalid: length > 2000)
            .shadow(color: .black.opacity(0.035), radius: 13, y: 3)
            .frame(maxWidth: 720)
        }
        #if os(macOS)
        .padding(.horizontal, 29).padding(.bottom, compact ? 12 : 22).padding(.top, 10)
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
    @Environment(\.compactChat) private var compact
    @Environment(Workspace.self) private var space
    let message: ChatMessage

    var body: some View {
        VStack(spacing: compact ? 8 : 13) {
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
                    VStack(alignment: .leading, spacing: compact ? 9 : 13) {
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
                        DisclosureMark()
                    }.font(.caption).foregroundStyle(.secondary)
                    .padding(.horizontal, 6).padding(.vertical, 4).contentShape(Rectangle())
                }.interactive(.link)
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
                        if space.state.task("meeting")?.draft != nil {
                            space.go(.chat, thread: "meeting")
                        } else { space.notify("评审已开始，问题已撤下", kind: .warning) }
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
        let file = space.state.artifacts.first(where: { $0.id == "trip" })
        let label = active ? "查看航班" : "最新行程"
        VStack(alignment: .leading, spacing: 14) {
            Button {
                if let file { space.panel = .document(file) }
            } label: {
                TicketLabel(price: message.price ?? 0, limit: message.limit ?? 0, active: active, label: label)
            }
            .interactive(.ticket)
            .disabled(file == nil)
            .accessibilityLabel(label + "，上海往返东京，" + yuan(message.price ?? 0) + (active ? "" : "，历史报价"))
            .help(active ? "查看航班与行程" : "这是历史报价，点击查看最新行程")
            ViewThatFits(in: .horizontal) {
                chips.fixedSize(horizontal: true, vertical: false)
                ScrollView(.horizontal, showsIndicators: false) { chips.padding(1) }
            }
        }.frame(maxWidth: 550)
    }

    private var chips: some View {
        HStack(spacing: 9) {
            Chip("帮我排个行程") {
                space.update(.send("帮我排个东京行程", "fare"))
                space.saved("五日行程已整理到成果库")
            }
            if space.state.isCurrentFare(message) {
                if (message.price ?? 0) > 1700 {
                    Chip("等到 ¥1,700 再说") { space.changeBudget(1700) }
                } else {
                    Chip("调整提醒价") { space.panel = .budget }
                }
            }
            if !space.state.isCurrentFare(message), let task = space.state.task("fare"), !task.done {
                Chip("调整提醒价") { space.panel = .budget }
            }
            Chip("看看价格走势") { space.panel = .task("fare") }
        }
    }
}

/// One hit target includes the image, price, whitespace and visual call to action.
private struct TicketLabel: View {
    @Environment(\.compactChat) private var compact
    let price: Int
    let limit: Int
    let active: Bool
    let label: String
    @Environment(\.controlHighlighted) private var hot
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        VStack(spacing: 0) {
            ZStack(alignment: .bottomLeading) {
                Color.clear.overlay {
                    Artwork.city.resizable().scaledToFill()
                        .scaleEffect(hot && !reduced ? 1.035 : 1)
                }.clipped()
                LinearGradient(colors: [.clear, .black.opacity(0.59)], startPoint: .center, endPoint: .bottom)
                VStack(alignment: .leading, spacing: 6) {
                    Text("上海  ⇄  东京").font(.system(size: 24, weight: .bold))
                    Text("4 月 2 日 — 4 月 6 日  ·  直飞往返").font(.callout.weight(.medium))
                }.foregroundStyle(.white).shadow(radius: 3).padding(17)
            }.frame(height: compact ? 120 : 158)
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
                HStack(spacing: 7) {
                    Text(label)
                    Image(systemName: "arrow.up.right")
                        .offset(x: hot && !reduced ? 2 : 0, y: hot && !reduced ? -2 : 0)
                }
                .font(.callout.weight(.semibold))
                .padding(.horizontal, 15).padding(.vertical, 10)
                .foregroundStyle(hot ? Color.white : .paper)
                .background(hot ? Color(red: 0.83, green: 0.28, blue: 0.05) : Color.primary, in: Capsule())
            }.padding(.horizontal, 16).padding(.vertical, compact ? 10 : 16)
        }.clipShape(RoundedRectangle(cornerRadius: 18)).tile(18).contentShape(Rectangle())
    }
}
