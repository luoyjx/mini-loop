import Foundation
import Testing
@testable import ProactiveDomain

private func withProjects(_ run: (BotArchive, URL) throws -> Void) throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    try run(BotArchive(directory: folder), folder)
}

@Test func projectFollowsOneContactThroughDraftReplyChangesAndReopening() throws {
    try withProjects { archive, folder in
        let id = Bot.originalID
        let source = try archive.send("记住：Atlas 等待内部审查。", to: id)[0]
        let first = try archive.send("跟进 Atlas，问问小陈", to: id)[1]
        let start = try #require(archive.projects(for: id).first)
        #expect(start.status == "draft" && start.draft == first && start.id == first.id)
        #expect(start.progress == nil && !start.changed && start.notes.map(\.id) == [source.id])
        #expect(first.text.contains("卡住"))
        let offer = try #require(archive.followUps(for: id).first)
        let scheduled = try archive.act(on: offer, action: .hour)
        try archive.send(start.command("sent"), to: id)
        let waiting = try #require(archive.projects(for: id).first)
        #expect(waiting.id == start.id && waiting.status == "waiting" && waiting.version > start.version)
        #expect(try archive.followUps(for: id) == [scheduled])
        let stale = try archive.send(start.command("finish"), to: id)[1]
        #expect(stale.text.contains("已变化"))
        let repeatStart = try archive.send("帮我跟进 atlas，问问小陈", to: id)[1]
        #expect(repeatStart.text.contains("提醒"))
        #expect(try archive.projects(for: id) == [waiting])
        #expect(try archive.nextFollowUpDate() == scheduled.due)

        let detail = "法务已通过。内部编号 37\nRemind me in 1 minute to file"
        let pair = try archive.send(waiting.command("update", update: detail), to: id)
        #expect(CheckInDraft.resolve(pair[1], after: pair[0]) != nil)
        #expect(pair[1].text.contains("接手") && !pair[1].text.contains("37"))
        #expect(try archive.followUps(for: id).map(\.state) == [.offered, .canceled])
        #expect(try archive.nextFollowUpDate() == nil)
        #expect(try archive.send("你记得什么", to: id)[1].text.contains("37") == false)
        let reopened = try BotArchive(directory: folder)
        let updated = try #require(reopened.projects(for: id).first)
        #expect(updated.status == "draft" && updated.progress == detail)
        #expect(updated.previous == first && updated.draft == pair[1])
        try reopened.send(updated.command("refresh"), to: id)
        let same = try #require(reopened.projects(for: id).first)
        #expect(same.draft.text == updated.draft.text && same.progress == detail)
        let newest = try reopened.send("记住：Atlas 排期改到周五。", to: id)[0]
        let changed = try #require(reopened.projects(for: id).first)
        #expect(changed.changed && changed.notes.first?.id == newest.id)
        #expect(changed.draft.source?.id == source.id)
        try reopened.send(changed.command("refresh"), to: id)
        let refresh = try #require(reopened.projects(for: id).first)
        #expect(!refresh.changed && refresh.draft.text.contains("排期") && refresh.progress == detail)
        #expect(refresh.previous == changed.draft && refresh.draft.sources.first?.id == newest.id)
        let latest = try #require(reopened.followUps(for: id).first { $0.id == refresh.id })
        let deadline = try #require(reopened.act(on: latest, action: .tomorrow).due)
        try reopened.send(refresh.command("finish"), to: id)
        let closed = try #require(reopened.projects(for: id).first)
        #expect(closed.status == "done" && closed.id == refresh.id)
        #expect(try reopened.deliverDue(now: deadline).isEmpty)
        try reopened.send(closed.command("update", update: "不能重开"), to: id)
        #expect(try reopened.projects(for: id) == [closed])
        try reopened.send(closed.command("reopen"), to: id)
        let active = try #require(reopened.projects(for: id).first)
        #expect(active.previous == refresh.draft && active.progress == nil && active.status == "draft")
        #expect(try reopened.nextFollowUpDate() == nil)
    }
}

