import Foundation

/// All state for a single, local, simulated assistant. The clock advances with
/// elapsed wall time between launches and can also jump to the next check.
public struct DemoState: Codable, Equatable, Sendable {
    public internal(set) var tasks: [FollowUp] = []
    public internal(set) var messages: [ChatMessage] = []
    public internal(set) var artifacts: [Artifact] = []
    public internal(set) var memories: [Preference] = []
    public internal(set) var outbox: [String] = []
    public internal(set) var muted = false
    public let meetingAt: Date
    public let tripAt: Date
    private let zone: TimeZone
    private var clock: Date
    private var anchor: Date

    var calendar: Calendar {
        var value = Calendar(identifier: .gregorian)
        value.timeZone = zone
        return value
    }

    public func currentTime(now: Date = Date()) -> Date {
        clock.addingTimeInterval(max(0, now.timeIntervalSince(anchor)))
    }

    public func task(_ id: String) -> FollowUp? { tasks.first { $0.id == id } }

    public func isCurrentFare(_ message: ChatMessage) -> Bool {
        guard message.kind == .fare, let flight = task("fare"), !flight.paused, !flight.done else {
            return false
        }
        return message.conditionVersion == flight.conditionVersion && message.quoteID == flight.prices.last?.id
    }

    public static func seed(now: Date = Date()) -> DemoState {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        func date(_ month: Int, _ day: Int, _ hour: Int, _ minute: Int = 0) -> Date {
            // All dates are fixed sample dates from the design, in the owner's time zone.
            calendar.date(from: DateComponents(year: 2027, month: month, day: day, hour: hour, minute: minute))!
        }
        let start = date(3, 19, 9, 41)
        var state = DemoState(meetingAt: date(3, 22, 15), tripAt: date(4, 2, 0),
                              zone: calendar.timeZone, clock: start, anchor: now)
        var flight = FollowUp(id: "fare", title: "东京机票追踪",
                              goal: "4 月 2 日出发，4 月 6 日返回。上海往返东京，仅查直飞，比较含税往返价。",
                              created: date(3, 13, 9, 41), next: date(3, 19, 20), hour: 9, limit: 2000, best: 1860)
        flight.record("开始追踪上海往返东京的直飞航班", at: flight.created)
        let quotes = [2460, 2380, 2420, 2290, 2330, 2260, 2350, 2320, 2160, 2210, 2170, 2100, 1860]
        for (index, price) in quotes.enumerated() {
            let morning = index.isMultiple(of: 2)
            let at = date(3, 13 + index / 2, morning ? 9 : 20, morning ? 41 : 0)
            flight.prices.append(Quote(id: UUID().uuidString, at: at, price: price))
            let hit = index == quotes.count - 1
            flight.record(hit ? "直飞最低 ¥1,860，已更新待选行程" : "直飞最低 ¥\(price)，未达提醒条件",
                          at: at, quiet: !hit)
        }
        var meeting = FollowUp(id: "meeting", title: "设计评审准备",
                               goal: "周一下午 3 点评审新版首页，会前整理分歧和需要拍板的事。",
                               created: date(3, 18, 9), next: date(3, 22, 14), hour: 14)
        meeting.record("已对照两版设计稿，整理出 2 个待定问题", at: date(3, 19, 9))
        var brief = FollowUp(id: "brief", title: "AI 产品晨报",
                             goal: "整理值得关注的 AI 产品变化，更新到晨报。",
                             created: date(3, 10, 8), next: date(3, 20, 8), hour: 8)
        brief.record("今天的晨报已整理到成果库", at: date(3, 19, 8))
        state.tasks = [flight, meeting, brief]
        state.memories = ["坐飞机尽量选上午出发、晚上回程。", "旅行时每天最多安排两个主要景点。", "晨报里优先关注 AI 助理和设计工具。"]
            .map { Preference(id: UUID().uuidString, text: $0) }
        state.publishTrip(price: 1860, at: start)
        state.publishAgenda(at: date(3, 19, 9))
        state.publishBrief(at: date(3, 19, 8))
        state.say("帮我盯一下 4 月 2 日到 6 日上海往返东京的机票，直飞含税低于 2,000 元就告诉我。",
                  on: "fare", at: flight.created, user: true)
        state.say("盯了 6 天，东京直飞终于降到 1,860 元了！比昨晚便宜 240 元，去程是你喜欢的上午航班。",
                  on: "fare", at: start, kind: .fare, proactive: true)
        return state
    }

