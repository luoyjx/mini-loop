import SwiftUI
import ProactiveDomain
#if os(macOS)
import AppKit

// Return belongs to the input method while the editor has marked text.
@MainActor
func composerAcceptsReturn(_ responder: NSResponder?, modifiers: EventModifiers) -> Bool {
    modifiers.isEmpty && (responder as? NSTextInputClient)?.hasMarkedText() != true
}

// AppKit can select the whole restored draft when it gives the first field
// focus. Only collapse that initial full selection, never a marked range.
@MainActor
func resumeDraft(_ text: String, in editor: NSTextView) {
    guard !text.isEmpty, editor.isEditable, !editor.hasMarkedText(), editor.string == text,
          editor.selectedRanges.count == 1,
          editor.selectedRange() == NSRange(location: 0, length: text.utf16.count) else { return }
    let caret = NSRange(location: text.utf16.count, length: 0)
    editor.setSelectedRange(caret)
    editor.scrollRangeToVisible(caret)
}
#endif

struct ChatView: View {
    @Environment(BotStore.self) private var store
    let bot: Bot
    #if os(macOS)
    private let inset: CGFloat = 30
    #else
    private let inset: CGFloat = 15
    #endif

    var body: some View {
        VStack(spacing: 0) {
            #if os(macOS)
            HStack(spacing: 12) {
                identity.padding(.leading, -8)
                Spacer()
                Text("Local demo").font(.callout).foregroundStyle(.secondary)
            }.padding(.horizontal, inset).frame(height: 74)
            Divider()
            #endif
            if store.messages.isEmpty {
                welcome(showGreeting: false)
            } else if store.messages.count == 1, let first = store.messages.first, !store.hasEarlier, !first.isUser,
                      first.text == BotArchive.greeting {
                welcome(showGreeting: true)
            } else {
                Timeline(bot: bot, inset: inset)
            }
            Composer(bot: bot)
                .frame(maxWidth: 745).padding(.horizontal, inset)
                #if os(macOS)
                .padding(.bottom, 24).padding(.top, 10)
                #else
                .padding(.bottom, 8).padding(.top, 6)
                #endif
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        #if os(iOS)
        .toolbar {
            ToolbarItem(placement: .principal) {
                identity
            }
        }
        #endif
    }

    private var identity: some View {
        Button { store.nameEditor = BotNameEditor(bot: bot) } label: {
            HStack(spacing: 9) {
                #if os(macOS)
                BotAvatar(name: bot.name, botID: bot.id, size: 36)
                Text(verbatim: bot.name).font(.system(size: 17, weight: .semibold)).lineLimit(1)
                #else
                BotAvatar(name: bot.name, botID: bot.id, size: 31)
                VStack(alignment: .leading, spacing: 0) {
                    Text(verbatim: bot.name).font(.headline).lineLimit(1)
                    Text("Local demo").font(.caption2).foregroundStyle(.secondary)
                }
                #endif
                Image(systemName: "pencil").font(.callout).foregroundStyle(.secondary)
            }
            .frame(minHeight: 44).padding(.horizontal, 8).contentShape(Rectangle())
        }
        .interactive(.link).help("Rename bot")
        .accessibilityLabel("Rename bot, \(bot.name)")
    }

    private func welcome(showGreeting: Bool) -> some View {
        VStack(spacing: 22) {
            BotAvatar(name: bot.name, botID: bot.id, size: 72)
                .shadow(color: Color.accentColor.opacity(0.10), radius: 22, y: 8)
            if showGreeting {
                Text(verbatim: "Hi, I’m \(bot.name). What are we working on?")
                    .textSelection(.enabled)
                    .font(.title2.weight(.medium)).multilineTextAlignment(.center)
            } else {
                Text("Start a conversation with \(bot.name)")
                    .font(.title2.weight(.medium)).multilineTextAlignment(.center)
            }
        }
        .frame(maxWidth: 410).padding(.horizontal, 22)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct Timeline: View {
    @Environment(BotStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduced
    private let spacing: CGFloat = 15
    @ViewState private var firstVisible: Int64?
    @ViewState private var awayFromPageEnd = false
    @ViewState private var ready = false
    let bot: Bot
    let inset: CGFloat
    // The bottom of a historical page is not necessarily the end of the chat.
    private var reviewing: Bool { store.hasLater || awayFromPageEnd }

    var body: some View {
        let snapshot = store.messages
        ScrollViewReader { proxy in
            GeometryReader { viewport in
                let returnInset: CGFloat = store.sourceVisit == nil ? 0 : 52
                let height = viewport.size.height - returnInset
                ScrollView {
                    LazyVStack(spacing: spacing) {
                        if store.hasEarlier {
                            Button("Earlier messages") {
                                let anchor = store.messages.first?.id
                                store.loadEarlier()
                                if let anchor { proxy.scrollTo(anchor, anchor: .bottom) }
                            }.interactive(.link).foregroundStyle(Color.accentColor).frame(minHeight: 44)
                        }
                        ForEach(Array(snapshot.enumerated()), id: \.element.id) { index, line in
                            let previous = index == 0 ? nil : snapshot[index - 1]
                            ConversationLine(line: line, bot: bot, previous: previous)
                                .id(line.id)
                                .onGeometryChange(for: Bool.self) { [spacing] item in
                                    let bounds = item.frame(in: .scrollView)
                                    // Include the gap before this bubble and the earlier-page control.
                                    return bounds.maxY > 0 && (index == 0 || bounds.minY <= spacing)
                                } action: { isFirst in
                                    guard isFirst else { return }
                                    firstVisible = line.id
                                    if ready && reviewing { store.markReading(line.id, for: bot.id) }
                                }
                        }
                        if store.hasLater {
                            Button("Later messages") {
                                let anchor = store.messages.last?.id
                                store.loadLater()
                                if let anchor { proxy.scrollTo(anchor, anchor: .top) }
                            }.interactive(.link).foregroundStyle(Color.accentColor).frame(minHeight: 44)
                                .padding(.bottom, returnInset == 0 ? 44 : 0)
                        }
                        Color.clear.frame(height: 1).id("tail")
                    }
                    .frame(maxWidth: 735).padding(.horizontal, inset).padding(.top, 24)
                    .frame(maxWidth: .infinity)
                    .onGeometryChange(for: Bool.self) { layout in
                        layout.frame(in: .scrollView).maxY > height + 48
                    } action: { awayFromPageEnd = $0 }
                }
                .defaultScrollAnchor(.bottom)
                .scrollDismissesKeyboard(.interactively)
                .padding(.bottom, returnInset)
                .overlay(alignment: .bottom) {
                    if let visit = store.sourceVisit, ready {
                        Button { store.backToAnswer(visit) } label: {
                            Label("Back to answer", systemImage: "arrow.uturn.backward")
                                .font(.callout.weight(.semibold)).foregroundStyle(Color.accentColor)
                                .padding(.horizontal, 15).frame(minHeight: 36)
                                .background(Color.paper, in: Capsule())
                                .overlay(Capsule().stroke(Color.rule))
                                .shadow(color: .black.opacity(0.12), radius: 5, y: 2)
                                .frame(minHeight: 44).contentShape(Capsule())
                        }
                        .interactive(.send).help("Back to answer")
                        .padding(.bottom, 4)
                    } else if reviewing && ready {
                        Button { store.jumpToLatest() } label: {
                            Image(systemName: "arrow.down").font(.body.weight(.semibold))
                                .frame(width: 36, height: 36)
                                .background(Color.paper, in: Circle())
                                .overlay(Circle().stroke(Color.rule))
                                .shadow(color: .black.opacity(0.12), radius: 5, y: 2)
                                .frame(width: 44, height: 44).contentShape(Circle())
                        }
                        .interactive(.send).help("Jump to latest").accessibilityLabel("Jump to latest")
                        .padding(.bottom, 4)
                    }
                }
                .task {
                    let anchor = store.readingPosition(for: bot.id)
                    await Task.yield()
                    guard !Task.isCancelled else { return }
                    if let anchor {
                        proxy.scrollTo(anchor, anchor: .top)
                    } else {
                        proxy.scrollTo("tail", anchor: .bottom)
                    }
                    ready = true
                }
                .onChange(of: reviewing) {
                    if ready { store.markReading(reviewing ? firstVisible : nil, for: bot.id) }
                }
                .onChange(of: viewport.size) {
                    guard ready else { return }
                    if reviewing, let firstVisible {
                        proxy.scrollTo(firstVisible, anchor: .top)
                    } else {
                        proxy.scrollTo("tail", anchor: .bottom)
                    }
                }
                .onChange(of: store.latestRequest) {
                    guard store.current.id == bot.id, store.latestRequest != nil else { return }
                    jumpToLatest(proxy)
                }
                .onChange(of: store.sourceVisit) { previous, visit in
                    guard store.current.id == bot.id, let target = visit ?? previous,
                          store.expandedSourceID == target.answerID else { return }
                    // Keep the question above the answer, or room for the next message after a note.
                    proxy.scrollTo(visit?.sourceID ?? target.answerID, anchor: UnitPoint(x: 0.5, y: 0.28))
                }
                .onChange(of: store.expandedSourceID) { _, id in
                    guard let id, store.current.id == bot.id else { return }
                    // Start at the answer even if several long quotes exceed one screen.
                    proxy.scrollTo(id, anchor: .top)
                }
            }
        }
    }

    private func jumpToLatest(_ proxy: ScrollViewProxy) {
        let request = store.latestRequest
        withAnimation(reduced ? nil : .easeOut(duration: 0.16), completionCriteria: .removed) {
            proxy.scrollTo("tail", anchor: .bottom)
        } completion: {
            // When the old page was replaced, the lazy stack now knows the
            // measured heights of the final rows. Settle on the true tail.
            guard store.current.id == bot.id, store.latestRequest == request,
                  !store.hasLater, store.sourceVisit == nil else { return }
            proxy.scrollTo("tail", anchor: .bottom)
        }
    }
}

private struct ConversationLine: View {
    @Environment(BotStore.self) private var store
    let line: BotMessage
    let bot: Bot
    let previous: BotMessage?

    private var text: String {
        // Only the bundled welcome is a template. Keep all conversation text verbatim.
        guard bot.id == Bot.originalID, line.id == 1, !line.isUser,
              line.originalStamp == nil, line.text == BotArchive.greeting else { return line.text }
        return "Hi, I’m \(bot.name). What are we working on?"
    }

    private var startsGroup: Bool {
        guard let previous else { return true }
        return !Calendar.current.isDate(line.time, inSameDayAs: previous.time) ||
            line.time.timeIntervalSince(previous.time) >= 900 || previous.originalStamp != line.originalStamp
    }
    private func timestamp(_ time: Date, _ original: String?) -> String {
        if let original { return original }
        let today = Calendar.current.isDateInToday(time)
        return (today ? "Today · " : "") + time.formatted(date: today ? .omitted : .abbreviated, time: .shortened)
    }
    private var stamp: String { timestamp(line.time, line.originalStamp) }

    var body: some View {
        VStack(spacing: 14) {
            if startsGroup {
                Text(stamp).font(.callout.weight(.medium)).foregroundStyle(.secondary)
            }
            VStack(alignment: .leading, spacing: 0) {
                bubble
                if !line.sources.isEmpty {
                    sourceDisclosure.padding(.leading, 37)
                }
            }
        }
    }

    private var sourceDisclosure: some View {
        let open = store.expandedSourceID == line.id
        return VStack(alignment: .leading, spacing: 0) {
            Button { store.toggleSource(for: line) } label: {
                HStack(spacing: 5) {
                    if line.sources.count == 1 {
                        Text(open ? "Hide source" : "Show source")
                    } else {
                        Text(open ? "Hide sources" : "Show \(line.sources.count) sources")
                    }
                    Image(systemName: open ? "chevron.up" : "chevron.down")
                        .font(.caption2.weight(.semibold)).accessibilityHidden(true)
                }
                .foregroundStyle(Color.accentColor).font(.callout.weight(.medium))
                .padding(.horizontal, 9)
                #if os(iOS)
                .frame(minHeight: 44)
                #else
                .frame(minHeight: 30)
                #endif
                .contentShape(Rectangle())
            }
            .interactive(.link)
            .help("Check the messages behind this answer")
            .accessibilityValue(open ? "Expanded" : "Collapsed")
            if open {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(line.sources, id: \.id) { source in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 12) {
                                Text("You · \(timestamp(source.time, source.originalStamp))")
                                    .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                                Button { store.viewInChat(source, from: line) } label: {
                                    Text("View in chat")
                                        .font(.callout.weight(.medium)).foregroundStyle(Color.accentColor)
                                        .padding(.horizontal, 5)
                                        #if os(iOS)
                                        .frame(minHeight: 44)
                                        #else
                                        .frame(minHeight: 26)
                                        #endif
                                        .contentShape(Rectangle())
                                }
                                .interactive(.link).help("Read this message in context")
                                .accessibilityHint(Text(verbatim: source.text))
                            }
                            Text(verbatim: source.text)
                                .font(.callout).lineSpacing(2)
                                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                        }
                        .padding(.leading, 12).padding(.vertical, 3)
                        .overlay(alignment: .leading) {
                            Capsule().fill(Color.accentColor.opacity(0.5)).frame(width: 3)
                        }
                        .padding(.leading, 9).frame(maxWidth: 520, alignment: .leading)
                        .accessibilityElement(children: .contain)
                    }
                }
            }
        }
    }

    private var bubble: some View {
        HStack(alignment: .bottom, spacing: 9) {
            if line.isUser {
                Spacer(minLength: 50)
            } else {
                BotAvatar(name: bot.name, botID: bot.id, size: 28)
            }
            VStack(alignment: line.isUser ? .trailing : .leading, spacing: 5) {
                Text(verbatim: text)
                    #if os(macOS)
                    .font(.system(size: 15.5))
                    #else
                    .font(.body)
                    #endif
                    .lineSpacing(3).fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .foregroundStyle(line.isUser ? Color.white : .primary)
                    .padding(.horizontal, 15).padding(.vertical, 11)
                    .background(line.isUser ? Color.violet : Color.primary.opacity(0.055),
                                in: RoundedRectangle(cornerRadius: 17, style: .continuous))
                    .overlay {
                        if store.sourceVisit?.sourceID == line.id {
                            RoundedRectangle(cornerRadius: 21, style: .continuous)
                                .stroke(Color.accentColor, lineWidth: 2).padding(-4)
                                .allowsHitTesting(false)
                        }
                    }
            }.help(stamp).frame(maxWidth: 545, alignment: line.isUser ? .trailing : .leading)
            if !line.isUser { Spacer(minLength: 25) }
        }.accessibilityElement(children: .combine)
            .accessibilityLabel((line.isUser ? "You" : bot.name) + ", " + text + ", " + stamp)
    }
}

private struct Composer: View {
    @Environment(BotStore.self) private var store
    @FocusState private var writing: Bool
    #if os(macOS)
    @ViewState private var receivedFocus = false
    #endif
    let bot: Bot
    private var draft: Binding<String> {
        Binding(get: { store.current.id == bot.id ? store.draft : "" },
                set: { store.updateDraft($0, for: bot.id) })
    }
    private func send() {
        store.send(to: bot.id)
        writing = true
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 10) {
                TextField("Message \(bot.name)…", text: draft, axis: .vertical)
                    .font(.title3).textFieldStyle(.plain).lineLimit(1...6)
                    .focused($writing).padding(.vertical, 9)
                    #if os(macOS)
                    .onChange(of: writing, initial: true) {
                        guard writing, !receivedFocus else { return }
                        receivedFocus = true
                        guard !bot.draft.isEmpty else { return }
                        // Allow AppKit to install the field editor and its initial selection.
                        Task { @MainActor in
                            await Task.yield()
                            guard writing, store.current.id == bot.id, NSEvent.pressedMouseButtons == 0,
                                  store.nameEditor == nil, !store.previewOpen,
                                  let editor = NSApp.keyWindow?.firstResponder as? NSTextView else { return }
                            resumeDraft(bot.draft, in: editor)
                        }
                    }
                    .onKeyPress(keys: [.return], phases: .down) { key in
                        guard composerAcceptsReturn(NSApp.keyWindow?.firstResponder, modifiers: key.modifiers)
                        else { return .ignored }
                        send()
                        return .handled
                    }
                    #endif
                Button(action: send) {
                    Image(systemName: "arrow.up").font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(.white).frame(width: 36, height: 36)
                        .background(store.canSend ? Color.violet : Color.secondary, in: Circle())
                        #if os(iOS)
                        .padding(4).contentShape(Rectangle())
                        #endif
                }.interactive(.send).disabled(!store.canSend).accessibilityLabel("Send message")
                    .help("Send message")
            }
            .padding(.leading, 18).padding(.trailing, 10).padding(.vertical, 10)
            .tile(21).fieldOutline($writing, radius: 21, invalid: store.draftOverflow > 0)
            .shadow(color: .black.opacity(0.04), radius: 10, y: 3)
            if store.draftOverflow > 0 {
                Text("\(store.draftOverflow) over the \(BotArchive.messageLimitUTF16) limit. Shorten to send.")
                    .font(.callout).foregroundStyle(.red).padding(.horizontal, 12)
            }
        }
    }
}