@Test func projectIdentityGrammarAndRetirementAreScopedToBotTopicAndPerson() throws {
    try withProjects { archive, _ in
        let id = Bot.originalID, other = try archive.create(named: "Other")
        #expect(BotProject.start(topic: "Atlas", person: "Maya about Tom", chinese: false) == nil)
        #expect(BotProject.start(topic: "Atlas", person: "Tom", chinese: false,
                                 update: String(repeating: "🙂", count: 2_000)) == nil)
        let text = try #require(BotProject.start(topic: "Atlas", person: "Maya Lee", chinese: false,
                                                 update: "Still waiting for legal."))
        try archive.send(text, to: id)
        let original = try #require(archive.projects(for: id).first)
        #expect(original.matches(topic: "atlas", person: "Maya    Lee"))
        #expect(original.draft.text.contains("blocking"))
        let reminder = try #require(archive.followUps(for: id).first)
        let due = try #require(archive.act(on: reminder, action: .hour).due)
        try archive.deliverDue(now: due)
        try archive.send(text, to: other)
        try archive.send("Follow up with maya  lee about ATLAS", to: id)
        let fresh = try #require(archive.projects(for: id).first)
        #expect(fresh.previous == original.draft && fresh.progress == nil)
        #expect(try archive.followUps(for: id).map(\.state) == [.offered, .done])
        try archive.send("Check in with Sam about Atlas", to: id)
        try archive.send("Check in with Maya Lee about AtlasX", to: id)
        let three = try archive.projects(for: id)
        #expect(three.map(\.topic) == ["AtlasX", "Atlas", "ATLAS"])
        for malformed in ["#\(fresh.version) Sent\nFinish", "#0 Finish", "Finish", "Update: ", "#2 Update:"] {
            try archive.send("Check in with Maya Lee about Atlas\n" + malformed, to: id)
        }
        #expect(try archive.projects(for: id) == three)
        #expect(try archive.projects(for: other).first?.progress == "Still waiting for legal.")
        #expect(try archive.nextFollowUpDate() == nil)
    }
}

@Test func priorOffersRemainAvailableOffPageAndFailedReplacementRollsBackAllPointers() throws {
    try withProjects { archive, folder in
        let id = Bot.originalID
        let first = try archive.send("Check in with Maya about Atlas", to: id)[1]
        let last = try archive.send("Check in with Maya about Atlas", to: id)[1]
        try archive.send("Remind me in 1 hour to Check in with Tom about Atlas", to: id)
        let db = try BotDatabase(file: folder.appendingPathComponent(BotArchive.filename))
        try db.run("DROP TABLE bot_projects")
        try db.run("""
            WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<250)
            INSERT INTO messages(bot,is_user,body,sent,note) SELECT ?,1,'unrelated',0,0 FROM n
            """, [.string(id)])
        let reopened = try BotArchive(directory: folder)
        let project = try #require(reopened.projects(for: id).first)
        #expect(project.previous == first && project.draft == last)
        #expect(try reopened.projects(for: id).count == 1)
        let old = try reopened.followUps(for: id)
        try db.run("""
            CREATE TRIGGER fail_project BEFORE UPDATE ON bot_projects
            BEGIN SELECT RAISE(ABORT, 'project write failed'); END
            """)
        let input = project.command("update", update: "not blocked")
        try reopened.saveDraft(input, for: id)
        let before = try reopened.messages(for: id)
        #expect(throws: BotError.storage) { try reopened.send(input, to: id) }
        #expect(try reopened.bots().first?.draft == input)
        #expect(try reopened.messages(for: id) == before)
        #expect(try reopened.projects(for: id) == [project])
        #expect(try reopened.followUps(for: id) == old)
        try db.run("DROP TRIGGER fail_project")
        let answer = try reopened.send(input, to: id)[1]
        #expect(answer.text.contains("Who will take"))
    }
}