    /// Returns false for a no-op, including an idle timer tick. Callers only
    /// need to persist or broadcast a snapshot when this returns true.
    @discardableResult
    public mutating func apply(_ action: Action, now: Date = Date()) -> Bool {
        let before = self
        var at = currentTime(now: now)
        if case .reset = action {
            self = .seed(now: now)
            return true
        }
        if case .advance(let id) = action, let item = task(id), !item.done, !item.paused {
            let destination = item.next ?? (item.waiting && id == "meeting" ? meetingAt : nil)
            if let destination, destination > at {
                at = destination
                clock = at
                anchor = now
            }
        }

        // Always expire stale approvals before processing any action. An edit,
        // pause or termination takes effect before checking elapsed slots.
        expire(at: at)
        switch action {
        case .tick, .advance, .reset: break
        case .check(let id):
            if let i = index(id) { check(i, at: at) }
        case .changeLimit(let limit): updateLimit(limit, at: at)
        case .setPaused(let id, let paused): pause(id, paused: paused, at: at)
        case .setMuted(let id, let muted):
            if let i = index(id), !tasks[i].done, tasks[i].muted != muted {
                tasks[i].muted = muted
                tasks[i].record(muted ? "已静音，后台检查继续" : "已恢复主动提醒", at: at)
            }
        case .muteAll(let value): muted = value
        case .finish(let id):
            if let i = index(id), !tasks[i].done { tasks[i].close("按你的要求结束跟进", at: at) }
        case .answer(let choice): answer(choice, at: at)
        case .review(let approve): review(approve, at: at)
        case .send(let text, let target): send(text, target: target, at: at)
        case .create(let goal, let hour): create(goal, hour: hour, at: at)
        case .confirm(let id, let hour): respond(id, confirm: true, hour: hour, at: at)
        case .dismiss(let id): respond(id, confirm: false, hour: 0, at: at)
        case .edit(let id, let goal, let hour): edit(id, goal: goal, hour: hour, at: at)
        case .clue(let id, let text): addClue(id, text: text, at: at)
        case .saveMemory(let id, let text): saveMemory(id, text: text, at: at)
        case .deleteMemory(let id):
            if let i = memories.firstIndex(where: { $0.id == id }) {
                memories.remove(at: i)
                refreshTrip(at: at)
            }
        }
        // At most one check per task after a long absence. A due daily brief
        // can arrive while the user is advancing a different commitment.
        let due = tasks.indices.filter { i in
            guard let next = tasks[i].next else { return false }
            return !tasks[i].paused && !tasks[i].done && !tasks[i].waiting && next <= at
        }.sorted { (tasks[$0].next ?? at) < (tasks[$1].next ?? at) }
        for i in due { check(i, at: at) }
        return self != before
    }

    func index(_ id: String) -> Int? { tasks.firstIndex { $0.id == id } }

    func nextSlot(after at: Date, hour: Int, minute: Int = 0) -> Date {
        calendar.nextDate(after: at, matching: DateComponents(hour: hour, minute: minute, second: 0),
                          matchingPolicy: .nextTime) ?? at.addingTimeInterval(86_400)
    }

    private mutating func expire(at: Date) {
        if at >= tripAt, let i = index("fare"), !tasks[i].done {
            tasks[i].close("已到出发日，停止查价", at: at)
        }
        if at >= meetingAt, let i = index("meeting"), !tasks[i].done {
            let notify = tasks[i].waiting && !tasks[i].paused && !tasks[i].muted && !muted
            tasks[i].close("会议已开始，待处理请求已失效。提纲仍可回顾", at: at)
            if notify {
                say("这场评审已经开始，我撤下了待确认的问题。提纲仍在成果库。", on: "meeting", at: at, proactive: true)
            }
        }
    }

    private mutating func check(_ i: Int, at: Date) {
        let item = tasks[i]
        guard !item.done, !item.paused, !item.waiting else { return }
        let quiet = muted || item.muted
        switch item.id {
        case "fare":
            let morning = nextSlot(after: at, hour: 9, minute: 41)
            let evening = nextSlot(after: at, hour: 20)
            tasks[i].next = min(morning, evening, tripAt)
            let samples = [1930, 1660, 1680, 1590, 1870, 1730, 1620, 1550]
            let price = samples[max(0, item.prices.count - 13) % samples.count]
            tasks[i].prices.append(Quote(id: UUID().uuidString, at: at, price: price))
            guard price < item.limit, price < (item.best ?? .max) else {
                let reason = price < item.limit ? "没有更低价" : "未低于 ¥\(item.limit)"
                tasks[i].record("直飞最低 ¥\(price)，\(reason)", at: at, quiet: true)
                return
            }
            tasks[i].best = price
            publishTrip(price: price, at: at)
            tasks[i].record("发现 ¥\(price) 的直飞往返，已更新待选行程", at: at, quiet: quiet)
            if !quiet {
                say("东京往返降到 ¥\(price) 了，低于你设的 ¥\(item.limit)。我已把新价格放进待选行程。",
                    on: item.id, at: at, kind: .fare, proactive: true)
            }
        case "meeting":
            tasks[i].waiting = true
            tasks[i].next = nil
            tasks[i].record("已准备好提纲，等你确定先讨论什么", at: at, quiet: quiet)
            if !quiet {
                say("评审提纲准备好了。首页方案还差一个决定，想先讨论信息层级，还是先定视觉方向？",
                    on: item.id, at: at, kind: .choice, proactive: true)
            }
        case "brief":
            tasks[i].next = nextSlot(after: at, hour: item.hour)
            if let daily = artifacts.first(where: { $0.id == "daily" }), calendar.isDate(daily.at, inSameDayAs: at) {
                tasks[i].record("晨报今天已更新，无新材料", at: at, quiet: true)
                return
            }
            publishBrief(at: at)
            tasks[i].record("已整理晨报，最新一期在成果库", at: at, quiet: quiet)
            if !quiet {
                say("晨报已更新。我挑了一条值得试试的交互，放在摘要最前面。",
                    on: item.id, at: at, kind: .daily, proactive: true)
            }
        default:
            tasks[i].next = nextSlot(after: at, hour: item.hour)
            guard let clue = item.clue else {
                tasks[i].record("没有新的本地线索，继续等待", at: at, quiet: true)
                return
            }
            tasks[i].clue = nil
            tasks[i].record("新线索 · \(clue)", at: at, quiet: quiet)
            if !quiet {
                say("「\(item.title)」有了新线索。\(clue)", on: item.id, at: at, kind: .clue, proactive: true)
            }
        }
    }
}
