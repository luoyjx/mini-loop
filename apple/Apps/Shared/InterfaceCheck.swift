#if os(macOS) && DEBUG
import AppKit
import ProactiveDomain

// Launch a debug build with --ui-check. The app uses a temporary workspace.
@MainActor
func runInterfaceCheck(_ space: BotStore) {
    Task {
        let fm = FileManager.default
        let destination = fm.temporaryDirectory.appendingPathComponent("Proactive-Check-\(UUID().uuidString)")
        do {
            try fm.createDirectory(at: destination, withIntermediateDirectories: true)
            print("Screenshots: \(destination.path)")
            try await Task.sleep(for: .milliseconds(800))
            guard let main = NSApp.windows.first(where: { $0.isVisible && $0.canBecomeMain }) else {
                throw CocoaError(.fileReadUnknown)
            }
            main.setContentSize(NSSize(width: 1280, height: 820))
            @MainActor func capture(_ name: String, sheet: Bool = false) async throws {
                try await Task.sleep(for: .milliseconds(480))
                let window = sheet ? main.attachedSheet : main
                guard let view = window?.contentView, let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)
                else { throw CocoaError(.fileReadUnknown) }
                view.cacheDisplay(in: view.bounds, to: bitmap)
                try bitmap.representation(using: .png, properties: [:])?.write(to: destination.appendingPathComponent(name + ".png"))
                print("Captured \(name)")
            }
            guard space.current.id == Bot.originalID, space.bots.count == 1 else { throw BotError.missing }
            try await capture("welcome")
            if CommandLine.arguments.contains("--projects-only") {
                try await checkProjectContinuity(space, capture: capture)
                exit(EXIT_SUCCESS)
            }
            space.nameEditor = .create
            try await capture("create", sheet: true)
            space.nameEditor = nil
            try await Task.sleep(for: .milliseconds(380))
            @MainActor func say(_ message: String) {
                space.updateDraft(message, for: space.current.id)
                space.send(to: space.current.id)
                precondition(space.draft.isEmpty)
            }
            say("Remember that the team meets on Wednesdays.")
            let original = space.current.id
            space.updateDraft("Ask Jordan about the agenda", for: original)
            try space.create("Product launch")
            let launch = space.current.id
            precondition(space.draft.isEmpty && space.messages.isEmpty)
            try await capture("new-bot")
            say("Remember that the release date is October 14.")
            say("Remember that Maya owns the launch notes.")
            say("What do you remember?")
            guard let answer = space.messages.last?.text, answer.contains("October 14"), answer.contains("Maya"),
                  !answer.contains("Wednesdays") else { throw BotError.storage }
            say("Actually, the release date is October 21.")
            say("What do you remember?")
            try await capture("corrected")
            guard space.messages.last?.text == "• the release date is October 21.\n• Maya owns the launch notes."
            else { throw BotError.storage }
            print("PASS: updated date in the same conversation")
            say("Who owns the launch notes?")
            guard let originalOwner = space.messages.last, originalOwner.text == "Maya owns the launch notes.",
                  originalOwner.source?.text == "Remember that Maya owns the launch notes." else { throw BotError.storage }
            say("Actually, Jordan Lee owns the launch notes.")
            say("Who’s responsible for the launch notes?")
            guard let newOwner = space.messages.last, newOwner.text == "Jordan Lee owns the launch notes.",
                  newOwner.source?.text == "Actually, Jordan Lee owns the launch notes." else { throw BotError.storage }
            space.toggleSource(for: newOwner)
            try await capture("owner")
            space.toggleSource(for: newOwner)
            print("PASS: project owner handoff with original and current sources")
            let paragraph = "Please verify the timeline with Engineering and confirm the rollout plan with Customer Success. Check that the help center and status page links still work.\n"
            let brief = "Review the launch brief and draft a concise update for our U.S. sales team.\n"
            let tail = "\nImportant: Keep this internal until Maya signs off."
            let longDraft = String((brief + String(repeating: paragraph, count: 30)).prefix(4000)) + tail
            let priorMessages = space.messages
            space.updateDraft(longDraft, for: launch)
            precondition(!space.canSend)
            space.send(to: launch)
            precondition(space.messages == priorMessages && space.draft == longDraft)
            try await capture("draft-limit")
            precondition(space.draftOverflow == tail.utf16.count)
            let editor = NSTextView()
            editor.setMarkedText("mei", selectedRange: NSRange(location: 3, length: 0),
                                 replacementRange: NSRange(location: NSNotFound, length: 0))
            precondition(editor.hasMarkedText() && !composerAcceptsReturn(editor, modifiers: []))
            resumeDraft(editor.string, in: editor)
            precondition(editor.hasMarkedText())
            editor.unmarkText()
            precondition(composerAcceptsReturn(editor, modifiers: []))
            precondition(!composerAcceptsReturn(editor, modifiers: .shift))
            let restoredDraft = "Review the Atlas plan 📅"
            editor.string = restoredDraft
            editor.setSelectedRange(NSRange(location: 7, length: 3))
            resumeDraft(restoredDraft, in: editor)
            precondition(editor.selectedRange() == NSRange(location: 7, length: 3))
            editor.selectAll(nil)
            resumeDraft(restoredDraft, in: editor)
            editor.insertText(" tomorrow", replacementRange: NSRange(location: NSNotFound, length: 0))
            precondition(editor.string == restoredDraft + " tomorrow")
            print("PASS: restored draft accepts a suffix, partial selection and marked text preserved")
            print("PASS: full oversized draft, blocked send, marked text and Shift-Return")
            space.updateDraft("Can we move the date?", for: launch)
            try await capture("bots")
            let before = space.messages
            let order = space.bots.map(\.id)
            space.nameEditor = BotNameEditor(bot: space.current)
            try await capture("rename", sheet: true)
            try space.rename(launch, to: "October launch")
            precondition(space.current.id == launch && space.current.name == "October launch")
            precondition(space.messages == before && space.bots.map(\.id) == order && space.draft == "Can we move the date?")
            try await capture("renamed")
            try space.create("Hiring")
            let hiring = space.current.id
            say("What do you remember?")
            guard space.messages.last?.text.contains("haven’t") == true else { throw BotError.storage }
            @MainActor func switchTo(_ id: String) throws {
                guard let target = space.bots.first(where: { $0.id == id }) else { throw BotError.missing }
                space.open(target)
            }
            try switchTo(original)
            precondition(space.draft == "Ask Jordan about the agenda")
            say("What do you remember?")
            precondition(space.messages.last?.text.contains("Wednesdays") == true)
            try switchTo(launch)
            space.updateDraft("stale input", for: original)
            precondition(space.draft == "Can we move the date?")
            main.setContentSize(NSSize(width: 710, height: 510))
            try await capture("compact")
            main.setContentSize(NSSize(width: 1060, height: 730))
            main.appearance = NSAppearance(named: .darkAqua)
            try await capture("dark")
            main.appearance = NSAppearance(named: .aqua)
            try switchTo(hiring)
            for index in 1...47 { say("Hiring note \(index)") }
            try switchTo(launch)
            try switchTo(hiring)
            precondition(space.hasEarlier && space.messages.count == 60)
            try await capture("long")
            guard space.readingPosition(for: hiring) == nil else { throw BotError.storage }
            try switchTo(launch)
            for index in 1...32 { say("Launch checklist item \(index)") }
            say("Who’s reviewing the launch notes?")
            say("What’s the release date?")
            space.updateDraft("Can we move the date?", for: launch)
            try switchTo(hiring)
            try switchTo(launch)
            guard space.hasEarlier, space.messages.count == 60 else { throw BotError.storage }
            try await capture("date-answer")
            guard let reply = space.messages.last, reply.text == "The release date is October 21.",
                  let source = reply.source, source.text == "Actually, the release date is October 21.",
                  !space.messages.contains(where: { $0.id == source.id }) else { throw BotError.storage }
            let lines = space.messages
            space.toggleSource(for: reply)
            try await capture("source")
            guard space.expandedSourceID == reply.id, space.messages == lines,
                  space.draft == "Can we move the date?" else { throw BotError.storage }
            space.toggleSource(for: reply)
            precondition(space.expandedSourceID == nil)
            space.toggleSource(for: reply)
            try switchTo(hiring)
            space.toggleSource(for: reply)
            precondition(space.expandedSourceID == nil)
            print("PASS: date source beyond the current page, unchanged draft, stale toggle rejected")
            try await Task.sleep(for: .milliseconds(380))
            @MainActor func transcript(_ view: NSView) -> NSScrollView? {
                if let scroll = view as? NSScrollView, scroll.bounds.width > 400,
                   scroll.documentView?.bounds.height ?? 0 > scroll.bounds.height * 2 { return scroll }
                for child in view.subviews {
                    if let scroll = transcript(child) { return scroll }
                }
                return nil
            }
            @MainActor func inspectReading(_ phase: String, move: Bool = false) async throws {
                guard let content = main.contentView, let view = transcript(content) else { throw BotError.storage }
                if move {
                    // Move a screen at a time so lazy rows can settle.
                    for _ in 0..<4 {
                        let y = view.documentVisibleRect.minY - view.bounds.height * 0.8
                        view.contentView.scroll(to: NSPoint(x: 0, y: y))
                        view.reflectScrolledClipView(view.contentView)
                        try await Task.sleep(for: .milliseconds(160))
                    }
                }
                try await capture(phase)
                print("Reading \(phase): \(view.documentVisibleRect) extent \(view.documentView?.bounds.height ?? 0) at \(space.readingPosition(for: hiring) ?? -1)")
            }
            try await inspectReading("reading", move: true)
            guard let anchor = space.readingPosition(for: hiring) else { throw BotError.missing }
            main.setContentSize(NSSize(width: 910, height: 600))
            try await inspectReading("resized")
            guard space.readingPosition(for: hiring) == anchor else { throw BotError.storage }
            try switchTo(launch)
            space.markReading(nil, for: hiring) // A late callback from the previous chat.
            guard space.readingPosition(for: launch) == nil, space.readingPosition(for: hiring) == anchor
            else { throw BotError.storage }
            try await Task.sleep(for: .milliseconds(290))
            try switchTo(hiring)
            try await Task.sleep(for: .milliseconds(290))
            try await inspectReading("resumed")
            guard space.readingPosition(for: hiring) == anchor else { throw BotError.storage }
            main.setContentSize(NSSize(width: 1060, height: 730))
            space.loadEarlier()
            space.loadLater()
            precondition(!space.hasEarlier && space.messages.count == 96 && space.messages.allSatisfy { $0.botID == hiring })
            try space.rename(hiring, to: "Hiring plan")
            precondition(!space.hasEarlier && space.messages.count == 96)
            try await Task.sleep(for: .milliseconds(400))
            let old = space.messages[10].id
            let hiringHistory = space.messages
            space.markReading(old, for: hiring)
            try switchTo(launch)
            try await Task.sleep(for: .milliseconds(290))
            try switchTo(hiring)
            try await capture("old-page")
            guard !space.hasEarlier, space.hasLater, space.messages == Array(hiringHistory.prefix(41)),
                  space.readingPosition(for: hiring) == old else {
                throw BotError.storage
            }
            say("Thanks")
            try await capture("sent")
            print("Tail after sending: \(space.messages.count) rows, earlier \(space.hasEarlier), later \(space.hasLater), anchor \(space.readingPosition(for: hiring) ?? -1)")
            if let content = main.contentView, let scroll = transcript(content), let document = scroll.documentView {
                print("Tail gap: \(document.bounds.maxY - scroll.documentVisibleRect.maxY)")
            }
            guard space.hasEarlier, !space.hasLater, space.messages.count == 60,
                  space.messages.dropLast(2).elementsEqual(hiringHistory.suffix(58)),
                  space.readingPosition(for: hiring) == nil, let content = main.contentView,
                  let scroll = transcript(content), let document = scroll.documentView,
                  document.bounds.maxY - scroll.documentVisibleRect.maxY <= 2 else { throw BotError.storage }
            print("PASS: reading position across resize, switch, older page and send")
            // Switch away before the jump animation finishes. A transient
            // visible row must never replace the cleared reading position.
            space.markReading(old, for: hiring)
            try switchTo(launch)
            try await Task.sleep(for: .milliseconds(300))
            try switchTo(hiring)
            try await Task.sleep(for: .milliseconds(350))
            guard space.hasLater else { throw BotError.storage }
            say("Thanks again!")
            try await Task.sleep(for: .milliseconds(50))
            try switchTo(launch)
            try await Task.sleep(for: .milliseconds(300))
            try switchTo(hiring)
            try await Task.sleep(for: .milliseconds(300))
            print("Rapid switch after sending: anchor \(space.readingPosition(for: hiring) ?? -1)")
            guard !space.hasLater, space.readingPosition(for: hiring) == nil,
                  space.messages.dropLast().last?.text == "Thanks again!" else { throw BotError.storage }
            do {
                try space.rename(launch, to: "Wrong bot")
                throw BotError.storage
            } catch BotError.missing {}
            try switchTo(launch)
            precondition(space.current.name == "October launch")
            print("PASS: rename in place, stale rename rejected, creation, drafts, isolated recall, stale composer and paginated history")
            if CommandLine.arguments.contains("--phone-preview") {
                space.preview.start()
                space.previewOpen = true
                try await Task.sleep(for: .milliseconds(900))
                try await capture("phone", sheet: true)
                guard let address = space.preview.url else {
                    print(space.preview.error ?? "No LAN listener")
                    throw CocoaError(.fileReadUnknown)
                }
                print("Preview URL \(address)")
                let config = URLSessionConfiguration.ephemeral
                config.timeoutIntervalForRequest = 4
                let http = URLSession(configuration: config)
                let (data, _) = try await http.data(from: address)
                precondition(String(decoding: data, as: UTF8.self).contains("Proactive"))
                let (_, unavailable) = try await http.data(from: address.deletingLastPathComponent().appendingPathComponent(BotArchive.filename))
                precondition((unavailable as? HTTPURLResponse)?.statusCode == 404)
                let base = address.deletingLastPathComponent()
                let bundled = Bundle.main.resourceURL!.appendingPathComponent("Phone")
                let names = try fm.contentsOfDirectory(atPath: bundled.path)
                precondition(names.count == 8 && names.contains("phone-projects.js"))
                for name in names {
                    let expected = try Data(contentsOf: bundled.appendingPathComponent(name))
                    let (loaded, response) = try await http.data(from: base.appendingPathComponent(name))
                    precondition((response as? HTTPURLResponse)?.statusCode == 200 && loaded == expected)
                }
                var request = URLRequest(url: address)
                request.httpMethod = "POST"
                let (_, refused) = try await http.data(for: request)
                precondition((refused as? HTTPURLResponse)?.statusCode == 405)
                space.preview.stop()
                try await capture("offline", sheet: true)
                print("PASS: loopback preview, 8 static assets, POST rejection and private snapshot exclusion")
            }
            space.previewOpen = false
            try await Task.sleep(for: .milliseconds(350))
            let folder = destination.appendingPathComponent("restore")
            let local = try BotStore(directory: folder)
            try local.create("Private notes")
            local.updateDraft("Keep for later", for: local.current.id)
            try local.rename(local.current.id, to: "Personal notes")
            let reopened = try BotStore(directory: folder)
            precondition(reopened.current.name == "Personal notes")
            precondition(reopened.current.id == local.current.id && reopened.draft == "Keep for later")
            print("PASS: selection and draft recovery")
            // Keep this independent of the visible window and the user's real archive.
            let project = reopened.current.id
            var all: [BotMessage] = []
            for i in 1...72 {
                reopened.updateDraft("Launch review \(i)", for: project)
                reopened.send(to: project)
                all += reopened.messages.suffix(2)
            }
            guard all.count == 144, reopened.hasEarlier, !reopened.hasLater,
                  reopened.messages.elementsEqual(all.suffix(60)) else { throw BotError.storage }
            let note = all[10].id
            reopened.updateDraft("Check the estimate with Maya before Friday", for: project)
            reopened.markReading(note, for: project)
            try reopened.create("Hiring")
            let hiringID = reopened.current.id
            reopened.markReading(nil, for: project) // Late callback after switching.
            guard let launchBot = reopened.bots.first(where: { $0.id == project }) else { throw BotError.missing }
            reopened.open(launchBot)
            let restored = try BotStore(directory: folder)
            guard restored.messages == Array(all.prefix(41)), !restored.hasEarlier, restored.hasLater,
                  restored.readingPosition(for: project) == note,
                  restored.readingPosition(for: hiringID) == nil,
                  restored.draft == reopened.draft,
                  restored.sourceVisit == nil, restored.expandedSourceID == nil else { throw BotError.storage }
            restored.markReading(all[39].id, for: project)
            restored.markReading(all[40].id, for: project)
            try await Task.sleep(for: .milliseconds(350))
            let settled = try BotStore(directory: folder)
            guard settled.messages == Array(all[11...70]), settled.hasEarlier, settled.hasLater,
                  settled.readingPosition(for: project) == all[40].id else { throw BotError.storage }
            settled.loadEarlier()
            guard !settled.hasEarlier, settled.messages == Array(all.prefix(71)) else { throw BotError.storage }
            settled.loadLater()
            guard settled.hasLater, settled.messages == Array(all.prefix(131)),
                  settled.latestRequest == nil else { throw BotError.storage }
            settled.loadLater()
            guard !settled.hasLater, settled.messages == all else { throw BotError.storage }
            settled.jumpToLatest()
            guard settled.hasEarlier, !settled.hasLater, settled.messages.elementsEqual(all.suffix(60)),
                  settled.draft == restored.draft, settled.readingPosition(for: project) == nil else {
                throw BotError.storage
            }
            restored.jumpToLatest()
            guard !restored.hasLater, restored.messages == Array(all.suffix(60)),
                  restored.latestRequest != nil else { throw BotError.storage }
            let latest = try BotStore(directory: folder)
            guard latest.messages.count == 60, latest.readingPosition(for: project) == nil,
                  latest.draft == restored.draft else { throw BotError.storage }
            latest.markReading(latest.messages[2].id, for: project)
            latest.flushReadingPosition()
            latest.markReading(latest.messages[3].id, for: project)
            latest.send(to: project)
            try await Task.sleep(for: .milliseconds(300))
            let sent = try BotStore(directory: folder)
            guard sent.readingPosition(for: project) == nil, sent.draft.isEmpty,
                  sent.messages.last?.id == latest.messages.last?.id else { throw BotError.storage }
            print("PASS: bounded reading window, both paging directions, switch, debounce, jump and send")
            main.setContentSize(NSSize(width: 1160, height: 820))
            try space.create("Client strategy")
            let client = space.current.id
            let briefNote = "Remember that Atlas wants a one-page brief."
            let dateNote = "Remember that the Atlas review date is May 8."
            let handoff = "Actually, Jordan Lee owns Atlas."
            say(briefNote)
            say("Remember that Maya owns Atlas.")
            say(dateNote)
            say("Remember that AtlasX is on hold.")
            say(handoff)
            for index in 1...32 { say("Prep item \(index)") }
            say("Thanks!")
            say("What do you remember about Atlas?")
            space.updateDraft("Draft the brief for Jordan", for: client)
            try switchTo(original)
            try switchTo(client)
            precondition(space.hasEarlier && space.messages.count == 60)
            try await capture("recall")
            guard let result = space.messages.last, result.source == nil,
                  result.sources.map(\.text) == [handoff, dateNote, briefNote],
                  result.sources.allSatisfy({ item in !space.messages.contains(where: { $0.id == item.id }) })
            else { throw BotError.storage }
            space.toggleSource(for: result)
            try await capture("recall-sources")
            precondition(space.expandedSourceID == result.id && space.draft == "Draft the brief for Jordan")
            try switchTo(original)
            space.toggleSource(for: result)
            precondition(space.expandedSourceID == nil)
            print("PASS: three cited Atlas notes outside the loaded page, unchanged draft and stale toggle rejected")
            try space.create("Field marketing")
            let account = space.current.id
            let terms = "Remember that Atlas needs a one-page brief."
            let exception = "Keep pricing internal until Legal signs off."
            say("The customer workshop is next Thursday.")
            say(terms)
            say(exception)
            say("Jordan will bring the latest product mockups.")
            for i in 1...62 { say("Workshop follow-up \(i)") }
            say("Thanks!")
            say("What do you remember about Atlas?")
            guard let answer = space.messages.last, let cited = answer.source else { throw BotError.storage }
            say("Please use the same template as last quarter.")
            say("Thanks!")
            for i in 1...8 { say("Design review \(i)") }
            let pending = "Draft the customer brief for Jordan"
            space.updateDraft(pending, for: account)
            try switchTo(original)
            try switchTo(account)
            try await Task.sleep(for: .milliseconds(350))
            guard space.hasEarlier, space.messages.count == 60,
                  !space.messages.contains(where: { $0.id == cited.id }) else { throw BotError.storage }
            space.toggleSource(for: answer)
            try await capture("context-answer")
            space.viewInChat(cited, from: answer)
            try await capture("context-original")
            guard let visit = space.sourceVisit, visit.sourceID == cited.id, visit.answerID == answer.id,
                  space.messages.count == 33, !space.hasEarlier, space.hasLater, space.messages[2].id == cited.id,
                  space.messages[4].text == exception, space.draft == pending,
                  let firstNote = space.readingPosition(for: account), firstNote <= cited.id
            else { throw BotError.storage }
            try space.rename(account, to: "Customer workshop")
            space.backToAnswer(visit)
            try await capture("context-return")
            guard space.sourceVisit == nil, space.expandedSourceID == answer.id, space.draft == pending,
                  space.messages.count == 60, !space.hasLater, space.messages.contains(answer),
                  let firstAnswer = space.readingPosition(for: account),
                  firstAnswer <= answer.id, firstAnswer >= answer.id - 7 else { throw BotError.storage }
            // A different bot's source must never navigate this chat.
            space.viewInChat(source, from: answer)
            precondition(space.sourceVisit == nil)
            space.viewInChat(cited, from: answer)
            guard let repeated = space.sourceVisit else { throw BotError.missing }
            space.backToAnswer(visit)
            precondition(space.sourceVisit == repeated && repeated.sourceID == cited.id && space.messages.count == 33)
            space.toggleSource(for: answer) // Stale callback from the page we left.
            precondition(space.sourceVisit == repeated)
            space.backToAnswer(repeated)
            space.toggleSource(for: answer)
            space.viewInChat(cited, from: answer)
            precondition(space.sourceVisit == nil)
            space.toggleSource(for: answer)
            space.viewInChat(cited, from: answer)
            try switchTo(original)
            space.backToAnswer(visit)
            space.viewInChat(cited, from: answer)
            precondition(space.sourceVisit == nil && space.expandedSourceID == nil)
            try switchTo(account)
            precondition(space.draft == pending)
            space.jumpToLatest()
            space.toggleSource(for: answer)
            space.viewInChat(cited, from: answer)
            precondition(space.sourceVisit?.answerID == answer.id)
            say("Thanks!")
            precondition(space.sourceVisit == nil && space.expandedSourceID == nil)
            print("PASS: bounded source and answer pages, adjacent context, rename, draft, send and stale requests")

            // Exercise both edges in a real window. Move the scroll view to the
            // paging control, then invoke the same action as its button.
            main.setContentSize(NSSize(width: 1100, height: 750))
            try space.create("Release planning")
            let calendar = space.current.id
            for i in 1...130 {
                let detail = i.isMultiple(of: 4) ? " Confirm the assignment and the delivery date with the design team." : ""
                say("Review item \(i) with Maya." + detail)
            }
            let calendarDraft = "Send Jordan the revised timeline on Friday."
            space.updateDraft(calendarDraft, for: calendar)
            let recent = space.messages
            guard recent.count == 60, space.hasEarlier, !space.hasLater else { throw BotError.storage }
            try await Task.sleep(for: .milliseconds(400))
            @MainActor func scrollToEdge(earlier: Bool) async throws {
                guard let root = main.contentView, let view = transcript(root), let page = view.documentView
                else { throw BotError.storage }
                let y = earlier ? 0 : page.bounds.maxY - view.documentVisibleRect.height
                view.contentView.scroll(to: NSPoint(x: 0, y: y))
                view.reflectScrolledClipView(view.contentView)
                try await Task.sleep(for: .milliseconds(180))
            }
            for _ in 0..<2 {
                try await scrollToEdge(earlier: true)
                space.loadEarlier()
                try await Task.sleep(for: .milliseconds(320))
            }
            guard space.messages.count == 180, let firstEdge = space.messages.first?.id else { throw BotError.storage }
            try await scrollToEdge(earlier: true)
            space.loadEarlier()
            try await capture("window-earlier")
            print("Earlier boundary \(firstEdge), first visible \(space.readingPosition(for: calendar) ?? -1)")
            guard space.hasEarlier, space.hasLater, space.messages.count == 180,
                  space.messages[60].id == firstEdge, let firstRow = space.readingPosition(for: calendar),
                  firstRow <= firstEdge, firstRow >= firstEdge - 15,
                  let lastEdge = space.messages.last?.id else { throw BotError.storage }
            try await scrollToEdge(earlier: false)
            space.loadLater()
            try await capture("window-later")
            print("Later boundary \(lastEdge), first visible \(space.readingPosition(for: calendar) ?? -1)")
            guard space.hasEarlier, !space.hasLater, space.messages.count == 180,
                  space.messages[119].id == lastEdge, space.messages.suffix(60).elementsEqual(recent),
                  let top = space.readingPosition(for: calendar), abs(top - lastEdge) <= 1 else { throw BotError.storage }
            space.jumpToLatest()
            try await capture("window-jump")
            guard space.messages == recent, space.hasEarlier, !space.hasLater, space.draft == calendarDraft,
                  space.readingPosition(for: calendar) == nil, let root = main.contentView,
                  let finalScroll = transcript(root), let finalPage = finalScroll.documentView,
                  finalPage.bounds.maxY - finalScroll.documentVisibleRect.maxY <= 2 else { throw BotError.storage }
            print("PASS: 180-row bidirectional paging, visible boundaries, jump to 60 rows and preserved draft")
            let shortcut = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [.command],
                                             timestamp: 0, windowNumber: main.windowNumber, context: nil,
                                             characters: "f", charactersIgnoringModifiers: "f", isARepeat: false, keyCode: 3)!
            guard main.performKeyEquivalent(with: shortcut), space.findRequest != nil else { throw BotError.storage }
            try await Task.sleep(for: .milliseconds(100))
            guard let searchEditor = main.firstResponder as? NSTextView, searchEditor.string.isEmpty
            else { throw BotError.storage }
            searchEditor.insertText("Review item", replacementRange: NSRange(location: NSNotFound, length: 0))
            try await Task.sleep(for: .milliseconds(60))
            guard space.findText == "Review item", space.draft == calendarDraft else { throw BotError.storage }
            space.find("review item 12", in: calendar)
            try await capture("find-recent")
            guard space.findMessage == "1 of 22", let hit = space.findSelection,
                  space.messages.first(where: { $0.id == hit })?.text.contains("Review item 129 with Maya.") == true
            else { throw BotError.storage }
            space.nextMatch(older: false)
            try await capture("find-early")
            guard space.findMessage == "22 of 22", let early = space.findSelection,
                  space.messages.first(where: { $0.id == early })?.text.hasPrefix("Review item 12 with Maya.") == true,
                  space.hasLater, space.messages.count <= 60, space.draft == calendarDraft
            else { throw BotError.storage }
            let foundPage = space.messages
            space.closeFind()
            try await capture("find-closed")
            guard let messageEditor = main.firstResponder as? NSTextView, messageEditor.string == calendarDraft,
                  messageEditor.selectedRange().length == 0, space.findSelection == nil,
                  space.messages == foundPage, space.draft == calendarDraft
            else { throw BotError.storage }
            space.openFind()
            space.find("Review item", in: calendar)
            try switchTo(original)
            try await Task.sleep(for: .milliseconds(230))
            guard space.findText.isEmpty, space.findSelection == nil, space.findRequest == nil,
                  space.current.id == original else { throw BotError.storage }
            print("PASS: scoped find, superseded query, wrap to old match, close, preserved draft and switch")
            let mixed = "MÜNCHEN 📅 München"
            guard let found = chatMatch(mixed, query: "münchen"), mixed[found] == "München" else { throw BotError.storage }
            main.setContentSize(NSSize(width: 710, height: 510))
            try space.create("Launch agenda")
            let agenda = space.current.id
            let agendaLines = (1...120).map { number -> String in
                switch number {
                case 1: return "Atlas opening remarks"
                case 84: return "ATLAS review with Maya"
                case 120: return "Atlas legal handoff"
                default: return "Agenda item \(number)"
                }
            }
            say(agendaLines.joined(separator: "\n"))
            space.updateDraft("Ask Maya for the latest agenda", for: agenda)
            try await Task.sleep(for: .milliseconds(360))
            space.openFind()
            var agendaOffsets: [CGFloat] = []
            for term in ["legal handoff", "review with Maya", "opening remarks"] {
                space.find(term, in: agenda)
                if term == "opening remarks" {
                    try await Task.sleep(for: .milliseconds(300))
                    space.nextMatch(older: true)
                }
                try await capture("agenda-" + String(term.prefix(4)))
                guard let root = main.contentView, let view = transcript(root), let page = view.documentView,
                      space.findSelection != nil, space.draft == "Ask Maya for the latest agenda" else { throw BotError.storage }
                agendaOffsets.append(view.documentVisibleRect.minY)
                if term == "legal handoff" {
                    space.closeFind()
                    try await capture("agenda-closed")
                    guard abs(agendaOffsets[0] - view.documentVisibleRect.minY) < 90 else { throw BotError.storage }
                    space.openFind()
                }
                print("Agenda \(term) y=\(view.documentVisibleRect.minY) total=\(page.bounds.height)")
            }
            guard agendaOffsets[0] > agendaOffsets[1] + 250, agendaOffsets[1] > agendaOffsets[2] + 600,
                  agendaOffsets[2] < 100 else { throw BotError.storage }
            print("PASS: Command-F, case folding, 120-line message targets and preserved reading position")
            try space.create("Atlas launch")
            let atlas = space.current.id
            say("I’m waiting for Legal to approve the Atlas brief.")
            try await capture("follow-up")
            guard let offer = space.followUps.values.first, offer.state == .offered,
                  space.pendingReminders.isEmpty else { throw BotError.storage }
            space.act(.tomorrow, on: offer)
            guard let scheduled = space.pendingReminders.first else { throw BotError.storage }
            space.act(.dismiss, on: offer) // a stale control
            guard space.pendingReminders.first == scheduled else { throw BotError.storage }
            space.act(.hour, on: scheduled)
            guard let changed = space.pendingReminders.first, changed.due != scheduled.due else { throw BotError.storage }
            try await capture("follow-moved")
            space.act(.cancel, on: changed)
            guard space.pendingReminders.isEmpty, space.followUps[offer.id]?.state == .canceled
            else { throw BotError.storage }
            main.setContentSize(NSSize(width: 1080, height: 740))
            say("Remember that Maya owns Atlas.")
            say("Remember that the Atlas review date is May 8.")
            say("Brief me on Atlas in 2 seconds")
            say("Actually, Jordan Lee owns Atlas.")
            space.updateDraft("Send the notes after the meeting", for: atlas)
            try await capture("brief-queued")
            for _ in 0..<40 where space.pendingReminders.count > 0 {
                try await Task.sleep(for: .milliseconds(100))
            }
            guard let brief = space.messages.last, brief.text.contains("Jordan Lee"),
                  !brief.text.contains("Maya"), brief.sources.count == 2,
                  let delivered = space.followUps[brief.id], delivered.state == .delivered,
                  space.draft == "Send the notes after the meeting" else { throw BotError.storage }
            try await capture("brief-due")
            space.toggleSource(for: brief)
            try await capture("brief-sources")
            space.act(.snooze, on: delivered)
            guard let snoozed = space.pendingReminders.first, snoozed.messageID == brief.id
            else { throw BotError.storage }
            space.act(.cancel, on: snoozed)
            say("Remind me in 1 second to share the launch notes.")
            try switchTo(agenda)
            space.act(.done, on: delivered)
            try await Task.sleep(for: .milliseconds(1350))
            guard space.arrived.contains(atlas), space.current.id == agenda, space.draft == "Ask Maya for the latest agenda"
            else { throw BotError.storage }
            try switchTo(atlas)
            space.catchUp()
            guard let due = space.messages.last, due.text == "Reminder: share the launch notes.",
                  let latestItem = space.followUps[due.id], latestItem.state == .delivered,
                  !space.arrived.contains(atlas), space.messages.filter({ $0.text == due.text }).count == 1
            else { throw BotError.storage }
            space.act(.done, on: latestItem)
            guard space.followUps[due.id]?.state == .done else { throw BotError.storage }
            print("PASS: local consent, cancel, latest cited brief, snooze, draft, cross-bot delivery and completion")
            say("Brief me on Atlas in 1 second if anything changes")
            let beforeCheck = space.messages
            try await Task.sleep(for: .milliseconds(1400))
            guard space.pendingReminders.isEmpty, space.messages == beforeCheck,
                  let checked = space.messages.last, space.followUps[checked.id]?.state == .unchanged
            else { throw BotError.storage }
            try await capture("follow-quiet")
            say("Brief me on Atlas in 1 second if anything changes")
            say("Actually, Casey owns Atlas.")
            space.openFind()
            space.find("Maya owns Atlas", in: atlas)
            try await Task.sleep(for: .milliseconds(1450))
            guard space.pendingReminders.isEmpty, space.hasLater, space.findSelection != nil,
                  space.findText == "Maya owns Atlas", space.messages.last?.text.contains("Got it") == true
            else { throw BotError.storage }
            space.jumpToLatest()
            guard let update = space.messages.last, update.text.contains("Casey owns Atlas."),
                  space.followUps[update.id]?.state == .delivered else { throw BotError.storage }
            print("PASS: reschedule, quiet check, change alert, search preserved while due and jump to delivery")
            space.closeFind()
            try await checkProjectContinuity(space, capture: capture)
            exit(EXIT_SUCCESS)
        } catch {
            print("Interface check failed: \(error)")
            exit(1)
        }
    }
}

