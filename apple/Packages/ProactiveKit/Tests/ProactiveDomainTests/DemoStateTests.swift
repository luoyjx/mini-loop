import Foundation
import ProactiveDomain
import Testing

private let anchor = Date(timeIntervalSince1970: 1_750_000_000)

@Test func priceWatchCommitsOnlyQualifyingChanges() throws {
    var state = DemoState.seed(now: anchor)
    let initial = try #require(state.messages.last)
    #expect(initial.price == 1860)
    #expect(state.isCurrentFare(initial))
    #expect(state.task("fare")?.log.filter(\.quiet).count == 12)

    state.apply(.send("降到 1,700 再告诉我", nil), now: anchor)
    #expect(state.task("fare")?.limit == 1700)
    #expect(!state.isCurrentFare(initial))
    let count = state.messages.count
    state.apply(.advance("fare"), now: anchor)
    #expect(state.task("fare")?.prices.last?.price == 1930)
    #expect(state.task("fare")?.log.first?.quiet == true)
    #expect(state.messages.count == count)

    state.apply(.advance("fare"), now: anchor)
    let alert = try #require(state.messages.last)
    #expect(alert.proactive && state.isCurrentFare(alert))
    #expect(alert.price == 1660)
    #expect(alert.limit == 1700)
    #expect(state.artifacts.first { $0.id == "trip" }?.price == alert.price)
    #expect(state.artifacts.first { $0.id == "daily" }?.version == 2)
    state.apply(.advance("fare"), now: anchor)
    #expect(state.task("fare")?.prices.last?.price == 1680)
    #expect(!state.isCurrentFare(alert))
    #expect(state.messages.filter { $0.kind == .fare }.count == 2)
    #expect(state.outbox.isEmpty)
}

@Test func thresholdIsExclusiveAndMuteKeepsArtifactsCurrent() {
    var state = DemoState.seed(now: anchor)
    state.apply(.changeLimit(1660), now: anchor)
    state.apply(.advance("fare"), now: anchor)
    state.apply(.advance("fare"), now: anchor)
    #expect(state.task("fare")?.log.first?.quiet == true)
    #expect(state.artifacts.first { $0.id == "trip" }?.price == 1860)

    state.apply(.setMuted("fare", true), now: anchor)
    state.apply(.advance("fare"), now: anchor)
    state.apply(.advance("fare"), now: anchor)
    #expect(state.artifacts.first { $0.id == "trip" }?.price == 1590)
    #expect(state.messages.filter { $0.kind == .fare }.count == 1)

    let count = state.messages.count
    state.apply(.muteAll(true), now: anchor)
    state.apply(.advance("meeting"), now: anchor)
    #expect(state.task("meeting")?.waiting == true)
    #expect(state.messages.count == count)
}

@Test func planningDoesNotTurnTravelDatesIntoBudgetChanges() {
    var state = DemoState.seed(now: anchor)
    state.apply(.send("帮我排个 2027 年东京行程", "fare"), now: anchor)
    #expect(state.messages.last?.kind == .trip)
    #expect(state.task("fare")?.limit == 2000)
    #expect(state.artifacts.first { $0.id == "trip" }?.title == "东京五日行程")
    state.apply(.send("2027 年东京机票低于 1700 再提醒我", "fare"), now: anchor)
    #expect(state.task("fare")?.limit == 1700)
    state.apply(.advance("fare"), now: anchor)
    state.apply(.advance("fare"), now: anchor)
    #expect(state.artifacts.first { $0.id == "trip" }?.title == "东京五日行程")
    #expect(state.artifacts.first { $0.id == "trip" }?.price == 1660)
}

@Test func restoreCoalescesMissedChecksAndPreservesTheClock() throws {
    var original = DemoState.seed(now: anchor)
    original.apply(.advance("fare"), now: anchor)
    let encoded = try JSONEncoder().encode(original)
    var restored = try JSONDecoder().decode(DemoState.self, from: encoded)
    #expect(restored == original)
    let later = anchor.addingTimeInterval(37 * 3600)
    #expect(restored.currentTime(now: later) == original.currentTime(now: anchor).addingTimeInterval(37 * 3600))
    restored.apply(.tick, now: later)
    #expect(restored.task("fare")?.prices.count == 15)
    #expect(restored.messages.filter { $0.kind == .daily }.count == 1)
    let changed = restored.apply(.tick, now: later)
    #expect(!changed)
    #expect(restored.task("meeting")?.waiting == false)
    let meetingCheck = try #require(restored.task("meeting")?.next)
    let delta = meetingCheck.timeIntervalSince(restored.currentTime(now: later))
    restored.apply(.tick, now: later.addingTimeInterval(delta))
    #expect(restored.task("meeting")?.waiting == true)
}

