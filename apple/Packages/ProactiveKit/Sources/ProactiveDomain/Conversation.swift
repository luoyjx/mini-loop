import Foundation

extension DemoState {
    @discardableResult
    mutating func say(_ text: String, on id: String?, at: Date, user: Bool = false,
                      kind: MessageKind = .text, proactive: Bool = false, goal: String? = nil,
                      hour: Int = 9, replyTo: String? = nil) -> String {
        let quote = kind == .fare ? task("fare") : nil
        let messageID = UUID().uuidString
        messages.append(ChatMessage(id: messageID, taskID: id, at: at, user: user, text: text, kind: kind,
                                    price: quote?.prices.last?.price, limit: quote?.limit, proactive: proactive,
                                    goal: goal, hour: hour, replyTo: replyTo, quoteID: quote?.prices.last?.id,
                                    conditionVersion: quote?.conditionVersion))
        return messageID
    }

    mutating func updateLimit(_ limit: Int, at: Date, request: String? = nil) {
        guard let i = index("fare"), !tasks[i].done, (100...99_999).contains(limit) else { return }
        say(request ?? "东京机票低于 ¥\(limit) 再告诉我。", on: "fare", at: at, user: true)
        guard tasks[i].limit != limit else {
            say("这趟往返的提醒价已经是 ¥\(limit) 了。", on: "fare", at: at)
            return
        }
        tasks[i].limit = limit
        tasks[i].conditionVersion += 1
        tasks[i].best = nil
        tasks[i].record("提醒价已改为低于 ¥\(limit)", at: at)
        let next = tasks[i].paused ? "任务仍处于暂停状态。" : "没有新低价时，我只会记录结果。"
        say("好，东京直飞含税往返低于 ¥\(limit) 再提醒你。\(next)", on: "fare", at: at)
    }

    mutating func pause(_ id: String, paused: Bool, at: Date) {
        guard let i = index(id), !tasks[i].done, tasks[i].paused != paused else { return }
        tasks[i].paused = paused
        tasks[i].record(paused ? "按你的要求暂停跟进" : "已恢复原来的跟进条件", at: at)
    }

    mutating func answer(_ choice: String, at: Date, request: String? = nil) {
        guard let i = index("meeting"), tasks[i].waiting, !tasks[i].paused, !tasks[i].done,
              tasks[i].draft == nil, at < meetingAt, ["信息层级", "视觉方向"].contains(choice) else { return }
        tasks[i].draft = "大家好，今天的首页评审先讨论\(choice)，再核对待定项。请大家准备好各自的方案和理由。"
        tasks[i].record("已按你的回答生成待审草稿", at: at)
        publishAgenda(at: at, first: choice)
        say(request ?? "先讨论\(choice)", on: "meeting", at: at, user: true)
        say("开场说明拟好了，等你审阅。", on: "meeting", at: at, kind: .draft)
    }

    mutating func review(_ approve: Bool, at: Date) {
        guard let i = index("meeting"), tasks[i].waiting, !tasks[i].paused, !tasks[i].done,
              let draft = tasks[i].draft, at < meetingAt else { return }
        if approve { outbox.append(draft) }
        let text = approve ? "草稿已保存到本地发件箱，没有对外发送。" : "已放弃这份草稿，评审提纲仍在成果库。"
        tasks[i].close(text, at: at)
        say(text, on: "meeting", at: at)
    }

    mutating func respond(_ id: String, confirm: Bool, hour: Int, at: Date) {
        guard let i = messages.firstIndex(where: { $0.id == id }), !messages[i].responded,
              let goal = messages[i].goal, [.memory, .suggest].contains(messages[i].kind) else { return }
        if confirm && messages[i].kind == .suggest && !(0...23).contains(hour) { return }
        messages[i].responded = true
        if !confirm {
            say("好，这次先不添加。", on: messages[i].taskID, at: at)
        } else if messages[i].kind == .memory {
            saveMemory(nil, text: goal, at: at)
            say("已记住。你可以随时在「记忆」里修改或删除。", on: messages[i].taskID, at: at)
        } else {
            create(goal, hour: hour, at: at, proposalIndex: i)
        }
    }

    mutating func create(_ goal: String, hour: Int, at: Date, proposalIndex: Int? = nil) {
        let goal = clean(goal)
        guard !goal.isEmpty, (0...23).contains(hour) else { return }
        let id = UUID().uuidString
        let title = shortTitle(goal)
        var item = FollowUp(id: id, title: title, goal: goal, created: at,
                            next: nextSlot(after: at, hour: hour), hour: hour)
        item.record("已确认长期跟进，等待本地线索", at: at)
        tasks.append(item)
        if let proposalIndex {
            messages[proposalIndex].taskID = id
            // Link the original request by ID, never by matching arbitrary text.
            if let reply = messages[proposalIndex].replyTo, let i = messages.firstIndex(where: { $0.id == reply }) {
                messages[i].taskID = id
            }
        } else {
            say(goal, on: id, at: at, user: true)
        }
        say("我会每天 \(hour):00 查看「\(title)」的新线索。原型只检查你补充的内容，没有新线索就不打扰你。",
            on: id, at: at, kind: .custom)
    }

    mutating func edit(_ id: String, goal: String, hour: Int, at: Date) {
        let goal = clean(goal)
        guard !["fare", "meeting"].contains(id), let i = index(id), !tasks[i].done,
              !goal.isEmpty, (0...23).contains(hour) else { return }
        tasks[i].goal = goal
        if id != "brief" { tasks[i].title = shortTitle(goal) }
        tasks[i].hour = hour
        tasks[i].next = nextSlot(after: at, hour: hour)
        tasks[i].record("已修改约定，每天 \(hour):00 检查", at: at)
    }

