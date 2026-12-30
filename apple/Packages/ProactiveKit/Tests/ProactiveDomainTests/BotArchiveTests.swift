import Foundation
@testable import ProactiveDomain
import Testing

private func withBotDirectory(_ test: (URL) throws -> Void) throws {
    let files = FileManager.default
    let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    try files.createDirectory(at: folder, withIntermediateDirectories: false)
    defer { try? files.removeItem(at: folder) }
    try test(folder)
}

private func legacyBotSample() throws -> Inbox {
    let tests = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    let file = tests.appendingPathComponent("../../../../../docs/proactive/work-sample.js").standardizedFileURL
    return try Inbox.sample(Data(contentsOf: file))
}

@Test func reopeningRestoresSelectionAndIndependentDrafts() throws {
    try withBotDirectory { folder in
        let original = Bot.originalID
        let second: String
        do {
            let archive = try BotArchive(directory: folder)
            let initial = try archive.bots()
            #expect(initial.map(\.name) == ["Proactive"])
            #expect(try archive.selectedID() == original)
            try archive.saveDraft("Unfinished proposal", for: original)
            second = try archive.create(named: "Design")
            #expect(try archive.selectedID() == second)
            #expect(try archive.messages(for: second).isEmpty)
            try archive.saveDraft("Color ideas\n  🔵", for: second)
            try archive.create(named: "Research")
            try archive.select(second)
        }
        let reopened = try BotArchive(directory: folder)
        let bots = try reopened.bots()
        #expect(try reopened.selectedID() == second)
        #expect(bots.first { $0.id == original }?.draft == "Unfinished proposal")
        #expect(bots.first { $0.id == second }?.draft == "Color ideas\n  🔵")
        let sent = try reopened.send("  Choose blue. \n", to: second)
        #expect(sent.map(\.isUser) == [true, false])
        #expect(sent.first?.text == "Choose blue.")
        #expect(try reopened.messages(for: second) == sent)
        let updated = try reopened.bots()
        #expect(updated.first { $0.id == original }?.draft == "Unfinished proposal")
        #expect(updated.first { $0.id == second }?.draft == "")
        #expect(updated.first { $0.id == second }?.lastMessage == sent.last?.text)
    }
}

@Test func readingPositionsSurviveRenameAndReopenWithoutChangingConversations() throws {
    try withBotDirectory { folder in
        let a = Bot.originalID
        let b: String
        let anchor: Int64
        let other: Int64
        do {
            let archive = try BotArchive(directory: folder)
            try archive.saveReadingPosition(nil, for: a)
            #expect(try archive.readingPositions().isEmpty)
            let turn = try archive.send("Review the budget", to: a)
            anchor = turn[1].id
            for _ in 0..<32 { try archive.send("Thanks", to: a) }
            try archive.saveDraft("Ask about the estimates", for: a)
            b = try archive.create(named: "Hiring")
            other = try archive.send("Review the budget", to: b)[0].id
            let before = try archive.bots()
            let transcript = try archive.messages(for: a, limit: 100)
            try archive.saveReadingPosition(turn[0].id, for: a)
            try archive.saveReadingPosition(other, for: b)
            try archive.saveReadingPosition(anchor, for: a)
            #expect(try archive.bots() == before)
            #expect(try archive.messages(for: a, limit: 100) == transcript)
            #expect(try archive.selectedID() == b)
            try archive.rename(a, to: "Planning")
        }
        let reopened = try BotArchive(directory: folder)
        #expect(try reopened.readingPositions() == [a: anchor, b: other])
        try reopened.saveReadingPosition(nil, for: b)
        #expect(try reopened.readingPositions() == [a: anchor])
        #expect(try reopened.bots().first { $0.id == a }?.draft == "Ask about the estimates")
    }
}

@Test func onlyAValidPositionOrSuccessfulSendCanReplaceABotsReadingPosition() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let a = Bot.originalID
        let b = try archive.create(named: "Contracts")
        let first = try archive.send("Thanks", to: a)[0].id
        let second = try archive.send("Thanks", to: b)[0].id
        try archive.saveReadingPosition(first, for: a)
        try archive.saveReadingPosition(second, for: b)
        for invalid in [second, Int64.max] {
            #expect(throws: BotError.missing) { try archive.saveReadingPosition(invalid, for: a) }
        }
        #expect(throws: BotError.input) { try archive.send(" ", to: a) }
        #expect(try archive.readingPositions() == [a: first, b: second])
        try archive.send("Thanks", to: a)
        #expect(try BotArchive(directory: folder).readingPositions() == [b: second])
    }
}

