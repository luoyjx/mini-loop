import Foundation
@testable import ProactiveDomain
import Testing

private func withFollowUps(_ test: (BotArchive, URL, Date) throws -> Void) throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    let morning = try #require(Calendar(identifier: .gregorian).date(from:
        DateComponents(year: 2026, month: 4, day: 15, hour: 8, minute: 30)))
    try test(BotArchive(directory: folder), folder, morning)
}

@Test func followUpsNeverReplayImportedTextOrGuessAmbiguousRequests() throws {
    try withFollowUps { archive, folder, now in
        let id = Bot.originalID
        let writer = try BotDatabase(file: folder.appendingPathComponent(BotArchive.filename))
        try writer.run("""
            INSERT INTO messages(bot,is_user,body,sent,original_stamp,note)
            VALUES (?,1,'Remind me in 1 second to call Legal',?,'Yesterday',0)
            """, [.string(id), .date(now)])
        for line in ["Remember that Remind me in 1 second to call Legal", "I'm not waiting for Legal.",
                     "I'm waiting for Legal?", "I’m waiting for Legal to not approve it.",
                     "I’m waiting for Legal. Never mind.", "I'm waiting for Legal but don't remind me.",
                     "I'm waiting for Legal\nTomorrow.", "What are my reminders?", "Brief me on Atlas"] {
            try archive.send(line, to: id, now: now)
        }
        let reopened = try BotArchive(directory: folder)
        #expect(try reopened.followUps(for: id).isEmpty)
        #expect(try reopened.nextFollowUpDate() == nil)
        #expect(try reopened.deliverDue(now: now.addingTimeInterval(3_600)).isEmpty)
        let tables = try writer.read("""
            SELECT name FROM sqlite_master WHERE name IN ('bot_follow_ups','bot_brief_sources')
            """) { $0.text(0) }
        #expect(tables.isEmpty)
    }
}

@Test func remindersValidateRangesAndRespectLocalAMAndPM() throws {
    try withFollowUps { archive, _, now in
        let id = Bot.originalID
        for invalid in ["in 0 seconds to reply", "in 366 days to reply", "in 31536001 seconds to reply",
                        "in 18446744073709551616 days to reply", "in 1.5 hours to reply",
                        "today at 8:30 AM to reply", "today at 9:60 AM to reply", "today at 13 PM to reply",
                        "tomorrow at 9 to reply", "in 5 seconds to ...", "in 1 minute to read\nand write"] {
            let response = try archive.send("Remind me \(invalid)", to: id, now: now)[1]
            #expect(response.text.hasPrefix("No reminder set. Try"))
        }
        for invalid in ["in 0 seconds", "in 366 days", "in 5", "in five minutes", "tomorrow",
                        "if anything changes", "in 1 hour if things change", "in 0 days if anything changes"] {
            let response = try archive.send("Brief me on Atlas \(invalid)", to: id, now: now)[1]
            #expect(response.text.hasPrefix("No brief scheduled. Try"))
        }
        #expect(try archive.followUps(for: id).isEmpty)
        let calendar = Calendar(identifier: .gregorian)
        let midnight = try #require(calendar.date(byAdding: .day, value: 1, to: calendar.startOfDay(for: now)))
        for (expression, due) in [
            ("in 365 days", now.addingTimeInterval(31_536_000)), ("in 1 second", now.addingTimeInterval(1)),
            ("in 60 minutes", now.addingTimeInterval(3_600)), ("in 2 hours", now.addingTimeInterval(7_200)),
            ("today at 9 AM", now.addingTimeInterval(1_800)), ("today at 12 PM", now.addingTimeInterval(12_600)),
            ("tomorrow at 12 AM", midnight), ("tomorrow at 9:30 pm", midnight.addingTimeInterval(77_400))
        ] {
            let response = try archive.send("Remind me \(expression) to check the draft", to: id, now: now)[1]
            #expect(response.text.contains("this chat"))
            #expect(response.text.contains("reopen"))
            let saved = try archive.followUps(for: id).first { $0.messageID == response.id }
            #expect(saved?.due == due)
            #expect(saved?.title == "check the draft")
        }
        #expect(try archive.nextFollowUpDate() == now.addingTimeInterval(1))
    }
}

