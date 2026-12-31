import SwiftUI
import ProactiveDomain
#if os(iOS)
import UIKit
#endif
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
    @ViewState private var showLatest = false
    @FocusState private var writing: Bool
    #if os(macOS)
    private let inset: CGFloat = 30
    #else
    private let inset: CGFloat = 15
    #endif

    private var routerLabel: String {
        if store.syncIssue != nil { return "Reconnecting" }
        let status = store.readOnly ? "Read only" : store.replyProviderLabel
        #if os(macOS)
        return store.isConnected ? "Router · " + status : "Connect"
        #else
        return store.isConnected ? status : "Local · Tap clock to connect"
        #endif
    }

    var body: some View {
        VStack(spacing: 0) {
            #if os(macOS)
            HStack(spacing: 12) {
                identity.padding(.leading, -8)
                Spacer()
                Button { store.connectionOpen = true } label: {
                    HStack(spacing: 5) {
                        Image(systemName: store.isConnected ? (store.syncIssue == nil ? "checkmark.circle.fill" : "exclamationmark.circle") : "link")
                            .foregroundStyle(store.isConnected ? (store.syncIssue == nil ? Color.success : .caution) : Color.brand)
                        Text(routerLabel)
                            .font(.callout.weight(.medium)).foregroundStyle(Color.muted).lineLimit(1)
                    }
                    .padding(.horizontal, 10).frame(minHeight: 32)
                    .background(Color.surface, in: RoundedRectangle(cornerRadius: Corner.control, style: .continuous))
                    .contentShape(Rectangle())
                }.interactive(.icon)
                    .help(store.syncIssue ?? (store.isConnected ? "Router connection and models" : "Connect to a separate Router workspace"))
                latestButton
                findButton
            }.padding(.horizontal, inset).frame(height: 64)
            Color.rule.frame(height: 1)
            #endif
            if store.findRequest != nil {
                ChatFindBar(id: bot.id).padding(.horizontal, inset).padding(.vertical, 6)
                Color.rule.frame(height: 1)
            } else if !store.projects.isEmpty {
                ProjectStrip(botID: bot.id).padding(.horizontal, inset).padding(.vertical, 4)
                Color.rule.frame(height: 1)
            }
            if store.messages.isEmpty {
                welcome(greeting: nil)
            } else if store.messages.count == 1, let first = store.messages.first,
                      bot.id == Bot.originalID, !store.hasEarlier, !store.hasLater, !first.isUser, first.originalStamp == nil,
                      first.text == BotArchive.greeting || first.text == Self.connectedGreeting {
                welcome(greeting: first.text)
            } else {
                Timeline(bot: bot, inset: inset, showLatest: $showLatest)
            }
            Composer(writing: $writing, bot: bot)
                .frame(maxWidth: 736).padding(.horizontal, inset)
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
            ToolbarItemGroup(placement: .topBarTrailing) {
                latestButton
                findButton
            }
        }
        .onDisappear { if store.current.id == bot.id { store.closeFind() } }
        #endif
    }

    @ViewBuilder private var latestButton: some View {
        if showLatest && store.sourceVisit == nil {
            IconButton("chevron.down.2", "Jump to latest") { store.jumpToLatest() }
                .foregroundStyle(Color.brand)
        }
    }

    private var findButton: some View {
        IconButton("magnifyingglass", "Find in chat") { store.openFind() }
            .keyboardShortcut("f", modifiers: .command)
    }

    @ViewBuilder private var identity: some View {
        if store.readOnly {
            identityLabel.accessibilityElement(children: .combine)
        } else {
            Button { store.nameEditor = BotNameEditor(bot: bot) } label: { identityLabel }
                .interactive(.link).help("Rename bot")
                .accessibilityLabel("Rename bot, \(bot.name)")
        }
    }

    private var identityLabel: some View {
        HStack(spacing: 9) {
            #if os(macOS)
            BotAvatar(name: bot.name, botID: bot.id, size: 36)
            Text(verbatim: bot.name).font(.system(size: 18, weight: .semibold)).tracking(-0.25).lineLimit(1)
            #else
            BotAvatar(name: bot.name, botID: bot.id, size: 31)
            VStack(alignment: .leading, spacing: 0) {
                Text(verbatim: bot.name).font(.headline).foregroundStyle(Color.ink).lineLimit(1)
                Text(routerLabel).font(.caption2).lineLimit(1).foregroundStyle(Color.muted)
            }
            #endif
            if !store.readOnly { Image(systemName: "pencil").font(.callout).foregroundStyle(Color.muted) }
        }
        .frame(minHeight: 44).padding(.horizontal, 8).contentShape(Rectangle())
    }

    // Preserve the connected transcript verbatim, including when searching across the two lines.
    private static let connectedHint = "Ask “What can you do?” to get started."
    private static let connectedGreeting = BotArchive.greeting + " " + connectedHint

    private func welcome(greeting message: String?) -> some View {
        let local = "Hi, I’m \(bot.name). What are we working on?"
        let text = message == BotArchive.greeting ? local : (message ?? "Start a conversation with \(bot.name)")
        let match = message != nil && store.findSelection == 1 ? chatMatch(text, query: store.findText) : nil
        let connected = message == Self.connectedGreeting
        let titleMatch = connected && match != nil ? chatMatch(BotArchive.greeting, query: store.findText) : nil
        let hintMatch = connected && match != nil && titleMatch == nil ? chatMatch(Self.connectedHint, query: store.findText) : nil
        // Keep the two text styles unless a search result spans their boundary.
        let separateHint = connected && (match == nil || titleMatch != nil || hintMatch != nil)
        let greeting = messageText(separateHint ? BotArchive.greeting : text, match: separateHint ? titleMatch : match)
            .textSelection(.enabled)
            .multilineTextAlignment(.center)
            .foregroundStyle(Color.ink)
        return ViewThatFits(in: .vertical) {
            VStack(spacing: 20) {
                BotAvatar(name: bot.name, botID: bot.id, size: 64)
                    .shadow(color: Color.action.opacity(0.14), radius: 14, y: 6)
                greeting
                    #if os(macOS)
                    .font(.system(size: 23, weight: .semibold)).tracking(-0.5)
                    #else
                    .font(.title2.weight(.semibold))
                    #endif
                if separateHint {
                    messageText(Self.connectedHint, match: hintMatch).font(.body).foregroundStyle(Color.muted)
                        .multilineTextAlignment(.center).textSelection(.enabled).padding(.top, -10)
                }
                if !store.readOnly {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) { starters }.fixedSize()
                        VStack(spacing: 8) { starters }
                    }
                    .disabled(!store.draft.isEmpty || store.transmitting)
                }
            }
            messageText(text, match: match).font(.headline).multilineTextAlignment(.center)
        }
        .frame(maxWidth: 540).padding(.horizontal, 20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder private var starters: some View {
        if store.supportsProjects {
            Chip(store.usesChineseForProjects ? "跟进项目" : "Start a project", "folder.badge.plus", prominent: true) {
                store.openProjects(.create, in: bot.id)
            }
        }
        ForEach(Starter.allCases, id: \.self) { starter in
            Button {
                guard store.current.id == bot.id, store.draft.isEmpty, !store.readOnly, !store.transmitting else { return }
                store.closeFind()
                store.updateDraft(store.usesChineseForProjects && starter == .checkIn ? "帮我跟进 Atlas，问问小陈" : starter.example, for: bot.id)
                writing = true
            } label: {
                Label(store.usesChineseForProjects ? (starter == .checkIn ? "跟进示例" : "项目简报") : starter.rawValue, systemImage: starter.icon).followUpLabel()
            }
            .interactive(.pill)
            .help("Insert an example to edit before sending")
            .accessibilityHint("Adds an example to the message field")
        }
    }
}

