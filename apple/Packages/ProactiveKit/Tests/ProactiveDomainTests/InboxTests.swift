import Foundation
import ProactiveDomain
import Testing

private func officeSample() throws -> Inbox {
    let tests = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    let file = tests.appendingPathComponent("../../../../../docs/proactive/work-sample.js").standardizedFileURL
    return try Inbox.sample(Data(contentsOf: file))
}

private func alteredSnapshot(_ edit: (inout [String: Any]) throws -> Void) throws -> Data {
    let encoded = try JSONEncoder().encode(officeSample())
    var object = try #require(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
    try edit(&object)
    return try JSONSerialization.data(withJSONObject: object)
}

@Test func workSampleRoundTripsAndCommandsContainOnlyTheReviewedInput() throws {
    let inbox = try officeSample()
    let snapshot = try JSONEncoder().encode(inbox)
    let restored = try Inbox.decode(snapshot, local: true)
    #expect(restored == inbox)
    #expect(inbox.sandbox)
    #expect(inbox.available("release"))
    let approval = InboxCommand(.approve, "launch", revision: inbox.revision, text: "Hold the launch.")
    let encoded = try JSONEncoder().encode(approval)
    let wire = try #require(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
    #expect(Set(wire.keys) == Set(["id", "revision", "kind", "targetID", "text"]))
    #expect(UUID(uuidString: approval.id) != nil)
    #expect(wire["kind"] as? String == "approve")
}

@Test func editedApprovalKeepsItsDestinationAndCannotReplay() throws {
    let inbox = try officeSample()
    let text = "Friday’s release is on hold pending QA."
    let approval = InboxCommand(.approve, "launch", revision: inbox.revision, text: text)
    let next = try inbox.preview(approval)
    let item = try #require(next.thread("launch"))
    #expect(next.revision == inbox.revision + 1)
    #expect(item.status == .done)
    #expect(item.action?.body == text)
    #expect(item.action?.connectorID == "slack")
    #expect(item.action?.destination == "#launch-team")
    #expect(item.messages.last?.role == .receipt)
    #expect(next.thread("renewal") == inbox.thread("renewal"))
    #expect(throws: InboxError.stale) { try next.preview(approval) }
    #expect(throws: InboxError.stale) {
        try next.preview(.init(.decline, "launch", revision: next.revision))
    }
}

@Test func checkingEvidenceInvalidatesAnOpenApproval() throws {
    let inbox = try officeSample()
    let pending = InboxCommand(.approve, "launch", revision: inbox.revision, text: "Ready for review.")
    let checked = try inbox.preview(.init(.refresh, "release", revision: inbox.revision))
    #expect(checked.thread("launch")?.messages.last?.role == .receipt)
    #expect(checked.thread("launch")?.status == .review)
    #expect(throws: InboxError.stale) { try checked.preview(pending) }
}

@Test func repliesShowEvidenceWithoutApprovingAnything() throws {
    let inbox = try officeSample()
    let thread = try #require(inbox.thread("launch"))
    let answer = try inbox.preview(.init(.reply, thread.id, revision: inbox.revision, text: "Why? Post it."))
    let updated = try #require(answer.thread(thread.id))
    #expect(updated.status == .review)
    #expect(updated.action == thread.action)
    #expect(updated.messages.suffix(2).map(\.role) == [.user, .router])
    #expect(updated.messages.last?.text == thread.reason)
    let evidence = try answer.preview(.init(.reply, thread.id, revision: answer.revision, text: "Show GitHub"))
    let source = try #require(thread.sources.first { $0.connectorID == "github" })
    #expect(evidence.thread(thread.id)?.messages.last?.text == source.excerpt)
}

@Test func disconnectingASourceBlocksDependentWorkButStillAllowsDeclining() throws {
    let inbox = try officeSample()
    let paused = try inbox.preview(.init(.connector, "github", revision: inbox.revision, enabled: false))
    #expect(!paused.available("release"))
    #expect(!paused.available("reviews"))
    #expect(paused.available("renewals"))
    #expect(throws: InboxError.unavailable) {
        try paused.preview(.init(.approve, "launch", revision: paused.revision, text: "Hold."))
    }
    #expect(throws: InboxError.unavailable) {
        try paused.preview(.init(.refresh, "release", revision: paused.revision))
    }
    let declined = try paused.preview(.init(.decline, "launch", revision: paused.revision))
    #expect(declined.thread("launch")?.status == .done)
    #expect(declined.thread("launch")?.messages.last?.role == .receipt)
    let connected = try declined.preview(.init(.connector, "github", revision: declined.revision, enabled: true))
    #expect(connected.available("reviews"))
    let off = try connected.preview(.init(.workflow, "reviews", revision: connected.revision, enabled: false))
    #expect(!off.available("reviews"))
    #expect(off.available("release"))
}

