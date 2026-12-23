import Foundation

/// The keyboard extension's principal class: the shared controller plus the speech core, which
/// only this target links (the unit tests compile the controller without it).
final class MyWhisperKeyboardViewController: KeyboardViewController {
    override var dictation: KeyboardDictating? { KeyboardCoreDictation.shared }
}

/// Dictation through the same speech core and database as the app, so the keyboard uses the
/// providers, dictionary, cleanup and history set up there. Core calls block (the transcription
/// is a network round trip), so they run in order on one background queue.
final class KeyboardCoreDictation: KeyboardDictating {
    static let shared = KeyboardCoreDictation()

    private let queue = DispatchQueue(label: "com.mywhisper.keyboard.dictation", qos: .userInitiated)
    /// The last recording, until it is transcribed, cancelled or replaced by the next one: a failed one can be
    /// sent again. On disk, since the core lets go of its audio and keyboards get too little memory for a copy.
    private let recordingURL = FileManager.default.temporaryDirectory.appendingPathComponent("last-dictation.pcm")
    // Touched only on `queue`.
    private var opened = false
    private var beginError: Error?
    private var recording: FileHandle?
    private var rate: UInt32 = 0

    func begin(sampleRate: Double, refused: @escaping (KeyboardDictationFailure) -> Void) {
        queue.async {
            self.rate = UInt32(sampleRate.rounded())
            self.beginError = nil
            self.discardRecording()
            FileManager.default.createFile(atPath: self.recordingURL.path, contents: nil)
            self.recording = try? FileHandle(forWritingTo: self.recordingURL)
            do {
                try self.start()
            } catch {
                self.beginError = error
                guard let failure = error as? KeyboardDictationFailure else { return }
                self.discardRecording()
                if failure == KeyboardDictationFailure(.noProvider) {
                    DictationIssue.save(DictationIssue(cause: .noProvider, detail: ""))
                }
                DispatchQueue.main.async { refused(failure) }
            }
        }
    }

    func push(_ samples: [Int16]) {
        queue.async {
            do {
                try self.recording?.write(contentsOf: samples.withUnsafeBytes { Data($0) })
            } catch {
                // Disk full: a retry must not send half a recording.
                self.discardRecording()
            }
            guard self.beginError == nil else { return }
            // The core's finish reports what went wrong with the utterance.
            try? CoreBridge.pushPcm(samples)
        }
    }

    func finish(_ completion: @escaping Completion) {
        queue.async {
            let result = self.transcript()
            DispatchQueue.main.async { completion(result) }
        }
    }

    func retry(_ completion: @escaping Completion) {
        queue.async {
            do {
                try self.start()
                let file = try FileHandle(forReadingFrom: self.recordingURL)
                while let data = try file.read(upToCount: 1 << 16), !data.isEmpty {
                    try CoreBridge.pushPcm(data.withUnsafeBytes { Array($0.bindMemory(to: Int16.self)) })
                }
            } catch {
                self.beginError = error
                try? CoreBridge.cancelUtterance()
            }
            let result = self.transcript()
            DispatchQueue.main.async { completion(result) }
        }
    }

    func cancel() {
        queue.async {
            self.beginError = nil
            self.discardRecording()
            try? CoreBridge.cancelUtterance()
        }
    }

    private func start() throws {
        try openIfNeeded()
        guard try CoreBridge.startUtterance(sampleRate: rate) else {
            try? CoreBridge.cancelUtterance()
            throw KeyboardDictationFailure(.noProvider)
        }
    }

    private func transcript() -> Result<String, KeyboardDictationFailure> {
        defer { beginError = nil }
        do {
            if let beginError { throw beginError }
            let text = try CoreBridge.finishUtterance().text
            discardRecording()
            if !text.isEmpty { DictationIssue.save(nil) }
            return .success(text)
        } catch let failure as KeyboardDictationFailure {
            return .failure(failure)
        } catch {
            // Same rules as the app: silence and too-short clips end quietly.
            let failure = mapSttError(CoreError.displayMessage(for: error))
            guard shouldSurfaceSttError(failure) else {
                discardRecording()
                return .success("")
            }
            let cause = Self.cause(of: failure)
            DictationIssue.save(DictationIssue(cause: cause, detail: failure.raw))
            return .failure(KeyboardDictationFailure(cause))
        }
    }

    private func discardRecording() {
        recording = nil
        try? FileManager.default.removeItem(at: recordingURL)
    }

    private static func cause(of failure: SttFailure) -> DictationIssue.Cause {
        switch failure.category {
        case .localSkipped: return .noProvider
        case .auth: return .signIn
        case .network: return .unreachable
        default: return .other
        }
    }

    private func openIfNeeded() throws {
        guard !opened else { return }
        // The app moves its database into the shared container on launch; never start an empty one here.
        guard let directory = KeyboardPreferences.coreDirectoryURL,
              FileManager.default.fileExists(atPath: directory.appendingPathComponent("state.db").path)
        else { throw KeyboardDictationFailure.setUp }
        _ = try CoreBridge.open(filesDir: directory.path, dbKeyHex: Self.databaseKey())
        opened = true
    }

    /// The app's key through the shared keychain group.
    /// shortcut: iOS builds store state.db unencrypted (core/Cargo.toml), so when the sideload's
    /// signing drops keychain sharing any valid key opens it. Remove the fallback when SQLCipher
    /// lands on iOS: the keyboard must then have the real key.
    private static func databaseKey() -> String {
        if let key = try? SystemKeychainBackend().loadHex(account: KeychainStore.dbKeyAccount),
           KeychainStore.isValidHexKey(key) {
            return key
        }
        return String(repeating: "0", count: KeychainStore.keyLength * 2)
    }
}