private enum Starter: String, CaseIterable {
    case checkIn = "Draft a check-in"
    case brief = "Get a brief"

    var icon: String { self == .checkIn ? "square.and.pencil" : "doc.text" }
    var example: String {
        switch self {
        case .checkIn: "Check in with Maya about Atlas"
        case .brief: "Brief me on Atlas"
        }
    }
}

// Match SQLite lower() and the phone preview, including mixed-case text
// containing non-ASCII letters. Folding ASCII leaves UTF-16 offsets intact.
func chatMatch(_ text: String, query: String) -> Range<String.Index>? {
    func folded(_ s: String) -> String {
        String(decoding: s.utf8.map { (65...90).contains($0) ? $0 + 32 : $0 }, as: UTF8.self)
    }
    let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
    let haystack = folded(text)
    guard !needle.isEmpty, let range = haystack.range(of: folded(needle), options: .literal) else { return nil }
    return Range(NSRange(range, in: haystack), in: text)
}

private func messageText(_ text: String, match: Range<String.Index>?) -> Text {
    guard let match else { return Text(verbatim: text) }
    var value = AttributedString(text)
    if let range = Range(NSRange(match, in: text), in: value) {
        value[range].backgroundColor = Color.match
        value[range].foregroundColor = Color.matchInk
    }
    return Text(value)
}

private struct ChatFindBar: View {
    @Environment(BotStore.self) private var store
    @FocusState private var focused: Bool
    let id: String

