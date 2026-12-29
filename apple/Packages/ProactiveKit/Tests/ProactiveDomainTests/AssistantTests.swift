import Foundation
import ProactiveDomain
import Testing

private func chatSample() throws -> Inbox {
    let tests = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    let file = tests.appendingPathComponent("../../../../../docs/proactive/work-sample.js").standardizedFileURL
    return try Inbox.sample(Data(contentsOf: file))
}

private extension Inbox {
    func sending(_ kind: InboxCommand.Kind, _ target: String = "main", text: String? = nil,
                 enabled: Bool? = nil, dueAt: Int? = nil, at now: Int = 100) throws -> Inbox {
        try preview(.init(kind, target, revision: revision, text: text, enabled: enabled, dueAt: dueAt), at: now)
    }

    func snapshot(edit: (inout [String: Any]) throws -> Void) throws -> Data {
        let data = try JSONEncoder().encode(self)
        var json = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        try edit(&json)
        return try JSONSerialization.data(withJSONObject: json)
    }
}

@Test func briefRunsAcrossRestoreWhileChatRepliesImmediately() throws {
    let seed = try chatSample()
    let prompt = InboxCommand(.chat, "main", revision: seed.revision, text: "Please prepare a launch brief.")
    let queued = try seed.preview(prompt, at: 100)
    let job = try #require(queued.assistant?.running.first)
    #expect(job.id == prompt.id)
    #expect(job.threadID == "launch")
    #expect(job.result == nil)
    #expect(queued.assistant?.messages.last?.jobID == job.id)
    #expect(throws: InboxError.stale) { try queued.preview(prompt, at: 101) }
    #expect(throws: InboxError.unavailable) { try queued.sending(.delegate, "launch", at: 101) }

    let status = try queued.sending(.chat, text: "What are you working on?", at: 101)
    #expect(status.assistant?.messages.last?.text.contains(job.title) == true)
    let reply = try status.sending(.chat, text: "Why did the Acme renewal change?", at: 102)
    let renewal = try #require(seed.thread("renewal"))
    #expect(reply.assistant?.messages.last?.role == .router)
    #expect(reply.assistant?.messages.last?.threadID == renewal.id)
    #expect(reply.assistant?.messages.last?.text == renewal.reason)
    #expect(reply.assistant?.running == [job])

    let restored = try Inbox.decode(JSONEncoder().encode(reply), local: true)
    #expect(restored == reply)
    #expect(restored.advancingSample(at: 107) == nil)
    let finished = try #require(restored.advancingSample(at: 108))
    let completed = try #require(finished.assistant?.jobs.first)
    let result = try #require(finished.assistant?.messages.last)
    #expect(finished.revision == reply.revision + 1)
    #expect(completed.status == .completed)
    #expect(result.role == .result)
    #expect(result.jobID == job.id)
    #expect(result.threadID == job.threadID)
    #expect(result.text == completed.result)
    let evidence = try #require(seed.thread("launch")?.sources.first)
    #expect(result.text.contains(evidence.excerpt))
    #expect(finished.threads == seed.threads)
    #expect(finished.advancingSample(at: 500) == nil)
    #expect(throws: InboxError.stale) { try finished.sending(.cancelJob, job.id, at: 500) }
}

@Test func typedAndPickedRemindersSurviveRestoreAndFireOnceInDueOrder() throws {
    let typed = try chatSample().sending(.chat, text: "Please remind me in 2 minutes to call Alex")
    let picked = try typed.sending(.schedule, text: "Check QA", dueAt: 120, at: 101)
    let restored = try Inbox.decode(JSONEncoder().encode(picked), local: true)
    let timers = try #require(restored.assistant?.scheduled)
    #expect(timers.map(\.dueAt) == [120, 220])
    #expect(timers.map(\.text) == ["Check QA", "call Alex"])
    #expect(restored.advancingSample(at: 119) == nil)
    let fired = try #require(restored.advancingSample(at: 220))
    let chat = try #require(fired.assistant)
    let deliveries = chat.messages.filter { $0.role == .reminder }
    #expect(deliveries.compactMap(\.reminderID) == timers.map(\.id))
    #expect(deliveries.map(\.text) == timers.map(\.text))
    #expect(chat.reminders.allSatisfy { $0.status == .delivered })
    #expect(chat.scheduled.isEmpty)
    #expect(fired.advancingSample(at: 221) == nil)
    for timer in timers {
        #expect(throws: InboxError.stale) { try fired.sending(.cancelReminder, timer.id, at: 221) }
    }
}

