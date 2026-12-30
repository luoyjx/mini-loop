import Foundation
import Testing
@testable import ProactiveDomain

private let firstSnapshot = """
    {"workspaceID":"shared","revision":7,"timeZone":"America/New_York","sources":["Atlas"],
     "bots":[{"id":"proactive","name":"Proactive","messages":[
       {"role":"user","text":"Remember that Maya owns Atlas.","at":1},
       {"role":"bot","text":"Noted.","at":1},
       {"role":"user","text":"Brief me on Atlas in 10 seconds","at":2},
       {"role":"bot","text":"Scheduled.","at":2},
       {"role":"bot","text":"Atlas brief","at":12,"briefSources":[0]}],
       "controls":[{"id":"job","messageID":1,"version":8,"label":"Needs input","actions":[{"key":"resume","label":"Use latest notes"}]}],
       "followUps":[{"id":3,"messageID":4,"botID":"proactive","version":2,"state":"delivered","due":12,"title":"Atlas","isBrief":true}]},
       {"id":"bot-1","name":"Hiring","messages":[],"controls":[],"followUps":[]}]}
    """

private func decoded(_ text: String = firstSnapshot) throws -> RouterSnapshot {
    try RouterSnapshot.decode(Data(text.utf8))
}

private func withRouter(_ test: (RouterHistory, URL, WorkspaceRouter) throws -> Void) throws {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let client = try WorkspaceRouter(address: "https://example.org", token: "demo-access")
    let history = try RouterHistory(directory: folder, client: client, snapshot: decoded())
    try test(history, folder, client)
}

@Test func routerRequiresTLSForManualSetupAndPrivateLoopbackForAutomaticSetup() throws {
    for address in ["http://localhost:8080", "http://127.0.0.1:48762", "https://u:r@example.org",
                    "https://example.org?token=example", "https://example.org#test", "ftp://example.org"] {
        #expect(throws: WorkspaceError.self) { try WorkspaceRouter(address: address, token: "test") }
    }
    for token in ["", " ", "not a token", "foo\nbar"] {
        #expect(throws: WorkspaceError.self) { try WorkspaceRouter(address: "https://example.org", token: token) }
    }
    #if os(macOS)
    let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: file) }
    for host in ["example.org", "127.0.0.1"] {
        try Data(#"{"url":"http://\#(host):48762","token":"example-local"}"#.utf8).write(to: file)
        try FileManager.default.setAttributes([.posixPermissions: 0o644], ofItemAtPath: file.path)
        #expect(throws: WorkspaceError.self) { try WorkspaceRouter.onMac(file: file) }
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        if host == "example.org" {
            #expect(throws: WorkspaceError.self) { try WorkspaceRouter.onMac(file: file) }
        } else {
            let setup = try WorkspaceRouter.onMac(file: file)
            #expect(setup.phonePreview?.path == "/connected/phone.html")
            #expect(setup.phonePreview?.query == nil)
            #expect(setup.phonePreview?.fragment?.hasPrefix("token=") == true)
        }
    }
    #endif
}