    var body: some View {
        HStack(spacing: 2) {
            TextField("Find in chat", text: Binding(
                get: { store.findText }, set: { store.find($0, in: id) }
            ))
            .textFieldStyle(.plain)
            .focused($focused)
            .task(id: store.findRequest) {
                // AppKit installs the field editor after the bar enters the
                // hierarchy. An immediate focus request can leave the draft
                // receiving the next keystroke instead of the query.
                await Task.yield()
                guard !Task.isCancelled, store.findRequest != nil, store.current.id == id else { return }
                focused = true
            }
            .onSubmit { store.nextMatch(older: true) }
            .submitLabel(.search)
            .padding(.leading, 12).frame(minHeight: 36)
            .accessibilityLabel("Find in chat")
            Text(verbatim: store.findMessage)
                .font(.caption.monospacedDigit()).foregroundStyle(Color.muted)
                .lineLimit(1).minimumScaleFactor(0.75).padding(.horizontal, 4)
            IconButton("chevron.up", "Older match") { store.nextMatch(older: true) }
                .disabled(store.findCount == 0).keyboardShortcut("g", modifiers: .command)
            IconButton("chevron.down", "Newer match") { store.nextMatch(older: false) }
                .disabled(store.findCount == 0).keyboardShortcut("g", modifiers: [.command, .shift])
            IconButton("xmark", "Close find") { store.closeFind() }
                .keyboardShortcut(.cancelAction)
        }
        .padding(.trailing, 4)
        .background(Color.surface, in: RoundedRectangle(cornerRadius: Corner.row))
        .overlay {
            RoundedRectangle(cornerRadius: Corner.row)
                .strokeBorder(focused ? Color.brand : .clear, lineWidth: 1.5)
                .allowsHitTesting(false)
        }
        .frame(maxWidth: 736)
    }
}

