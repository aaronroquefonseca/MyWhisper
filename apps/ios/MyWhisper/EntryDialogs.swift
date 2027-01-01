import SwiftUI

/// Shared add/edit sheets for the settings screens. Forms collect raw
/// strings and build `SttChainEntry` / `Cleanup.Entry` on save; validation
/// for words/snippets reuses `DictionaryStore` (no duplicated rules).
///
/// Cloud provider lists mirror core exactly: STT `SttChainEntry.provider`
/// is `OpenAI | Groq | Mistral | Gemini | Deepgram`; cleanup
/// `LlmEntry.provider` is `CloudLlm::name` (`Groq | OpenRouter | OpenAI |
/// Claude | Google`).

/// What the form fills in for the user, the same as on Android.
enum ProviderDefaults {
    static func speechModel(_ provider: String) -> String {
        switch provider {
        case "Deepgram": return "nova-3"
        case "Gemini": return "gemini-3.8-flash"
        case "Mistral": return "voxtral-mini-latest"
        case "Groq": return "whisper-large-v3-turbo"
        default: return "whisper-1"
        }
    }

    static func cleanupModel(_ provider: String) -> String {
        switch provider {
        case "Groq": return "llama-3.3-70b-versatile"
        case "OpenRouter": return "moonshotai/kimi-k2"
        case "Claude": return "claude-haiku-5-5"
        case "Google": return "gemini-3.8-flash"
        default: return "gpt-6-luna"
        }
    }

    /// A model the user typed stays; a suggested one follows the provider.
    static func model(_ current: String, from old: String, to new: String, suggested: (String) -> String) -> String {
        let current = current.trimmingCharacters(in: .whitespaces)
        return current.isEmpty || current == suggested(old) ? suggested(new) : current
    }

    static func keyPage(_ provider: String) -> URL {
        let page: String
        switch provider {
        case "Groq": page = "https://console.groq.com/keys"
        case "Mistral": page = "https://console.mistral.ai/api-keys"
        case "Deepgram": page = "https://console.deepgram.com"
        case "Gemini", "Google": page = "https://aistudio.google.com/apikey"
        case "OpenRouter": page = "https://openrouter.ai/settings/keys"
        case "Claude": page = "https://platform.claude.com/settings/keys"
        default: page = "https://platform.openai.com/api-keys"
        }
        return URL(string: page)!
    }
}

/// Provider, key and model of a cloud provider: all most people need.
private struct CloudFields: View {
    let providers: [String]
    let suggested: (String) -> String
    @Binding var provider: String
    @Binding var apiKey: String
    @Binding var model: String
    @Binding var url: String

    var body: some View {
        Section {
            Picker("Provider", selection: Binding(get: { provider }, set: { new in
                guard new != provider else { return }
                model = ProviderDefaults.model(model, from: provider, to: new, suggested: suggested)
                // Never send one company's key to another, or a key to the old address.
                apiKey = ""
                url = ""
                provider = new
            })) {
                ForEach(providers, id: \.self) { Text($0) }
            }
            LabeledField(label: "API key", text: $apiKey, prompt: "Required", isSecure: true)
            Link("Create API key on \(provider)", destination: ProviderDefaults.keyPage(provider))
        }
        Section {
            LabeledField(label: "Model", text: $model, prompt: "Required")
        } footer: {
            if model == suggested(provider) {
                Text("The suggested model is already filled in. Change it if you prefer another one.")
            } else {
                Text("Enter the model name exactly as the provider writes it.")
            }
        }
    }
}

// MARK: - STT entry form

/// Add/edit sheet for one `SttChainEntry`. `entry == nil` means add with
/// `kind` preset; edit locks the kind (kind switches go through
/// delete + add so ids never change meaning).
struct SttEntryForm: View {
    static let cloudProviders = ["OpenAI", "Groq", "Mistral", "Gemini", "Deepgram"]

    var entry: SttChainEntry?
    var kind: SttEntryKind
    var onSave: (SttChainEntry) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var name: String
    @State private var url: String
    @State private var model: String
    @State private var provider: String
    @State private var apiKey: String
    @State private var streaming: Bool
    @State private var enabled: Bool

