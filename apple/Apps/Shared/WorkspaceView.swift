import SwiftUI
import ProactiveDomain

struct WorkspaceView: View {
    @Environment(BotStore.self) private var store
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        @Bindable var store = store
        let tint: Color = scheme == .dark ? .iris : .violet
        Group {
            #if os(macOS)
            GeometryReader { geometry in
                HStack(spacing: 0) {
                    BotList()
                        .frame(width: min(302, max(235, geometry.size.width * 0.255)))
                        .background(Color.accentColor.opacity(0.035).ignoresSafeArea())
                    Divider()
                    ChatView(bot: store.current).id(store.current.id)
                }
            }
            .sheet(isPresented: $store.routerPreviewOpen) {
                if let url = store.routerPreviewURL {
                    VStack(spacing: 0) {
                        HStack {
                            Text("Connected iPhone preview").font(.headline)
                            Spacer()
                            IconButton("xmark", "Close") { store.routerPreviewOpen = false }.keyboardShortcut(.cancelAction)
                        }.padding(.horizontal).padding(.vertical, 8)
                        Divider()
                        ConnectedPhonePage(url: url)
                    }
                    .frame(width: 402, height: min(925, max(480, (NSScreen.main?.visibleFrame.height ?? 820) - 140)))
                }
            }
            .sheet(isPresented: $store.previewOpen) {
                VStack(spacing: 0) {
                    HStack {
                        Text("iPhone preview").font(.title2.bold())
                        Spacer()
                        IconButton("xmark", "Close") { store.previewOpen = false }.keyboardShortcut(.cancelAction)
                    }.padding(.horizontal, 20).padding(.vertical, 10)
                    Divider()
                    PhoneView()
                }
                .environment(store).background(Color.paper).notice(store.toast)
                .frame(width: 748, height: min(933, max(520, (NSScreen.main?.visibleFrame.height ?? 820) - 140)))
            }
            #else
            NavigationStack(path: $store.path) {
                BotList().navigationTitle("Bots")
                    .toolbar { ToolbarItem(placement: .topBarTrailing) { NewBotButton() } }
                    .navigationDestination(for: String.self) { id in
                        if id == store.current.id {
                            ChatView(bot: store.current).id(id).navigationBarTitleDisplayMode(.inline)
                        }
                    }
            }
            #endif
        }
        .background(Color.paper)
        .notice(store.toast)
        .sheet(isPresented: $store.connectionOpen, onDismiss: { store.modelOptionsOpen = false }) {
            RouterForm().environment(store).tint(tint)
        }
        .sheet(item: $store.nameEditor) { editor in
            BotNameForm(bot: editor.bot).environment(store).tint(tint).accentColor(tint)
        }
        .tint(tint).accentColor(tint)
    }
}

struct BotAvatar: View {
    let name: String
    let botID: String?
    let size: CGFloat
    private var tint: Color {
        let colors: [Color] = [.teal, .indigo, .pink, .blue, .orange, .purple, .cyan]
        let tone = (botID ?? name).utf8.reduce(0) { ($0 * 31 + Int($1)) % colors.count }
        return colors[tone]
    }
    private var letters: String {
        name.split(whereSeparator: \.isWhitespace).prefix(2).map { String($0.prefix(1)) }.joined().uppercased()
    }

    var body: some View {
        if botID == Bot.originalID {
            Brand(size: size)
        } else {
            Text(letters)
                .font(.system(size: size * 0.39, weight: .semibold, design: .rounded))
                .lineLimit(1).minimumScaleFactor(0.55).frame(width: size, height: size)
                .foregroundStyle(tint)
                .background(tint.opacity(0.145), in: RoundedRectangle(cornerRadius: size * 0.31, style: .continuous))
                .accessibilityHidden(true)
        }
    }
}

private struct BotList: View {
    @Environment(BotStore.self) private var store

    var body: some View {
        VStack(spacing: 0) {
            #if os(macOS)
            HStack {
                Text("Bots").font(.system(size: 23, weight: .bold)).tracking(-0.6)
                Spacer()
                NewBotButton()
            }.padding(.horizontal, 19).frame(height: 74)
            #endif
            ScrollView {
                LazyVStack(spacing: 4) {
                    ForEach(store.bots) { bot in
                        BotRow(bot: bot)
                    }
                }.padding(.horizontal, 11).padding(.vertical, 6)
            }
            .scrollIndicators(.hidden)
        }
    }
}

private struct BotRow: View {
    @Environment(BotStore.self) private var store
    let bot: Bot

    private var timestamp: String {
        let today = Calendar.current.isDateInToday(bot.updatedAt)
        return bot.updatedAt.formatted(date: today ? .omitted : .abbreviated, time: today ? .shortened : .omitted)
    }