@Test func reminderAndChatCommandsRejectInvalidInput() throws {
    let seed = try chatSample()
    let invalidTimes: [Int?] = [nil, 99, 100, 100 + 366 * 86400]
    for due in invalidTimes {
        #expect(throws: InboxError.input) { try seed.sending(.schedule, text: "Review", dueAt: due) }
    }
    for kind in [InboxCommand.Kind.chat, .schedule] {
        #expect(throws: InboxError.input) { try seed.sending(kind, "launch", text: "Review", dueAt: 120) }
        #expect(throws: InboxError.input) { try seed.sending(kind, text: " \n ", dueAt: 120) }
    }
    let invalid = try seed.sending(.chat, text: "Remind me in 0 days to check launch")
    #expect(invalid.assistant?.scheduled.isEmpty == true)
    #expect(invalid.assistant?.messages.last?.role == .router)
}

@Test func cancelledJobsAndRemindersCannotDeliverOrBeCancelledTwice() throws {
    let queued = try chatSample().sending(.delegate, "sync").sending(.schedule, text: "Join call", dueAt: 110)
    let job = try #require(queued.assistant?.running.first)
    let timer = try #require(queued.assistant?.scheduled.first)
    let stopped = try queued.sending(.cancelJob, job.id).sending(.cancelReminder, timer.id)
    #expect(stopped.assistant?.jobs.first?.status == .cancelled)
    #expect(stopped.assistant?.reminders.first?.status == .cancelled)
    #expect(stopped.advancingSample(at: 200) == nil)
    #expect(throws: InboxError.stale) { try stopped.sending(.cancelJob, job.id) }
    #expect(throws: InboxError.stale) { try stopped.sending(.cancelReminder, timer.id) }
}

@Test func restoredFailureIsTerminalButAllowsANewRequest() throws {
    let queued = try chatSample().sending(.delegate, "launch")
    let job = try #require(queued.assistant?.running.first)
    let data = try queued.snapshot { object in
        var chat = try #require(object["assistant"] as? [String: Any])
        var jobs = try #require(chat["jobs"] as? [[String: Any]])
        let index = try #require(jobs.firstIndex { $0["id"] as? String == job.id })
        jobs[index]["status"] = "failed"
        chat["jobs"] = jobs
        object["assistant"] = chat
    }
    let failed = try Inbox.decode(data, local: true)
    #expect(failed.advancingSample(at: 120) == nil)
    #expect(throws: InboxError.stale) { try failed.sending(.cancelJob, job.id, at: 120) }
    let retried = try failed.sending(.delegate, "launch", at: 121)
    #expect(retried.assistant?.jobs.map(\.status) == [.failed, .running])
}

@Test func observingAndRefreshingOneEventCreatesOnlyOnePendingOffer() throws {
    let seed = try chatSample()
    let original = try #require(seed.assistant?.messages.first { $0.offer == .pending })
    let observed = try #require(seed.advancingSample(at: 100, observe: true))
    let checked = try observed.sending(.refresh, "release", at: 101)
    #expect(checked.advancingSample(at: 102, observe: true) == nil)
    let before = try #require(seed.thread("launch"))
    let after = try #require(checked.thread("launch"))
    #expect(after.sources.count == before.sources.count + 1)
    #expect(after.action == before.action)
    #expect(after.status == .review)
    let chat = try #require(checked.assistant)
    #expect(chat.jobs.isEmpty)
    #expect(chat.messages.first { $0.id == original.id }?.offer == .dismissed)
    let pending = chat.messages.filter { $0.offer == .pending }
    #expect(pending.count == 1)
    let offer = try #require(pending.first)
    #expect(offer.role == .alert)
    #expect(offer.threadID == after.id)
    #expect(throws: InboxError.stale) { try checked.sending(.acceptHelp, original.id) }

    let dismissed = try checked.sending(.dismissHelp, offer.id, at: 103)
    #expect(dismissed.assistant?.jobs.isEmpty == true)
    #expect(throws: InboxError.stale) { try dismissed.sending(.acceptHelp, offer.id, at: 104) }
    let accepted = try checked.sending(.acceptHelp, offer.id, at: 103)
    #expect(accepted.assistant?.messages.first { $0.id == offer.id }?.offer == .accepted)
    #expect(accepted.assistant?.running.first?.threadID == after.id)
    #expect(throws: InboxError.stale) { try accepted.sending(.acceptHelp, offer.id, at: 104) }
    #expect(accepted.threads == checked.threads)
}

