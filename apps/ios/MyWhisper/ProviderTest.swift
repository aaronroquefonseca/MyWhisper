import SwiftUI

/// Android `ProviderTest`: one short real request per chain row (and per add/edit form), through the
/// same core code as a dictation, so a wrong key, model or address fails here first.
enum ProviderTest {
    struct Outcome: Equatable {
        let passed: Bool
        let latencyMs: Int
        /// What the provider answered, or its error.
        let excerpt: String
        /// The likely cause in plain words; nil when it passed.
        var problem: LocalizedStringKey?
    }

    /// Why the Test button is off for this config, or nil when it can run.
    static func blockedReason(kind: String, url: String, model: String) -> LocalizedStringKey? {
        let url = url.trimmingCharacters(in: .whitespaces)
        if kind == "Local" { return nil }
        // A computer running MyWhisper has one model and needs no name; for other servers the core sends a usual one.
        if kind != "SelfHosted", model.trimmingCharacters(in: .whitespaces).isEmpty { return "Enter a model first." }
        let scheme = url.components(separatedBy: "://").first?.lowercased() ?? ""
        switch kind {
        case "SelfHosted":
            if url.isEmpty { return "Enter a server URL first." }
            if !url.contains("://") || !["http", "https", "ws", "wss"].contains(scheme) {
                return "URL must start with http(s):// or ws(s)://."
            }
        case "Ollama":
            if url.isEmpty { return "Enter a server URL first." }
            if !url.contains("://") || !["http", "https"].contains(scheme) { return "Base URL must start with http(s)://." }
        default:
            if !url.isEmpty, !url.contains("://") || !["http", "https"].contains(scheme) {
                return "Base URL must start with http(s)://."
            }
        }
        return nil
    }

    static func speech(_ entry: SttChainEntry) async -> Outcome {
        await run(kind: "stt", entry: entry.toDict())
    }

    static func cleanup(_ entry: Cleanup.Entry) async -> Outcome {
        await run(kind: "llm", entry: CleanupChain.toDict(entry))
    }

    private static func run(kind: String, entry: [String: Any]) async -> Outcome {
        await withCheckedContinuation { continuation in
            // Blocks until the provider answers, up to a minute.
            DispatchQueue.global(qos: .userInitiated).async {
                let start = Date()
                let result = Result { try CoreBridge.testProvider(kind: kind, entry: entry) }
                let latency = Int(Date().timeIntervalSince(start) * 1000)
                continuation.resume(returning: outcome(result, latencyMs: latency))
            }
        }
    }

    static func outcome(_ result: Result<String, Error>, latencyMs: Int) -> Outcome {
        switch result {
        case .success(let text):
            let answer = excerpt(text)
            return Outcome(passed: !answer.isEmpty, latencyMs: latencyMs, excerpt: answer,
                           problem: answer.isEmpty ? "The provider responded but returned no text." : nil)
        case .failure(let error):
            let message = CoreError.displayMessage(for: error)
            return Outcome(passed: false, latencyMs: latencyMs, excerpt: excerpt(message), problem: problem(message))
        }
    }

    private static func problem(_ message: String) -> LocalizedStringKey {
        // The core's own limit; a server's timeout names the request.
        if message == "timed out" { return "The provider took more than a minute to respond." }
        let lower = message.lowercased()
        if lower.contains("server 404") || (lower.contains("model") && (lower.contains("not found") || lower.contains("does not exist"))) {
            return "The provider doesn't recognize this model, or the server address is incorrect."
        }
        switch mapSttError(message).category {
        case .auth: return "Test failed. The API key is missing or incorrect."
        case .network: return "Couldn't reach the provider. Check your connection or the server address."
        default: return "Test failed. The provider returned an error."
        }
    }

    static func excerpt(_ text: String, max: Int = 120) -> String {
        let flat = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return flat.count <= max ? flat : String(flat.prefix(max)).trimmingCharacters(in: .whitespaces) + "…"
    }
}

/// Android `ProviderTestButton`: Test, then the outcome inline under it.
struct ProviderTestButton: View {
    let blockedReason: LocalizedStringKey?
    let probe: () async -> ProviderTest.Outcome
    @State private var running = false
    @State private var outcome: ProviderTest.Outcome?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button {
                running = true
                outcome = nil
                Task {
                    let result = await probe()
                    outcome = result
                    running = false
                }
            } label: {
                Label(running ? "Testing…" : "Test", systemImage: "checkmark.seal")
            }
            .disabled(running || blockedReason != nil)
            if let outcome {
                ProviderTestResult(outcome: outcome)
            } else if let blockedReason {
                Text(blockedReason).font(.caption).foregroundStyle(.secondary)
            }
        }
        .sensoryFeedback(.success, trigger: outcome?.passed == true ? outcome : nil)
    }
}

/// The plain reason first, then what the provider said.
struct ProviderTestResult: View {
    let outcome: ProviderTest.Outcome

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let problem = outcome.problem {
                Label(problem, systemImage: "xmark.octagon.fill")
                if !outcome.excerpt.isEmpty { Text(verbatim: outcome.excerpt).foregroundStyle(.secondary) }
            } else {
                Label("Working · \(outcome.latencyMs) ms · \(outcome.excerpt)", systemImage: "checkmark.circle.fill")
            }
        }
        .font(.caption)
        .foregroundStyle(outcome.passed ? Color.green : WhisperColors.error)
        .textSelection(.enabled)
    }
}