    mutating func addClue(_ id: String, text: String, at: Date) {
        let text = clean(text)
        guard !["fare", "meeting", "brief"].contains(id), let i = index(id), !tasks[i].done, !text.isEmpty else {
            return
        }
        // Keep all pending notes if a second one arrives before the next slot.
        if let prior = tasks[i].clue { tasks[i].clue = prior + "\n" + text }
        else { tasks[i].clue = text }
        tasks[i].record("已补充线索，等待下次检查", at: at, quiet: true)
    }

    /// A small, local grammar for the demo. Unknown requests become suggestions
    /// with an explicit confirmation rather than a fabricated assistant result.
    mutating func send(_ raw: String, target: String?, at: Date) {
        let text = clean(raw)
        guard !text.isEmpty else { return }
        let has: ([String]) -> Bool = { keys in keys.contains { text.contains($0) } }
        let delegation = has(["每天", "每周", "每月", "持续", "帮我跟", "帮我盯", "定时", "定期"])
        let item: FollowUp?
        if has(["东京", "机票", "航班"]) { item = task("fare") }
        else if has(["会议", "评审"]) { item = task("meeting") }
        else if has(["晨报"]) { item = task("brief") }
        else { item = task(target ?? "fare") }
        let id = item?.id
        if let prefix = ["帮我记住", "请记住", "记住"].first(where: { text.hasPrefix($0) }) {
            let goal = String(text.dropFirst(prefix.count)).trimmingCharacters(in: CharacterSet(charactersIn: " ：:，,\n"))
            say(text, on: id, at: at, user: true)
            if goal.isEmpty { say("想让我记住哪条偏好？", on: id, at: at) }
            else { say("要把这条偏好保留到记忆里吗？", on: id, at: at, kind: .memory, goal: goal) }
            return
        }
        if !delegation, id == "fare", item?.done == false,
           has(["降到", "改到", "改成", "等到", "低于", "以下", "预算", "提醒价", "元再", "再提醒", "再告诉", "再说"]),
           let amount = quotedLimit(text) {
            updateLimit(amount, at: at, request: text)
            return
        }
        if !delegation, id == "meeting", let item, item.waiting, item.draft == nil, !item.paused, has(["视觉", "层级"]) {
            answer(text.contains("视觉") ? "视觉方向" : "信息层级", at: at, request: text)
            return
        }
        let request = say(text, on: id, at: at, user: true)
        if let item, !item.done, ["暂停", "恢复", "继续跟进"].contains(where: text.hasPrefix) {
            let paused = text.hasPrefix("暂停")
            pause(item.id, paused: paused, at: at)
            say("「\(item.title)」\(paused ? "已暂停" : "已恢复跟进")。", on: item.id, at: at)
        } else if !delegation, let item, has(["进展", "进度", "还在", "查到", "怎么样"]) {
            say("\(item.title) · \(item.status)\n\(item.log.first?.text ?? item.goal)", on: item.id, at: at)
        } else if !delegation, id == "fare", has(["行程", "安排一下"]),
                  let price = artifacts.first(where: { $0.id == "trip" })?.price {
            publishTrip(price: price, at: at, requested: true)
            if let i = index("fare"), !tasks[i].done {
                tasks[i].record("已整理五日行程，未进行预订", at: at)
            }
            say("五日行程已整理好，你可以在成果库里查看或导出。", on: "fare", at: at, kind: .trip)
        } else if !delegation, has(["你好", "在吗", "你是谁", "你能做什么", "帮助", "hello", "Hello"]) {
            say("我是 Milo。我会按约定检查模拟票价、准备会前提纲，或跟进你补充的线索。试试「每天 9 点跟进客户验收」。", on: id, at: at)
        } else {
            let hour = suggestedHour(text)
            say("要设为每天 \(hour):00 跟进吗？我只会检查你补充的本地线索，有变化再来找你。",
                on: id, at: at, kind: .suggest, goal: text, hour: hour, replyTo: request)
        }
    }
}

private func quotedLimit(_ text: String) -> Int? {
    let line = text.replacingOccurrences(of: ",", with: "").replacingOccurrences(of: "，", with: "")
    guard let range = line.range(of: #"(?<!\d)[1-9]\d{2,4}(?!\d|\s*年)"#, options: .regularExpression) else { return nil }
    return Int(line[range])
}

private func suggestedHour(_ text: String) -> Int {
    guard let mark = text.firstIndex(where: { "点时:：".contains($0) }) else { return 9 }
    let digits = text[..<mark].reversed().drop(while: { $0.isWhitespace }).prefix(while: { $0.isNumber })
    guard let hour = Int(String(digits.reversed())), (0...23).contains(hour) else { return 9 }
    if hour < 12 && (text.contains("下午") || text.contains("晚上")) { return hour + 12 }
    return hour
}

private func shortTitle(_ goal: String) -> String {
    let trimmed = goal.replacingOccurrences(of: #"^每天\s*(上午|下午|晚上|早上)?\s*\d{1,2}\s*(点|时|[:：]00)\s*(请)?(帮我)?"#,
                                            with: "", options: .regularExpression)
    return String((trimmed.isEmpty ? goal : trimmed).prefix(18))
}

func clean(_ text: String) -> String {
    String(text.trimmingCharacters(in: .whitespacesAndNewlines).prefix(2_000))
}