@Test func offeredFollowUpsRequireConsentAndRejectStaleOrInvalidActions() throws {
    try withFollowUps { archive, folder, now in
        let id = Bot.originalID
        let offer = try archive.send("I'm waiting for Legal to approve the Atlas brief.", to: id, now: now)
        #expect(offer[1].text == "Want me to remind you to follow up?")
        let original = try #require(archive.followUps(for: id).first)
        #expect(original.state == .offered)
        #expect(original.messageID == offer[1].id)
        #expect(original.due == nil)
        #expect(try archive.deliverDue(now: now.addingTimeInterval(86_400)).isEmpty)
        let peer = try BotArchive(directory: folder)
        #expect(throws: BotFollowUp.ActionError.stale) { try peer.act(on: original, action: .snooze, now: now) }
        let scheduled = try archive.act(on: original, action: .hour, now: now)
        #expect(scheduled.due == now.addingTimeInterval(3_600))
        #expect(throws: BotFollowUp.ActionError.stale) { try peer.act(on: original, action: .dismiss, now: now) }
        #expect(try peer.act(on: scheduled, action: .cancel, now: now).state == .canceled)
        #expect(try archive.messages(for: id).suffix(2) == offer[...])
        #expect(try archive.nextFollowUpDate() == nil)
        try archive.send("I’m waiting for Finance.", to: id, now: now)
        let next = try #require(archive.followUps(for: id).first { $0.state == .offered })
        let tomorrow = try archive.act(on: next, action: .tomorrow, now: now)
        #expect(tomorrow.due == now.addingTimeInterval(86_400 + 1_800))
        try archive.send("I'm waiting for Comms.", to: id, now: now)
        let third = try #require(archive.followUps(for: id).first { $0.state == .offered })
        #expect(try archive.act(on: third, action: .dismiss, now: now).state == .dismissed)
        #expect(try peer.deliverDue(now: now.addingTimeInterval(172_800)).map(\.text) == ["Reminder: Follow up with Finance"])
    }
}

@Test func dueRemindersRespectBotScopeFocusDraftAndPositionAcrossReopenAndSnooze() throws {
    try withFollowUps { archive, folder, now in
        let a = Bot.originalID
        let b = try archive.create(named: "Finance")
        try archive.send("Remind me in 1 hour to plan", to: a, now: now)
        let line = try archive.send("Remind me in 5 seconds to call Legal", to: a, now: now)
        try archive.send("Remind me in 5 seconds to send quotes", to: b, now: now)
        let pending = try archive.send("What are my reminders?", to: a, now: now)[1]
        let rows = pending.text.components(separatedBy: "\n")
        try #require(rows.count == 2)
        #expect(rows.first?.hasSuffix("call Legal") == true)
        #expect(rows.last?.hasSuffix("plan") == true)
        #expect(try archive.followUps(for: a).map(\.title) == ["call Legal", "plan"])
        let scheduled = try #require(archive.followUps(for: a).first)
        try archive.rename(a, to: "Contracts")
        try archive.saveDraft("In progress", for: a)
        try archive.saveReadingPosition(line[0].id, for: a)
        #expect(try archive.deliverDue(now: now.addingTimeInterval(4)).isEmpty)
        let reopened = try BotArchive(directory: folder)
        let wake = now.addingTimeInterval(20)
        let delivered = try reopened.deliverDue(now: wake)
        #expect(delivered.map(\.botID) == [a, b])
        #expect(delivered.map(\.text) == ["Reminder: call Legal", "Reminder: send quotes"])
        #expect(try archive.deliverDue(now: wake).isEmpty)
        #expect(try archive.bots().first { $0.id == a }?.draft == "In progress")
        #expect(try archive.readingPositions() == [a: line[0].id])
        #expect(try archive.selectedID() == b)
        let current = try #require(archive.followUps(for: a).first)
        #expect(current.id == scheduled.id)
        #expect(current.messageID == delivered.first?.id)
        #expect(current.messageID != scheduled.messageID)
        #expect(throws: BotFollowUp.ActionError.stale) { try archive.act(on: scheduled, action: .cancel, now: wake) }
        let snoozed = try reopened.act(on: current, action: .snooze, now: wake)
        #expect(snoozed.state == .scheduled)
        #expect(snoozed.due == wake.addingTimeInterval(900))
        #expect(try archive.deliverDue(now: wake.addingTimeInterval(899)).isEmpty)
        let again = try archive.deliverDue(now: wake.addingTimeInterval(900))
        #expect(again.map(\.text) == ["Reminder: call Legal"])
        let replacement = try #require(archive.followUps(for: a).first)
        #expect(replacement.messageID == again.first?.id)
        #expect(throws: BotFollowUp.ActionError.stale) { try archive.act(on: current, action: .done, now: wake) }
        #expect(try archive.act(on: replacement, action: .done, now: wake).state == .done)
        #expect(try reopened.nextFollowUpDate() == now.addingTimeInterval(3_600))
        #expect(try reopened.send("List reminders", to: b, now: wake)[1].text == "No reminders scheduled in this chat.")
    }
}