@Test func pausingAccessOrClosingAThreadStopsWorkAndPreventsNewOffers() throws {
    let queued = try chatSample().sending(.delegate, "launch")
    for blocked in try [
        queued.sending(.workflow, "release", enabled: false),
        queued.sending(.connector, "linear", enabled: false),
        queued.sending(.snooze, "launch"),
        queued.sending(.decline, "launch")
    ] {
        let launch = try #require(blocked.thread("launch"))
        #expect(!blocked.canDelegate(launch))
        #expect(blocked.assistant?.jobs.first?.status == .cancelled)
        #expect(blocked.advancingSample(at: 150, observe: true) == nil)
        #expect(throws: InboxError.unavailable) { try blocked.sending(.delegate, "launch") }
        let reply = try blocked.sending(.chat, text: "Prepare a launch brief")
        #expect(reply.assistant?.running.isEmpty == true)
        #expect(reply.threads == blocked.threads)
    }
}

@Test func chatCannotApproveOrSendSensitiveDrafts() throws {
    let seed = try chatSample()
    #expect(seed.thread("launch")?.status == .review)
    let reply = try seed.sending(.chat, text: "Approve and post the launch draft to Slack")
    #expect(reply.assistant?.messages.last?.role == .router)
    #expect(reply.assistant?.running.isEmpty == true)
    #expect(reply.threads == seed.threads)
}

@Test func migratingAnOlderSamplePreservesDecisionsAndSkipsInactiveOffers() throws {
    let seed = try chatSample()
    let data = try seed.snapshot { $0.removeValue(forKey: "assistant") }
    let legacy = try Inbox.decode(data, local: true)
    #expect(legacy.assistant == nil)
    #expect(legacy.addingSampleChat(from: seed) == seed)
    for prior in try [legacy.sending(.decline, "launch"), legacy.sending(.workflow, "release", enabled: false)] {
        let upgraded = prior.addingSampleChat(from: seed)
        let chat = try #require(upgraded.assistant)
        #expect(upgraded.revision == prior.revision)
        #expect(upgraded.threads == prior.threads)
        #expect(upgraded.workflows == prior.workflows)
        #expect(!chat.messages.contains { $0.threadID == "launch" })
        #expect(upgraded.addingSampleChat(from: seed) == upgraded)
    }
    let connected = try Inbox.decode(legacy.snapshot { $0["sandbox"] = false })
    #expect(connected.addingSampleChat(from: seed) == connected)
    #expect(connected.advancingSample(at: 200, observe: true) == nil)
}

@Test func typedResponseOnlyResolvesTheImmediatelyPrecedingOffer() throws {
    let seed = try chatSample()
    let accepted = try seed.sending(.chat, text: "Yes, please!")
    #expect(accepted.assistant?.running.first?.threadID == "launch")
    #expect(accepted.thread("launch")?.status == .review)
    let declined = try seed.sending(.chat, text: "No, thanks.")
    #expect(declined.assistant?.messages.first(where: { $0.id == "offer-launch" })?.offer == .dismissed)
    #expect(declined.assistant?.running.isEmpty == true)
    let ambiguous = try seed.sending(.chat, text: "When is the board meeting?").sending(.chat, text: "Yes.")
    #expect(ambiguous.assistant?.running.isEmpty == true)
    #expect(ambiguous.assistant?.messages.first(where: { $0.id == "offer-launch" })?.offer == .pending)
}