@Test func snoozingAThreadPreservesItsProposalAndOriginalStatus() throws {
    let inbox = try officeSample()
    for id in ["launch", "sync"] {
        let snoozed = try inbox.preview(.init(.snooze, id, revision: inbox.revision))
        #expect(snoozed.thread(id)?.status == .snoozed)
        #expect(throws: InboxError.unavailable) {
            try snoozed.preview(.init(.reply, id, revision: snoozed.revision, text: "What changed?"))
        }
        #expect(throws: InboxError.stale) {
            try snoozed.preview(.init(.approve, id, revision: snoozed.revision, text: "Send"))
        }
        let resumed = try snoozed.preview(.init(.resume, id, revision: snoozed.revision))
        #expect(resumed.thread(id) == inbox.thread(id))
    }
}

@Test func draftsAndRepliesUseTheSameUTF16Limit() throws {
    let inbox = try officeSample()
    let limit = String(repeating: "📅", count: 2000)
    #expect(InboxCommand.accepts(limit))
    for bad in ["", " \n ", limit + "x"] {
        for kind in [InboxCommand.Kind.approve, .reply] {
            #expect(throws: InboxError.input) {
                try inbox.preview(.init(kind, "launch", revision: inbox.revision, text: bad))
            }
        }
    }
}

@Test func remoteSnapshotsCannotBeLoadedOrMutatedAsLocalSamples() throws {
    let data = try alteredSnapshot { $0["sandbox"] = false }
    let remote = try Inbox.decode(data)
    #expect(!remote.sandbox)
    #expect(throws: InboxError.invalid) { try Inbox.decode(data, local: true) }
    #expect(throws: InboxError.invalid) { try Inbox.sample(data) }
    #expect(throws: InboxError.invalid) {
        try Inbox.sample(Data("globalThis.proactiveSample = ".utf8) + data)
    }
    #expect(throws: InboxError.stale) {
        try remote.preview(.init(.decline, "launch", revision: remote.revision))
    }
}

@Test func inboxRejectsInvalidRevisionsDuplicatesAndUnscopedItems() throws {
    let oversized = Data(repeating: 32, count: Inbox.maxBytes + 1)
    let version = try alteredSnapshot { $0["version"] = 2 }
    let revision = try alteredSnapshot { $0["revision"] = -1 }
    let duplicate = try alteredSnapshot { object in
        let threads = try #require(object["threads"] as? [[String: Any]])
        object["threads"] = threads + threads
    }
    let missingProposal = try alteredSnapshot { object in
        var threads = try #require(object["threads"] as? [[String: Any]])
        let i = try #require(threads.firstIndex { $0["id"] as? String == "launch" })
        threads[i].removeValue(forKey: "action")
        object["threads"] = threads
    }
    for invalid in [Data("{}".utf8), oversized, version, revision, duplicate, missingProposal] {
        #expect(throws: InboxError.invalid) { try Inbox.decode(invalid) }
    }
    // The connector exists, but this workflow does not grant access to it.
    for field in ["sources", "action"] {
        let unscoped = try alteredSnapshot { object in
            var threads = try #require(object["threads"] as? [[String: Any]])
            let i = try #require(threads.firstIndex { $0["id"] as? String == "launch" })
            if field == "action" {
                var action = try #require(threads[i]["action"] as? [String: Any])
                action["connectorID"] = "gmail"
                threads[i]["action"] = action
            } else {
                var sources = try #require(threads[i]["sources"] as? [[String: Any]])
                let index = try #require(sources.indices.first)
                sources[index]["connectorID"] = "gmail"
                threads[i]["sources"] = sources
            }
            object["threads"] = threads
        }
        #expect(throws: InboxError.invalid) { try Inbox.decode(unscoped) }
    }
}

@Test func routerAcceptsHTTPSOrTokenlessLoopbackAndRejectsEmbeddedCredentials() throws {
    let local = try RouterClient(address: " http://127.0.0.1:48761 ")
    #expect(local.endpoint.port == 48761)
    let remote = try RouterClient(address: "https://router.example/work", token: "sample-token")
    #expect(remote.endpoint.path == "/work")
    for (address, token) in [
        ("http://127.0.0.1:48761", "sample-token"), ("http://router.example", ""),
        ("https://user:pass@router.example", ""), ("https://router.example?x=1", ""),
        ("https://router.example#inbox", ""), ("https://router.example", "invalid\ntoken"),
        ("file:///tmp/office", ""), ("", "")
    ] {
        #expect(throws: RouterClient.EndpointError.self) { try RouterClient(address: address, token: token) }
    }
}