@Test func searchingTenThousandMessagesReturnsEachMatchingSequenceOnceWithinOneBot() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = try archive.create(named: "Launch")
        // The welcome belongs to the default bot at sequence 1. Alternate
        // speakers and keep timestamps identical so only sequence defines order.
        let fixture = try BotDatabase(file: folder.appendingPathComponent(BotArchive.filename))
        try fixture.run("""
            WITH RECURSIVE series(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM series WHERE i<10000)
            INSERT INTO messages (bot,is_user,body,sent,note)
            SELECT ?, i%2, CASE i
              WHEN 11 THEN 'Atlas budget, BUDGET 15%_[Q1] for O''Brien'
              WHEN 12 THEN 'Atlas 15XYZ[Q1]'
              WHEN 5001 THEN '预算 🌱 Budget for sales'
              WHEN 10000 THEN 'The budget is ready.'
              ELSE 'Follow up ' || i END, 1700000000, 0 FROM series
            """, [.string(id)])
        try archive.saveReadingPosition(12, for: id)
        try archive.saveDraft("Budget draft only", for: id)
        try archive.send("Atlas budget 15%_[Q1]", to: Bot.originalID)
        try archive.select(Bot.originalID)
        let before = try archive.bots()
        let search = archive.messageSearch
        let hits = try search.matchingMessageIDs(for: id, containing: "  BuDgEt\n")
        #expect(hits == [12, 5002, 10001])
        for term in ["%", "_", "15%_[Q1]", "O'Brien"] {
            #expect(try search.matchingMessageIDs(for: id, containing: term) == [12])
        }
        #expect(try search.matchingMessageIDs(for: id, containing: "[") == [12, 13])
        #expect(try search.matchingMessageIDs(for: id, containing: "预算 🌱") == [5002])
        for term in ["", "\n \t", "draft only"] {
            #expect(try search.matchingMessageIDs(for: id, containing: term).isEmpty)
        }
        #expect(try search.matchingMessageIDs(for: "missing", containing: "budget").isEmpty)
        let page = try archive.messagePage(for: id, around: hits.first)
        #expect(page.lines.contains { $0.id == 12 && $0.text.hasPrefix("Atlas budget") })
        #expect(try archive.selectedID() == Bot.originalID)
        #expect(try archive.bots() == before)
        #expect(try archive.readingPositions() == [id: 12])
    }
}

@Test func searchRendersOnlyTheDefaultWelcomeAndReadsCommittedNames() throws {
    try withBotDirectory { folder in
        let id = Bot.originalID
        let archive = try BotArchive(directory: folder)
        let search = archive.messageSearch
        #expect(try search.matchingMessageIDs(for: id, containing: "Proactive") == [1])
        try archive.rename(id, to: "Atlas Support")
        #expect(try archive.matchingMessageIDs(for: id, containing: "I’m Atlas Support.") == [1])
        #expect(try search.matchingMessageIDs(for: id, containing: "Proactive").isEmpty)
        let turn = try archive.send(BotArchive.greeting, to: id)
        let literal = turn.filter { $0.text.contains("Proactive") }.map(\.id)
        #expect(try search.matchingMessageIDs(for: id, containing: "Proactive") == literal)
        let writer = try BotDatabase(file: folder.appendingPathComponent(BotArchive.filename))
        try writer.transaction {
            try writer.run("UPDATE messages SET original_stamp='Yesterday' WHERE seq=1")
            #expect(try search.matchingMessageIDs(for: id, containing: "Atlas Support") == [1])
        }
        #expect(try search.matchingMessageIDs(for: id, containing: "Atlas Support").isEmpty)
        #expect(try search.matchingMessageIDs(for: id, containing: "Proactive") == [1] + literal)
    }
}

@Test func aBackgroundSearchDoesNotNeedTheWriterOrRecreateMissingStorage() async throws {
    let files = FileManager.default
    let folder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    defer { try? files.removeItem(at: folder) }
    let search = try BotArchive(directory: folder).messageSearch
    let ids = try await Task.detached(priority: .utility) {
        try search.matchingMessageIDs(for: Bot.originalID, containing: "working on?")
    }.value
    #expect(ids == [1])
    let file = folder.appendingPathComponent(BotArchive.filename)
    try files.removeItem(at: file)
    #expect(throws: BotError.storage) { try search.matchingMessageIDs(for: Bot.originalID, containing: "working") }
    #expect(!files.fileExists(atPath: file.path))
}

