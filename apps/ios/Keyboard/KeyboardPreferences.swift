import AVFoundation
import Foundation

enum KeyboardLanguage: String, CaseIterable, Codable, Identifiable {
    case englishUS = "en_US"
    case englishUK = "en_GB"
    case spanish = "es"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .englishUS: return "English (US)"
        case .englishUK: return "English (UK)"
        case .spanish: return "Español"
        }
    }

    var spaceTitle: String {
        switch self {
        case .englishUS: return "English"
        case .englishUK: return "English (UK)"
        case .spanish: return "Español"
        }
    }

    static var preferredEnglish: Self {
        let english = Locale.preferredLanguages.map(Locale.init(identifier:)).first { $0.language.languageCode?.identifier == "en" }
        return english?.region?.identifier == "GB" ? .englishUK : .englishUS
    }

    static var preferred: Self {
        let supported = Locale.preferredLanguages.map(Locale.init(identifier:)).first {
            $0.language.languageCode?.identifier == "en" || $0.language.languageCode?.identifier == "es"
        }
        return supported?.language.languageCode?.identifier == "es" ? .spanish : preferredEnglish
    }
}

struct KeyboardPreferences: Codable, Equatable {
    var autoCapitalization = true
    var autoCorrection = true
    var predictive = true
    var periodShortcut = true
    var enableCapsLock = true
    var characterPreview = true
    var keyClicks = true
    var swipeTyping: Bool?
    private var swipeLanguage: String?
    private var enabledLanguages: [KeyboardLanguage]?
    private var primaryLanguage: KeyboardLanguage?
    var swipeToSwitch: Bool?
    // Optional so older saved settings still decode. Not in `transferText`: new bits would break existing codes.
    var haptics: Bool?
    var numberRow: Bool?
    var periodKey: Bool?
    var sideButton: Bool?
    var rememberLanguage: Bool?

    static let defaultsKey = "mw.keyboard.settings.v1"
    static let group = "group.com.mywhisper.mobile"
    static let transferPrefix = "MyWhisper-K1-"
    private static let flags: [WritableKeyPath<Self, Bool>] = [
        \.autoCapitalization, \.autoCorrection, \.predictive, \.periodShortcut,
        \.enableCapsLock, \.characterPreview, \.keyClicks, \.usesSwipeTyping, \.switchesLanguageBySwipe,
    ]

    var usesSwipeTyping: Bool {
        get { swipeTyping != false }
        set { swipeTyping = newValue }
    }

    var switchesLanguageBySwipe: Bool {
        get { swipeToSwitch != false }
        set { swipeToSwitch = newValue }
    }

    var usesHaptics: Bool {
        get { haptics == true }
        set { haptics = newValue }
    }

    var showsNumberRow: Bool {
        get { numberRow == true }
        set { numberRow = newValue }
    }

    var showsPeriodKey: Bool {
        get { periodKey == true }
        set { periodKey = newValue }
    }

    /// Start in the last language used instead of the default one.
    var remembersLanguage: Bool {
        get { rememberLanguage == true }
        set { rememberLanguage = newValue }
    }

    /// Settings/emoji button opposite the mic, so suggestions sit centered.
    var showsSideButton: Bool {
        get { sideButton != false }
        set { sideButton = newValue }
    }

    var languages: [KeyboardLanguage] {
        let enabled = enabledLanguages ?? [legacyLanguage, legacyLanguage == .spanish ? .preferredEnglish : .spanish]
        return KeyboardLanguage.allCases.filter(enabled.contains)
    }

    var defaultLanguage: KeyboardLanguage {
        get {
            if let primaryLanguage, languages.contains(primaryLanguage) { return primaryLanguage }
            return languages.contains(legacyLanguage) ? legacyLanguage : (languages.first ?? .preferred)
        }
        set {
            guard languages.contains(newValue) else { return }
            primaryLanguage = newValue
        }
    }

    private var legacyLanguage: KeyboardLanguage {
        switch swipeLanguage {
        case "es": return .spanish
        case "en": return .preferredEnglish
        default: return .preferred
        }
    }

    mutating func setLanguage(_ language: KeyboardLanguage, enabled: Bool) {
        var updated = languages
        if enabled {
            if !updated.contains(language) { updated.append(language) }
        } else {
            guard updated.count > 1 else { return }
            updated.removeAll { $0 == language }
        }
        primaryLanguage = updated.contains(defaultLanguage) ? defaultLanguage : updated.first
        enabledLanguages = updated
    }

    func language(after current: KeyboardLanguage, movingRight: Bool) -> KeyboardLanguage {
        let enabled = languages
        guard let index = enabled.firstIndex(of: current) else { return defaultLanguage }
        return enabled[(index + (movingRight ? -1 : 1) + enabled.count) % enabled.count]
    }

