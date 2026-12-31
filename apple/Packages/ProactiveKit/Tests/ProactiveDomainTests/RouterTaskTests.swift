import Foundation
import Testing
@testable import ProactiveDomain

private let taskWire = """
{"workspaceID":"studio","revision":15,"sources":[],"access":"chat","capabilities":["delta"],
 "execution":{"hosts":[{"id":"local","label":"Office Mac","botIDs":["atlas"],"online":true,"remote":false},
                       {"id":"cloud","label":"Team worker","online":true,"remote":true}],
              "device":"Work phone","permissions":["dispatch","stop","send"],"scoped":true,"mailFrom":"a@example.org"},
 "bots":[{"id":"atlas","name":"Atlas","messages":[
  {"role":"bot","text":"Draft an update?","at":10},
  {"role":"bot","text":"Ready for review","at":30}],
 "controls":[{"id":"task","label":"Review email","version":5,"messageID":0,
  "actions":[{"key":"send","label":"Send once"},{"key":"edit","label":"Edit"}],
  "card":{"kind":"email","phase":"review","hostID":"local","host":"Office Mac","remote":false,
    "instruction":"New date","body":"Friday","revision":2,"resultMessageID":1,
    "to":"m@example.org","subject":"Launch","from":"a@example.org","expiresAt":4102444800,
    "decisionID":"6C35A293-5224-4318-943F-1DE2E1F2E102",
    "detail":"Approve this email","updatedAt":43,"requestID":"original"}}]}]}
"""

private func taskHistory(_ directory: URL, token: String = "phone", wire: String = taskWire) throws -> RouterHistory {
    try RouterHistory(directory: directory, client: WorkspaceRouter(address: "https://example.org", token: token),
                      snapshot: RouterSnapshot.decode(Data(wire.utf8)))
}

@Test func nativeDispatchRequiresScopeAndExplicitFields() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let history = try taskHistory(directory)
    let execution = try #require(history.snapshot.execution)
    #expect(execution.device == "Work phone")
    #expect(execution.canDispatch(to: execution.hosts[0], for: "atlas"))
    #expect(!execution.canDispatch(to: execution.hosts[1], for: "atlas"))
    #expect(!execution.canDispatch(to: execution.hosts[0], for: "other"))
    #expect(throws: WorkspaceError.self) { try history.prepare(.create("Other")) }
    let remote = RouterDispatch(hostID: "cloud", kind: .brief, instruction: "Friday")
    #expect(throws: WorkspaceError.self) { try history.prepare(.dispatch(botID: "atlas", task: remote)) }
    let local = RouterDispatch(hostID: "local", kind: .brief, instruction: "Friday",
                               to: "other@example.com", subject: "Do not include")
    #expect(throws: BotError.self) { try history.prepare(.dispatch(botID: "other", task: local)) }
    let first = try history.prepare(.dispatch(botID: "atlas", task: local))
    let result = try #require(JSONSerialization.jsonObject(with: first.body) as? [String: String])
    #expect(result == ["type": "dispatch", "workspaceID": "studio", "requestID": first.requestID,
                       "botID": "atlas", "hostID": "local", "kind": "brief", "instruction": "Friday"])
    try history.saveDraft("My private notes", for: "atlas")
    let other = try taskHistory(directory, token: "second")
    #expect(other.bots().first?.draft == "")
    let reopened = try taskHistory(directory)
    #expect(try reopened.prepare(.dispatch(botID: "atlas", task: local)).requestID == first.requestID)
    #expect(reopened.bots().first?.draft == "My private notes")
}