@Test func briefsReadCurrentBotNotesAtDeliveryAndKeepEachHistoricalCitation() throws {
    try withFollowUps { archive, folder, now in
        let a = Bot.originalID
        let b = try archive.create(named: "Elsewhere")
        try archive.send("Remember that Casey owns Atlas.", to: b, now: now)
        try archive.send("Remember that AtlasX is paused.", to: a, now: now)
        let missing = try archive.send("Brief me on Atlas", to: a, now: now)[1]
        #expect(missing.text.contains("don’t have any saved notes"))
        #expect(missing.sources.isEmpty)
        let owner = try archive.send("Remember that Maya owns Atlas.", to: a, now: now)[0]
        let immediate = try archive.send("Brief me on Atlas.", to: a, now: now)[1]
        #expect(immediate.source?.id == owner.id)
        let confirmation = try archive.send("Brief me on Atlas in 5 seconds", to: a, now: now)[1]
        #expect(confirmation.sources.isEmpty)
        let scheduled = try #require(archive.followUps(for: a).first)
        #expect(scheduled.isBrief && scheduled.title == "Atlas")
        #expect(scheduled.messageID == confirmation.id)
        try archive.send("Remember that Atlas is internal.", to: a, now: now)
        let date = try archive.send("Remember that the Atlas date is June 12.", to: a, now: now)[0]
        let color = try archive.send("Remember that Atlas uses blue.", to: a, now: now)[0]
        let update = try archive.send("Actually, Jordan owns Atlas.", to: a, now: now)[0]
        let due = now.addingTimeInterval(5)
        let delivered = try #require(archive.deliverDue(now: due).first)
        #expect(delivered.sources.map(\.id) == [update.id, color.id, date.id])
        #expect(delivered.text.contains("Jordan owns Atlas."))
        #expect(!delivered.text.contains("Maya"))
        #expect(!delivered.text.contains("Casey"))
        let item = try #require(archive.followUps(for: a).first)
        try archive.act(on: item, action: .snooze, now: due)
        let change = try archive.send("Correction: Ari now owns Atlas.", to: a, now: due)[0]
        let next = try #require(archive.deliverDue(now: due.addingTimeInterval(900)).first)
        #expect(next.sources.map(\.id) == [change.id, color.id, date.id])
        let reopened = try BotArchive(directory: folder)
        for answer in [missing, immediate, delivered, next] {
            let page = try reopened.messagePage(for: a, around: answer.id, limit: 1)
            #expect(page.lines == [answer])
            #expect(try reopened.messages(for: a, after: answer.id - 1, limit: 1) == [answer])
        }
        #expect(try reopened.followUps(for: a).first?.messageID == next.id)
        #expect(try reopened.followUps(for: b).isEmpty)
    }
}

@Test func simultaneousBriefsShareOnlyTheCurrentBotsNotesAndKeepDueOrder() throws {
    try withFollowUps { archive, folder, now in
        let a = Bot.originalID
        let b = try archive.create(named: "Marketing")
        let first = try archive.send("Remember that Maya owns Atlas.", to: a, now: now)[0]
        let other = try archive.send("Remember that Jordan owns Atlas.", to: b, now: now)[0]
        let release = try archive.send("Remember that Ari owns Orion.", to: a, now: now)[0]
        try archive.send("Brief me on Orion in 5 seconds", to: a, now: now)
        try archive.send("Brief me on Atlas in 1 second", to: a, now: now)
        try archive.send("Brief me on Atlas in 2 seconds", to: b, now: now)
        try archive.send("Brief me on Orion in 6 seconds", to: b, now: now)
        let reopened = try BotArchive(directory: folder)
        let batch = try reopened.deliverDue(now: now.addingTimeInterval(10))
        #expect(batch.map(\.botID) == [a, b, a, b])
        #expect(batch.compactMap { $0.source?.id } == [first.id, other.id, release.id])
        #expect(batch.last?.text.contains("don’t have any saved notes") == true)
        #expect(try archive.messages(for: a, limit: 2) == batch.filter { $0.botID == a })
        #expect(try archive.messages(for: b, limit: 2) == batch.filter { $0.botID == b })
    }
}