    static func load() -> Self {
        let shared = sharedURL.flatMap { try? Data(contentsOf: $0) }
        for data in [shared, UserDefaults.standard.data(forKey: defaultsKey)].compactMap({ $0 }) {
            if let settings = try? JSONDecoder().decode(Self.self, from: data) { return settings }
        }
        return Self()
    }

    func saveLocally() {
        guard let data = try? JSONEncoder().encode(self) else { return }
        UserDefaults.standard.set(data, forKey: Self.defaultsKey)
    }

    /// Writes only from the containing app. A keyboard without Full Access can read the shared file.
    @discardableResult
    func saveFromApp() -> Bool {
        saveLocally()
        guard let url = Self.sharedURL, let data = try? JSONEncoder().encode(self) else { return false }
        do {
            try data.write(to: url, options: .atomic)
            CFNotificationCenterPostNotification(CFNotificationCenterGetDarwinNotifyCenter(), Self.changedNotification, nil, nil, true)
            return true
        } catch {
            return false
        }
    }

    static let sharedURL: URL? = sharedContainerURL?.appendingPathComponent("keyboard-preferences.json")
    /// Posted after the app saves, so a keyboard already on screen (the Try it field) applies the change.
    static let changedNotification = CFNotificationName("com.mywhisper.keyboard-preferences-changed" as CFString)

    /// The app group container shared by MyWhisper and its keyboard.
    static let sharedContainerURL: URL? = {
        let manager = FileManager.default
        let bundleID = Bundle.main.bundleIdentifier ?? ""
        // SideStore appends the team to the group and inserts it before the extension suffix.
        let team = bundleID.split(separator: ".").first { component in
            component.utf8.count == 10 && component.utf8.allSatisfy { (48...57).contains($0) || (65...90).contains($0) }
        }
        let identifiers = [group] + (team.map { [group + "." + String($0)] } ?? [])
        return identifiers.lazy.compactMap { manager.containerURL(forSecurityApplicationGroupIdentifier: $0) }.first
    }()

    /// The speech core's files (`state.db`), shared so the keyboard dictates with the app's
    /// providers, dictionary and history.
    static let coreDirectoryURL: URL? = sharedContainerURL?.appendingPathComponent("MyWhisper", isDirectory: true)

    private static let fullAccessURL = sharedContainerURL?.appendingPathComponent("keyboard-full-access")

    /// The keyboard reaches the shared container only with Full Access, so it leaves this mark
    /// there for the app's setup checklist. It stays if Full Access is later turned off.
    static var fullAccessSeen: Bool {
        fullAccessURL.map { FileManager.default.fileExists(atPath: $0.path) } ?? false
    }

    static func markFullAccess() {
        guard let url = fullAccessURL, !FileManager.default.fileExists(atPath: url.path) else { return }
        try? Data().write(to: url)
    }

    /// Manual transfer for sideloads whose signing profile omits the shared group.
    /// Contains typing toggles and language choices only.
    var transferText: String {
        var bits = 0
        for (index, key) in Self.flags.enumerated() where self[keyPath: key] { bits |= 1 << index }
        for (index, language) in KeyboardLanguage.allCases.enumerated() {
            if languages.contains(language) { bits |= 1 << (index + Self.flags.count) }
            if language == defaultLanguage { bits |= index << (Self.flags.count + 3) }
        }
        return Self.transferPrefix + String(bits, radix: 16)
    }

    init() {}

    init?(transferText: String) {
        guard transferText.hasPrefix(Self.transferPrefix),
              let bits = Int(transferText.dropFirst(Self.transferPrefix.count), radix: 16),
              (0..<(1 << (Self.flags.count + 5))).contains(bits) else { return nil }
        let choices = KeyboardLanguage.allCases
        let enabled = choices.enumerated().compactMap { index, language in
            bits & (1 << (index + Self.flags.count)) == 0 ? nil : language
        }
        let primary = bits >> (Self.flags.count + 3)
        guard choices.indices.contains(primary), enabled.contains(choices[primary]) else { return nil }
        enabledLanguages = enabled
        primaryLanguage = choices[primary]
        for (index, key) in Self.flags.enumerated() { self[keyPath: key] = bits & (1 << index) != 0 }
        guard self.transferText == transferText else { return nil }
    }
}

/// The keyboard's last failed dictation, shown as a card in the app's Activity tab like Android's
/// `DictationIssue`. A small file in the shared container; a successful dictation clears it.
struct DictationIssue: Codable, Equatable {
    enum Cause: String, Codable { case noProvider, signIn, unreachable, other }