@Test func nativeStartBindsOnlyTheDisplayedTaskHost() throws {
    let wire = """
    {"id":"task","label":"Prepare brief","version":2,"messageID":0,
     "actions":[{"key":"start","label":"Start"}],
     "card":{"kind":"brief","phase":"proposed","hostID":"worker-7","host":"Team Mac","remote":true,
             "instruction":"Prepare a memo","body":"","revision":0,"detail":"Review target","updatedAt":23}}
    """
    let task = try JSONDecoder().decode(RouterControl.self, from: Data(wire.utf8))
    let generic = RouterControl(id: "routine", messageID: 0, version: 1,
                                label: "Start routine", actions: task.actions, card: nil)
    for item in [task, generic] {
        let start = RouterOperation.control(botID: "atlas", item: item, action: "start")
        let payload = try start.payload(workspaceID: "studio", requestID: "start", expectedProvider: "local")
        let fields = try #require(JSONSerialization.jsonObject(with: payload) as? [String: Any])
        #expect(fields["hostID"] as? String == (item.id == "task" ? "worker-7" : nil))
        #expect(fields["decisionID"] == nil)
    }
}

@Test func nativeTaskReviewBindsVersionAndKeepsExternalSendSeparate() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let history = try taskHistory(directory)
    let row = try #require(history.controls(for: "atlas")[1]?.first)
    let card = try #require(row.card)
    #expect(card.resultMessageID == 1 && card.reviewComplete)
    #expect(!card.canSend(at: Date(timeIntervalSince1970: 4_102_444_800)))
    let send = try history.prepare(.control(botID: "atlas", item: row, action: "send"))
    let fields = try #require(JSONSerialization.jsonObject(with: send.body) as? [String: Any])
    #expect(fields["version"] as? Int == 5)
    #expect(fields["action"] as? String == "send")
    #expect(fields["decisionID"] as? String == "6C35A293-5224-4318-943F-1DE2E1F2E102")
    #expect(fields["body"] == nil && fields["to"] == nil && fields["hostID"] == nil)
    #expect(throws: WorkspaceError.self) {
        try history.prepare(.control(botID: "atlas", item: row, action: "send", editedBody: "Changed"))
    }
    let edit = try history.prepare(.control(botID: "atlas", item: row, action: "edit", editedBody: "Monday"))
    let changed = try #require(JSONSerialization.jsonObject(with: edit.body) as? [String: Any])
    #expect(changed["body"] as? String == "Monday")
    #expect(changed["decisionID"] == nil)
    let next = taskWire.replacingOccurrences(of: #""version":5"#, with: #""version":6"#)
        .replacingOccurrences(of: #""revision":15"#, with: #""revision":16"#)
    try history.accept(RouterSnapshot.decode(Data(next.utf8)))
    #expect(throws: WorkspaceError.self) { try history.prepare(.control(botID: "atlas", item: row, action: "send")) }
}

@Test func nativeTaskRejectsBrokenReferencesAndIncompleteApprovals() {
    for (target, replacement) in [
        (#""resultMessageID":1"#, #""resultMessageID":0"#),
        (#""resultMessageID":1"#, #""resultMessageID":2"#),
        (#""phase":"review""#, #""phase":"draft""#),
        (#""expiresAt":4102444800,"#, ""),
        (#""decisionID":"6C35A293-5224-4318-943F-1DE2E1F2E102","#, ""),
        (#""6C35A293-5224-4318-943F-1DE2E1F2E102""#, "\"\""),
        (#""to":"m@example.org""#, #""to":"""#),
        (#""id":"cloud""#, #""id":"local""#)
    ] {
        let invalid = taskWire.replacingOccurrences(of: target, with: replacement)
        #expect(throws: WorkspaceError.self) { try RouterSnapshot.decode(Data(invalid.utf8)) }
    }
}

#if os(macOS)
@Test func nativeTaskHandoffCreatesIndependentPrivatePlainTextCopies() throws {
    let text = "Atlas\nFriday"
    let first = try PrivateTaskCopy.make(text)
    defer { try? FileManager.default.removeItem(at: first.deletingLastPathComponent()) }
    let second = try PrivateTaskCopy.make(text)
    defer { try? FileManager.default.removeItem(at: second.deletingLastPathComponent()) }
    #expect(first != second && first.lastPathComponent == "Draft.txt")
    #expect(try String(contentsOf: first, encoding: .utf8) == text)
    let attrs = try FileManager.default.attributesOfItem(atPath: first.path)
    #expect((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)
}
#endif

@Test func nativeDeviceProfilesSeparateEveryGrantAndPreserveOwnerDrafts() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let unscoped = taskWire.replacingOccurrences(of: #""scoped":true"#, with: #""scoped":false"#)
    let all = unscoped.replacingOccurrences(of: #""access":"chat""#, with: #""access":"owner""#)
    let owner = try taskHistory(directory, token: "owner-token", wire: all)
    try owner.saveDraft("Private memo", for: "atlas")
    let nextOwner = try taskHistory(directory, token: "rotated-owner-token", wire: all)
    #expect(nextOwner.bots().first?.draft == "Private memo")
    let writer = try taskHistory(directory, token: "writer", wire: unscoped)
    #expect(writer.bots().first?.draft == "")
    try writer.saveDraft("Next task", for: "atlas")
    let reader = try taskHistory(directory, token: "reader",
                                 wire: unscoped.replacingOccurrences(of: #""access":"chat""#, with: #""access":"read""#))
    #expect(reader.bots().first?.draft == "")
    #expect(try taskHistory(directory, token: "writer", wire: unscoped).bots().first?.draft == "Next task")
}

#if os(macOS)
@Test func nativeTextEditClaimsRequireLocalOwnerAndAReceiptTicket() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: directory) }
    let wire = taskWire.replacingOccurrences(of: #""access":"chat""#, with: #""access":"owner""#)
        .replacingOccurrences(of: #""phase":"review""#, with: #""phase":"handoff""#)
        .replacingOccurrences(of: #""key":"send""#, with: #""key":"resume""#)
    let remote = try taskHistory(directory, wire: wire)
    let item = try #require(remote.controls(for: "atlas")[1]?.first)
    let claim = RouterOperation.macCopy(botID: "atlas", item: item, action: .openCopy)
    #expect(throws: WorkspaceError.self) { try remote.prepare(claim) }
    let file = directory.appending(path: "connection.json")
    try Data(#"{"url":"http://127.0.0.1:48762","token":"test-owner"}"#.utf8).write(to: file)
    try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
    let client = try WorkspaceRouter.onMac(file: file)
    let local = try RouterHistory(directory: directory, client: client, snapshot: remote.snapshot)
    let request = try local.prepare(claim)
    let claimFields = try #require(JSONSerialization.jsonObject(with: request.body) as? [String: Any])
    #expect(claimFields["action"] as? String == "openCopy")
    #expect(claimFields["copyID"] == nil)
    #expect(throws: WorkspaceError.self) { try local.prepare(.macCopy(botID: "atlas", item: item, action: .opened)) }
    let claimed = wire.replacingOccurrences(of: #""revision":15"#, with: #""revision":16"#)
        .replacingOccurrences(of: #""version":5"#, with: #""version":6"#)
        .replacingOccurrences(of: #""phase":"handoff""#, with: #""phase":"handoff","copyID":"one-ticket""#)
    try local.accept(RouterSnapshot.decode(Data(claimed.utf8)))
    let ticket = try #require(local.controls(for: "atlas")[1]?.first)
    #expect(throws: WorkspaceError.self) { try local.prepare(.macCopy(botID: "atlas", item: ticket, action: .openCopy)) }
    let receipt = try local.prepare(.macCopy(botID: "atlas", item: ticket, action: .opened))
    let fields = try #require(JSONSerialization.jsonObject(with: receipt.body) as? [String: Any])
    #expect(fields["action"] as? String == "opened" && fields["copyID"] as? String == "one-ticket")
    #expect(fields["body"] == nil && fields["decisionID"] == nil)
}
#endif
