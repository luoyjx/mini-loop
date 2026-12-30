import Foundation
import Testing
@testable import ProactiveDomain

private let modeling = """
    {"workspaceID":"desk","revision":4,"sources":[],"models":{
      "providers":[{"id":"openai","name":"OpenAI","model":"gpt-6-luna","region":"US","configured":true}],
      "defaultProvider":"openai","dailyBudgetUSD":1.25,"maxOutputTokens":512,
      "usage":{"date":"2026-12-30","requests":1,"inputTokens":21,"outputTokens":12,"costUSD":0.0000081,
               "reservedUSD":0.001,"lastFirstTokenMs":174}},
     "bots":[{"id":"main","name":"Atlas","provider":"inherit","messages":[
        {"role":"user","text":"What should I do?","at":1},
        {"role":"bot","text":"Review the timeline.","at":2,
         "modelInfo":{"provider":"openai","model":"gpt-6-luna","inputTokens":21,"outputTokens":12,
                      "costUSD":0.0000081,"firstTokenMs":174}},
        {"role":"user","text":"Please elaborate.","at":3}],
        "controls":[{"id":"turn","messageID":2,"version":1,"label":"Replying",
                   "actions":[{"key":"stopReply","label":"Stop"}]}]},
        {"id":"other","name":"Legal","provider":"local","messages":[]}]}
    """

private func withModelHistory(_ test: (RouterHistory) throws -> Void) throws {
    let dir = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let client = try WorkspaceRouter(address: "https://example.com", token: "demo")
    let snapshot = try RouterSnapshot.decode(Data(modeling.utf8))
    try test(RouterHistory(directory: dir, client: client, snapshot: snapshot))
}