private struct Timeline: View {
    @Environment(BotStore.self) private var store
    @Environment(\.accessibilityReduceMotion) private var reduced
    private let spacing: CGFloat = 18
    @ViewState private var firstVisible: Int64?
    @ViewState private var awayFromPageEnd = false
    @ViewState private var ready = false
    @ViewState private var settledMatch: UUID?
    let bot: Bot
    let inset: CGFloat
    @Binding var showLatest: Bool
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
                            Button("Earlier messages") { store.loadEarlier() }
                                .interactive(.link).foregroundStyle(Color.brand).frame(minHeight: 44)
                        }
                        ForEach(Array(snapshot.enumerated()), id: \.element.id) { index, line in
                            let previous = index == 0 ? nil : snapshot[index - 1]
                            ConversationLine(line: line, bot: bot, previous: previous, viewportHeight: height) { token, y in
                                guard settledMatch != token, store.current.id == bot.id,
                                      store.scrollRequest == .search(line.id, token), store.findSelection == line.id
                                else { return }
                                settledMatch = token
                                proxy.scrollTo(line.id, anchor: UnitPoint(x: 0.5, y: y))
                            }
                                .id(line.id)
                                .onGeometryChange(for: Bool.self) { [spacing] item in
                                    let bounds = item.frame(in: .scrollView)
                                    // Include the gap before this bubble and the earlier-page control.
                                    return bounds.maxY > 0 && (index == 0 || bounds.minY <= spacing)
                                } action: { isFirst in
                                    guard isFirst, store.current.id == bot.id,
                                          let first = store.messages.first, let last = store.messages.last,
                                          first.id <= line.id, line.id <= last.id else { return }
                                    firstVisible = line.id
                                    if ready && reviewing { store.markReading(line.id, for: bot.id) }
                                }
                        }
                        if store.hasLater {
                            Button("Later messages") { store.loadLater() }
                                .interactive(.link).foregroundStyle(Color.brand).frame(minHeight: 44)
                        }
                        Color.clear.frame(height: 1).id("tail")
                    }
                    .frame(maxWidth: 736).padding(.horizontal, inset).padding(.top, 24)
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
                                .followUpLabel()
                                .shadow(color: .black.opacity(0.08), radius: 5, y: 2)
                        }
                        .interactive(.pill).help("Back to answer")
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
                    showLatest = reviewing
                }
                .onChange(of: reviewing) {
                    showLatest = reviewing
                    if ready { store.markReading(reviewing ? firstVisible : nil, for: bot.id) }
                }
                .onChange(of: viewport.size) { old, new in
                    guard ready else { return }
                    // A closing find bar increases the viewport. Keep the
                    // offset inside a multi-screen message instead of jumping
                    // to the beginning of its first visible row.
                    if reviewing, old.width == new.width, new.height > old.height { return }
                    if reviewing, let firstVisible {
                        proxy.scrollTo(firstVisible, anchor: .top)
                    } else {
                        proxy.scrollTo("tail", anchor: .bottom)
                    }
                }
                .onChange(of: store.partialReplies) {
                    // Only follow the live tail when the reader is already there.
                    guard ready, !reviewing, !store.partialReplies.isEmpty, store.findRequest == nil,
                          store.sourceVisit == nil, store.expandedSourceID == nil,
                          store.current.id == bot.id else { return }
                    proxy.scrollTo("tail", anchor: .bottom)
                }
                .onChange(of: store.scrollRequest) { _, request in
                    guard store.current.id == bot.id, let request else { return }
                    // Move only after the new rows have been installed. The previous
                    // edge remains visible next to the newly revealed messages.
                    switch request {
                    case .latest: jumpToLatest(proxy)
                    case .earlier(let edge): proxy.scrollTo(edge, anchor: .bottom)
                    case .later(let edge): proxy.scrollTo(edge, anchor: .top)
                    case .search(let line, let token):
                        // A lazy stack may still be estimating a very tall
                        // row. Seek to the right end before measuring its text.
                        let anchor = initialAnchor(for: line, height: height)
                        withAnimation(nil, completionCriteria: .removed) {
                            proxy.scrollTo(line, anchor: anchor)
                        } completion: {
                            guard store.current.id == bot.id, store.scrollRequest == request,
                                  store.findSelection == line, settledMatch != token else { return }
                            proxy.scrollTo(line, anchor: anchor)
                        }
                    }
                }
                .onChange(of: store.sourceVisit) { previous, visit in
                    guard store.current.id == bot.id, let target = visit ?? previous,
                          store.expandedSourceID == target.answerID ||
                          store.followUps[target.answerID]?.id == target.sourceID else { return }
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

    private func initialAnchor(for line: Int64, height: CGFloat) -> UnitPoint {
        guard let body = store.messages.first(where: { $0.id == line })?.text,
              let match = chatMatch(body, query: store.findText) else { return .center }
        let rows = body.utf8.filter { $0 == 10 }.count
        guard CGFloat(rows) * 18 > height || body.utf8.count > 800 else { return .center }
        let fraction = CGFloat(body.utf8.distance(from: body.startIndex, to: match.lowerBound)) /
            CGFloat(max(1, body.utf8.count))
        return UnitPoint(x: 0.5, y: fraction < 0.05 ? 0 : fraction > 0.95 ? 1 : fraction)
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
    let viewportHeight: CGFloat
    let settleMatch: (UUID, CGFloat) -> Void
    #if os(macOS)
    private let contentInset: CGFloat = 38
    #else
    private let contentInset: CGFloat = 0
    #endif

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
                Text(stamp).font(.callout.monospacedDigit().weight(.medium)).foregroundStyle(Color.muted)
            }
            VStack(alignment: .leading, spacing: 0) {
                if let prompt = line.inReplyToText {
                    Label {
                        Text(verbatim: "In reply to “\(prompt)”").lineLimit(1)
                    } icon: {
                        Image(systemName: "arrowshape.turn.up.left")
                    }
                    .font(.callout).foregroundStyle(Color.muted)
                    .padding(.leading, contentInset).padding(.bottom, 6)
                    .help(prompt)
                }
                bubble
                let project = line.isUser ? nil : store.projects.first { $0.id == line.id }
                let checkIn = project?.checkIn ?? CheckInDraft.resolve(line, after: previous)
                if let draft = checkIn {
                    CheckInActions(line: line, draft: draft, project: project)
                        .padding(.leading, contentInset).padding(.top, 5)
                }
                if !line.sources.isEmpty {
                    sourceDisclosure.padding(.leading, contentInset)
                }
                if !line.isUser, let item = store.followUps[line.id] {
                    if item.messageID != item.id, !item.isBrief,
                       item.title.hasPrefix("Check in with ") || item.title.hasPrefix("跟进 ") {
                        Button { store.viewOriginal(for: item) } label: {
                            Text(item.title.hasPrefix("跟进 ") ? "查看原始消息" : "View original message")
                                .followUpLabel()
                        }
                        .interactive(.pill).padding(.leading, contentInset).padding(.top, 5)
                        if let linked = store.projects.first(where: { $0.id == item.id }) {
                            ProjectLink(project: linked).padding(.leading, contentInset).padding(.top, 5)
                        }
                    }
                    FollowUpLine(item: item, checkIn: checkIn)
                        .padding(.leading, contentInset).padding(.top, 5)
                        .disabled(store.transmitting || store.readOnly)
                }
                ForEach(store.controls[line.id] ?? []) { item in
                    if let card = item.card {
                        TaskCardView(botID: bot.id, item: item, card: card)
                            .padding(.leading, contentInset).padding(.top, 8)
                    } else {
                        RouterControlLine(botID: bot.id, item: item).padding(.leading, contentInset).padding(.top, 4)
                    }
                }
                if let task = store.taskReferences[line.id] {
                    Button { store.showTask(task) } label: {
                        Text("View task").followUpLabel()
                    }
                    .interactive(.pill).padding(.leading, contentInset).padding(.top, 5)
                }
                if let info = line.modelInfo {
                    ModelUsageLine(info: info).padding(.leading, contentInset).padding(.top, 5)
                }
                if let receipt = line.receipt {
                    RouterReceiptLine(receipt: receipt).padding(.leading, contentInset).padding(.top, 4)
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
                .foregroundStyle(Color.brand).font(.callout.weight(.medium))
                .padding(.trailing, 8)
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
                                    .font(.caption.weight(.medium)).foregroundStyle(Color.muted)
                                Button { store.viewInChat(source, from: line) } label: {
                                    Text("View in chat")
                                        .font(.callout.weight(.medium)).foregroundStyle(Color.brand)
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
                            Capsule().fill(Color.brand.opacity(0.5)).frame(width: 3)
                        }
                        .frame(maxWidth: 520, alignment: .leading)
                        .padding(.trailing, 12).padding(.vertical, 4)
                        .background(Color.surface, in: RoundedRectangle(cornerRadius: Corner.control))
                        .accessibilityElement(children: .contain)
                    }
                }
            }
        }
    }

    private var bubble: some View {
        HStack(alignment: .top, spacing: 12) {
            if line.isUser {
                Spacer(minLength: 32)
            }
            #if os(macOS)
            if !line.isUser { BotAvatar(name: bot.name, botID: bot.id, size: 26) }
            #endif
            VStack(alignment: line.isUser ? .trailing : .leading, spacing: 5) {
                let match = store.findSelection == line.id ? chatMatch(text, query: store.findText) : nil
                messageText(text, match: match)
                    .overlay {
                        // Centering an entire multi-screen bubble can hide the match.
                        // Measure a prefix in the actual column, with the same font
                        // and wrapping. Only the active, oversized row does this.
                        if let match, case .search(_, let token) = store.scrollRequest {
                            GeometryReader { full in
                                if full.size.height > viewportHeight - 64 {
                                    let prefix = String(text[..<match.upperBound])
                                    Text(verbatim: prefix)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .hidden().accessibilityHidden(true)
                                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { offset in
                                            let delta = max(1, full.size.height - viewportHeight + 22)
                                            let y = (offset - viewportHeight * 0.45) / delta
                                            Task { @MainActor in
                                                await Task.yield()
                                                settleMatch(token, min(1, max(0, y)))
                                            }
                                        }
                                        .id(token)
                                }
                            }
                            .allowsHitTesting(false)
                        }
                    }
                    .font(.messageBody)
                    .lineSpacing(3).fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .foregroundStyle(line.isUser ? Color.outgoingInk : .ink)
                    .padding(.horizontal, line.isUser ? 15 : 0).padding(.vertical, line.isUser ? 10 : 4)
                    .background(line.isUser ? Color.outgoing : .clear,
                                in: RoundedRectangle(cornerRadius: Corner.card, style: .continuous))
                    .overlay {
                        if store.sourceVisit?.sourceID == line.id {
                            RoundedRectangle(cornerRadius: Corner.composer, style: .continuous)
                                .stroke(Color.brand, lineWidth: 2).padding(-4)
                                .allowsHitTesting(false)
                        }
                    }
            }.help(stamp).frame(maxWidth: 580, alignment: line.isUser ? .trailing : .leading)
            if !line.isUser { Spacer(minLength: 0) }
        }.accessibilityElement(children: .combine)
            .accessibilityLabel((line.isUser ? "You" : bot.name) + ", " + text + ", " + stamp)
    }
}