@Test func pausedTasksWaitForResumeAndExpiredTasksStayClosed() {
    var state = DemoState.seed(now: anchor)
    state.apply(.setPaused("fare", true), now: anchor)
    state.apply(.advance("brief"), now: anchor)
    state.apply(.check("fare"), now: anchor)
    #expect(state.task("fare")?.prices.count == 13)
    state.apply(.setPaused("fare", false), now: anchor)
    #expect(state.task("fare")?.prices.count == 14)
    let expired = anchor.addingTimeInterval(16 * 86_400)
    state.apply(.tick, now: expired)
    state.apply(.check("fare"), now: expired)
    #expect(state.task("fare")?.prices.count == 14)
    #expect(state.task("fare")?.done == true)
    #expect(state.task("meeting")?.done == true)
}

@Test func meetingRequiresSeparateReviewAndCannotSendTwice() throws {
    var state = DemoState.seed(now: anchor)
    state.apply(.advance("meeting"), now: anchor)
    #expect(state.messages.last?.kind == .choice)
    state.apply(.answer("视觉方向"), now: anchor)
    let draft = try #require(state.task("meeting")?.draft)
    #expect(state.outbox.isEmpty)
    #expect(state.artifacts.first { $0.id == "agenda" }?.body.contains("01　视觉方向") == true)

    var stale = state
    stale.apply(.review(true), now: anchor.addingTimeInterval(3600))
    #expect(stale.task("meeting")?.done == true)
    #expect(stale.task("meeting")?.draft == nil)
    #expect(stale.outbox.isEmpty)

    var discarded = state
    discarded.apply(.review(false), now: anchor)
    discarded.apply(.review(true), now: anchor)
    #expect(discarded.outbox.isEmpty)

    state.apply(.review(true), now: anchor)
    state.apply(.review(true), now: anchor)
    #expect(state.outbox == [draft])
    #expect(state.task("meeting")?.done == true)
}

@Test func customFollowUpRequiresConsentAndConsumesNotesOnce() throws {
    var state = DemoState.seed(now: anchor)
    state.apply(.send("每天下午 3 点帮我跟进客户验收进度", nil), now: anchor)
    let proposal = try #require(state.messages.last)
    #expect(proposal.kind == .suggest)
    #expect(proposal.hour == 15)
    #expect(state.tasks.count == 3)
    state.apply(.confirm(proposal.id, 15), now: anchor)
    state.apply(.confirm(proposal.id, 15), now: anchor)
    #expect(state.tasks.count == 4)
    let id = try #require(state.tasks.last?.id)
    state.apply(.clue(id, "第一轮已通过"), now: anchor)
    state.apply(.clue(id, "等待签字"), now: anchor)
    state.apply(.advance(id), now: anchor)
    state.apply(.check(id), now: anchor)
    let alerts = state.messages.filter { $0.kind == .clue }
    #expect(alerts.count == 1)
    #expect(alerts.first?.text.contains("第一轮已通过\n等待签字") == true)
    state.apply(.edit(id, "跟进验收签字", 16), now: anchor)
    #expect(state.task(id)?.hour == 16)
    state.apply(.finish(id), now: anchor)
    let snapshot = state
    state.apply(.clue(id, "过时的线索"), now: anchor)
    state.apply(.advance(id), now: anchor)
    #expect(state == snapshot)
}

@Test func explicitTravelPreferencesUpdateOnlyTheItinerary() throws {
    var state = DemoState.seed(now: anchor)
    let oldTrip = try #require(state.artifacts.first { $0.id == "trip" })
    state.apply(.send("记住旅行时每天只安排一个景点", nil), now: anchor)
    let proposal = try #require(state.messages.last)
    #expect(proposal.kind == .memory)
    #expect(state.memories.count == 3)
    state.apply(.confirm(proposal.id, 9), now: anchor)
    let added = try #require(state.memories.last)
    let newTrip = try #require(state.artifacts.first { $0.id == "trip" })
    #expect(newTrip.version == oldTrip.version + 1)
    #expect(newTrip.body.contains("每天一个景点"))
    #expect(state.artifacts.filter { $0.id != "trip" }.allSatisfy { $0.version == 1 })
    state.apply(.deleteMemory(added.id), now: anchor)
    #expect(state.artifacts.first { $0.id == "trip" }?.body == oldTrip.body)
}