@Test func unchangedBriefStaysSilentAcrossBotsAndDoesNotBumpActivity() throws {
    try withFollowUps { archive, folder, now in
        let a = Bot.originalID
        let b = try archive.create(named: "Finance")
        try archive.send("Remember that Maya owns Atlas.", to: a, now: now)
        let command = "Brief me on Atlas in 10 minutes if anything changes."
        let turn = try archive.send(command, to: a, now: now)
        #expect(turn[1].text.contains("the latest Atlas notes in this chat"))
        #expect(turn[1].text.contains("only post a brief if the summary changes"))
        let scheduled = try #require(archive.followUps(for: a).first)
        #expect(scheduled.baseline == "Atlas brief\nMaya owns Atlas.")
        let list = try archive.send("List reminders", to: a, now: now)[1]
        #expect(list.text.hasSuffix("Atlas brief (only if changed)"))
        try archive.send("Remember that Maya owns Atlas.", to: a, now: now) // same wording, new source
        try archive.send("Remember that Jordan owns AtlasX.", to: a, now: now)
        try archive.send("Remember that Jordan owns Atlas.", to: b, now: now.addingTimeInterval(1))
        try archive.saveDraft("Check costs", for: a)
        try archive.saveReadingPosition(turn[0].id, for: a)
        let history = try archive.messages(for: a)
        let bots = try archive.bots()
        let reopened = try BotArchive(directory: folder)
        let due = now.addingTimeInterval(600)
        #expect(try reopened.deliverDue(now: due).isEmpty)
        let checked = try #require(archive.followUps(for: a).first)
        #expect(checked.state == .unchanged)
        #expect(checked.messageID == turn[1].id)
        #expect(checked.baseline == nil)
        #expect(try archive.nextFollowUpDate() == nil)
        #expect(try archive.messages(for: a) == history)
        #expect(try archive.bots() == bots)
        #expect(try archive.readingPositions() == [a: turn[0].id])
        #expect(try archive.selectedID() == b)
        #expect(throws: BotFollowUp.ActionError.stale) { try archive.act(on: scheduled, action: .hour, now: due) }
        try archive.send("Actually, Jordan owns Atlas.", to: a, now: due)
        #expect(try archive.deliverDue(now: due.addingTimeInterval(600)).isEmpty)
    }
}

@Test func movingAConditionalBriefKeepsItsFirstBaselineAndSnoozeAlwaysPosts() throws {
    try withFollowUps { archive, folder, now in
        let id = Bot.originalID
        try archive.send("Brief me on Atlas in 1 hour if anything changes", to: id, now: now)
        let original = try #require(archive.followUps(for: id).first)
        #expect(original.baseline?.contains("don’t have any saved notes") == true)
        let note = try archive.send("Remember that Maya owns Atlas.", to: id, now: now)[0]
        let later = try archive.act(on: original, action: .hour, now: now.addingTimeInterval(60))
        #expect(later.due == now.addingTimeInterval(3_660))
        #expect(later.baseline == original.baseline)
        #expect(throws: BotFollowUp.ActionError.stale) { try archive.act(on: original, action: .cancel, now: now) }
        let tomorrow = try archive.act(on: later, action: .tomorrow, now: now)
        let due = try #require(tomorrow.due)
        #expect(due == now.addingTimeInterval(86_400 + 1_800))
        #expect(tomorrow.baseline == original.baseline)
        let reopened = try BotArchive(directory: folder)
        #expect(try reopened.deliverDue(now: now.addingTimeInterval(3_660)).isEmpty)
        let first = try #require(reopened.deliverDue(now: due).first)
        #expect(first.source?.id == note.id)
        let delivered = try #require(archive.followUps(for: id).first)
        #expect(delivered.state == .delivered)
        #expect(delivered.baseline == nil)
        let snoozed = try archive.act(on: delivered, action: .snooze, now: due)
        #expect(snoozed.baseline == nil)
        let second = try #require(reopened.deliverDue(now: due.addingTimeInterval(900)).first)
        #expect(second.id != first.id)
        #expect(second.text == first.text)
        #expect(second.source == first.source)
    }
}

