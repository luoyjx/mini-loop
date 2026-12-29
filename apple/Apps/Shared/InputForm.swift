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

    static func budget(_ input: String) -> Int? {
        let line = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard line.range(of: #"^[¥￥]?\h*(?:[0-9]{3,5}|[0-9]{1,2}[,，][0-9]{3})\h*元?$"#,
                         options: .regularExpression) != nil,
              let amount = Int(line.filter(\.isNumber)), (100...99999).contains(amount) else { return nil }
        return amount
    }

    private var issue: String? {
        if trimmed.count > 2000 { return "请控制在 2,000 字以内。" }
        if trimmed.isEmpty { return nil }
        switch panel {
        case .budget:
            if Self.budget(trimmed) == nil { return "请输入 100 到 99,999 之间的整数，如 ¥1,700。" }
        case .memory(let current):
            if space.state.memories.contains(where: { $0.id != current?.id && $0.text == trimmed }) {
                return "已经有这条记忆了。"
            }
        default: break
        }
        return nil
    }

    private var valid: Bool { !trimmed.isEmpty && issue == nil }

    var body: some View {
        TextField(placeholder, text: $value, axis: .vertical)
            .textFieldStyle(.plain).font(.system(size: 16)).lineLimit(1...6)
            .padding(15).background(Color.surface, in: RoundedRectangle(cornerRadius: 12))
            .focused($focus).fieldOutline($focus, invalid: issue != nil).onAppear { focus = true }
        if let issue {
            Label(issue, systemImage: "exclamationmark.circle").font(.callout).foregroundStyle(.red)
        }
        switch panel {
        case .budget:
            Text("首次低于提醒价后，只有再次出现新低价才会打扰你。")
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
        HStack {
            Chip("保存", "checkmark", prominent: true) { save() }
                .disabled(!valid)
                #if os(macOS)
                .keyboardShortcut(.return, modifiers: .command)
                .help("保存 · ⌘Return")
                #else
                .opacity(valid ? 1 : 0.4)
                #endif
            if case .memory(let item?) = panel {
                Spacer()
                Button("删除记忆", role: .destructive) { deleting = true }
                    .confirmationDialog("删除这条记忆？", isPresented: $deleting, titleVisibility: .visible) {
                        Button("删除", role: .destructive) {
                            space.update(.deleteMemory(item.id))
                            space.panel = nil
                            space.saved("记忆已删除")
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
            guard let amount = Self.budget(trimmed) else { return }
            space.changeBudget(amount)
            space.go(.chat, thread: "fare")
        case .memory(let item):
            if item?.text == trimmed {
                space.panel = nil
                space.notify("记忆没有变化")
                return
            }
            space.update(.saveMemory(item?.id, trimmed))
            guard space.state.memories.contains(where: { $0.text == trimmed }) else {
                return space.notify("未保存，请重新打开这条记忆", kind: .warning)
            }
            space.panel = nil
            space.saved("记忆已保存")
        case .clue(let id):
            space.update(.clue(id, trimmed))
            space.panel = .task(id)
            space.saved("线索已添加")
        case .create:
            space.update(.create(trimmed, hour))
            space.go(.chat, thread: space.state.tasks.last?.id)
            space.saved("已创建跟进，每天 \(hour):00 检查")
        case .edit(let id):
            space.update(.edit(id, trimmed, hour))
            space.panel = .task(id)
            space.saved("跟进已更新")
        default: break
        }
    }
}