@Test func historyPagesUseSequenceAcrossEqualTimesAndOtherBots() throws {
    try withBotDirectory { folder in
        let id: String
        var expected: [BotMessage] = []
        do {
            let archive = try BotArchive(directory: folder)
            id = try archive.create(named: "Project")
            for index in 0..<53 {
                let text = index == 0 ? "Remember that the pilot starts in May" : "Entry \(index)"
                let turn = try archive.send(text, to: id)
                #expect(turn.first?.time == turn.last?.time)
                expected += turn
                if index == 20 { try archive.send("Other conversation", to: Bot.originalID) }
            }
        }
        let archive = try BotArchive(directory: folder)
        let latest = try archive.messages(for: id)
        #expect(latest.count == 60)
        let cursor = try #require(latest.first?.id)
        let older = try archive.messages(for: id, before: cursor)
        #expect(older.count == 46)
        #expect(older + latest == expected)
        let start = try #require(older.first?.id)
        #expect(try archive.messages(for: id, before: start).isEmpty)
        for limit in [0, 501] {
            #expect(throws: BotError.input) { try archive.messages(for: id, limit: limit) }
        }
        let first = try archive.send("What did I say first?", to: id)
        let notes = try archive.send("What do you remember?", to: id)
        #expect(first.last?.text.contains("pilot starts in May") == true)
        #expect(notes.last?.text == "• the pilot starts in May")
    }
}

@Test func openingAroundASequenceReadsANeighborhoodAndCanPageBothWays() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = try archive.create(named: "Launch")
        var all: [BotMessage] = []
        for i in 1...130 {
            all += try archive.send("Review item \(i)", to: id)
            if i % 7 == 0 { try archive.send("Unrelated", to: Bot.originalID) }
        }
        let first = try archive.messagePage(for: id, around: all[10].id)
        #expect(!first.hasEarlier && first.hasLater)
        #expect(first.lines == Array(all.prefix(41)))
        let mid = try archive.messagePage(for: id, around: all[130].id)
        #expect(mid.hasEarlier && mid.hasLater)
        #expect(mid.lines == Array(all[101...160]))
        let older = try archive.messages(for: id, before: all[101].id)
        let newer = try archive.messages(for: id, after: all[160].id)
        let tail = try archive.messages(for: id, after: all[220].id)
        #expect(first.lines + older + mid.lines + newer + tail == all)
        #expect(try archive.messages(for: id, after: all[259].id).isEmpty)
        let latest = try archive.messagePage(for: id)
        let nearEnd = try archive.messagePage(for: id, around: all[233].id)
        #expect(nearEnd.hasEarlier && !nearEnd.hasLater)
        #expect(nearEnd.lines == latest.lines && latest.lines == Array(all.suffix(60)))
        let whole = try archive.messagePage(for: id, around: all[130].id, limit: 500)
        #expect(!whole.hasEarlier && !whole.hasLater && whole.lines == all)
        #expect(throws: BotError.missing) { try archive.messagePage(for: Bot.originalID, around: all[10].id) }
        for limit in [0, 501] {
            #expect(throws: BotError.input) { try archive.messagePage(for: id, around: all[10].id, limit: limit) }
            #expect(throws: BotError.input) { try archive.messages(for: id, after: all[10].id, limit: limit) }
        }
    }
}

@Test func seekingToAnAnswerKeepsItsSourceWhenTheQuestionIsJustOutsideThePage() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = try archive.create(named: "Launch")
        let note = try archive.send("Remember that Maya owns Atlas.", to: id)
        let turn = try archive.send("Who owns Atlas?", to: id)
        try archive.send("Actually, Jordan owns Atlas.", to: id)
        try archive.send("Who owns Atlas?", to: id)
        let centered = try archive.messagePage(for: id, around: turn[1].id, limit: 1)
        let next = try archive.messages(for: id, after: turn[0].id, limit: 1)
        #expect(centered.hasEarlier && centered.hasLater)
        #expect(centered.lines == [turn[1]] && next == centered.lines)
        #expect(next.first?.source?.id == note[0].id)
    }
}

@Test func newAnswersAndReopenedPagesKeepIdenticalSourcesAcrossCorrectionsAndBots() throws {
    try withBotDirectory { folder in
        let db = try BotArchive(directory: folder)
        let a = try db.create(named: "Operations")
        let b = try db.create(named: "Partner notes")
        let first = try db.send("Remember that Maya is responsible for Atlas.", to: a)
        let other = try db.send("Remember that Casey owns Atlas.", to: b)
        let date = try db.send("Remember that the Atlas DATE IS June 12.", to: a)
        var expected: [BotMessage] = []
        func ask(_ text: String, _ ids: [Int64]) throws {
            let pair = try db.send(text, to: a)
            #expect(pair.count == 2 && pair[0].sources.isEmpty)
            #expect(pair[1].sources.map(\.id) == ids)
            #expect(try db.messages(for: a, limit: 2) == pair)
            expected.append(pair[1])
        }
        try ask("Who owns Atlas?", [first[0].id])
        try ask("When is the Atlas date?", [date[0].id])
        let second = try db.send("Actually, Jordan is now responsible for Atlas.", to: a)
        #expect(second[1].sources.isEmpty)
        try ask("Who’s responsible for Atlas?", [second[0].id])
        let third = try db.send("Correction: Ari now owns Atlas.", to: a)
        try ask("What do you remember about Atlas?", [third[0].id, date[0].id])
        try ask("Who is the owner of Atlas?", [third[0].id])
        try ask("Who owns AtlasX?", [])
        try ask("What do you remember?", [])
        let peer = try db.send("Who owns Atlas?", to: b)
        #expect(peer[1].source?.id == other[0].id && peer[1].text == "Casey owns Atlas.")
        let reopened = try BotArchive(directory: folder)
        for answer in expected {
            let result = try reopened.messagePage(for: a, around: answer.id, limit: 1)
            #expect(result.lines == [answer])
        }
    }
}