@Test func conditionalBriefComparesOnlyVisibleNotesAndTheOverflowHint() throws {
    try withFollowUps { archive, _, now in
        let id = Bot.originalID
        let note = "Remember that Atlas is internal."
        let command = "Brief me on Atlas in 1 second if anything changes"
        for _ in 0..<3 { try archive.send(note, to: id, now: now) }
        try archive.send(command, to: id, now: now)
        try archive.send(note, to: id, now: now)
        let due = now.addingTimeInterval(1)
        let first = try #require(archive.deliverDue(now: due).first)
        #expect(first.text.contains("Showing the 3 most recent matches."))
        try archive.send(command, to: id, now: due)
        try archive.send(note, to: id, now: due)
        try archive.send("Remind me in 1 second to check costs", to: id, now: due)
        let batch = try archive.deliverDue(now: due.addingTimeInterval(1))
        #expect(batch.map(\.text) == ["Reminder: check costs"])
        #expect(try archive.followUps(for: id).map(\.state) == [.delivered, .unchanged, .delivered])
    }
}

@Test func earlierReminderTableUpgradesWithoutReplayingOrLosingPendingActions() throws {
    try withFollowUps { archive, folder, now in
        let id = Bot.originalID
        try archive.send("Remind me in 5 seconds to review", to: id, now: now)
        let scheduled = try #require(archive.followUps(for: id).first)
        let writer = try BotDatabase(file: folder.appendingPathComponent(BotArchive.filename))
        try writer.run("ALTER TABLE bot_follow_ups DROP COLUMN baseline")
        let reopened = try BotArchive(directory: folder)
        #expect(try reopened.followUps(for: id) == [scheduled])
        let moved = try reopened.act(on: scheduled, action: .hour, now: now)
        #expect(moved.due == now.addingTimeInterval(3_600))
        try reopened.send("Brief me on Atlas in 1 day if anything changes", to: id, now: now)
        let conditional = try #require(reopened.followUps(for: id).last)
        #expect(conditional.baseline != nil)
        let canceled = try reopened.act(on: conditional, action: .cancel, now: now)
        #expect(canceled.baseline == nil)
        #expect(try archive.deliverDue(now: now.addingTimeInterval(5)).isEmpty)
        #expect(try archive.deliverDue(now: now.addingTimeInterval(86_400)).map(\.text) == ["Reminder: review"])
    }
}

@Test func failedFollowUpWritesRollBackBothTurnsAndAllowExactlyOneRetry() throws {
    try withFollowUps { archive, folder, now in
        let id = Bot.originalID
        let writer = try BotDatabase(file: folder.appendingPathComponent(BotArchive.filename))
        let turn = try archive.send("Remind me in 1 second to review", to: id, now: now)
        try archive.saveDraft("Keep this", for: id)
        try archive.saveReadingPosition(turn[0].id, for: id)
        let before = try archive.messages(for: id)
        try writer.run("""
            CREATE TRIGGER fail_schedule BEFORE INSERT ON bot_follow_ups
            BEGIN SELECT RAISE(ABORT, 'schedule failed'); END
            """)
        #expect(throws: BotError.storage) { try archive.send("Remind me in 2 hours to file", to: id, now: now) }
        #expect(try archive.messages(for: id) == before)
        #expect(try archive.bots().first?.draft == "Keep this")
        #expect(try archive.readingPositions() == [id: turn[0].id])
        try writer.run("""
            CREATE TRIGGER fail_delivery BEFORE UPDATE ON bot_follow_ups
            BEGIN SELECT RAISE(ABORT, 'delivery failed'); END
            """)
        let due = now.addingTimeInterval(1)
        #expect(throws: BotError.storage) { try archive.deliverDue(now: due) }
        #expect(try archive.messages(for: id) == before)
        #expect(try archive.nextFollowUpDate() == due)
        try writer.run("DROP TRIGGER fail_delivery")
        let reopened = try BotArchive(directory: folder)
        #expect(try reopened.deliverDue(now: due).map(\.text) == ["Reminder: review"])
        #expect(try archive.deliverDue(now: due).isEmpty)
    }
}