@Test func routerRejectsDuplicateBotsForgedSourcesAndControlsOnUserMessages() throws {
    for (a, b) in [
        (#""id":"bot-1""#, #""id":"proactive""#),
        (#""messageID":1"#, #""messageID":0"#),
        (#""messageID":4"#, #""messageID":9"#),
        (#""botID":"proactive""#, #""botID":"bot-1""#),
        (#""briefSources":[0]"#, #""briefSources":[0,0]"#),
        (#""briefSources":[0]"#, #""briefSources":[1]"#),
        (#""briefSources":[0]"#, #""briefSources":[9]"#)
    ] {
        #expect(throws: WorkspaceError.self) {
            try decoded(firstSnapshot.replacingOccurrences(of: a, with: b))
        }
    }
}

@Test func routerProjectionPreservesAbsoluteMessageReferencesAndExactControlVersions() throws {
    try withRouter { history, _, _ in
        let page = try history.messagePage(for: "proactive", limit: 1)
        let last = try #require(page.lines.first)
        #expect(page.hasEarlier && !page.hasLater && last.id == 5)
        #expect(last.source?.id == 1)
        #expect(last.source?.text == "Remember that Maya owns Atlas.")
        #expect(try history.messages(for: "proactive", before: 5, limit: 2).map(\.id) == [3, 4])
        #expect(try history.messages(for: "proactive", after: 2, limit: 2).map(\.id) == [3, 4])
        #expect(try history.matchingMessages(for: "proactive", containing: "ATLAS")() == [1, 3, 5])
        #expect(try history.matchingMessages(for: "bot-1", containing: "Atlas")().isEmpty)
        let reminder = try #require(history.followUps(for: "proactive").first)
        #expect(reminder.id == 4 && reminder.messageID == 5)
        let action = try history.prepare(.act(reminder, .done))
        let data = try #require(JSONSerialization.jsonObject(with: action.body) as? [String: Any])
        #expect(data["workspaceID"] as? String == "shared")
        #expect(data["id"] as? Int == 3)
        #expect(data["messageID"] as? Int == 4)
        #expect(data["version"] as? Int == 2)
        let item = try #require(history.controls(for: "proactive")[2]?.first)
        let op = RouterOperation.control(botID: "proactive", item: item, action: "resume")
        let control = try #require(JSONSerialization.jsonObject(with: history.prepare(op).body) as? [String: Any])
        #expect(control["version"] as? Int == 8)
        #expect(control["id"] as? String == "job")
        #expect(throws: WorkspaceError.self) {
            try history.prepare(.control(botID: "proactive", item: item, action: "unknown"))
        }
    }
}

@Test func routerKeepsDraftAndRetryScopedToEndpointWorkspaceAndBot() throws {
    try withRouter { history, folder, client in
        let op = RouterOperation.send(botID: "proactive", text: "My first draft")
        try history.saveDraft("My first draft", for: "proactive")
        try history.saveDraft("Private second draft", for: "bot-1")
        try history.saveReadingPosition(2, for: "proactive")
        try history.select("bot-1")
        let pending = try history.prepare(op)
        #expect(!String(decoding: pending.body, as: UTF8.self).contains("Private second draft"))
        let reopened = try RouterHistory(directory: folder, client: client, snapshot: decoded())
        #expect(try reopened.selectedID() == "bot-1")
        #expect(reopened.readingPositions()["proactive"] == 2)
        #expect(try reopened.prepare(op).id == pending.id)
        try reopened.saveDraft("I edited it", for: "proactive")
        try reopened.finish(pending, sentDraft: "My first draft", botID: "proactive")
        #expect(reopened.bots().first?.draft == "I edited it")
        #expect(try reopened.prepare(op).id != pending.id)
        let separate = try RouterHistory(directory: folder, client: client,
                                          snapshot: decoded(firstSnapshot.replacingOccurrences(of: "shared", with: "other")))
        let otherHost = try WorkspaceRouter(address: "https://other.example.org", token: "test")
        let remote = try RouterHistory(directory: folder, client: otherHost, snapshot: decoded())
        #expect(separate.bots().allSatisfy { $0.draft.isEmpty })
        #expect(remote.bots().allSatisfy { $0.draft.isEmpty })
        let files = try FileManager.default.contentsOfDirectory(at: folder.appending(path: "RouterDrafts"),
                                                               includingPropertiesForKeys: nil)
        for url in files {
            let saved = try String(contentsOf: url, encoding: .utf8)
            #expect(!saved.contains("demo-access") && !saved.contains("Maya"))
        }
        #expect(!FileManager.default.fileExists(atPath: folder.appending(path: BotArchive.filename).path))
    }
}

@Test func routerRefusesWorkspaceSubstitutionAndLateRevisions() throws {
    try withRouter { history, _, _ in
        let next = firstSnapshot.replacingOccurrences(of: #""revision":7"#, with: #""revision":8"#)
            .replacingOccurrences(of: "Hiring", with: "Recruiting")
            .replacingOccurrences(of: #""messages":[]"#, with: #""messages":[{"role":"bot","text":"Ready","at":14}]"#)
        let changed = try history.accept(decoded(next))
        let late = try history.accept(decoded())
        #expect(changed == ["bot-1"])
        #expect(late.isEmpty)
        #expect(history.revision == 8)
        #expect(history.bots().last?.name == "Recruiting")
        #expect(throws: WorkspaceError.self) {
            try history.accept(decoded(firstSnapshot.replacingOccurrences(of: "shared", with: "other")))
        }
        #expect(throws: WorkspaceError.self) {
            try history.accept(decoded(firstSnapshot.replacingOccurrences(of: #""revision":7"#, with: #""revision":9"#)))
        }
    }
}

#if os(macOS)
private func projectFixture(_ run: (URL, RouterProjectFiles, URL) throws -> Void) throws {
    let fm = FileManager.default
    let folder = fm.temporaryDirectory.resolvingSymlinksInPath().appending(path: UUID().uuidString)
    try fm.createDirectory(at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
    defer { try? fm.removeItem(at: folder) }
    let setup = folder.appending(path: "connection.json")
    let project = folder.appending(path: "Launch notes.md")
    try Data("# Private project notes".utf8).write(to: project)
    let client = try WorkspaceRouter(address: "https://example.org", token: "test")
    #expect(client.projectFiles == nil)
    for enabled in [false, true] {
        let json = #"{"url":"http://127.0.0.1:48762","token":"example-local","managedSources":\#(enabled)}"#
        try Data(json.utf8).write(to: setup)
        try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: setup.path)
        let host = try WorkspaceRouter.onMac(file: setup)
        if enabled {
            let picker = try #require(host.projectFiles)
            try run(folder, picker, project)
        } else {
            #expect(host.projectFiles == nil)
        }
    }
}

@Test func projectFilesRequireExplicitGrantAndKeepOtherEntriesAfterRevocation() throws {
    try projectFixture { folder, grants, file in
        let list = folder.appending(path: "sources.json")
        #expect(try grants.entries().isEmpty)
        for alias in ["", ".hidden", "Needs space", "a/", "_first", String(repeating: "a", count: 65), "á"] {
            #expect(throws: RouterProjectFiles.Failure.self) { try grants.add(file, as: alias, reserved: []) }
        }
        #expect(throws: RouterProjectFiles.Failure.self) { try grants.add(file, as: "atlas", reserved: ["AtLaS"]) }
        #expect(!FileManager.default.fileExists(atPath: list.path))
        let added = try grants.add(file, as: "Legal_1-2", reserved: ["Atlas"])
        let row = try #require(added.first)
        let attrs = try FileManager.default.attributesOfItem(atPath: list.path)
        #expect((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)
        let dictionary = try JSONDecoder().decode([String: String].self, from: Data(contentsOf: list))
        #expect(dictionary == ["Legal_1-2": file.path])
        #expect(throws: RouterProjectFiles.Failure.self) { try grants.add(file, as: "LEGAL_1-2", reserved: []) }
        let second = folder.appending(path: "Other.txt")
        try Data("Other notes".utf8).write(to: second)
        _ = try grants.add(second, as: "Other", reserved: [])
        try FileManager.default.removeItem(at: file)
        let left = try grants.remove(row)
        #expect(left.count == 1 && left.first?.file == second)
        _ = try grants.add(second, as: "Legal_1-2", reserved: [])
        #expect(throws: RouterProjectFiles.Failure.self) { try grants.remove(row) }
        #expect(try grants.entries().count == 2)
        #expect(try String(contentsOf: second, encoding: .utf8) == "Other notes")
    }
}

@Test func projectFilesRefuseUnknownDataLinksOrReplacedConnections() throws {
    try projectFixture { folder, grants, file in
        let list = folder.appending(path: "sources.json")
        let fm = FileManager.default
        let link = folder.appending(path: "link.md")
        try fm.createSymbolicLink(at: link, withDestinationURL: file)
        #expect(throws: RouterProjectFiles.Failure.self) { try grants.add(link, as: "Link", reserved: []) }
        try fm.createSymbolicLink(at: list, withDestinationURL: file)
        #expect(throws: RouterProjectFiles.Failure.self) { try grants.add(file, as: "Legal", reserved: []) }
        try fm.removeItem(at: list)
        for (raw, mode) in [(#"{"user":"other"}"#, 0o600), ("{}", 0o644), ("[]", 0o600),
                            (#"{"a":"/one.md","a":"/two.txt"}"#, 0o600)] {
            let bytes = Data(raw.utf8)
            try bytes.write(to: list)
            try fm.setAttributes([.posixPermissions: mode], ofItemAtPath: list.path)
            #expect(throws: RouterProjectFiles.Failure.self) { try grants.add(file, as: "Legal", reserved: []) }
            #expect(try Data(contentsOf: list) == bytes)
        }
        try fm.removeItem(at: list)
        let setup = folder.appending(path: "connection.json")
        try Data(#"{"url":"http://127.0.0.1:48762","token":"other","managedSources":true}"#.utf8).write(to: setup)
        #expect(throws: WorkspaceError.self) { try grants.add(file, as: "Legal", reserved: []) }
        #expect(!fm.fileExists(atPath: list.path))
    }
}
#endif
