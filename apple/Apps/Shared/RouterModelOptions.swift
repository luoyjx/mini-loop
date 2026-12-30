import SwiftUI
import ProactiveDomain

private func dollars(_ value: Double) -> String {
    value.formatted(.currency(code: "USD").locale(Locale(identifier: "en_US"))
        .precision(.fractionLength(2...7)))
}

struct ModelUsageLine: View {
    let info: RouterModelInfo
    var body: some View {
        DisclosureGroup {
            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 6) {
                if let cost = info.costUSD {
                    GridRow { Text("Est. cost").foregroundStyle(Color.muted); Text(verbatim: dollars(cost)) }
                }
                if let input = info.inputTokens, let output = info.outputTokens {
                    GridRow { Text("Tokens").foregroundStyle(Color.muted); Text("\(input) in · \(output) out") }
                }
                if let first = info.firstTokenMs {
                    GridRow { Text("First token").foregroundStyle(Color.muted); Text("\(first) ms") }
                }
                if info.estimated == true {
                    Text("The Router estimated usage for this reply.")
                        .foregroundStyle(Color.muted)
                }
            }
            .padding(.vertical, 6).monospacedDigit().textSelection(.enabled).foregroundStyle(Color.ink)
            .frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            Text(verbatim: info.model)
                .lineLimit(1).truncationMode(.middle).foregroundStyle(Color.muted)
        }
        .font(.callout).frame(maxWidth: 500, alignment: .leading)
    }
}

struct RouterModelOptions: View {
    @Environment(BotStore.self) private var store
    let models: RouterModels
    @ViewState private var proposal: String?
    private var target: String { proposal == "inherit" ? models.defaultProvider : (proposal ?? "local") }
    private var choices: [RouterModels.Provider] { models.providers.filter(\.configured) }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                IconButton("chevron.left", "Back to connection") { store.modelOptionsOpen = false }
                Text("Models & usage").font(.title2.weight(.semibold)).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                Chip("Done") { store.connectionOpen = false }.keyboardShortcut(.cancelAction)
            }
            .padding(.horizontal, 16).padding(.vertical, 12)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    routing
                    Divider()
                    usage
                    #if os(macOS)
                    if !store.readOnly, let editor = store.modelSettings {
                        Divider()
                        RouterKeyEditor(editor: editor, models: models)
                    } else { instructions }
                    #else
                    instructions
                    #endif
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(20)
            }
        }
        .foregroundStyle(Color.ink)
        .background(Color.paper)
        #if os(macOS)
        .frame(width: 520, height: min(740, max(420, (NSScreen.main?.visibleFrame.height ?? 850) - 150)))
        #else
        .presentationDetents([.large])
        #endif
        .onChange(of: models.defaultProvider) { proposal = nil }
        .onChange(of: store.provider) { proposal = nil }
        .alert("Change replies for \(store.current.name)?",
               isPresented: Binding(get: { proposal != nil }, set: { if !$0 { proposal = nil } }),
               presenting: proposal) { id in
            Button("Change provider") { store.chooseProvider(id) }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            if target == "local" {
                Text("The Router will handle new messages locally. Switching providers starts fresh model context.")
            } else {
                Text("New chat questions and recent exchanges with this model will go to \(models.name(of: target)). This changes replies on all connected devices. Switching providers starts fresh model context.")
            }
        }
    }

    private var routing: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                BotAvatar(name: store.current.name, botID: store.current.id, size: 26)
                Text(verbatim: store.current.name).font(.headline).lineLimit(1).accessibilityAddTraits(.isHeader)
            }
            Picker("Replies", selection: Binding(get: { store.provider }, set: { id in
                if id != store.provider { proposal = id }
            })) {
                Text("Default · \(models.name(of: models.defaultProvider))").tag("inherit")
                Text("Local only").tag("local")
                ForEach(choices) { provider in
                    Text(verbatim: provider.name + " · " + provider.model).tag(provider.id)
                }
                if !["local", "inherit"].contains(store.provider),
                   !choices.contains(where: { $0.id == store.provider }) {
                    Text("\(models.name(of: store.provider)) · Unavailable").tag(store.provider)
                }
            }.pickerStyle(.menu).disabled(store.transmitting || store.syncIssue != nil || store.readOnly)
            if let live = models.providers.first(where: { $0.id == store.effectiveProvider }) {
                Text(verbatim: live.model + " · " + live.region).font(.callout.weight(.medium))
            }
            Text("Cloud replies use new questions and recent exchanges in this bot. Sharing saved notes requires a separate confirmation each time. Reminders and watched files stay on the Router.")
                .font(.callout).foregroundStyle(Color.muted).fixedSize(horizontal: false, vertical: true)
            if let issue = store.syncIssue ?? store.commandIssue ?? models.issue {
                Label(issue, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(Color.caution).font(.callout)
            }
        }
    }

    private var usage: some View {
        let usage = models.usage
        let progress = min(1, (usage.costUSD + usage.reservedUSD) / max(models.dailyBudgetUSD, 0.000001))
        return VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack { usageTitle; Spacer(); usageDate }
                VStack(alignment: .leading, spacing: 4) { usageTitle; usageDate }
            }
            Text("Est. \(dollars(usage.costUSD)) of \(dollars(models.dailyBudgetUSD))")
                .font(.title3.weight(.semibold)).monospacedDigit()
            ProgressView(value: progress)
                .tint(progress >= 1 ? Color.caution : Color.brand)
                .accessibilityLabel("Daily budget used, including reservations")
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) { counters }.fixedSize()
                VStack(alignment: .leading, spacing: 4) { counters }
            }.font(.callout).monospacedDigit().foregroundStyle(Color.muted)
            if usage.reservedUSD > 0 {
                Text("\(dollars(usage.reservedUSD)) reserved for replies in progress.").font(.callout)
            }
            if let estimated = usage.estimated, estimated > 0 {
                Text("Requests with estimated usage · \(estimated)").font(.callout)
            }
        }
    }

    private var usageTitle: some View {
        RouterSectionTitle(title: "Workspace usage", symbol: "chart.bar")
    }

    private var usageDate: some View {
        Text(verbatim: models.usage.date + " UTC")
            .font(.callout.monospacedDigit()).foregroundStyle(Color.muted)
    }

    @ViewBuilder private var counters: some View {
        Text(models.usage.requests == 1 ? "1 request" : "\(models.usage.requests) requests")
        Text("\(models.usage.inputTokens) in · \(models.usage.outputTokens) out")
        if let time = models.usage.lastFirstTokenMs { Text("First token \(time) ms") }
    }

    private var instructions: some View {
        Text("Manage provider keys and workspace limits on the Mac running this Router.")
            .foregroundStyle(Color.muted).font(.callout)
    }
}