@Test func CheckInStartsWithACopyableDraftAndOnlyOffersToRemind() throws {
    try withFollowUps { archive, folder, now in
        let bot = Bot.originalID
        let pair = try archive.send("Check in with Maya about Atlas", to: bot, now: now)
        #expect(pair[1].text == "Hi Maya, could you share a quick update on Atlas?\n\nWhat’s the next step, and is there anything I can help with?")
        #expect(pair[1].sources.isEmpty)
        let draft = try #require(CheckInDraft.resolve(pair[1], after: pair[0]))
        #expect(draft.refinePrompt == "Use Atlas notes once: Draft a short check-in for Maya asking about the next step. Omit private details.")
        #expect(CheckInDraft.resolve(pair[1], after: nil) == nil)
        let reopened = try BotArchive(directory: folder)
        let offer = try #require(reopened.followUps(for: bot).first)
        #expect(offer.title == "Check in with Maya about Atlas")
        #expect(offer.messageID == pair[1].id)
        #expect(offer.state == .offered && !offer.isBrief && offer.due == nil)
        #expect(try reopened.nextFollowUpDate() == nil)
        #expect(try reopened.deliverDue(now: now.addingTimeInterval(7200)).isEmpty)
        let scheduled = try reopened.act(on: offer, action: .hour, now: now)
        #expect(scheduled.due == now.addingTimeInterval(3600))
        let delivered = try reopened.deliverDue(now: now.addingTimeInterval(3600))
        #expect(delivered.map(\.text) == ["Reminder: Check in with Maya about Atlas"])
        #expect(try reopened.deliverDue(now: now.addingTimeInterval(7200)).isEmpty)
    }
}

@Test func CheckInUsesThreeCurrentNotesInThisBotWithoutCopyingTheirContents() throws {
    try withFollowUps { archive, folder, now in
        let id = Bot.originalID
        let other = try archive.create(named: "Other")
        try archive.send("Remember that Atlas is blocked by private details", to: other, now: now)
        try archive.send("Remember that Atlas is waiting for a private review", to: id, now: now)
        try archive.send("Remember that Atlas launch date is May 10.", to: id, now: now)
        let date = try archive.send("Actually, Atlas launch date is May 12.", to: id, now: now)[0]
        let a = try archive.send("Remember that Atlas review is confidential", to: id, now: now)[0]
        let b = try archive.send("Remember that Atlas update is ready", to: id, now: now)[0]
        try archive.send("Remember that AtlasX is blocked", to: id, now: now)
        let answer = try archive.send("Check in with Maya about Atlas.", to: id, now: now)[1]
        #expect(answer.sources.map(\.id) == [b.id, a.id, date.id])
        #expect(answer.text == "Hi Maya, could you share a quick update on Atlas?\n\nIs the current timeline still on track? Please flag any changes.")
        try archive.send("Actually, Atlas launch date is June 12.", to: id, now: now)
        let reopened = try BotArchive(directory: folder)
        let historical = try reopened.messages(for: id).first { $0.id == answer.id }
        #expect(historical == answer)
        let blocker = try reopened.send("Remember that Atlas is delayed by a private incident", to: id, now: now)[0]
        let latest = try reopened.send("帮我跟进 Atlas，问问 小陈。", to: id, now: now)[1]
        #expect(latest.text == "小陈，你好！想跟进一下 Atlas 的进展。\n\n之前卡住的地方解决了吗？还需要什么支持？")
        #expect(latest.sources.first?.id == blocker.id)
        #expect(try reopened.followUps(for: id).contains { $0.title == "跟进 Atlas，联系 小陈" })
        #expect(try reopened.followUps(for: other).isEmpty)
    }
}

@Test func CheckInHandlesChineseAndExcludesUnrelatedWordFragmentsAndCommands() throws {
    try withFollowUps { archive, _, now in
        let id = Bot.originalID
        try archive.send("记住：星河 排期已确认", to: id, now: now)
        let date = try archive.send("帮我跟进星河, 问问小陈", to: id, now: now)[1]
        #expect(date.text.hasSuffix("目前还能按计划推进吗？如果排期有变化，麻烦告诉我。"))
        try archive.send("Remember that Cassini update is unblocked", to: id, now: now)
        let update = try archive.send("CHECK IN WITH Maya Lee ABOUT Cassini", to: id, now: now)[1]
        #expect(update.text.hasSuffix("What has changed since our last update, and what comes next?"))
        let title = String(repeating: "x", count: 65)
        for malformed in ["Don’t check in with Maya about Atlas", "Check in with Maya about \(title)",
                          "Check in with Maya about Atlas\nRemind me in 1 hour to ask", "帮我跟进，问问小陈",
                          "Remember that Check in with Maya about Atlas", "帮我跟进 Atlas，问问 小陈？"] {
            try archive.send(malformed, to: id, now: now)
        }
        #expect(try archive.followUps(for: id).count == 2)
        #expect(try archive.nextFollowUpDate() == nil)
    }
}