private struct CheckInActions: View {
    @Environment(BotStore.self) private var store
    @ViewState private var reviewing = false
    let line: BotMessage
    let draft: CheckInDraft
    let project: BotProject?

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 5) { buttons }.fixedSize()
            VStack(alignment: .leading) { buttons }
        }
        .sheet(isPresented: $reviewing) {
            CheckInEditor(original: line.text, chinese: draft.chinese)
        }
    }

    @ViewBuilder private var buttons: some View {
        Button { reviewing = true } label: {
            Label(draft.chinese ? "编辑与复制" : "Edit & copy", systemImage: "doc.on.doc").followUpLabel()
        }.interactive(.pill)
        if let project { ProjectLink(project: project) }
        if store.isConnected, !store.readOnly, store.capabilities.contains("memory"),
           !line.sources.isEmpty, store.effectiveProvider != "local" {
            Button {
                guard store.current.id == line.botID, store.draft.isEmpty, !store.transmitting else { return }
                store.closeFind()
                store.updateDraft(draft.refinePrompt, for: line.botID)
            } label: {
                Text(draft.chinese ? "用模型重写…" : "Refine with notes…").followUpLabel()
            }
            .interactive(.pill)
            .disabled(!store.draft.isEmpty || store.transmitting)
            .help("Fill the composer. Send the request to preview the notes before sharing.")
        }
    }
}

/// Edits are transient and never become the chat draft or a task.
struct CheckInEditor: View {
    @Environment(\.dismiss) private var dismiss
    @ViewState private var text: String
    @ViewState private var copied = false
    @FocusState private var focused: Bool
    let chinese: Bool