@Test func botRecallNeverUsesAnotherBotsMessagesOrNotes() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let a = Bot.originalID
        try archive.send("Remember that room A is booked", to: a)
        let b = try archive.create(named: "Home")
        let first = try archive.send("What did I say?", to: b)
        #expect(first.last?.text.contains("first message") == true)
        try archive.send("记住：带上雨伞", to: b)
        let home = try archive.messages(for: b)
        try archive.select(a)
        let recent = try archive.send("What did I say last?", to: a)
        #expect(recent.last?.text.contains("room A is booked") == true)
        let notes = try archive.send("What do you remember?", to: a)
        #expect(notes.last?.text == "• room A is booked")
        #expect(try archive.messages(for: b) == home)
        try archive.select(b)
        let other = try archive.send("你记得什么？", to: b)
        #expect(other.last?.text == "• 带上雨伞")
        #expect(other.allSatisfy { $0.botID == b })
    }
}

@Test func correctingARememberedDatePreservesNoteOrderAndOriginalHistory() throws {
    try withBotDirectory { folder in
        let first = "Remember that the release date is October 14."
        let id: String
        let original: [BotMessage]
        do {
            let archive = try BotArchive(directory: folder)
            id = try archive.create(named: "Launch")
            original = try archive.send(first, to: id)
            try archive.send("Remember that Maya owns the launch notes.", to: id)
            for index in 0..<31 { try archive.send("Entry \(index)", to: id) }
            try archive.send("Remember that the release date is December 3.", to: Bot.originalID)
            try archive.send("Actually, the release date is October 21.", to: id)
            try archive.rename(id, to: "Release")
        }
        let archive = try BotArchive(directory: folder)
        let history = try archive.messages(for: id, limit: 120)
        #expect(Array(history.prefix(2)) == original)
        let earliest = try archive.send("What was my first message?", to: id)
        #expect(earliest.last?.text == "Your first message was “\(first)”")
        let answer = try archive.send("What is the release date?", to: id)
        let date = try #require(answer.last?.text)
        #expect(date.contains("October 21") && !date.contains("October 14"))
        let notes = try archive.send("What do you remember?", to: id)
        #expect(notes.last?.text == "• the release date is October 21.\n• Maya owns the launch notes.")
        try archive.send("Remember that the release date is October 22.", to: id)
        let updated = try archive.send("What do you remember?", to: id)
        #expect(updated.last?.text == "• the release date is October 22.\n• Maya owns the launch notes.")
        let other = try archive.send("What do you remember?", to: Bot.originalID)
        #expect(other.last?.text == "• the release date is December 3.")
    }
}

@Test func topicRecallFindsOnlySavedWholePhrasesBeyondTheCurrentPage() throws {
    try withBotDirectory { folder in
        let id: String
        let note = "Remember that Atlas: kickoff starts at 10."
        let question = "What do you remember about ATLAS kickoff?"
        do {
            let archive = try BotArchive(directory: folder)
            id = try archive.create(named: "Launch")
            try archive.send("Atlas kickoff starts at 9.", to: id)
            try archive.send("Remember that AtlasX kickoff starts at 8.", to: id)
            try archive.send("Remember that Atlas pilot kickoff starts at 11.", to: id)
            let miss = try archive.send(question, to: id)
            #expect(miss.last?.text == "I don’t have any saved notes about that in this chat.")
            #expect(miss.last?.sources == [])
            try archive.send(note, to: id)
            for i in 0..<31 { try archive.send("Entry \(i)", to: id) }
            try archive.rename(id, to: "Release")
            try archive.select(Bot.originalID)
            try archive.send("Remember that Atlas kickoff starts at noon.", to: Bot.originalID)
        }
        let archive = try BotArchive(directory: folder)
        try archive.select(id)
        let answer = try archive.send(question, to: id)
        #expect(answer.last?.text == "Atlas: kickoff starts at 10.")
        #expect(answer.last?.source?.text == note)
        let page = try archive.messages(for: id, limit: 1)
        #expect(page.first?.sources.map(\.text) == [note])
    }
}