@Test func nativeModelRequestsPinTheDisplayedProviderAndKeepTheDraftPrivate() throws {
    try withModelHistory { history in
        #expect(history.models?.usage.lastFirstTokenMs == 174)
        #expect(history.effectiveProvider(for: "main") == "openai")
        #expect(history.effectiveProvider(for: "other") == "local")
        try history.saveDraft("Not yet sent", for: "main")
        let command = try history.prepare(.model(botID: "main", provider: "local", previousProvider: "inherit"))
        let json = try #require(JSONSerialization.jsonObject(with: command.body) as? [String: String])
        #expect(json["type"] == "model")
        #expect(json["previousProvider"] == "inherit")
        #expect(json["provider"] == "local")
        #expect(!json.values.contains("Not yet sent"))
        let outgoing = RouterOperation.send(botID: "main", text: "An example")
        let send = try history.prepare(outgoing)
        let first = try #require(JSONSerialization.jsonObject(with: send.body) as? [String: String])
        #expect(first["expectedProvider"] == "openai")
        let disabled = modeling.replacingOccurrences(of: #""configured":true"#, with: #""configured":false"#)
            .replacingOccurrences(of: #""revision":4"#, with: #""revision":5"#)
        try history.accept(RouterSnapshot.decode(Data(disabled.utf8)))
        #expect(history.effectiveProvider(for: "main") == "local")
        #expect(try history.prepare(outgoing).id != send.id)
        #expect(history.bots().first?.draft == "Not yet sent")
        #expect(try history.messagePage(for: "main").lines[1].modelInfo?.firstTokenMs == 174)
    }
}

@Test func nativeReplyExcerptsSurvivePagingWithoutGuessingFromTheActivePrompt() throws {
    try withModelHistory { history in
        let updated = modeling.replacingOccurrences(of: #""revision":4"#, with: #""revision":5"#)
            .replacingOccurrences(of: #""at":3}"#, with: """
                "at":3,"inReplyToText":"ignored"},
                {"role":"bot","at":4,"text":"I couldn’t finish.","inReplyToText":" What   should I do? "},
                {"role":"bot","at":5,"text":"Plan the review.","inReplyToText":"\(String(repeating: "a", count: 110))"}
                """)
        try history.accept(RouterSnapshot.decode(Data(updated.utf8)))
        let historyPage = try history.messagePage(for: "main", limit: 3)
        #expect(historyPage.hasEarlier)
        #expect(historyPage.lines[0].inReplyToText == nil)
        #expect(historyPage.lines[1].inReplyToText == "What should I do?")
        #expect(historyPage.lines[2].inReplyToText?.count == 96)
    }
}

@Test func nativePartialRepliesRequireTheExactWorkspaceRevisionBotControlAndLine() throws {
    let json = """
        {"workspaceID":"desk","revision":4,"replies":[
        {"botID":"main","messageID":2,"id":"turn","text":"Review tomorrow"},
        {"botID":"main","messageID":2,"id":"expired","text":"A stale reply"},
        {"botID":"main","messageID":0,"id":"turn","text":"Old message"},
        {"botID":"other","messageID":2,"id":"turn","text":"Private reply"}]}
        """
    func frame(_ raw: String) throws -> RouterStreams {
        try JSONDecoder().decode(RouterStreams.self, from: Data(raw.utf8))
    }
    try withModelHistory { history in
        let partial = try history.partialReplies(frame(json), for: "main")
        let other = try history.partialReplies(frame(json), for: "other")
        #expect(partial == ["turn":"Review tomorrow"])
        #expect(other.isEmpty)
        for changed in [json.replacingOccurrences(of: "desk", with: "other"),
                        json.replacingOccurrences(of: "revision\":4", with: "revision\":3")] {
            #expect(throws: WorkspaceError.self) { try history.partialReplies(frame(changed), for: "main") }
        }
        for changed in [modeling.replacingOccurrences(of: "stopReply", with: "prepare"),
                        modeling.replacingOccurrences(of: "messageID\":2", with: "messageID\":1"),
                        modeling.replacingOccurrences(of: "costUSD\":0.0000081", with: "costUSD\":-1")] {
            #expect(throws: WorkspaceError.self) { try RouterSnapshot.decode(Data(changed.utf8)) }
        }
    }
}

#if os(macOS)
private func withManagedSettings(_ test: (URL, RouterModelSettings) throws -> Void) throws {
    let fm = FileManager.default
    let dir = fm.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
    try fm.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    defer { try? fm.removeItem(at: dir) }
    let setup = dir.appending(path: "connection.json")
    let text = #"{"url":"http://127.0.0.1:48762","token":"temporary","managedModels":true}"#
    try Data(text.utf8).write(to: setup)
    try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: setup.path)
    let client = try WorkspaceRouter.onMac(file: setup)
    #expect(client.projectFiles == nil)
    #expect(try WorkspaceRouter(address: "https://example.com", token: "example").modelSettings == nil)
    try test(dir, #require(client.modelSettings))
}

@Test func privateModelPreferencesProtectKeysAndRejectOutdatedWrites() throws {
    try withManagedSettings { dir, editor in
        let initial = try editor.read()
        #expect(initial.defaultProvider == "local")
        let added = try editor.apply(.setKey(provider: "openai", key: "test-value-001"), to: initial)
        #expect(added.configured == ["openai"])
        #expect(!String(reflecting: added).contains("test-value-001"))
        let file = dir.appending(path: "models.json")
        let attrs = try FileManager.default.attributesOfItem(atPath: file.path)
        #expect((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)
        let second = try editor.apply(.setKey(provider: "qwen", key: "test-value-002"), to: added)
        #expect(throws: RouterModelSettings.Failure.self) {
            try editor.apply(.removeKey(provider: "openai"), to: added)
        }
        let updated = try editor.apply(.defaults(provider: "openai", dailyBudgetUSD: 0.65, maxOutputTokens: 720), to: second)
        #expect(try editor.read().defaultProvider == "openai")
        let removed = try editor.apply(.removeKey(provider: "openai"), to: updated)
        #expect(removed.defaultProvider == "local" && removed.configured == ["qwen"])
        #expect(removed.dailyBudgetUSD == 0.65 && removed.maxOutputTokens == 720)
        #expect(try !String(contentsOf: file, encoding: .utf8).contains("test-value-001"))
    }
}

@Test func privateModelPreferencesRejectInvalidSettingsUnsafeFilesAndReplacedConnections() throws {
    try withManagedSettings { dir, editor in
        let initial = try editor.read()
        let bad: [RouterModelSettings.Edit] = [
            .setKey(provider: "other", key: "test-value"),
            .setKey(provider: "qwen", key: "contains space"),
            .setKey(provider: "glm", key: "short"),
            .defaults(provider: "glm", dailyBudgetUSD: 1, maxOutputTokens: 512),
            .defaults(provider: "local", dailyBudgetUSD: -1, maxOutputTokens: 512),
            .defaults(provider: "local", dailyBudgetUSD: 1, maxOutputTokens: 63)
        ]
        for edit in bad {
            #expect(throws: RouterModelSettings.Failure.self) { try editor.apply(edit, to: initial) }
        }
        let fm = FileManager.default
        let file = dir.appending(path: "models.json")
        let setup = dir.appending(path: "connection.json")
        #expect(!fm.fileExists(atPath: file.path))
        try fm.createSymbolicLink(at: file, withDestinationURL: setup)
        #expect(throws: RouterModelSettings.Failure.self) { try editor.read() }
        try fm.removeItem(at: file)
        let bytes = Data(#"{"extra":1}"#.utf8)
        try bytes.write(to: file)
        try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        #expect(throws: RouterModelSettings.Failure.self) { try editor.read() }
        #expect(try Data(contentsOf: file) == bytes)
        try fm.removeItem(at: file)
        try Data(#"{"url":"http://127.0.0.1:48762","token":"different","managedModels":true}"#.utf8).write(to: setup)
        #expect(throws: WorkspaceError.self) {
            try editor.apply(.setKey(provider: "qwen", key: "test-value"), to: initial)
        }
        #expect(!fm.fileExists(atPath: file.path))
    }
}
#endif