    init(original: String, chinese: Bool) {
        self.chinese = chinese
        _text = ViewState(initialValue: original)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(chinese ? "跟进草稿" : "Check-in draft").font(.title2.bold())
            TextEditor(text: $text)
                .accessibilityLabel(chinese ? "跟进草稿" : "Check-in draft")
                .scrollContentBackground(.hidden)
                .frame(minHeight: 120).padding(8).focused($focused)
                .background(Color.surface, in: .rect(cornerRadius: Corner.control))
                .fieldOutline($focused, radius: Corner.control)
                .onChange(of: text) { copied = false }
            Text(chinese ? "只复制正文，不会发送。关闭后不保留修改。" :
                "Copy the text to use elsewhere. Nothing is sent. Closing discards your edits.")
                .font(.callout).foregroundStyle(Color.muted)
            HStack {
                Spacer(minLength: 0)
                Chip(chinese ? "关闭" : "Close") { dismiss() }.keyboardShortcut(.cancelAction)
                Chip(copied ? (chinese ? "已复制" : "Copied") : (chinese ? "复制" : "Copy"), prominent: true) {
                    #if os(macOS)
                    NSPasteboard.general.clearContents()
                    copied = NSPasteboard.general.setString(text, forType: .string)
                    #elseif os(iOS)
                    UIPasteboard.general.string = text
                    copied = true
                    #endif
                }
                .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(22)
        .background(Color.paper).foregroundStyle(Color.ink)
        #if os(macOS)
        .frame(width: 460, height: 360)
        #endif
    }
}

struct FollowUpLine: View {
    @Environment(BotStore.self) private var store
    let item: BotFollowUp
    let checkIn: CheckInDraft?

    private var zh: Bool { checkIn?.chinese == true || item.title.hasPrefix("跟进 ") }
    private var tomorrow: String {
        let remoteZone = store.routerTimeZone.map { $0 != TimeZone.current.identifier } ?? false
        if zh { return remoteZone ? "明早 9 点（Router 时间）" : "明早 9 点" }
        return remoteZone ? "Tomorrow, 9 AM (Router time)" : "Tomorrow, 9 AM"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            switch item.state {
            case .offered:
                if let checkIn {
                    Menu {
                        Button(checkIn.chinese ? "一小时后" : "In 1 hour") { store.act(.hour, on: item) }
                        Button(tomorrow) { store.act(.tomorrow, on: item) }
                        Button(checkIn.chinese ? "不用提醒" : "Dismiss") { store.act(.dismiss, on: item) }
                    } label: {
                        Label(checkIn.chinese ? "需要稍后提醒吗？" : "Remind me later", systemImage: "clock")
                            .font(.callout).foregroundStyle(Color.muted)
                            #if os(iOS)
                            .frame(minHeight: 44)
                            #endif
                    }
                    .menuStyle(.button).interactive(.link)
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 5) { choices }.fixedSize()
                        VStack(alignment: .leading) { choices }
                    }
                }
            case .scheduled:
                if let due = item.due {
                    Label((zh ? "下次提醒 · " : "Next · ") + due.formatted(date: .abbreviated, time: .standard), systemImage: "clock")
                        .foregroundStyle(Color.muted).font(.callout)
                }
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 5) { scheduling }.fixedSize()
                    VStack(alignment: .leading) { scheduling }
                }
            case .unchanged: status("Checked · No changes")
            case .delivered:
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 5) { completion }.fixedSize()
                    VStack(alignment: .leading) { completion }
                }
            case .dismissed: status(zh ? "未设提醒" : "No reminder set")
            case .canceled: status(zh ? "提醒已取消" : "Canceled")
            case .done: status(zh ? "提醒已完成" : "Done")
            }
        }
    }

    private func status(_ text: String) -> some View {
        Label(text, systemImage: item.state == .done || item.state == .unchanged ? "checkmark.circle" : "xmark.circle")
            .font(.callout).foregroundStyle(Color.muted)
    }
    @ViewBuilder private var scheduling: some View {
        Menu {
            Button(zh ? "一小时后" : "In 1 hour") { store.act(.hour, on: item) }
            Button(tomorrow) { store.act(.tomorrow, on: item) }
        } label: {
            HStack(spacing: 5) {
                Text(zh ? "更改时间" : "Change time")
                Image(systemName: "chevron.down").font(.caption2)
            }
            .followUpLabel()
        }
        .menuStyle(.button).interactive(.pill)
        #if os(macOS)
        .menuIndicator(.hidden)
        #endif
        action(zh ? "取消提醒" : "Cancel reminder", .cancel)
    }

    @ViewBuilder private var choices: some View {
        action("In 1 hour", .hour)
        action(tomorrow, .tomorrow)
        action("Dismiss", .dismiss)
    }
    @ViewBuilder private var completion: some View {
        action(zh ? "完成提醒" : "Done", .done)
        action(zh ? "推迟 15 分钟" : "Snooze 15 min", .snooze)
    }
    private func action(_ text: String, _ action: BotFollowUp.Action) -> some View {
        Button { store.act(action, on: item) } label: {
            Text(text).followUpLabel()
        }
        .interactive(.pill)
        .accessibilityHint(Text(verbatim: item.title))
    }
}