@Test func topicRecallRanksCurrentValuesAndKeepsEarlierSources() throws {
    try withBotDirectory { folder in
        let id = Bot.originalID
        let question = "What do you remember about Atlas?"
        let original = "Remember that Maya owns the Atlas launch."
        let update = "Actually, Jordan owns the Atlas launch."
        let notes = ["Atlas is internal.", "Atlas uses blue.", "Atlas ships Friday."]
        do {
            let archive = try BotArchive(directory: folder)
            try archive.send(original, to: id)
            try archive.send(question, to: id)
            for note in notes { try archive.send("Remember that " + note, to: id) }
            try archive.send(update, to: id)
            let miss = try archive.send("What do you remember about Maya?", to: id)
            #expect(miss.last?.text == "I don’t have any saved notes about that in this chat.")
            try archive.send(question, to: id)
        }
        let archive = try BotArchive(directory: folder)
        let answers = try archive.messages(for: id).filter { !$0.sources.isEmpty }
        #expect(answers.count == 2)
        #expect(answers.first?.source?.text == original)
        let latest = try #require(answers.last)
        let visible = "• Jordan owns the Atlas launch.\n• Atlas ships Friday.\n• Atlas uses blue."
        #expect(latest.text.contains(visible) && latest.text != visible)
        #expect(!latest.text.contains(notes[0]) && !latest.text.contains("Maya"))
        #expect(latest.source == nil)
        #expect(latest.sources.map(\.text) == [update, "Remember that " + notes[2], "Remember that " + notes[1]])
    }
}

@Test func dateAnswersKeepTheSourceThatAppliedAtEachTurnAcrossPages() throws {
    try withBotDirectory { folder in
        let question = "What’s the release date?"
        let note = "Remember that the release date is October 14."
        let id: String
        let original, correction: BotMessage
        do {
            let archive = try BotArchive(directory: folder)
            id = try archive.create(named: "Launch")
            let saved = try archive.send(note, to: id)
            original = try #require(saved.first)
            #expect(saved.allSatisfy { $0.source == nil })
            for index in 0..<31 { try archive.send("Entry \(index)", to: id) }
            let first = try archive.send(question, to: id)
            #expect(first.first?.source == nil)
            #expect(first.last?.source?.id == original.id)
            let missing = try archive.send(question, to: Bot.originalID)
            #expect(missing.allSatisfy { $0.source == nil })

            let edit = try archive.send("Actually, the release date is October 14.", to: id)
            correction = try #require(edit.first)
            #expect(edit.allSatisfy { $0.source == nil })
            try archive.send("Remember that the beta release date is October 14.", to: id)
            try archive.send(note, to: Bot.originalID)
            let summary = try archive.send("What do you remember?", to: id)
            #expect(summary.allSatisfy { $0.source == nil })
            let second = try archive.send(question, to: id)
            #expect(second.last?.source?.id == correction.id)
            try archive.rename(id, to: "Release")
        }
        let archive = try BotArchive(directory: folder)
        let earlier = try archive.messages(for: id, before: correction.id, limit: 1)
        let latest = try archive.messages(for: id, limit: 1)
        for (page, expected) in [(earlier, original), (latest, correction)] {
            let answer = try #require(page.first)
            #expect(answer.text == "The release date is October 14.")
            #expect(answer.source?.id == expected.id)
            #expect(answer.source?.text == expected.text)
            #expect(answer.source?.time == expected.time)
        }
    }
}

@Test func dateCorrectionsAndQuestionsRequireAnExistingNote() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = Bot.originalID
        try archive.send("The release date is October 14.", to: id)
        try archive.send("October 17.", to: id)
        try archive.send("Actually, the release date is October 21.", to: id)
        try archive.send("What is the release date?", to: id)
        let notes = try archive.send("What do you remember?", to: id)
        #expect(notes.last?.text.contains("haven’t asked") == true)
    }
}