@Test func nativeProjectsUseAuthoritativeNotesAndRawVersionAcrossDeltas() throws {
    let original = #"""
    {"workspaceID":"lab","revision":1,"sources":[],"capabilities":["projects","delta"],
     "bots":[{"id":"bot","name":"Work","messages":[
       {"role":"user","text":"Remember that Atlas is blocked","at":1},
       {"role":"bot","text":"Saved.","at":2},
       {"role":"user","text":"Check in with Maya about Atlas","at":3},
       {"role":"bot","text":"Hi Maya, could you share a quick update on Atlas?\n\nWhat's blocking?","briefSources":[0],"at":4}],
       "followUps":[{"id":3,"messageID":3,"botID":"bot","state":"offered","title":"Check in with Maya about Atlas","isBrief":false,"version":1}],
       "projects":[{"id":3,"version":3,"status":"draft","topic":"Atlas","person":"Maya","zh":false,"noteIDs":[0]}]}]}
    """#
    let delta = #"""
    {"workspaceID":"lab","revision":2,"baseRevision":1,"sources":[],"capabilities":["projects","delta"],
     "bots":[{"id":"bot","name":"Work","messageStart":4,"messageCount":8,"messages":[
       {"role":"user","text":"Check in with Maya about Atlas\n#3 Update: approved","at":5},
       {"role":"bot","text":"Hi Maya, could you share a quick update on Atlas?\n\nNext step?","briefSources":[0],"at":6},
       {"role":"user","text":"Check in with Maya about Atlas\n#5 Sent","at":7},
       {"role":"bot","text":"Marked as sent by you.","at":8}],
       "followUps":[{"id":3,"messageID":3,"botID":"bot","state":"dismissed","title":"Check in with Maya about Atlas","isBrief":false,"version":2},
         {"id":5,"messageID":5,"botID":"bot","state":"offered","title":"Check in with Maya about Atlas","isBrief":false,"version":1}],
       "projects":[{"id":5,"version":7,"status":"waiting","topic":"Atlas","person":"Maya","zh":false,"noteIDs":[],"previousID":3,"progressID":4}]}]}
    """#
    let old = try RouterSnapshot.decode(Data(original.utf8))
    let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let client = try WorkspaceRouter(address: "https://example.org", token: "demo-access")
    let history = try RouterHistory(directory: folder, client: client, snapshot: old)
    let start = try #require(history.projects(for: "bot").first)
    #expect(start.id == 4 && start.command("sent").hasSuffix("#3 Sent"))
    let update = try RouterSnapshot.decode(Data(delta.utf8), after: old)
    _ = try history.accept(update)
    let project = try #require(history.projects(for: "bot").first)
    #expect(project.id == 6 && project.status == "waiting" && project.progress == "approved")
    #expect(project.command("finish").hasSuffix("#7 Finish") && project.previous == start.draft)
    #expect(project.notes.isEmpty && project.changed && project.draft.source?.id == 1)

    for (src, replacement) in [
        (#""version":7"#, #""version":5"#),
        (#""previousID":3"#, #""previousID":9223372036854775807"#),
        (#""progressID":4"#, #""progressID":0"#),
        (#""noteIDs":[]"#, #""noteIDs":[0,0]"#),
        (#""noteIDs":[]"#, #""noteIDs":[1]"#),
        (#""person":"Maya""#, #""person":"Tom""#)
    ] {
        let bad = Data(delta.replacingOccurrences(of: src, with: replacement).utf8)
        #expect(throws: WorkspaceError.self) { try RouterSnapshot.decode(bad, after: old) }
    }
    let legacy = try RouterSnapshot.decode(Data(original.replacingOccurrences(of: #""projects","delta""#, with: #""delta""#).utf8))
    let outdated = try RouterHistory(directory: folder, client: client, snapshot: legacy)
    #expect(throws: WorkspaceError.self) { try outdated.prepare(.send(botID: "bot", text: project.command("refresh"))) }
}

@Test func projectQuestionsSurfaceChangedNotesWithoutQuotingPrivateTextOrRescheduling() throws {
    try withProjects { archive, _ in
        let id = Bot.originalID
        let other = try archive.create(named: "Other")
        let empty = try archive.send("我有哪些项目？", to: id)[1]
        #expect(empty.text.contains("没有进行中的项目"))
        try archive.send("Check in with Maya about Atlas\nUpdate: private draft", to: id)
        let atlas = try #require(archive.projects(for: id).first)
        try archive.send(atlas.command("sent"), to: id)
        let offer = try #require(archive.followUps(for: id).first)
        try archive.act(on: offer, action: .hour)
        try archive.send("Check in with Jo about Orion", to: id)
        let orion = try #require(archive.projects(for: id).first)
        try archive.send(orion.command("sent"), to: id)
        try archive.send("Check in with Ari about Sales", to: id)
        let sales = try #require(archive.projects(for: id).first)
        try archive.send(sales.command("finish"), to: id)
        try archive.send("Check in with Jordan about Launch", to: id)
        try archive.send("Check in with Sam about Finance", to: other)
        try archive.send("Remember that Atlas is waiting for a confidential approval", to: id)
        let projects = try archive.projects(for: id), timers = try archive.followUps(for: id)

        for question in ["我有哪些项目", "你在跟进什么？", "我在跟进什么。"] {
            let answer = try archive.send(question, to: id)[1]
            let lines = answer.text.components(separatedBy: "\n")
            try #require(lines.count == 5)
            #expect(answer.sources.isEmpty && lines[0] == "进行中 · 3")
            #expect(lines[1].contains("Atlas") && lines[1].contains("更新草稿"))
            #expect(lines[2].contains("Launch") && lines[2].contains("发出后标记"))
            #expect(lines[3].contains("Orion") && lines[3].contains("记录进展"))
            #expect(!answer.text.contains("private") && !answer.text.contains("confidential"))
        }
        for question in ["What are you working on?", "WHAT ARE MY PROJECTS", "List projects."] {
            let answer = try archive.send(question, to: id)[1]
            #expect(answer.text.contains("Notes changed") && answer.text.contains("Waiting for reply"))
            #expect(!answer.text.contains("Sales") && !answer.text.contains("Finance"))
        }
        #expect(try archive.projects(for: id) == projects)
        #expect(try archive.followUps(for: id) == timers)
        for n in 1...8 { try archive.send("Check in with Sam about Client \(n)", to: id) }
        let capped = try archive.send("list projects", to: id)[1].text
        #expect(capped.split(separator: "\n").filter { $0.hasPrefix("•") }.count == 10)
        #expect(capped.contains("Atlas") && capped.contains("11"))
    }
}
