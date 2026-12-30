import Foundation
import Testing
@testable import ProactiveDomain

private let legacy = """
    {"workspaceID":"office-1","revision":9,"sources":["Atlas"],
     "bots":[{"id":"work","name":"Atlas","messages":[
       {"role":"user","text":"Remember that Maya owns Atlas.","at":1},
       {"role":"bot","text":"Saved.","at":2}]},
       {"id":"sales","name":"Sales","messages":[]}]}
    """

private let baseline = legacy.replacingOccurrences(of: #""revision":9"#,
    with: #""revision":9,"access":"owner","capabilities":["delta","routines","memory"]"#)

private let patch = """
    {"workspaceID":"office-1","baseRevision":9,"revision":12,"sources":["Legal"],
     "access":"owner","capabilities":["delta","routines","memory"],"selectedID":"review",
     "bots":[{"id":"review","name":"Review","messages":[],"messageStart":0,"messageCount":0},
       {"id":"sales","name":"Sales West","messages":[],"messageStart":0,"messageCount":0},
       {"id":"work","name":"Atlas","messageStart":2,"messageCount":3,"messages":[
          {"role":"bot","text":"Maya owns Atlas.","at":3,"briefSources":[0]}],
        "controls":[{"id":"plan","messageID":1,"version":3,"label":"Paused",
                     "actions":[{"key":"routineResume","label":"Resume"}]}]}]}
    """

private func decodeUpdate(_ text: String = baseline, after old: RouterSnapshot? = nil) throws -> RouterSnapshot {
    try RouterSnapshot.decode(Data(text.utf8), after: old)
}

private func inHistory(_ snapshot: String = baseline,
                       _ test: (RouterHistory, URL) throws -> Void) throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let client = try WorkspaceRouter(address: "https://example.org", token: "demo-access")
    let history = try RouterHistory(directory: folder, client: client, snapshot: decodeUpdate(snapshot))
    try test(history, folder)
}

@Test func nativeDeltaMergesByBotAndChecksReferencesAgainstTheCombinedHistory() throws {
    try inHistory { history, _ in
        #expect(history.snapshot.baseHeader == "office-1:9")
        #expect(history.snapshot.access == .owner)
        try history.saveReadingPosition(1, for: "work")
        try history.saveDraft("Keep this draft", for: "sales")
        let updated = try decodeUpdate(patch, after: history.snapshot)
        #expect(updated.isIncremental)
        #expect(updated.selectedID == "review")
        #expect(try history.accept(updated) == ["work"])
        #expect(history.snapshot.baseHeader == "office-1:12")
        #expect(history.sources == ["Legal"])
        #expect(history.bots().map(\.name) == ["Review", "Sales West", "Atlas"])
        #expect(history.bots()[1].draft == "Keep this draft")
        #expect(history.readingPositions()["work"] == 1)
        let latest = try #require(history.messagePage(for: "work", limit: 1).lines.first)
        #expect(latest.id == 3 && latest.source?.text == "Remember that Maya owns Atlas.")
        let action = try #require(history.controls(for: "work")[2]?.first)
        #expect(action.actions.first?.key == "routineResume")
        #expect(try history.accept(updated).isEmpty)
        #expect(try history.messagePage(for: "work").lines.count == 3)
    }
}