@Test func correctionsOnlyReplaceTheExactNamedDateAndIgnoreLegacyChat() throws {
    try withBotDirectory { folder in
        let id = Bot.originalID
        var seed = try legacyBotSample()
        for text in ["Remember that the release date is April 15.",
                     "Actually, the release date is May 1."] {
            seed = try seed.preview(InboxCommand(.chat, "main", revision: seed.revision, text: text), at: 12345)
        }
        try JSONEncoder().encode(seed).write(to: folder.appendingPathComponent("office-v1.json"))
        let archive = try BotArchive(directory: folder)
        func ask(_ message: String) throws -> String {
            try archive.send(message, to: id).last?.text ?? ""
        }
        #expect(try ask("What’s the release date?") == "The release date is April 15.")
        _ = try ask("Remember that the beta release date is March 19.")
        _ = try ask("Actually, the release date is February 29, 2027.")
        _ = try ask("Actually, the release date is May 5?")
        _ = try ask("Actually, the release date is July 1 and reviews start now.")
        _ = try ask("Correction: the release date is 04/05.")
        #expect(try ask("When is the release date?") == "The release date is April 15.")
        #expect(try ask("Correction: the Release date is now February 29, 2028.").contains("Updated"))
        #expect(try ask("What's release date?") == "The Release date is February 29, 2028.")
        #expect(try ask("When is the beta release date?") == "The beta release date is March 19.")
    }
}

@Test func ownerAnswersKeepTheirOriginalSourcesAfterReassignmentAndReopening() throws {
    try withBotDirectory { folder in
        let question = "Who owns the launch notes?"
        let original = "Remember that Maya owns the launch notes."
        let correction = "Actually, Jordan Lee owns the launch notes."
        let id: String
        do {
            let archive = try BotArchive(directory: folder)
            id = try archive.create(named: "Launch")
            try archive.send(original, to: id)
            let first = try archive.send(question, to: id)
            #expect(first.last?.text == "Maya owns the launch notes.")
            try archive.send("Remember that drafts stay internal.", to: id)
            try archive.send(correction, to: id)
            try archive.send("Actually, Maya and Sam own the launch notes.", to: id)
            try archive.send("Remember that Alex owns the launch notes.", to: Bot.originalID)
            let second = try archive.send("Who’s responsible for the launch notes?", to: id)
            #expect(second.last?.text == "Jordan Lee owns the launch notes.")
            try archive.send("Remember that Sam owns the launch notes.", to: id)
            try archive.rename(id, to: "Release")
        }
        let archive = try BotArchive(directory: folder)
        let history = try archive.messages(for: id)
        let answers = history.filter { $0.source != nil }
        #expect(answers.map(\.text) == ["Maya owns the launch notes.", "Jordan Lee owns the launch notes."])
        #expect(answers.compactMap { $0.source?.text } == [original, correction])
        let notes = try archive.send("What do you remember?", to: id)
        #expect(notes.last?.text == "• Sam owns the launch notes.\n• drafts stay internal.")
        let other = try archive.send(question, to: Bot.originalID)
        #expect(other.last?.text == "Alex owns the launch notes.")
    }
}

@Test func reviewingAndApprovingDoNotTransferOwnership() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        func say(_ text: String) throws -> BotMessage {
            let pair = try archive.send(text, to: Bot.originalID)
            return try #require(pair.last)
        }
        _ = try say("Remember that Renée owns the kickoff guide.")
        _ = try say("Remember that Maya approves the kickoff guide.")
        _ = try say("Actually, Chris is reviewing the kickoff guide.")
        _ = try say("Actually, Alex owns the kickoff guide and Jordan owns the timeline.")
        _ = try say("Actually, Nobody owns the kickoff guide.")
        let before = try say("Who is the owner of the kickoff guide?")
        #expect(before.text == "Renée owns the kickoff guide.")
        let handoff = "Correction: Sam Rivera is now responsible for the kickoff guide."
        _ = try say(handoff)
        let after = try say("Who owns Kickoff Guide?")
        #expect(after.text == "Sam Rivera owns the kickoff guide.")
        #expect(after.source?.text == handoff)
        let summary = try say("What do you remember?")
        #expect(summary.text == "• Sam Rivera owns the kickoff guide.\n• Maya approves the kickoff guide.")
    }
}

@Test func ownerCorrectionsRequireOnePersonAndAnExistingOwnerEvenForANamedDate() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        func ask(_ message: String) throws -> String {
            try archive.send(message, to: Bot.originalID).last?.text ?? ""
        }
        _ = try ask("Remember that the release date is October 14.")
        _ = try ask("Maya owns the release date.")
        _ = try ask("Actually, Jordan Lee owns the release date.")
        _ = try ask("Who owns the release date?")
        #expect(try ask("What do you remember?") == "• the release date is October 14.")
        _ = try ask("Remember that Alex owns the release date.")
        _ = try ask("Actually, the release date is October 21.")
        _ = try ask("Sam owns the release date.")
        _ = try ask("Actually, Maya owns the release date?")
        #expect(try ask("Who owns the release date?") == "Alex owns the release date.")
        #expect(try ask("What’s the release date?") == "The release date is October 21.")
    }
}