    private var selected: Bool {
        #if os(macOS)
        store.current.id == bot.id
        #else
        false
        #endif
    }

    var body: some View {
        Button { store.open(bot) } label: {
            HStack(spacing: 12) {
                BotAvatar(name: bot.name, botID: bot.id, size: 42)
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        if store.arrived.contains(bot.id) {
                            Circle().fill(Color.accentColor).frame(width: 8, height: 8)
                                .accessibilityLabel("New message")
                        }
                        Text(verbatim: bot.name).font(.headline).lineLimit(1)
                        Spacer(minLength: 0)
                        if bot.lastMessage != nil {
                            Text(timestamp)
                                .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                .fixedSize()
                        }
                    }
                    if bot.draft.isEmpty {
                        Text(verbatim: bot.lastMessage ?? "No messages yet")
                            .font(.callout).foregroundStyle(.secondary).lineLimit(1)
                    } else {
                        HStack(spacing: 5) {
                            Text("Draft").fontWeight(.semibold).foregroundStyle(Color.accentColor)
                            Text(verbatim: bot.draft).foregroundStyle(.secondary).lineLimit(1)
                        }.font(.callout)
                    }
                }
            }.padding(12).contentShape(Rectangle())
                .background(Color.accentColor.opacity(selected ? 0.095 : 0),
                            in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }.interactive(.row).accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct NewBotButton: View {
    @Environment(BotStore.self) private var store
    var body: some View {
        Button { store.nameEditor = .create } label: {
            HStack(spacing: 6) {
                Image(systemName: "plus").fontWeight(.semibold)
                Text("New bot").fontWeight(.medium)
            }
            #if os(macOS)
            .padding(.horizontal, 10).frame(height: 31)
            .background(Color.accentColor.opacity(0.095), in: RoundedRectangle(cornerRadius: 9))
            #else
            .frame(minHeight: 44)
            #endif
            .foregroundStyle(Color.accentColor).contentShape(Rectangle())
        }.interactive(.pill).disabled(store.readOnly).help("Create a bot with its own conversation").accessibilityLabel("New bot")
    }
}

private struct BotNameForm: View {
    let bot: Bot?
    @Environment(BotStore.self) private var store
    @ViewState private var name: String
    @ViewState private var failure: String?
    @FocusState private var focused: Bool

    init(bot: Bot?) {
        self.bot = bot
        _name = ViewState(initialValue: bot?.name ?? "")
    }

    private var issue: String? {
        if let failure { return failure }
        guard !name.isEmpty else { return nil }
        guard let cleaned = Bot.cleanName(name) else { return BotError.name.localizedDescription }
        let key = Bot.key(cleaned)
        return store.bots.contains(where: { $0.id != bot?.id && Bot.key($0.name) == key }) ? BotError.duplicate.localizedDescription : nil
    }

    private var canSave: Bool {
        !store.transmitting && !store.readOnly && issue == nil && !name.isEmpty && Bot.cleanName(name) != bot?.name
    }

    private func save() {
        guard let editor = store.nameEditor, editor.id == bot?.id, canSave else { return }
        do {
            if let bot {
                try store.rename(bot.id, to: name)
            } else {
                try store.create(name)
            }
        } catch { failure = error.localizedDescription }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text(bot == nil ? "New bot" : "Rename bot").font(.title2.bold())
            HStack(spacing: 12) {
                BotAvatar(name: Bot.cleanName(name) ?? "?", botID: bot?.id, size: 42)
                TextField("Bot name", text: $name)
                    .textFieldStyle(.plain).focused($focused)
                    .autocorrectionDisabled().font(.title3).padding(12)
                    .background(Color.surface, in: RoundedRectangle(cornerRadius: 12))
                    .fieldOutline($focused, invalid: issue != nil).onSubmit(save)
                    .onChange(of: name) { failure = nil }
            }
            Text(issue ?? store.commandIssue ?? (bot == nil ? "This bot will have its own conversation history."
                                      : "Your conversation and draft stay with this bot."))
                .font(.callout).foregroundStyle(issue == nil && store.commandIssue == nil ? Color.secondary : .red)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                if store.transmitting { ProgressView().controlSize(.small) }
                Chip("Cancel") { store.nameEditor = nil }.keyboardShortcut(.cancelAction).disabled(store.transmitting)
                Chip(bot == nil ? "Create" : "Save", prominent: true, action: save).disabled(!canSave)
                    .keyboardShortcut(.defaultAction)
            }
        }.padding(24).background(Color.paper)
            .interactiveDismissDisabled(store.transmitting)
            .onAppear { focused = true }
            #if os(macOS)
            .frame(width: 405)
            #else
            .presentationDetents([.height(285), .medium, .large])
            #endif
    }
}