    init(entry: SttChainEntry, onSave: @escaping (SttChainEntry) -> Void) {
        self.entry = entry
        kind = entry.kind
        self.onSave = onSave
        _name = State(initialValue: entry.name)
        _url = State(initialValue: entry.url)
        _model = State(initialValue: entry.model)
        _provider = State(initialValue: entry.provider)
        _apiKey = State(initialValue: entry.apiKey)
        _streaming = State(initialValue: entry.streaming)
        _enabled = State(initialValue: entry.enabled)
    }

    init(kind: SttEntryKind, onSave: @escaping (SttChainEntry) -> Void) {
        entry = nil
        self.kind = kind
        self.onSave = onSave
        _name = State(initialValue: "")
        _url = State(initialValue: "")
        _model = State(initialValue: kind == .cloud ? ProviderDefaults.speechModel("OpenAI") : "")
        _provider = State(initialValue: kind == .cloud ? "OpenAI" : "")
        _apiKey = State(initialValue: "")
        _streaming = State(initialValue: true)
        _enabled = State(initialValue: true)
    }

    /// Android's form rules: a model, a valid URL, and a key for cloud providers.
    private var problem: LocalizedStringKey? {
        if let reason = ProviderTest.blockedReason(kind: kind.rawValue, url: url, model: model) { return reason }
        if kind == .cloud, apiKey.trimmingCharacters(in: .whitespaces).isEmpty { return "Enter the provider's API key." }
        return nil
    }

