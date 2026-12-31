import SwiftUI
import ProactiveDomain

struct WorkspaceView: View {
    @Environment(BotStore.self) private var store

    var body: some View {
        @Bindable var store = store
        Group {
            #if os(macOS)
            GeometryReader { geometry in
                HStack(spacing: 0) {
                    BotList()
                        .frame(width: min(302, max(235, geometry.size.width * 0.255)))
                        .background(Color.rail.ignoresSafeArea())
                    Color.rule.frame(width: 1).ignoresSafeArea()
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
                BotList().background(Color.rail.ignoresSafeArea()).navigationTitle("Bots")
                    .toolbar { ToolbarItem(placement: .topBarTrailing) { NewBotButton() } }
                    .navigationDestination(for: String.self) { id in
                        if id == store.current.id {
                            ChatView(bot: store.current).id(id).background(Color.paper.ignoresSafeArea()).navigationBarTitleDisplayMode(.inline)
                        }
                    }
            }
            #endif
        }
        .foregroundStyle(Color.ink)
        .background(Color.paper.ignoresSafeArea())
        .notice(store.toast)
        .sheet(isPresented: $store.connectionOpen, onDismiss: { store.modelOptionsOpen = false }) {
            RouterForm().environment(store).tint(Color.brand)
        }
        .sheet(item: $store.computerSheet) { panel in
            ComputerSheetView(panel: panel).environment(store).tint(Color.brand)
        }
        .sheet(item: $store.taskSheet) { sheet in
            TaskSheetView(sheet: sheet).environment(store).tint(Color.brand)
        }
        .sheet(item: $store.projectSheet) { sheet in
            ProjectSheetView(sheet: sheet).environment(store).tint(Color.brand)
        }
        .sheet(item: $store.nameEditor) { editor in
            BotNameForm(bot: editor.bot).environment(store).tint(Color.brand)
        }
        .tint(Color.brand)
    }
}

struct BotAvatar: View {
    let name: String
    let botID: String?
    let size: CGFloat
    private var letters: String {
        name.split(whereSeparator: \.isWhitespace).prefix(2).map { String($0.prefix(1)) }.joined().uppercased()
    }

    var body: some View {
        if botID == Bot.originalID {
            Brand(size: size)
        } else {
            let pair = Color.avatarPair(botID ?? name)
            Text(letters)
                .font(.system(size: size * 0.38, weight: .semibold))
                .lineLimit(1).minimumScaleFactor(0.55).frame(width: size, height: size)
                .foregroundStyle(pair.ink)
                .background(pair.tile, in: RoundedRectangle(cornerRadius: size * 0.27, style: .continuous))
                .overlay {
                    RoundedRectangle(cornerRadius: size * 0.27, style: .continuous).strokeBorder(pair.ink.opacity(0.12))
                }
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
                Text("Bots").font(.system(size: 22, weight: .bold)).tracking(-0.6)
                Spacer()
                NewBotButton()
            }.padding(.horizontal, 20).frame(height: 64)
            #endif
            ScrollView {
                LazyVStack(spacing: 4) {
                    ForEach(store.bots) { bot in
                        BotRow(bot: bot)
                    }
                }.padding(.horizontal, 10).padding(.vertical, 8)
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
        store.current.id == bot.id
    }

    var body: some View {
        Button { store.open(bot) } label: {
            HStack(spacing: 10) {
                BotAvatar(name: bot.name, botID: bot.id, size: 38)
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 6) {
                        if store.arrived.contains(bot.id) {
                            Circle().fill(Color.brand).frame(width: 8, height: 8)
                                .accessibilityLabel("New message")
                        }
                        Text(verbatim: bot.name)
                            #if os(macOS)
                            .font(.system(size: 14, weight: .semibold))
                            #else
                            .font(.headline)
                            #endif
                            .foregroundStyle(Color.ink).lineLimit(1)
                        Spacer(minLength: 0)
                        if bot.lastMessage != nil {
                            Text(timestamp)
                                .font(.caption.monospacedDigit()).foregroundStyle(Color.muted).lineLimit(1)
                                .fixedSize()
                        }
                    }
                    if bot.draft.isEmpty {
                        Text(verbatim: bot.lastMessage ?? "No messages yet")
                            .font(.callout).foregroundStyle(Color.muted).lineLimit(1)
                    } else {
                        HStack(spacing: 5) {
                            Text("Draft").fontWeight(.semibold).foregroundStyle(Color.brand)
                            Text(verbatim: bot.draft).foregroundStyle(Color.muted).lineLimit(1)
                        }.font(.callout)
                    }
                }
            }
            .padding(12).contentShape(Rectangle())
            .background(selected ? Color.selection : .clear,
                        in: RoundedRectangle(cornerRadius: Corner.row, style: .continuous))
            .overlay(alignment: .leading) {
                if selected {
                    Capsule().fill(Color.brand).frame(width: 3, height: 24)
                }
            }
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
            .followUpLabel()
            #else
            .frame(minHeight: 44)
            #endif
            .foregroundStyle(Color.brand).contentShape(Rectangle())
        }.interactive(.pill).disabled(!store.canCreateBot).help("Create a bot with its own conversation").accessibilityLabel("New bot")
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
                    .background(Color.surface, in: RoundedRectangle(cornerRadius: Corner.control))
                    .fieldOutline($focused, radius: Corner.control, invalid: issue != nil).onSubmit(save)
                    .onChange(of: name) { failure = nil }
            }
            Text(issue ?? store.commandIssue ?? (bot == nil ? "This bot will have its own conversation history."
                                      : "Your conversation and draft stay with this bot."))
                .font(.callout).foregroundStyle(issue == nil && store.commandIssue == nil ? Color.muted : .danger)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                if store.transmitting { ProgressView().controlSize(.small) }
                Chip("Cancel") { store.nameEditor = nil }.keyboardShortcut(.cancelAction).disabled(store.transmitting)
                Chip(bot == nil ? "Create" : "Save", prominent: true, action: save).disabled(!canSave)
                    .keyboardShortcut(.defaultAction)
            }
        }.padding(24).foregroundStyle(Color.ink).background(Color.paper)
            .interactiveDismissDisabled(store.transmitting)
            .onAppear { focused = true }
            #if os(macOS)
            .frame(width: 405)
            #else
            .presentationDetents([.height(285), .medium, .large])
            #endif
    }
}
