import Foundation

extension DemoState {
    private mutating func publish(_ id: String, taskID: String, title: String,
                                  at: Date, price: Int? = nil, body: String) {
        let prior = artifacts.firstIndex { $0.id == id }
        let version = prior.map { artifacts[$0].version + 1 } ?? 1
        let artifact = Artifact(id: id, taskID: taskID, title: title, at: at,
                                price: price, body: body, version: version)
        if let prior { artifacts[prior] = artifact } else { artifacts.append(artifact) }
    }

    mutating func publishTrip(price: Int, at: Date, requested: Bool = false) {
        let pace = memories.last {
            $0.text.contains("每天") && ($0.text.contains("景点") || $0.text.contains("景区"))
        }?.text ?? ""
        let relaxed = pace.contains("一个") || pace.contains("1个") || pace.contains("一处")
        let plan = relaxed ? [
            "抵达羽田，入住浅草，下午留给休息。",
            "上野公园赏樱，下午自由活动。",
            "在新宿御苑慢慢逛，今天不换区。",
            "傍晚去目黑川看夜樱，白天自由活动。",
            "上午整理行李，下午前往羽田机场。"
        ] : [
            "抵达羽田，入住浅草。傍晚沿隅田川散步。",
            "上午逛上野公园，下午去谷中银座。",
            "新宿御苑赏樱，晚上在神乐坂吃饭。",
            "上午去代官山，傍晚看目黑川夜樱。",
            "筑地吃早午餐，下午留足去羽田机场的时间。"
        ]
        let days = plan.enumerated().map { "4 月 \($0.offset + 2) 日　\($0.element)" }.joined(separator: "\n")
        let body = """
        上海 ⇄ 东京 · 模拟含税往返 ¥\(price) / 人
        以下时间为当地时间，尚未预订。

        4 月 2 日　上海浦东 09:10 → 东京羽田 13:05
        4 月 6 日　东京羽田 18:25 → 上海浦东 20:40

        五日安排\(relaxed ? " · 每天一个景点" : "")
        \(days)
        """
        let prior = artifacts.first { $0.id == "trip" }
        let title = requested ? "东京五日行程" : prior?.title ?? "东京往返 · 待选行程"
        guard prior?.body != body || prior?.title != title else { return }
        publish("trip", taskID: "fare", title: title, at: at, price: price, body: body)
    }

    mutating func publishAgenda(at: Date, first: String = "信息层级") {
        let hierarchy = "信息层级 · 回访用户最常做的事是哪一项？"
        let visual = "视觉方向 · 两种强调色能否清楚地标出下一步？"
        let body = """
        3 月 22 日 15:00 · 预计 30 分钟

        评审目标
        确定首页第一屏的内容顺序，选出一版进入可用性测试。方案 A 先展示最近项目，方案 B 先展示待确认的变更。

        01　\(first == "视觉方向" ? visual : hierarchy)

        02　\(first == "视觉方向" ? hierarchy : visual)

        结束前请确认测试负责人和回看日期。
        """
        publish("agenda", taskID: "meeting", title: "首页设计评审提纲", at: at, body: body)
    }

    mutating func publishBrief(at: Date) {
        let topics = [
            "Muse · 把长期目标和进展放在一起，用户可以在对话中继续改计划。",
            "dot · 从头像进入活动记录，核对单项任务的进度与待答问题。",
            "Claude Duet · 晨间简报把已起草的内容和需要决定的事一起带回来。",
            "Grok Bot · 把周期任务先变成建议，用户确认后再启动。"
        ]
        let day = calendar.component(.day, from: at)
        let topic = topics[day % topics.count]
        let decisions = tasks.filter { $0.waiting && !$0.done && !$0.paused }.map(\.title)
        let body = """
        今天值得试试的交互
        \(topic)

        今天需要你决定的事
        \(decisions.isEmpty ? "当前没有待回答的问题。" : decisions.joined(separator: "、"))

        摘自项目研究资料，非实时新闻。
        """
        publish("daily", taskID: "brief", title: "AI 产品晨报", at: at, body: body)
    }

    mutating func refreshTrip(at: Date) {
        if let price = artifacts.first(where: { $0.id == "trip" })?.price {
            publishTrip(price: price, at: at)
        }
    }

    mutating func saveMemory(_ id: String?, text: String, at: Date) {
        let text = clean(text)
        guard !text.isEmpty else { return }
        if let id {
            guard let i = memories.firstIndex(where: { $0.id == id }) else { return }
            memories[i].text = text
        } else if !memories.contains(where: { $0.text == text }) {
            memories.append(Preference(id: UUID().uuidString, text: text))
        }
        refreshTrip(at: at)
    }
}