    var body: some View {
        NavigationStack {
            Form {
                if kind == .selfHosted {
                    Section {
                        // This phone's own address never works; show what a computer at home looks like.
                        LabeledField(label: "Server address", text: $url, prompt: "https://192.168.1.20:8080", isURL: true)
                        LabeledField(label: "Model", text: $model, prompt: "Not needed for MyWhisper")
                        LabeledField(label: "API key", text: $apiKey, prompt: "Optional", isSecure: true)
                    } footer: {
                        Text("Use MyWhisper on your computer or your own server if it supports OpenAI's transcription API.")
                    }
                }
                if kind == .cloud {
                    CloudFields(
                        providers: Self.cloudProviders, suggested: ProviderDefaults.speechModel,
                        provider: $provider, apiKey: $apiKey, model: $model, url: $url
                    )
                }
                if kind != .local {
                    Section {
                        DisclosureGroup("Advanced") {
                            LabeledField(label: "Name", text: $name, prompt: "Optional")
                            if kind == .cloud {
                                LabeledField(label: "Provider address", text: $url, prompt: "Default", isURL: true)
                            } else {
                                Toggle("Send audio as you speak", isOn: $streaming)
                            }
                        }
                    }
                }
                if kind != .local {
                    Section {
                        // The button names every other problem itself.
                        let blocked = ProviderTest.blockedReason(kind: kind.rawValue, url: url, model: model)
                        if blocked == nil, let problem { Text(problem).font(.caption).foregroundStyle(.secondary) }
                        ProviderTestButton(blockedReason: blocked) {
                            await ProviderTest.speech(draft)
                        }
                    }
                }
                if kind == .local {
                    Section {
                        Text("Local references the live on-device configuration. Nothing to fill in.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle(entry == nil ? "Add speech provider" : "Edit provider")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { save() }.disabled(problem != nil)
                }
            }
        }
    }

    /// The form as an entry, to test or save.
    private var draft: SttChainEntry {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedName: String
        if trimmedName.isEmpty == false {
            resolvedName = trimmedName
        } else if kind == .selfHosted {
            resolvedName = String(localized: "Server")
        } else if kind == .cloud {
            resolvedName = provider
        } else {
            resolvedName = "Local"
        }
        return SttChainEntry(
            id: entry?.id ?? "stt-\(UUID().uuidString)", name: resolvedName, kind: kind,
            enabled: enabled, provider: provider, url: url.trimmingCharacters(in: .whitespaces),
            model: model.trimmingCharacters(in: .whitespaces), apiKey: apiKey.trimmingCharacters(in: .whitespaces), streaming: streaming
        )
    }

    private func save() {
        onSave(draft)
        dismiss()
    }
}

/// A form row like iOS Settings: the label stays visible on the left once the field has a value.
struct LabeledField: View {
    let label: LocalizedStringKey
    @Binding var text: String
    var prompt: LocalizedStringKey = ""
    var isURL = false
    var isSecure = false

    var body: some View {
        LabeledContent(label) {
            Group {
                if isSecure {
                    SecureField(label, text: $text, prompt: Text(prompt))
                } else {
                    TextField(label, text: $text, prompt: Text(prompt))
                }
            }
            .multilineTextAlignment(.trailing)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .keyboardType(isURL ? .URL : .default)
        }
    }
}

// MARK: - LLM entry form

/// Add/edit sheet for one `Cleanup.Entry`. Edit locks the kind, same as STT.
struct LlmEntryForm: View {
    static let cloudProviders = ["Groq", "OpenRouter", "OpenAI", "Claude", "Google"]

    var entry: Cleanup.Entry?
    var kind: Cleanup.EntryKind
    var onSave: (Cleanup.Entry) -> Void
    @Environment(\.dismiss) private var dismiss

    @State private var name: String
    @State private var url: String
    @State private var model: String
    @State private var provider: String
    @State private var apiKey: String
    @State private var enabled: Bool
    @State private var keepAlive: String
    @State private var thinking: Bool?

    init(entry: Cleanup.Entry, onSave: @escaping (Cleanup.Entry) -> Void) {
        self.entry = entry
        kind = entry.kind
        self.onSave = onSave
        _name = State(initialValue: entry.name)
        _url = State(initialValue: entry.url)
        _model = State(initialValue: entry.model)
        _provider = State(initialValue: entry.provider)
        _apiKey = State(initialValue: entry.apiKey)
        _enabled = State(initialValue: entry.enabled)
        _keepAlive = State(initialValue: entry.keepAlive)
        _thinking = State(initialValue: entry.thinking)
    }

    init(kind: Cleanup.EntryKind, onSave: @escaping (Cleanup.Entry) -> Void) {
        entry = nil
        self.kind = kind
        self.onSave = onSave
        _name = State(initialValue: "")
        _url = State(initialValue: "")
        _model = State(initialValue: kind == .cloud ? ProviderDefaults.cleanupModel("OpenAI") : "")
        _provider = State(initialValue: kind == .cloud ? "OpenAI" : "")
        _apiKey = State(initialValue: "")
        _enabled = State(initialValue: true)
        _keepAlive = State(initialValue: "")
        _thinking = State(initialValue: nil)
    }

    /// Ollama keep-alive values core understands; a custom one from another device stays listed.
    private var keepAliveChoices: [String] {
        let standard = ["", "-1", "0", "5m", "15m", "30m", "2h", "5h", "24h"]
        return standard.contains(keepAlive) ? standard : standard + [keepAlive]
    }

    private func keepAliveLabel(_ value: String) -> Text {
        switch value {
        case "": return Text("Server default")
        case "-1": return Text("Always")
        case "0": return Text("Unload after each use")
        default: return Text(verbatim: value)
        }
    }

    private var problem: LocalizedStringKey? {
        if let reason = ProviderTest.blockedReason(kind: CleanupChain.capitalizedKind(kind), url: url, model: model) { return reason }
        if kind == .cloud, apiKey.trimmingCharacters(in: .whitespaces).isEmpty { return "Enter the provider's API key." }
        return nil
    }

    var body: some View {
        NavigationStack {
            Form {
                if kind == .ollama {
                    Section {
                        LabeledField(label: "Server address", text: $url, prompt: "http://192.168.1.20:11434", isURL: true)
                        LabeledField(label: "Model", text: $model, prompt: "Required")
                        LabeledField(label: "API key", text: $apiKey, prompt: "Optional", isSecure: true)
                    } footer: {
                        Text("Use a server you run yourself. Works with Ollama.")
                    }
                }
                if kind == .cloud {
                    CloudFields(
                        providers: Self.cloudProviders, suggested: ProviderDefaults.cleanupModel,
                        provider: $provider, apiKey: $apiKey, model: $model, url: $url
                    )
                }
                if kind != .local {
                    Section {
                        DisclosureGroup("Advanced") {
                            LabeledField(label: "Name", text: $name, prompt: "Optional")
                            if kind == .cloud {
                                LabeledField(label: "Provider address", text: $url, prompt: "Default", isURL: true)
                            }
                            // Core sends it to Ollama as `think`, to Claude and Gemini as their budget; others ignore it.
                            Picker("Thinking", selection: $thinking) {
                                Text("Model default").tag(Bool?.none)
                                Text("On").tag(Bool?.some(true))
                                Text("Off").tag(Bool?.some(false))
                            }
                            if kind == .ollama {
                                Picker("Keep model loaded", selection: $keepAlive) {
                                    ForEach(keepAliveChoices, id: \.self) { keepAliveLabel($0).tag($0) }
                                }
                            }
                        }
                    } footer: {
                        Text("Thinking off is usually faster for cleanup.")
                    }
                    Section {
                        let blocked = ProviderTest.blockedReason(kind: CleanupChain.capitalizedKind(kind), url: url, model: model)
                        if blocked == nil, let problem { Text(problem).font(.caption).foregroundStyle(.secondary) }
                        ProviderTestButton(blockedReason: blocked) {
                            await ProviderTest.cleanup(draft)
                        }
                    }
                }
                if kind == .local {
                    Section {
                        Text("Local cleanup has no on-device engine — this row is always skipped.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .navigationTitle(entry == nil ? "Add cleanup provider" : "Edit provider")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { save() }.disabled(problem != nil)
                }
            }
        }
    }

    /// The form as an entry, to test or save.
    private var draft: Cleanup.Entry {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedName: String
        if trimmedName.isEmpty == false {
            resolvedName = trimmedName
        } else if kind == .ollama {
            resolvedName = "Ollama"
        } else if kind == .cloud {
            resolvedName = provider
        } else {
            resolvedName = "Local"
        }
        return Cleanup.Entry(
            id: entry?.id ?? "lm-\(UUID().uuidString)", name: resolvedName, kind: kind,
            enabled: enabled, url: url.trimmingCharacters(in: .whitespaces), model: model.trimmingCharacters(in: .whitespaces),
            provider: provider, apiKey: apiKey.trimmingCharacters(in: .whitespaces),
            keepAlive: keepAlive, thinking: thinking
        )
    }

    private func save() {
        onSave(draft)
        dismiss()
    }
}

// MARK: - Snippet form

/// User-facing text for `DictionaryError` (forms show it inline).
func dictionaryErrorText(_ error: DictionaryError) -> String {
    switch error {
    case .emptyWord: return "Enter a word."
    case .emptyTrigger: return "Enter a trigger."
    case .emptyReplacement: return "Enter a replacement."
    case .duplicateTrigger:
        return String(localized: "That phrase already belongs to another snippet. Edit the existing snippet or choose a different phrase.")
    }
}

/// Add/edit snippet sheet; validation via `DictionaryStore.validateSnippet`.
/// `existing == nil` means add, otherwise edit (trigger is the identity —
/// changing it deletes the old row; the owner handles that).
struct SnippetForm: View {
    var existing: DictionaryStore.Snippet?
    var onSave: (String, String, String?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var trigger: String
    @State private var replacement: String
    @State private var error: String?

    init(existing: DictionaryStore.Snippet? = nil, onSave: @escaping (String, String, String?) -> Void) {
        self.existing = existing
        self.onSave = onSave
        _trigger = State(initialValue: existing?.trigger ?? "")
        _replacement = State(initialValue: existing?.replacement ?? "")
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Trigger") {
                    TextField("e.g. investor ask", text: $trigger)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }
                Section("Replacement") {
                    TextField("e.g. investor asks", text: $replacement)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }
                if let error = error {
                    Text(error).foregroundStyle(.red).font(.caption)
                }
            }
            .navigationTitle(existing == nil ? "Add snippet" : "Edit snippet")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        do {
                            let valid = try DictionaryStore.validateSnippet(trigger: trigger, replacement: replacement)
                            try DictionaryStore.validateUnused(trigger: valid.0, replacing: existing?.trigger)
                            onSave(valid.0, valid.1, existing?.trigger)
                            dismiss()
                        } catch let validation as DictionaryError {
                            error = dictionaryErrorText(validation)
                        } catch {
                            self.error = error.localizedDescription
                        }
                    }
                }
            }
        }
    }
}

#Preview {
    SttEntryForm(kind: .cloud, onSave: { _ in })
}
