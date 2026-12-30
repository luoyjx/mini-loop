#if os(macOS)
import SwiftUI
import ProactiveDomain

/// Mac-only key editing. The controls never prefill API keys. A new key
/// goes directly to the local file helper, never through a chat command.
struct RouterKeyEditor: View {
    @Environment(BotStore.self) private var store
    let editor: RouterModelSettings
    let models: RouterModels
    @ViewState private var saved: RouterModelSettings.Values?
    @ViewState private var provider = "openai"
    @ViewState private var secret = ""
    @ViewState private var editingKey = false
    @ViewState private var workspaceDefault = "local"
    @ViewState private var budget = ""
    @ViewState private var tokens = ""
    @ViewState private var warning: String?
    @ViewState private var notice: String?
    @ViewState private var confirmation: Change?

    private enum Change: String, Identifiable {
        case replace = "Replace API key?"
        case remove = "Remove API key?"
        case setDefault = "Change the workspace default?"
        var id: String { rawValue }
    }

    private var configured: Bool { saved?.configured.contains(provider) == true }
    private var selected: RouterModels.Provider? { models.providers.first { $0.id == provider } }
    private var providerName: String { models.name(of: provider) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            RouterSectionTitle(title: "API keys on this Mac", symbol: "key")
            if let saved {
                credentials
                Divider().padding(.vertical, 6)
                workspace(saved)
            }
            if let warning {
                Label(warning, systemImage: "exclamationmark.circle")
                    .font(.callout).foregroundStyle(Color.danger)
            } else if let notice {
                Label(notice, systemImage: "checkmark.circle").font(.callout).foregroundStyle(Color.success)
            }
        }
        .onAppear {
            do { load(try editor.read()) }
            catch { warning = error.localizedDescription }
        }
        .onChange(of: provider) {
            editingKey = false
            secret = ""
            notice = nil
            warning = nil
        }
        .onDisappear { secret = "" }
        .alert(confirmation?.rawValue ?? "Confirm",
               isPresented: Binding(get: { confirmation != nil }, set: { if !$0 { confirmation = nil } }),
               presenting: confirmation) { action in
            switch action {
            case .remove:
                Button("Remove key", role: .destructive) { apply(.removeKey(provider: provider)) }
            case .replace:
                Button("Replace key") { saveKey() }
            case .setDefault:
                Button("Change default") { saveDefaults() }
            }
            Button("Cancel", role: .cancel) {}
        } message: { action in
            switch action {
            case .remove:
                Text("All bots using \(providerName) will lose access. If it’s the default, the workspace will switch to Local only.")
            case .replace:
                Text("All bots using \(providerName) will use this new key.")
            case .setDefault:
                Text("All bots set to Default will use \(models.name(of: workspaceDefault)). Cloud providers receive new questions and recent exchanges with the same model.")
            }
        }
    }

    private var credentials: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Picker("Provider", selection: $provider) {
                    ForEach(models.providers) { entry in
                        Text(verbatim: entry.name + (saved?.configured.contains(entry.id) == true ? " · Saved" : ""))
                            .tag(entry.id)
                    }
                }
                if !editingKey {
                    Spacer(minLength: 0)
                    if configured {
                        Button("Remove") { confirmation = .remove }
                            .foregroundStyle(Color.danger).interactive(.link, tint: .danger)
                    }
                    Chip(configured ? "Replace key…" : "Add key…") { editingKey = true }
                }
            }
            if let selected {
                Text(verbatim: selected.model + " · " + selected.region).font(.callout).foregroundStyle(Color.muted)
            }
            if provider == "qwen" {
                Text("Use a Virginia key with a United States deployment.").font(.callout)
            }
            if editingKey {
                HStack {
                    SecureField(configured ? "New API key" : "API key", text: $secret)
                        .privacySensitive().autocorrectionDisabled()
                        .routerField(autofocus: true)
                        .onChange(of: secret) {
                            if secret.utf8.count > 512 {
                                secret = ""
                                warning = RouterModelSettings.Failure.key.localizedDescription
                            }
                        }
                    Chip("Cancel") { secret = ""; editingKey = false; warning = nil }
                    Chip("Save key", prominent: true) {
                        if configured { confirmation = .replace }
                        else { saveKey() }
                    }
                    .disabled(secret.isEmpty)
                }
            }
            Text("Keys are stored in a private file on this Mac. Devices with chat access can use saved providers and spend the shared budget.")
                .font(.callout).foregroundStyle(Color.muted).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func workspace(_ values: RouterModelSettings.Values) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            RouterSectionTitle(title: "Workspace settings", symbol: "slider.horizontal.3")
            Picker("Default", selection: $workspaceDefault) {
                Text("Local only").tag("local")
                ForEach(models.providers.filter { values.configured.contains($0.id) }) { choice in
                    Text(verbatim: choice.name).tag(choice.id)
                }
            }
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Daily budget (USD)").font(.callout.weight(.medium))
                    TextField("Daily budget (USD)", text: $budget).monospacedDigit().routerField()
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text("Max output tokens").font(.callout.weight(.medium))
                    TextField("Max output tokens", text: $tokens).monospacedDigit().routerField()
                }
            }
            HStack {
                Text("Set $0 to pause paid replies.")
                    .font(.callout).foregroundStyle(Color.muted)
                Spacer()
                Chip("Save settings", prominent: true) {
                    if workspaceDefault != saved?.defaultProvider { confirmation = .setDefault }
                    else { saveDefaults() }
                }
            }
        }
    }

    private func load(_ values: RouterModelSettings.Values) {
        saved = values
        workspaceDefault = values.defaultProvider
        budget = String(values.dailyBudgetUSD)
        tokens = String(values.maxOutputTokens)
    }

    private func saveDefaults() {
        guard let amount = Double(budget), let count = Int(tokens) else {
            warning = RouterModelSettings.Failure.limits.localizedDescription
            return
        }
        apply(.defaults(provider: workspaceDefault, dailyBudgetUSD: amount, maxOutputTokens: count))
    }

    private func saveKey() {
        apply(.setKey(provider: provider, key: secret))
        secret = ""
    }

    private func apply(_ change: RouterModelSettings.Edit) {
        guard let saved else { return }
        do {
            let updated = try editor.apply(change, to: saved)
            switch change {
            case .setKey, .removeKey:
                self.saved = updated
                editingKey = false
                if !updated.configured.contains(workspaceDefault) { workspaceDefault = "local" }
                secret = ""
                notice = updated.configured.contains(provider) ? "Key saved. Choose it above to use it in this chat." : "Key removed."
            case .defaults:
                load(updated)
                notice = "Workspace settings saved."
            }
            warning = nil
            Task { await store.refreshRouter() }
        } catch { warning = error.localizedDescription }
    }
}
#endif