@Test func botNamesTrimAndRejectCanonicalDuplicatesWithoutChangingFocus() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = try archive.create(named: "\n Café Plan \t")
        for duplicate in ["  CAFE\u{301} PLAN  ", "Café Plan", " proactive "] {
            #expect(throws: BotError.duplicate) { try archive.create(named: duplicate) }
        }
        let limit = String(repeating: "🌱", count: 24)
        for invalid in ["", " \n ", "a\nb", "a\u{0}b", limit + "x"] {
            #expect(throws: BotError.name) { try archive.create(named: invalid) }
        }
        #expect(try archive.selectedID() == id)
        let bots = try archive.bots()
        #expect(bots.count == 2)
        #expect(bots.first { $0.id == id }?.name == "Café Plan")
        let atLimit = try archive.create(named: limit)
        #expect(try archive.selectedID() == atLimit)
    }
}

@Test func renamingPreservesConversationIdentityOrderAndFocusAfterReopening() throws {
    try withBotDirectory { folder in
        let original = Bot.originalID
        let other: String
        let before: [Bot]
        let history: [BotMessage]
        let otherHistory: [BotMessage]
        do {
            let archive = try BotArchive(directory: folder)
            try archive.send("Remember that room A is booked", to: original)
            try archive.saveDraft("Unfinished text", for: original)
            other = try archive.create(named: "Design")
            try archive.send("Remember that room B is booked", to: other)
            try archive.saveDraft("Separate draft", for: other)
            before = try archive.bots()
            history = try archive.messages(for: original)
            otherHistory = try archive.messages(for: other)
            try archive.rename(original, to: "  O'Brien’s notes\n")
            try archive.rename(original, to: "O'Brien’s Notes")
            try archive.rename(original, to: "O'Brien’s Notes")
            #expect(try archive.selectedID() == other)
        }
        let reopened = try BotArchive(directory: folder)
        let after = try reopened.bots()
        #expect(after.map(\.id) == before.map(\.id))
        #expect(after.map(\.updatedAt) == before.map(\.updatedAt))
        #expect(after.map(\.draft) == before.map(\.draft))
        #expect(after.map(\.lastMessage) == before.map(\.lastMessage))
        #expect(after.first { $0.id == original }?.name == "O'Brien’s Notes")
        #expect(after.first { $0.id == other } == before.first { $0.id == other })
        #expect(try reopened.selectedID() == other)
        #expect(try reopened.messages(for: original) == history)
        #expect(try reopened.messages(for: other) == otherHistory)
        let remembered = try reopened.send("What do you remember?", to: original)
        #expect(remembered.last?.text == "• room A is booked")
        let identity = try reopened.send("Who are you?", to: original)
        #expect(identity.last?.text.contains("O'Brien’s Notes") == true)
        #expect(try reopened.messages(for: other) == otherHistory)
        #expect(throws: BotError.duplicate) { try reopened.create(named: "O'BRIEN’S NOTES") }
        let reused = try reopened.create(named: "Proactive")
        #expect(reused != original)
        #expect(try reopened.messages(for: reused).isEmpty)
    }
}

@Test func invalidRenamesPreserveBothBotsAndAllowCaseOnlyChanges() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = try archive.create(named: "Café")
        try archive.saveDraft("Unsent", for: id)
        try archive.rename(id, to: " \tCAFÉ  ")
        let before = try archive.bots()
        #expect(before.first { $0.id == id }?.name == "CAFÉ")
        for invalid in [" \n ", "A\nB", "A\u{0}B", String(repeating: "🌱", count: 25)] {
            #expect(throws: BotError.name) { try archive.rename(id, to: invalid) }
        }
        #expect(throws: BotError.duplicate) { try archive.rename(id, to: " proactive ") }
        #expect(throws: BotError.duplicate) { try archive.rename(Bot.originalID, to: "Cafe\u{301}") }
        #expect(throws: BotError.missing) { try archive.rename("absent", to: "Café") }
        #expect(try archive.bots() == before)
        #expect(try archive.selectedID() == id)
    }
}

@Test func oversizedDraftSurvivesSwitchRenameAndReopenUntilShortened() throws {
    try withBotDirectory { folder in
        let limit = String(repeating: "a", count: 3998) + "📅"
        let draft = limit + "\nKeep this internal."
        let id: String
        do {
            let archive = try BotArchive(directory: folder)
            try archive.saveDraft("Check the agenda", for: Bot.originalID)
            id = try archive.create(named: "Launch")
            try archive.saveDraft(draft, for: id)
            #expect(throws: BotError.input) { try archive.send(draft, to: id) }
            try archive.select(Bot.originalID)
            try archive.rename(id, to: "October launch")
        }
        let archive = try BotArchive(directory: folder)
        try archive.select(id)
        #expect(try archive.messages(for: id).isEmpty)
        #expect(try archive.bots().first { $0.id == id }?.draft == draft)
        try archive.send(limit, to: id)
        #expect(try archive.messages(for: id).first?.text == limit)
        let bots = try archive.bots()
        #expect(bots.first { $0.id == id }?.draft == "")
        #expect(bots.first { $0.id == Bot.originalID }?.draft == "Check the agenda")
    }
}