@MainActor
private func checkProjectContinuity(_ space: BotStore,
                                    capture: @MainActor (String, Bool) async throws -> Void) async throws {
    try space.create("Project check-in")
    let id = space.current.id
    space.openProjects(.create, in: id)
    try await capture("project-start", true)
    space.projectSheet = nil
    try await Task.sleep(for: .milliseconds(380))
    space.updateDraft("记住：Atlas 项目在等待法务确认。", for: id)
    space.send(to: id)
    guard let request = BotProject.start(topic: "Atlas", person: "小陈", chinese: true),
          space.submitProject(request, in: id),
          let response = space.messages.last, response.sources.count == 1,
          response.text.contains("之前卡住"), !response.text.contains("法务"),
          let offer = space.followUps[response.id], offer.state == .offered,
          space.pendingReminders.isEmpty else { throw BotError.storage }
    try await capture("check-in", false)
    space.act(.dismiss, on: offer)
    guard space.pendingReminders.isEmpty,
          space.followUps[response.id]?.state == .dismissed else { throw BotError.storage }
    print("PASS: cited check-in before opt-in, dismiss without scheduling")
    guard let first = space.projects.first, first.status == "draft", !first.changed else { throw BotError.storage }
    let sent = first.command("sent")
    space.updateDraft("Keep this unsent", for: id)
    guard !space.submitProject(sent, in: id, matching: first), space.draft == "Keep this unsent" else {
        throw BotError.storage
    }
    space.updateDraft("", for: id)
    guard space.submitProject(sent, in: id, matching: first),
          let waiting = space.projects.first, waiting.status == "waiting",
          !space.submitProject(sent, in: id, matching: first),
          let another = BotProject.start(topic: "Harbor", person: "林静", chinese: true, update: "等待设计确认"),
          space.submitProject(another, in: id), space.projects.count == 2 else { throw BotError.storage }
    space.updateDraft("记住：Atlas 的排期调整到周五。", for: id)
    space.send(to: id)
    guard let changed = space.projects.first(where: { $0.id == first.id }), changed.changed else { throw BotError.storage }
    space.openProjects(.list, in: id)
    try await capture("projects", true)
    space.projectSheet = nil
    try await Task.sleep(for: .milliseconds(380))
    space.openProjects(.detail(changed), in: id)
    try await capture("project-changed", true)
    space.projectSheet = nil
    try await Task.sleep(for: .milliseconds(380))
    guard space.submitProject(changed.command("refresh"), in: id, matching: changed),
          let refreshed = space.projects.first, !refreshed.changed, refreshed.previous?.id == first.id,
          refreshed.draft.text != first.draft.text,
          let reminder = space.followUps[refreshed.id] else { throw BotError.storage }
    space.act(.hour, on: reminder)
    let progress = "法务已确认，小陈准备交接。"
    guard space.submitProject(refreshed.command("update", update: progress), in: id, matching: refreshed),
          let updated = space.projects.first, updated.progress == progress,
          updated.previous?.id == refreshed.id, updated.draft.text != refreshed.draft.text,
          !updated.draft.text.contains("法务"), space.pendingReminders.isEmpty,
          space.followUps[refreshed.id]?.state == .canceled else { throw BotError.storage }
    space.openProjects(.detail(updated), in: id)
    try await capture("project-detail", true)
    space.projectSheet = nil
    guard space.submitProject(updated.command("finish"), in: id, matching: updated),
          let done = space.projects.first, done.status == "done",
          space.submitProject(done.command("reopen"), in: id, matching: done),
          let reopened = space.projects.first, reopened.status == "draft",
          reopened.previous?.id == updated.id, space.projects.count == 2 else { throw BotError.storage }
    try space.create("Separate projects")
    guard space.projects.isEmpty, !space.submitProject(reopened.command("finish"), in: id, matching: reopened),
          let original = space.bots.first(where: { $0.id == id }) else { throw BotError.storage }
    space.open(original)
    guard space.projects.first == reopened else { throw BotError.storage }
    print("PASS: project handoff, protected composer, stale action, two projects, changed notes, revised draft, reminder cleanup, finish and reopen")
}
#endif
