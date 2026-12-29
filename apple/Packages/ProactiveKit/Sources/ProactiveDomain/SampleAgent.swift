import Foundation

extension Inbox {
    public func canDelegate(_ thread: WorkThread) -> Bool {
        [.active, .review].contains(thread.status) && available(thread.workflowID) &&
            !thread.sources.isEmpty && assistant != nil &&
            assistant?.running.contains(where: { $0.threadID == thread.id }) == false
    }

    /// One deterministic demo clock. Only the local sandbox advances on device.
    /// Connected clients receive authoritative messages from the independent agent.
    public func advancingSample(at now: Int, observe: Bool = false) -> Inbox? {
        guard sandbox, var chat = assistant else { return nil }
        let due = chat.scheduled.first.map { $0.dueAt <= now } ?? false
        let ready = chat.running.contains { now - $0.startedAt >= 8 }
        guard due || ready || observe else { return nil }
        var next = self
        chat.tick(in: self, at: now)
        next.assistant = chat
        if observe { _ = next.observeRelease(at: now) }
        guard next != self else { return nil }
        next.revision += 1
        return next
    }

    @discardableResult
    mutating func observeRelease(at now: Int) -> Bool {
        let source = WorkSource(id: "launch-qa-followup", connectorID: "linear", title: "ENG-482 · QA update",
            excerpt: "QA reproduced the checkout failure on the release build. Friday’s launch is still blocked.", stamp: "Just now")
        guard assistant != nil, available("release"),
              let i = threads.firstIndex(where: { $0.id == "launch" && [.active, .review].contains($0.status) }),
              !threads[i].sources.contains(where: { $0.id == source.id }) else { return false }
        threads[i].sources.append(source)
        assistant?.resolve("launch", as: .dismissed)
        assistant?.post(.alert, source.excerpt + " Want me to prepare an updated brief?", now,
                        thread: "launch", offer: .pending, id: "offer-" + source.id)
        return true
    }
}

private extension WorkThread {
    var brief: (title: String, specialist: String, recommendation: String) {
        switch workflowID {
        case "release": ("Launch brief", "Release analyst",
            "Hold the announcement. Ask Priya for a passing checkout test and QA verification. Update Alex before noon PT.")
        case "renewals": ("Renewal brief", "Account analyst",
            "Confirm the July 1 start date and the $2,400 monthly fee with Finance. Taxes are separate.")
        case "meetings": ("Board meeting brief", "Meeting researcher",
            "Join at 1 PM PT. Have Sam walk through the revised forecast on slide 8 after the demo.")
        default: ("Review brief", "Review analyst",
            "Wait for the required security sign-off before merging, even with green checks.")
        }
    }
}

extension AssistantChat {
    fileprivate mutating func post(_ role: AgentLine.Role, _ text: String, _ now: Int,
                                   thread: String? = nil, job: String? = nil, reminder: String? = nil,
                                   offer: AgentLine.Offer? = nil, id: String = UUID().uuidString) {
        messages.append(.init(id: id, role: role, text: text, threadID: thread, jobID: job,
                              reminderID: reminder, at: now, stamp: nil, offer: offer))
        if messages.count > 80 { messages.removeFirst(messages.count - 80) }
    }

    fileprivate mutating func resolve(_ thread: String, as decision: AgentLine.Offer) {
        for i in messages.indices where messages[i].threadID == thread && messages[i].offer == .pending {
            messages[i].offer = decision
        }
    }

    mutating func receive(_ command: InboxCommand, in inbox: Inbox, at now: Int) throws {
        let id = command.targetID
        let text = command.text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        switch command.kind {
        case .chat, .schedule:
            guard id == "main", InboxCommand.accepts(text) else { throw InboxError.input }
            if command.kind == .chat {
                try chat(text, id: command.id, in: inbox, at: now)
            } else {
                guard let due = command.dueAt else { throw InboxError.input }
                try schedule(command.id, text, due, at: now)
            }
        case .acceptHelp, .dismissHelp:
            guard let i = messages.firstIndex(where: { $0.id == id && $0.offer == .pending }),
                  let target = messages[i].threadID else { throw InboxError.stale }
            if command.kind == .dismissHelp {
                messages[i].offer = .dismissed
                post(.router, "I’ll leave this one with you.", now, thread: target)
            } else {
                try delegate(target, id: command.id, in: inbox, at: now)
            }
        case .delegate: try delegate(id, id: command.id, in: inbox, at: now)
        case .cancelJob:
            guard let i = jobs.firstIndex(where: { $0.id == id && $0.status == .running }) else { throw InboxError.stale }
            cancel(i, at: now)
        case .cancelReminder:
            guard let i = reminders.firstIndex(where: { $0.id == id && $0.status == .scheduled }) else { throw InboxError.stale }
            reminders[i].status = .cancelled
            post(.router, "I cancelled that reminder.", now, reminder: id)
        default: throw InboxError.invalid
        }
    }