private struct Composer: View {
    @Environment(BotStore.self) private var store
    @FocusState.Binding var writing: Bool
    #if os(macOS)
    @ViewState private var receivedFocus = false
    #endif
    let bot: Bot
    private var draft: Binding<String> {
        Binding(get: { store.current.id == bot.id ? store.draft : "" },
                set: { store.updateDraft($0, for: bot.id) })
    }
    private func insert(_ example: String) {
        guard store.current.id == bot.id, store.draft.isEmpty, !store.readOnly else { return }
        store.closeFind()
        draft.wrappedValue = example
        writing = true
    }

    private var routines: some View {
        Menu("Routines & meetings") {
            Button("Repeat a reminder") { insert("Remind me every weekday at 9 AM to review the pipeline.") }
            Button("Schedule a morning brief") { insert("Send me a morning brief every weekday at 8 AM.") }
            Button("Check for daily changes") { insert("Brief me on Atlas every day at 9 AM if anything changes.") }
            Button("Prepare for a meeting") { insert("Prepare me for the Atlas meeting tomorrow at 2 PM.") }
            Button("Set quiet hours") { insert("Quiet hours from 6 PM to 8 AM.") }
            Button("List routines") { insert("What are my routines?") }
        }
    }

    private var memory: some View {
        Menu("Bot memory") {
            Button("Review or forget notes") { insert("What do you remember?") }
            Button("Save a preference") { insert("Remember my tone preference is concise.") }
            Button("Correct a preference") { insert("Actually, my tone preference is warm.") }
            if store.effectiveProvider != "local" {
                Button("Use notes once…") { insert("Use Atlas notes once: Draft a short update for Maya.") }
            }
        }
    }

    private var shortcuts: some View {
        Menu {
            if store.supportsProjects, !store.readOnly {
                Button(store.usesChineseForProjects ? "跟进项目…" : "Start a project…") {
                    store.openProjects(.create, in: bot.id)
                }
            }
            Section("Try a message") {
                Button(Starter.checkIn.rawValue) { insert(Starter.checkIn.example) }
                Button("Set a reminder") { insert("Remind me in 10 seconds to review the launch brief.") }
                Button("Suggest a follow-up") { insert("I’m waiting for Legal to approve the Atlas brief.") }
                Button("Get a project brief") { insert(Starter.brief.example) }
                Button("Check for changes") { insert("Brief me on Atlas in 10 seconds if anything changes") }
                Button("List reminders") { insert("What are my reminders?") }
            }.disabled(!store.draft.isEmpty || store.readOnly)
            if store.isConnected {
                Section("Router") {
                    if store.capabilities.contains("routines") { routines }
                    if store.capabilities.contains("memory") { memory }
                    if store.effectiveProvider != "local" {
                        Button("Ask the model for a draft") { insert("Draft a short launch date check-in for Maya.") }
                    }
                    Button("What can you do?") { insert("What can you do?") }
                    Button("Delegate a brief") { insert("Prepare a brief on Atlas") }
                    Button("Check delegated work") { insert("What are you working on?") }
                    Menu("Sources") {
                        Button("Check sources") { insert("What are you watching?") }
                        if store.capabilities.contains("thresholds") {
                            Button("Set a watched file price alert") { insert("Alert me when Atlas is below $1,800.") }
                            Button("List price alerts") { insert("What are my price alerts?") }
                        }
                        ForEach(store.sources, id: \.self) { id in
                            Button("Watch \(id) · Read only") { insert("Watch \(id)") }
                        }
                    }
                }.disabled(!store.draft.isEmpty || store.readOnly)
            }
            if !store.computers.isEmpty {
                Button { store.openComputers(for: bot.id) } label: {
                    Label("Remote computer…", systemImage: "desktopcomputer")
                }
                .disabled(store.transmitting || store.syncIssue != nil)
            }
            if !store.taskCards.isEmpty {
                Menu("Jump to task") {
                    ForEach(store.taskCards) { item in
                        Button { store.showTask(item) } label: {
                            Text(verbatim: item.label + " · " + String((item.card?.subject ?? item.card?.instruction ?? "").prefix(42)))
                        }
                    }
                }
            }
            if !store.pendingReminders.isEmpty {
                Section("Jump to reminder") {
                    ForEach(store.pendingReminders) { item in
                        Button { store.showReminder(item) } label: {
                            Text(verbatim: (item.isBrief ? "Brief · " : "") + item.title)
                            if let due = item.due { Text(due.formatted(date: .abbreviated, time: .shortened)) }
                        }
                    }
                }
            }
            Divider()
            if store.models != nil {
                Button("Models & usage…") {
                    store.modelOptionsOpen = true
                    store.connectionOpen = true
                }
            }
            Button(store.isConnected ? "Router connection…" : "Connect to Router…") { store.connectionOpen = true }
        } label: {
            Image(systemName: store.pendingReminders.isEmpty ? "clock" : "clock.fill")
                .font(.system(size: 18))
                #if os(iOS)
                .frame(width: 44, height: 44)
                #else
                .frame(width: 36, height: 36)
                #endif
                .contentShape(Rectangle())
        }
        .menuStyle(.button).interactive(.icon)
        #if os(macOS)
        .menuIndicator(.hidden)
        #endif
        .foregroundStyle(store.pendingReminders.isEmpty ? Color.muted : Color.brand)
        .accessibilityLabel("Reminders, briefs and Router connection")
        .help(store.isConnected ? "Reminders, routines, memory and Router connection" : "Reminders and briefs")
    }