    let cause: Cause
    let detail: String
    /// Set while `recordingURL` holds the audio of this dictation, so the app can send it again.
    var sampleRate: UInt32?

    /// The keyboard's last recording. Shared, so the app can retry it; private to the keyboard without a group.
    static let recordingURL = (KeyboardPreferences.sharedContainerURL ?? FileManager.default.temporaryDirectory)
        .appendingPathComponent("last-dictation.pcm")

    private static var url: URL? {
        KeyboardPreferences.sharedContainerURL?.appendingPathComponent("last-dictation-issue.json")
    }

    static func load() -> DictationIssue? {
        guard let url, let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(DictationIssue.self, from: data)
    }

    /// Nil clears it.
    static func save(_ issue: DictationIssue?) {
        guard let url else { return }
        if let issue, let data = try? JSONEncoder().encode(issue) {
            try? data.write(to: url, options: .atomic)
        } else {
            try? FileManager.default.removeItem(at: url)
        }
    }

    /// Deletes the recording; a saved problem stays, without its Retry.
    static func discardRecording() {
        try? FileManager.default.removeItem(at: recordingURL)
        if var issue = load(), issue.sampleRate != nil {
            issue.sampleRate = nil
            save(issue)
        }
    }
}

/// Ranked input kinds (`preferences.mic_priority`, core `MicKind`), like Android's `MicRoute`.
/// The app mirrors the order into the shared container for the keyboard, which records.
enum MicRoute {
    static let wired = "Wired"
    static let builtIn = "BuiltIn"
    static let bluetooth = "Bluetooth"
    static let carPlay = "CarPlay"
    static let defaults = [wired, builtIn, bluetooth, carPlay]

    static func kind(of port: AVAudioSession.Port) -> String? {
        switch port {
        case .builtInMic: return builtIn
        case .headsetMic, .usbAudio, .lineIn: return wired
        case .bluetoothHFP, .bluetoothLE: return bluetooth
        case .carAudio: return carPlay
        default: return nil
        }
    }

    /// Saved order with unknown kinds dropped and missing ones appended.
    static func priority(from settings: [String: Any]?) -> [String] {
        let prefs = settings?["preferences"] as? [String: Any]
        return normalized(prefs?["mic_priority"] as? [String] ?? [])
    }

    static func normalized(_ saved: [String]) -> [String] {
        var seen = Set<String>()
        return (saved.filter(defaults.contains) + defaults).filter { seen.insert($0).inserted }
    }

    /// First item whose kind ranks highest; nil when none is ranked.
    static func pick<T>(priority: [String], items: [T], kind: (T) -> String?) -> T? {
        for wanted in priority {
            if let hit = items.first(where: { kind($0) == wanted }) { return hit }
        }
        return nil
    }

    /// Pure `preferences.mic_priority` write transform.
    static func applying(_ order: [String], to settings: [String: Any]) -> [String: Any] {
        var settings = settings
        var prefs = settings["preferences"] as? [String: Any] ?? [:]
        prefs["mic_priority"] = order
        settings["preferences"] = prefs
        return settings
    }

    /// What the keyboard needs from the app's microphone settings.
    struct Shared: Codable, Equatable {
        var priority: [String]
        var releaseDelayMs: Int
    }

    private static let sharedURL = KeyboardPreferences.sharedContainerURL?.appendingPathComponent("microphone.json")

    static func share(from settings: [String: Any]?) {
        let delay = ((settings?["stt"] as? [String: Any])?["release_delay_ms"] as? NSNumber)?.intValue ?? 0
        let value = Shared(priority: priority(from: settings), releaseDelayMs: delay)
        guard value != shared, let url = sharedURL, let data = try? JSONEncoder().encode(value) else { return }
        try? data.write(to: url, options: .atomic)
    }

    static var shared: Shared {
        let saved = sharedURL.flatMap { try? Data(contentsOf: $0) }.flatMap { try? JSONDecoder().decode(Shared.self, from: $0) }
        return Shared(priority: normalized(saved?.priority ?? []), releaseDelayMs: saved?.releaseDelayMs ?? 0)
    }

    /// Point the keyboard's audio session at the first connected microphone in the shared order.
    /// shortcut: the web view records through this session, but whether WebKit keeps the preferred
    /// input is unverified on device; if it doesn't, record natively in the keyboard instead.
    static func preferSharedInput() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, options: [.allowBluetooth, .mixWithOthers])
        guard let input = pick(priority: shared.priority, items: session.availableInputs ?? [], kind: { kind(of: $0.portType) })
        else { return }
        try? session.setPreferredInput(input)
    }
}