    private mutating func delegate(_ target: String, id: String, in inbox: Inbox, at now: Int, prompt: String? = nil) throws {
        guard let item = inbox.thread(target), inbox.canDelegate(item) else { throw InboxError.unavailable }
        if jobs.count >= 24 {
            guard let old = jobs.firstIndex(where: { $0.status != .running }) else { throw InboxError.unavailable }
            jobs.remove(at: old)
        }
        let brief = item.brief
        jobs.append(.init(id: id, threadID: target, title: brief.title, agent: brief.specialist,
                          status: .running, result: nil, startedAt: now))
        resolve(target, as: .accepted)
        post(.user, prompt ?? "Prepare the \(brief.title.lowercased()).", now, thread: target, job: id)
        post(.router, "I asked the \(brief.specialist.lowercased()) to prepare it. I’ll bring the brief back here.",
             now, thread: target, job: id)
    }

    private mutating func schedule(_ id: String, _ text: String, _ due: Int, at now: Int, prompt: String? = nil) throws {
        guard due > now, due - now <= 365 * 86400, InboxCommand.accepts(text) else { throw InboxError.input }
        if reminders.count >= 24 {
            guard let old = reminders.firstIndex(where: { $0.status != .scheduled }) else { throw InboxError.unavailable }
            reminders.remove(at: old)
        }
        reminders.append(.init(id: id, text: text, dueAt: due, status: .scheduled))
        post(.user, prompt ?? text, now, reminder: id)
        post(.router, "I’ll remind you here.", now, reminder: id)
    }

    private mutating func cancel(_ i: Int, at now: Int) {
        jobs[i].status = .cancelled
        let job = jobs[i]
        post(.router, "I stopped the \(job.title.lowercased()).", now, thread: job.threadID, job: job.id)
    }

    mutating func reconcile(with inbox: Inbox, at now: Int) {
        for i in jobs.indices where jobs[i].status == .running {
            guard let thread = inbox.thread(jobs[i].threadID), [.active, .review].contains(thread.status),
                  inbox.available(thread.workflowID) else { cancel(i, at: now); continue }
        }
        for item in inbox.threads where item.status == .done { resolve(item.id, as: .dismissed) }
    }

    fileprivate mutating func tick(in inbox: Inbox, at now: Int) {
        reconcile(with: inbox, at: now)
        for timer in scheduled where timer.dueAt <= now {
            guard let i = reminders.firstIndex(where: { $0.id == timer.id }) else { continue }
            reminders[i].status = .delivered
            post(.reminder, timer.text, now, reminder: timer.id)
        }
        for i in jobs.indices where jobs[i].status == .running && now - jobs[i].startedAt >= 8 {
            let job = jobs[i]
            guard let item = inbox.thread(job.threadID) else { continue }
            let report = ([item.brief.recommendation] + item.sources.map { "• \($0.title) — \($0.excerpt)" }).joined(separator: "\n\n")
            jobs[i].status = .completed
            jobs[i].result = report
            post(.result, report, now, thread: job.threadID, job: job.id)
        }
    }

