import SwiftUI
import ProactiveDomain

struct TaskRow: View {
    @Environment(InboxStore.self) private var store
    var job: DelegatedWork?
    var timer: AgentReminder?
    private var active: Bool { job?.status == .running || timer?.status == .scheduled }
    private var subtitle: String {
        if let job {
            let status = job.status == .running ? "In progress" : job.status.rawValue.capitalized
            return "\(job.agent) · \(status)"
        }
        guard let timer else { return "" }
        let date = Date(timeIntervalSince1970: TimeInterval(timer.dueAt))
        return timer.status.rawValue.capitalized + " · " + date.formatted(date: .abbreviated, time: .standard)
    }

    var body: some View {
        HStack(spacing: 12) {
            if job?.status == .running {
                ProgressView().controlSize(.small).frame(width: 24)
            } else {
                Image(systemName: job == nil ? "bell" : "doc.text")
                    .font(.title3).foregroundStyle(Color.accentColor).frame(width: 24)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(job?.title ?? timer?.text ?? "").font(.headline).lineLimit(2)
                Text(subtitle).font(.callout).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
            if active {
                Chip("Cancel") {
                    if let job { store.perform(.cancelJob, job.id) }
                    if let timer { store.perform(.cancelReminder, timer.id) }
                }.disabled(!store.canAct)
            }
        }.padding(12).background(Color.surface, in: RoundedRectangle(cornerRadius: 13))
    }
}

struct ChatActivity: View {
    @Environment(InboxStore.self) private var store

    var body: some View {
        if let chat = store.chat {
            Text("In progress").font(.headline)
            if store.activityCount == 0 {
                Text("No tasks or reminders pending.").foregroundStyle(.secondary)
            }
            ForEach(chat.running) { job in TaskRow(job: job) }
            ForEach(chat.scheduled) { timer in TaskRow(timer: timer) }
            HStack {
                Chip("Remind me", "bell") { store.panel = .reminder }
                Chip("Delegate", "arrow.triangle.branch") { store.panel = .delegate }
            }
            Divider()
            HStack {
                Text("Device notifications").font(.headline)
                Spacer()
                Chip(store.alerts.enabled ? "Turn off" : "Enable") {
                    Task {
                        await store.alerts.toggle()
                        store.alerts.schedule(store.chat?.scheduled ?? [], replacing: true)
                    }
                }.disabled(store.alerts.requesting)
            }
            Text("Get local alerts for scheduled reminders. Important updates and completed briefs can alert you when the app receives them. Message text stays private.")
                .foregroundStyle(.secondary)
            if let error = store.alerts.error { Text(error).foregroundStyle(.orange) }
            if chat.jobs.contains(where: { $0.status != .running }) || chat.reminders.contains(where: { $0.status != .scheduled }) {
                Divider()
                Text("History").font(.headline)
                ForEach(chat.jobs.reversed().filter { $0.status != .running }) { job in
                    VStack(alignment: .leading, spacing: 10) {
                        TaskRow(job: job)
                        if let report = job.result {
                            DisclosureGroup("Read brief") {
                                Text(verbatim: report).textSelection(.enabled).padding(.top, 8)
                            }
                        } else if job.status == .failed, let item = store.inbox.thread(job.threadID), store.inbox.canDelegate(item) {
                            Chip("Try again") { store.perform(.delegate, item.id) }.disabled(!store.canAct)
                        }
                    }
                }
                ForEach(chat.reminders.reversed().filter { $0.status != .scheduled }) { timer in TaskRow(timer: timer) }
            }
        }
    }
}

struct DelegatePicker: View {
    @Environment(InboxStore.self) private var store
    var body: some View {
        Text("Choose a topic. A specialist will use its sources and bring the brief back to Chat. Nothing will be sent externally.")
            .foregroundStyle(.secondary)
        let items = store.inbox.threads.filter(store.inbox.canDelegate)
        if items.isEmpty { Text("No other active topics are available. Check your workflows or return to Chat.") }
        ForEach(items) { item in
            Button { store.perform(.delegate, item.id) } label: {
                HStack(spacing: 12) {
                    FlowIcon(id: item.workflowID)
                    VStack(alignment: .leading, spacing: 5) {
                        Text(item.title).font(.headline)
                        Text((store.inbox.workflow(item.workflowID)?.name ?? "Brief") + " · \(item.sources.count) sources")
                            .foregroundStyle(.secondary).font(.callout)
                    }
                    Spacer()
                    DisclosureMark()
                }.padding(14).tile(12)
            }.interactive(.row).disabled(!store.canAct)
        }
    }
}

struct ReminderForm: View {
    @Environment(InboxStore.self) private var store
    @ViewState private var text = ""
    @ViewState private var date = Date.now.addingTimeInterval(600)
    @FocusState private var typing: Bool
    var body: some View {
        TextField("Remind me to…", text: $text, axis: .vertical).textFieldStyle(.plain)
            .font(.title3).lineLimit(1...4).focused($typing).padding(13)
            .background(Color.surface, in: RoundedRectangle(cornerRadius: 12)).fieldOutline($typing)
        HStack {
            Chip("In 10 sec") { date = .now.addingTimeInterval(10) }
            Chip("In 5 min") { date = .now.addingTimeInterval(300) }
            Chip("In 1 hr") { date = .now.addingTimeInterval(3600) }
        }
        DatePicker("Local time", selection: $date, in: Date.now...Date.now.addingTimeInterval(365 * 86400))
            .datePickerStyle(.compact)
        TimelineView(.periodic(from: .now, by: 1)) { time in
            let valid = Int(date.timeIntervalSince1970) > Int(time.date.timeIntervalSince1970)
            VStack(alignment: .leading, spacing: 12) {
                Text(valid ? "Due \(date.formatted(date: .abbreviated, time: .standard)) · \(store.alerts.enabled ? "Device alerts enabled" : "In Chat only")" : "Choose a future time.")
                    .font(.callout).foregroundStyle(.secondary)
                HStack {
                    Spacer()
                    Chip("Set reminder", "bell", prominent: true) {
                        let command = InboxCommand(.schedule, "main", revision: store.inbox.revision,
                                                   text: text, dueAt: Int(date.timeIntervalSince1970))
                        Task { await store.submit(command) }
                    }.disabled(!valid || !InboxCommand.accepts(text) || !store.canAct)
                }
            }
        }
    }
}
