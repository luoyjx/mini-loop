import SwiftUI
import ProactiveDomain

struct InputForm: View {
    @Environment(Workspace.self) private var space
    let panel: Panel
    @ViewState private var value: String
    @ViewState private var hour: Int
    @ViewState private var deleting = false
    @FocusState private var focus: Bool

    init(panel: Panel, state: DemoState) {
        self.panel = panel
        var text = ""
        var time = 9
        switch panel {
        case .budget: text = String(state.task("fare")?.limit ?? 2000)
        case .memory(let item): text = item?.text ?? ""
        case .edit(let id):
            text = state.task(id)?.goal ?? ""
            time = state.task(id)?.hour ?? 9
        default: break
        }
        _value = State(initialValue: text)
        _hour = State(initialValue: time)
    }

    private var trimmed: String { value.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var placeholder: String {
        switch panel {
        case .budget: "人民币含税往返价"
        case .memory: "例如，旅行时每天最多安排一个景点"
        case .clue: "写下新的进展"
        default: "你想让 Milo 持续跟进什么？"
        }
    }

    private var valid: Bool {
        if case .budget = panel { return (100...99999).contains(Int(trimmed) ?? -1) }
        return !trimmed.isEmpty && trimmed.count <= 2000
    }

    var body: some View {
        TextField(placeholder, text: $value, axis: .vertical)
            .textFieldStyle(.plain).font(.system(size: 16)).lineLimit(1...6)
            .padding(15).background(Color.surface, in: RoundedRectangle(cornerRadius: 12))
            .focused($focus).onAppear { focus = true }
        switch panel {
        case .budget:
            Text("首次低于提醒价后，只有再次出现新低价才会打扰你。可填 100 至 99,999 之间的整数。")
                .foregroundStyle(.secondary)
        case .create, .edit:
            Picker("每日检查时间", selection: $hour) {
                ForEach(0..<24) { hour in
                    Text(String(format: "%02d:00", hour)).tag(hour)
                }
            }.pickerStyle(.menu)
            Text("使用本机演示时间。自建任务只检查你补充的线索，没有新内容时保持安静。")
                .foregroundStyle(.secondary)
        case .memory: Text("保存在本机，可以随时修改或删除。").foregroundStyle(.secondary)
        case .clue: Text("下次检查时会一起整理新线索。").foregroundStyle(.secondary)
        default: EmptyView()
        }
        if trimmed.count > 2000 { Text("请控制在 2,000 字以内。").foregroundStyle(.red) }
        HStack {
            Chip("保存", "checkmark", prominent: true) { save() }.disabled(!valid).opacity(valid ? 1 : 0.4)
            if case .memory(let item?) = panel {
                Spacer()
                Button("删除记忆", role: .destructive) { deleting = true }
                    .confirmationDialog("删除这条记忆？", isPresented: $deleting, titleVisibility: .visible) {
                        Button("删除", role: .destructive) {
                            space.update(.deleteMemory(item.id))
                            space.panel = nil
                        }
                        Button("取消", role: .cancel) {}
                    }
            }
        }
    }

    private func save() {
        guard valid else { return }
        switch panel {
        case .budget:
            guard let amount = Int(trimmed) else { return }
            space.update(.changeLimit(amount))
            space.go(.chat, thread: "fare")
        case .memory(let item):
            space.update(.saveMemory(item?.id, trimmed))
            space.panel = nil
            space.notify("记忆已保存")
        case .clue(let id):
            space.update(.clue(id, trimmed))
            space.panel = .task(id)
        case .create:
            space.update(.create(trimmed, hour))
            space.go(.chat, thread: space.state.tasks.last?.id)
        case .edit(let id):
            space.update(.edit(id, trimmed, hour))
            space.panel = .task(id)
        default: break
        }
    }
}