    // Limited English grammar for the bundled sample. No free-form tool calls.
    private mutating func chat(_ text: String, id: String, in inbox: Inbox, at now: Int) throws {
        let q = text.lowercased()
        func matches(_ words: String) -> Bool {
            q.range(of: "\\b(" + words + ")\\b", options: .regularExpression) != nil
        }
        // A short answer applies only to the question directly above it.
        if let line = messages.last, line.offer == .pending, let target = line.threadID {
            let response = q.replacingOccurrences(of: #"[.,!?]+$"#, with: "", options: .regularExpression)
                .replacingOccurrences(of: #"\s*,\s*"#, with: " ", options: .regularExpression)
            if ["yes", "yes please", "sure", "go ahead"].contains(response) {
                if let item = inbox.thread(target), inbox.canDelegate(item) {
                    return try delegate(target, id: id, in: inbox, at: now, prompt: text)
                }
                post(.user, text, now)
                post(.router, running.contains(where: { $0.threadID == target }) ?
                    "That brief is already in progress." : "That topic is paused or closed.", now)
                return
            }
            if ["no", "no thanks", "not now"].contains(response) {
                resolve(target, as: .dismissed)
                post(.user, text, now)
                post(.router, "I’ll leave this one with you.", now, thread: target)
                return
            }
        }
        let pattern = #"(?is)^(?:please )?remind me in (\d+) (seconds?|minutes?|hours?|days?) to (.+)$"#
        if let regex = try? NSRegularExpression(pattern: pattern),
           let match = regex.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)) {
            func group(_ value: Int) -> String { (text as NSString).substring(with: match.range(at: value)) }
            let unit = ["s": 1, "m": 60, "h": 3600, "d": 86400][String(group(2).prefix(1)).lowercased()] ?? 1
            if let n = Int(group(1)), n > 0, n <= 365 * 86400 / unit {
                return try schedule(id, group(3), now + n * unit, at: now, prompt: text)
            }
        }
        let topics = [("launch","launch|friday|release|checkout|eng-482|priya|alex|qa|284"),
                      ("renewal","acme|renewals?|pricing|monthly|terms"), ("sync","board|meeting|deck|slides?"),
                      ("auth","sso|eng-473|279|security")]
        let topic = topics.first { matches($0.1) }?.0
        let context = messages.last { $0.threadID != nil }?.threadID
        let request = matches("^(?:(?:can|could|would) you )?(?:please )?(?:prepare|draft|make|create|put together|write)\\b.*\\b(?:brief|report|analysis)")
        let answer: String
        var link: String?
        if matches("approve|post|send|publish|dispatch") {
            answer = "Open the draft to review its destination and approve it separately. Nothing was sent."
        } else if matches("remind me") {
            answer = "Try “Remind me in 10 minutes to check the launch.” You can also pick a time."
        } else if q.range(of: #"^(hi|hello|hey|thanks|thank you)[!. ]*$"#, options: .regularExpression) != nil {
            answer = q.hasPrefix("th") ? "Anytime." : "Hi! I can check on the launch, Acme’s renewal or the board meeting."
        } else if matches("watching|monitoring") {
            let active = inbox.workflows.filter { flow in
                inbox.available(flow.id) && inbox.threads.contains { $0.workflowID == flow.id && [.active, .review].contains($0.status) }
            }
            answer = active.isEmpty ? "No active workflows." : "Active workflows include " + active.map(\.name).joined(separator: ", ") + "."
        } else if matches("jobs?|working on|running|in progress|brief status") {
            answer = running.isEmpty ? "No briefs are in progress." : running.map { "\($0.title) is in progress." }.joined(separator: " ")
        } else if matches("attention|urgent|priority|priorities|focus") {
            let first = inbox.threads.first { $0.status == .review && inbox.available($0.workflowID) }
            link = first?.id
            answer = first?.summary ?? "No active drafts need your review."
        } else if let item = inbox.thread(topic ?? context ?? ""), topic != nil || request || matches("why|what changed|latest|update|that|it|this") {
            if ![.active, .review].contains(item.status) || !inbox.available(item.workflowID) {
                answer = "That thread is closed or paused. Check its workflow and connectors."
            } else if request && inbox.canDelegate(item) {
                return try delegate(item.id, id: id, in: inbox, at: now, prompt: text)
            } else {
                link = item.id
                if request { answer = "That brief is already in progress." }
                else if matches("why|reason|trigger") { answer = item.reason }
                else if item.id == "sync", matches("when|time|starts?") {
                    answer = item.sources.first(where: { $0.connectorID == "calendar" })?.excerpt ?? item.summary
                }
                else if let source = item.sources.last(where: { row in
                    q.contains(row.connectorID) || row.title.lowercased().split(separator: " ").contains { $0.count > 3 && q.contains($0) }
                }) { answer = source.excerpt }
                else if matches("latest|changed|update|new") { answer = item.sources.last?.excerpt ?? item.summary }
                else { answer = item.summary }
            }
        } else { answer = "I can check the launch, Acme renewal, board meeting or SSO review. Ask for a brief or set a reminder anytime." }
        post(.user, text, now)
        post(.router, answer, now, thread: link)
    }
}