    @ViewBuilder private var connectionStatus: some View {
        if store.syncIssue != nil {
            HStack(spacing: 8) {
                Label("Reconnecting. Drafts stay on this device.", systemImage: "wifi.exclamationmark")
                    .foregroundStyle(Color.caution)
                Spacer(minLength: 0)
                Button("Try now") { Task { await store.refreshRouter() } }
                    .disabled(store.transmitting)
            }
        } else if store.readOnly {
            Label("This device has read-only access.", systemImage: "lock")
                .foregroundStyle(Color.muted)
        } else if store.unconfirmedProvider != nil && !store.transmitting {
            Label(store.retryNeedsEdit
                  ? "Replies changed. Edit your draft or restore the previous model before sending."
                  : "Delivery unconfirmed. Send this draft again to retry the same request.",
                  systemImage: "exclamationmark.circle")
                .foregroundStyle(Color.caution)
        }
    }

    private func send() {
        store.send(to: bot.id)
        writing = true
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 6) {
                shortcuts
                if store.supportsProjects && store.projects.isEmpty && !store.readOnly {
                    IconButton("folder.badge.plus", store.usesChineseForProjects ? "跟进项目" : "Start a project") {
                        store.openProjects(.create, in: bot.id)
                    }
                    .foregroundStyle(Color.brand)
                }
                if store.canProposeTask {
                    IconButton("arrow.up.forward.square", "Delegate a task") {
                        store.openTask(.compose(bot.id))
                    }
                    .foregroundStyle(Color.brand)
                    .disabled(store.transmitting || store.syncIssue != nil)
                }
                TextField("Message \(bot.name)…", text: draft,
                          prompt: Text("Message \(bot.name)…").foregroundColor(.muted), axis: .vertical)
                    .font(.messageBody).textFieldStyle(.plain).lineLimit(1...6)
                    .focused($writing).padding(.vertical, 9)
                    #if os(iOS)
                    .frame(minHeight: 44)
                    #endif
                    .disabled(store.readOnly)
                    #if os(macOS)
                    .onChange(of: store.findRequest) { _, request in
                        guard store.current.id == bot.id else { return }
                        if request != nil {
                            writing = false
                            receivedFocus = false
                        } else if store.nameEditor == nil {
                            writing = true
                        }
                    }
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
                    Image(systemName: store.transmitting ? "ellipsis" : "arrow.up").font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(store.canSend ? Color.onAction : Color.muted)
                        .frame(width: 36, height: 36)
                        .background(store.canSend ? Color.action : Color.surface,
                                    in: RoundedRectangle(cornerRadius: Corner.row, style: .continuous))
                        #if os(iOS)
                        .padding(4).contentShape(Rectangle())
                        #endif
                }.interactive(.send).disabled(!store.canSend).accessibilityLabel("Send message")
                    .help("Send message")
            }
            #if os(macOS)
            .padding(10)
            #else
            .padding(4)
            #endif
            .background {
                RoundedRectangle(cornerRadius: Corner.composer, style: .continuous).fill(Color.raised)
                    .shadow(color: .black.opacity(0.07), radius: 10, y: 3)
            }
            .overlay(RoundedRectangle(cornerRadius: Corner.composer, style: .continuous).strokeBorder(Color.edge))
            .fieldOutline($writing, radius: Corner.composer, invalid: store.draftOverflow > 0)
            connectionStatus.font(.callout).padding(.horizontal, 12)
            if store.draftOverflow > 0 {
                Text("\(store.draftOverflow) over the \(BotArchive.messageLimitUTF16) limit. Shorten to send.")
                    .font(.callout).foregroundStyle(Color.danger).padding(.horizontal, 12)
            }
        }
    }
}