@Test func rejectedOperationsKeepHistoryAndDraftsAndBoundTextRoundTrips() throws {
    try withBotDirectory { folder in
        let archive = try BotArchive(directory: folder)
        let id = try archive.create(named: "O'Brien’s SQL notes")
        let draft = "SELECT '🌱';\u{0}still here"
        try archive.saveDraft(draft, for: id)
        let limit = String(repeating: "🌱", count: 2000)
        for invalid in [" \n", limit + "x"] {
            #expect(throws: BotError.input) { try archive.send(invalid, to: id) }
        }
        #expect(throws: BotError.missing) { try archive.select("absent") }
        #expect(throws: BotError.missing) { try archive.saveDraft(draft, for: "absent") }
        #expect(throws: BotError.missing) { try archive.send(draft, to: "absent") }
        #expect(try archive.selectedID() == id)
        #expect(try archive.messages(for: id).isEmpty)
        let bots = try archive.bots()
        #expect(bots.first { $0.id == id }?.draft == draft)
        try archive.send(draft, to: id)
        try archive.send(limit, to: id)
        let rows = try archive.messages(for: id)
        #expect(rows.filter(\.isUser).map(\.text) == [draft, limit])
    }
}

@Test func scriptedLaunchAndAutomaticFollowUpStartWithACleanWelcome() throws {
    let seed = try legacyBotSample()
    let observed = try #require(seed.advancingSample(at: 100, observe: true))
    for sample in [seed, observed] {
        try withBotDirectory { folder in
            let file = folder.appendingPathComponent("office-v1.json")
            let original = try JSONEncoder().encode(sample)
            try original.write(to: file)
            let archive = try BotArchive(directory: folder)
            let rows = try archive.messages(for: Bot.originalID)
            #expect(!archive.importWarning)
            #expect(rows.count == 1)
            #expect(rows.first?.isUser == false)
            #expect(rows.first?.text.contains("Proactive") == true)
            #expect(try Data(contentsOf: file) == original)
        }
    }
}

@Test func realLegacyConversationImportsOnceInOrderAndPreservesBothFiles() throws {
    try withBotDirectory { folder in
        let file = folder.appendingPathComponent("office-v1.json")
        let personal = folder.appendingPathComponent("workspace-v1.json")
        let untouched = Data("personal workspace".utf8)
        try untouched.write(to: personal)
        let seed = try legacyBotSample()
        let command = InboxCommand(.chat, "main", revision: seed.revision, text: "Remember that May 8 is reserved")
        let prior = try seed.preview(command, at: 12345)
        let lines = try #require(prior.assistant?.messages)
        let original = try JSONEncoder().encode(prior)
        try original.write(to: file)
        let imported: [BotMessage]
        do {
            let archive = try BotArchive(directory: folder)
            #expect(!archive.importWarning)
            imported = try archive.messages(for: Bot.originalID)
            #expect(imported.map(\.text) == lines.map(\.text))
            #expect(imported.map(\.isUser) == lines.map { $0.role == .user })
            #expect(imported.map(\.originalStamp) == lines.map(\.stamp))
            #expect(imported.last?.time == Date(timeIntervalSince1970: 12345))
        }
        let reopened = try BotArchive(directory: folder)
        #expect(try reopened.messages(for: Bot.originalID) == imported)
        let recalled = try reopened.send("What do you remember?", to: Bot.originalID)
        #expect(recalled.last?.text == "• May 8 is reserved")
        #expect(try Data(contentsOf: file) == original)
        #expect(try Data(contentsOf: personal) == untouched)
    }
}

@Test func corruptLegacyDataIsPreservedAndAnInvalidDatabaseIsNeverReset() throws {
    let invalid = Data(repeating: 0x7f, count: 1024)
    try withBotDirectory { folder in
        let file = folder.appendingPathComponent("office-v1.json")
        try invalid.write(to: file)
        let archive = try BotArchive(directory: folder)
        #expect(archive.importWarning)
        #expect(try archive.selectedID() == Bot.originalID)
        #expect(try Data(contentsOf: file) == invalid)
    }
    try withBotDirectory { folder in
        let database = folder.appendingPathComponent(BotArchive.filename)
        try invalid.write(to: database)
        #expect(throws: BotError.storage) { try BotArchive(directory: folder) }
        #expect(try Data(contentsOf: database) == invalid)
    }
}