@Test func nativeDeltaRejectsMissingOrMismatchedHistoryBeforeChangingAnything() throws {
    let old = try decodeUpdate()
    #expect(throws: WorkspaceError.self) { try decodeUpdate(patch) }
    for (from, to) in [
        (#""baseRevision":9"#, #""baseRevision":8"#),
        (#""baseRevision":9,"#, ""),
        (#""revision":12"#, #""revision":9"#),
        (#""workspaceID":"office-1""#, #""workspaceID":"other""#),
        (#""messageStart":2"#, #""messageStart":0"#),
        (#""messageStart":2"#, #""messageStart":-1"#),
        (#""messageStart":2,"#, ""),
        (#""messageCount":3"#, #""messageCount":2"#),
        (#""messageCount":3"#, #""messageCount":9223372036854775807"#),
        (#""messageCount":3,"#, ""),
        (#""briefSources":[0]"#, #""briefSources":[1]"#),
        (#""briefSources":[0]"#, #""briefSources":[2]"#),
        (#""messageID":1"#, #""messageID":0"#),
        (#""selectedID":"review""#, #""selectedID":"other""#),
        (#""id":"sales""#, #""id":"elsewhere""#),
        (#""id":"review""#, #""id":"sales""#),
        (#""access":"owner""#, #""access":"unknown""#)
    ] {
        #expect(throws: WorkspaceError.self) {
            try decodeUpdate(patch.replacingOccurrences(of: from, with: to), after: old)
        }
    }
    #expect(old.bots[0].messages.count == 2)
}

@Test func nativeDeltaAcceptsSameRevisionReceiptAndLegacyResponses() throws {
    let old = try decodeUpdate()
    let same = """
        {"workspaceID":"office-1","revision":9,"baseRevision":9,"sources":["Atlas"],
         "access":"owner","capabilities":["delta","routines","memory"],
         "bots":[{"id":"work","name":"Atlas","messages":[],"messageStart":2,"messageCount":2},
                 {"id":"sales","name":"Sales","messages":[],"messageStart":0,"messageCount":0}]}
        """
    let result = try decodeUpdate(same, after: old)
    #expect(result.bots[0].messages.count == 2)
    let fallback = try decodeUpdate(legacy, after: old)
    #expect(fallback.access == .chat)
    #expect(fallback.baseHeader == nil)
    #expect(!fallback.isIncremental)
    let unsafe = try decodeUpdate(baseline.replacingOccurrences(of: "office-1", with: #"office\r\nHost: test"#))
    #expect(unsafe.baseHeader == nil)
}

@Test func nativeDeltaRepairFetchesOneFullSnapshotAndKeepsOnlyAValidCreationReceipt() async throws {
    let old = try decodeUpdate()
    let broken = Data(patch.replacingOccurrences(of: #""messageStart":2"#, with: #""messageStart":4"#).utf8)
    let recovered = baseline
        .replacingOccurrences(of: #""revision":9"#, with: #""revision":13"#)
        .replacingOccurrences(of: #""bots":["#, with: #""bots":[{"id":"review","name":"Review","messages":[]},"#)
    var calls = 0
    let result = try await RouterSnapshot.reconcile(broken, after: old) {
        calls += 1
        return Data(recovered.utf8)
    }
    #expect(calls == 1)
    #expect(result.selectedID == "review" && result.revision == 13)
    #expect(!result.isIncremental)
    for wrong in [baseline, recovered.replacingOccurrences(of: "office-1", with: "other"),
                  recovered.replacingOccurrences(of: "review", with: "not-here")] {
        await #expect(throws: WorkspaceError.self) {
            try await RouterSnapshot.reconcile(broken, after: old) { Data(wrong.utf8) }
        }
    }
    let valid = try await RouterSnapshot.reconcile(Data(patch.utf8), after: old) {
        throw WorkspaceError.disconnected
    }
    #expect(valid.isIncremental)
}

@Test func nativeDeltaPreservesOldCitationsAndBoundedPagesAfterTenThousandMessages() throws {
    let row = #"{"role":"user","text":"An archived note.","at":1}"#
    let old = """
        {"workspaceID":"long","revision":1,"sources":[],"capabilities":["delta"],
         "bots":[{"id":"work","name":"Work","messages":[\(Array(repeating: row, count: 10_000).joined(separator: ","))]}]}
        """
    let update = """
        {"workspaceID":"long","revision":2,"baseRevision":1,"sources":[],"capabilities":["delta"],
         "bots":[{"id":"work","name":"Work","messageStart":10000,"messageCount":10001,
                  "messages":[{"role":"bot","text":"See this note.","at":2,"briefSources":[0,9999]}]}]}
        """
    try inHistory(old) { history, _ in
        let next = try decodeUpdate(update, after: history.snapshot)
        try history.accept(next)
        let tail = try history.messagePage(for: "work")
        #expect(tail.hasEarlier && tail.lines.count == 60)
        #expect(tail.lines.last?.id == 10_001)
        #expect(tail.lines.last?.sources.map(\.id) == [1, 10_000])
        #expect(try history.messagePage(for: "work", around: 1).lines.first?.id == 1)
        #expect(update.utf8.count * 1_000 < old.utf8.count)
    }
}

private func receipt(_ id: String, text: String = "Please review.", role: String = "user",
                     bot: String = "work", version: Int = 10) -> String {
    let row = #"{"role":"\#(role)","text":"\#(text)","at":3,"requestID":"\#(id)"}"#
    let head = baseline.replacingOccurrences(of: #""revision":9"#, with: #""revision":\#(version)"#)
    if bot == "work" { return head.replacingOccurrences(of: #""at":2}]"#, with: #""at":2},\#(row)]"#) }
    return head.replacingOccurrences(of: #""messages":[]"#, with: #""messages":[\#(row)]"#)
}

@Test func nativeLostSendResponseUsesTheExactReceiptEvenAfterReopening() throws {
    for reopening in [false, true] {
        try inHistory { history, folder in
            let op = RouterOperation.send(botID: "work", text: " Please review. ")
            try history.saveDraft(" Please review. ", for: "work")
            try history.saveDraft("Other message", for: "sales")
            let request = try history.prepare(op)
            #expect(history.unconfirmedProvider(for: "work") == "local")
            let updated = try decodeUpdate(receipt(request.id))
            let current: RouterHistory
            if reopening {
                current = try RouterHistory(directory: folder, client: history.client, snapshot: updated)
            } else {
                try history.accept(updated)
                current = history
            }
            #expect(!current.isPending(request))
            #expect(current.unconfirmedProvider(for: "work") == nil)
            #expect(current.bots().map(\.draft) == ["", "Other message"])
            #expect(try current.prepare(op).id != request.id)
        }
    }
}

@Test func nativeSameTextOrAnotherBotCannotConfirmAnUnrelatedSend() throws {
    for fault in ["text", "role", "bot", "id"] {
        try inHistory { history, _ in
            let op = RouterOperation.send(botID: "work", text: "Please review.")
            try history.saveDraft("Please review.", for: "work")
            let request = try history.prepare(op)
            let update = receipt(fault == "id" ? "OtherID" : request.id,
                                 text: fault == "text" ? "Something else" : "Please review.",
                                 role: fault == "role" ? "bot" : "user",
                                 bot: fault == "bot" ? "sales" : "work")
            try history.accept(decodeUpdate(update))
            #expect(history.bots()[0].draft == "Please review.")
            #expect(history.isPending(request))
            #expect(try history.prepare(op).id == request.id)
        }
    }
}

@Test func nativeEditingBeforeReceiptPreservesTheDraftEvenAfterUndo() throws {
    try inHistory { history, folder in
        try history.saveDraft("Please review.", for: "work")
        let request = try history.prepare(.send(botID: "work", text: "Please review."))
        try history.saveDraft("My next question", for: "work")
        try history.saveDraft("Please review.", for: "work")
        let current = try RouterHistory(directory: folder, client: history.client, snapshot: decodeUpdate(receipt(request.id)))
        #expect(!current.isPending(request))
        #expect(current.bots()[0].draft == "Please review.")
    }
}

@Test func nativeReadOnlyGrantCannotPrepareAnyMutationButKeepsDrafts() throws {
    try inHistory(baseline.replacingOccurrences(of: "owner", with: "read")) { history, _ in
        try history.saveDraft("Local only", for: "work")
        for op in [RouterOperation.send(botID: "work", text: "Local only"), .create("Private"),
                   .rename(botID: "work", name: "New", previousName: "Atlas"),
                   .model(botID: "work", provider: "local", previousProvider: "inherit")] {
            #expect(throws: WorkspaceError.self) { try history.prepare(op) }
        }
        #expect(history.bots()[0].draft == "Local only")
        #expect(history.unconfirmedProvider(for: "work") == nil)
    }
}

@Test func nativeFailedDraftWriteSurvivesUntilLocalStorageRecovers() throws {
    try inHistory { history, folder in
        let drafts = folder.appending(path: "RouterDrafts", directoryHint: .isDirectory)
        let hidden = folder.appending(path: "held", directoryHint: .isDirectory)
        try FileManager.default.moveItem(at: drafts, to: hidden)
        #expect(throws: (any Error).self) { try history.saveDraft("Unsent", for: "work") }
        #expect(history.unsavedDrafts["work"] == "Unsent")
        #expect(history.bots()[0].draft == "Unsent")
        try FileManager.default.moveItem(at: hidden, to: drafts)
        try history.saveDraft("Another draft", for: "sales")
        #expect(history.unsavedDrafts.isEmpty)
        let restored = try RouterHistory(directory: folder, client: history.client, snapshot: decodeUpdate())
        #expect(restored.bots().map(\.draft) == ["Unsent", "Another draft"])
    }
}
