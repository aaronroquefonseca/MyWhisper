import AVFoundation
import UIKit

/// MyWhisper keyboard with local predictions, autocorrect, and emoji.
class KeyboardViewController: UIInputViewController {

    private enum Page { case letters, symbols, more }
    private enum Shift { case off, on, locked }

    private var page: Page = .letters
    private var shift: Shift = .off
    private var settings = KeyboardPreferences.load()
    private lazy var language = startingLanguage
    private static let lastLanguageKey = "mw.keyboard.lastLanguage"

    /// iOS builds a fresh keyboard each time it appears: default language, or the last one used if enabled.
    private var startingLanguage: KeyboardLanguage {
        guard settings.remembersLanguage,
              let saved = UserDefaults.standard.string(forKey: Self.lastLanguageKey).flatMap(KeyboardLanguage.init(rawValue:)),
              settings.languages.contains(saved) else { return settings.defaultLanguage }
        return saved
    }
    private weak var stripNotice: UIButton?
    private weak var microphonePreview: KeyboardMicPreview?
    /// Speech to text for the mic key. The extension's own subclass provides it; nil in tests.
    var dictation: KeyboardDictating? { nil }
    private var micDockedLeading = UserDefaults.standard.bool(forKey: "mw.keyboard.micLeading") {
        didSet { UserDefaults.standard.set(micDockedLeading, forKey: "mw.keyboard.micLeading") }
    }
    private weak var sideButton: UIButton?
    private weak var languagePan: UIPanGestureRecognizer?
    private var languageCarousel: (view: UIView, labels: [UILabel])?
    private lazy var tick: UISelectionFeedbackGenerator = {
        if #available(iOS 17.5, *) { return UISelectionFeedbackGenerator(view: view) }
        return UISelectionFeedbackGenerator()
    }()
    /// The bottom-row key beside 123 types a comma instead of opening emoji; holding it switches, and the last choice sticks.
    private var emojiKeyIsComma = UserDefaults.standard.bool(forKey: "mw.keyboard.emojiKeyComma")
    /// What choosing an entry in the open hold popup does (accents, period symbols, emoji/comma).
    private var popupAction: ((String) -> Void)?
    private lazy var haptic = makeHaptic()
    /// One delay for every press-and-hold (cursor, accents, symbols, delete repeat), so they all feel the same.
    private static let holdDelay: TimeInterval = 0.35
    /// The region's currency, as the system keyboard shows it on the 123 page whatever the language.
    private static var currency: String {
        let symbol = Locale.current.currencySymbol ?? "$"
        return symbol.count == 1 ? symbol : "$"
    }
    // Portrait metrics measured from the system keyboard on a 402 pt iPhone: 43 pt keys, 12 pt gaps.
    private static let rowHeight: CGFloat = 43
    private static let rowGap: CGFloat = 12
    /// iOS draws a ~17 pt band above every third-party keyboard depending on the keyboard shown
    /// before (Wispr Flow's too), and the keyboard can't see or prevent it. A slim strip keeps the
    /// total within about 9 pt of the system keyboard's height with or without the band.
    private static let stripHeight: CGFloat = 36
    /// Space between the strip and the first row; the bottom row sits on the keyboard's edge, as
    /// iOS already leaves room under it (the system keyboard's own row reaches lower, into the dock).
    private static let stripGap: CGFloat = 6
    private static let portraitHeight = stripHeight + stripGap + 4 * rowHeight + 3 * rowGap
    private static let numberRowHeight: CGFloat = 38
    private var pendingUndo: (original: String, replacement: String)?
    /// Text a suggestion tap inserted, ending in its automatic space. Punctuation typed next goes before that space.
    private var suggestionInsert: String?
    private var emojiMode = false
    /// Non-nil while the emoji search keyboard is up; typed letters edit this query.
    private var emojiSearch: String?
    private weak var emojiSearchBar: KeyboardEmojiSearchBar?
    private weak var spaceKey: KeyboardKeyButton?
    private let rowsView = KeyboardKeyArea()
    private var layout: Layout?
    private var letterKeys: [(button: KeyboardKeyButton, letter: String)] = []
    private weak var shiftButton: KeyboardKeyButton?
    private var predictionButtons: [KeyboardSuggestionButton] = []
    private var predictionDividers: [UIView] = []
    private var predictionTask: Task<Void, Never>?
    private var suggestion: Suggestion?
    private var scheduledSuggestion: SuggestionInput?
    private var transfer: KeyboardPreferences?
    /// A failed dictation offered in the strip for a while; typing and rebuilds don't lose it.
    private var failure: KeyboardDictationFailure?
    private var failureTask: Task<Void, Never>?
    private var visible = false
    private var replacingText = false
    private var lastShiftTap: TimeInterval?
    private var cursorDrag: KeyboardCursorDrag?
    /// Caret steps not yet sent: one move goes to the host at a time, so a slow host never builds a backlog.
    private var cursorPending = 0
    private var cursorInFlight = false
    private var cursorFlight = 0
    private var cursorDocument: UUID?
    /// Set once the host confirms a cursor move during this drag; then each move waits for that confirmation.
    private var hostReportsCursor = false
    private weak var cursorGesture: UIGestureRecognizer?
    private var lastSwipe: SwipeCommit?
    private var swipeLexicon: (locale: String, words: KeyboardSwipeLexicon)?
    private var swipeLexiconLoad: Task<Void, Never>?
    private var loadingSwipeLocale: String?
    private var pendingSwipe: Task<Void, Never>?
    private lazy var swipeGesture = KeyboardSwipeGesture(target: self, action: #selector(handleSwipe(_:)))
    /// Swipe trail like the system keyboard: only where the finger was in the last moment,
    /// a smooth ribbon that tapers to nothing at the tail and shrinks away when the finger rests.
    private var trailLayer: CAShapeLayer?
    private var trailPoints: [(point: CGPoint, time: CFTimeInterval)] = []
    private var trailConsumed = 0
    private var trailLink: CADisplayLink?
    private static let trailDuration: CFTimeInterval = 0.2
    private static let trailWidth: CGFloat = 7

    private struct SwipeCommit {
        let document: UUID
        let prefix: String
        let word: String
        let alternatives: [String]
        let contextAfter: String
    }
    /// Hold choices in the system keyboard's order for each language; the first opens under the finger.
    private static let englishAccents: [String: String] = [
        "a": "àáâäæãåā", "c": "çćč", "e": "èéêëēėę", "i": "îïíīįì", "l": "ł",
        "n": "ñń", "o": "ôöòóœøōõ", "s": "ßśš", "u": "ûüùúū", "y": "ÿ", "z": "žźż",
    ]
    private static let spanishAccents: [String: String] = [
        "a": "áàäâãåąæāª", "c": "çćč", "e": "éèëêęėē", "i": "íïìîįī", "l": "ł",
        "n": "ń", "o": "óòöôõøœōº", "s": "śš", "u": "úüùûū", "z": "žźż",
    ]
    private var accents: [String: String] {
        language == .spanish ? Self.spanishAccents : Self.englishAccents
    }
    private var accentChoices: [(UILabel, String)] = []
    private var accentStrip: UIView?
    private var selectedAccent: Int?

    private struct Layout: Equatable {
        var width: CGFloat
        /// The height iOS actually gave the view; it doesn't always honor the constraint.
        var height: CGFloat
        var compact: Bool
        var dark: Bool
        var globe: Bool
        var keyboardType: UIKeyboardType
        var returnType: UIReturnKeyType
    }

    private struct SuggestionInput: Equatable {
        var document: UUID
        var word: String
        /// Letters of `word` after the caret, when the caret sits inside an earlier word.
        var trailing: Int
        var allowsCorrection: Bool
    }

    private struct Suggestion {
        var document: UUID
        var word: String
        var trailing: Int
        var correction: String?
    }
    private var heightConstraint: NSLayoutConstraint?
    private var popup: UILabel?
    private weak var pressedKey: UIButton?
    private var pressTint: UIView?
    private var deleteTimer: Timer?
    private var deleteRepeated = false
    private var lastSpaceAt: TimeInterval?

    private var isDark = false
    private lazy var checker = UITextChecker()
    private lazy var spellLanguages: [KeyboardLanguage: String] = {
        let available = UITextChecker.availableLanguages.map { ($0, Locale(identifier: $0)) }
        var languages: [KeyboardLanguage: String] = [:]
        for language in KeyboardLanguage.allCases {
            let preferred = Locale(identifier: language.rawValue)
            let match = available.first { $0.1.identifier == preferred.identifier }
                ?? available.first { $0.1.language.languageCode == preferred.language.languageCode }
            languages[language] = match?.0
        }
        return languages
    }()

    private var spellLanguage: String? { spellLanguages[language] }

    // MARK: - Lifecycle

    // The remote host can query this before UIKit loads the extension's view.
    override var hasDictationKey: Bool {
        get { true }
        set { super.hasDictationKey = true }
    }

    override func loadView() {
        super.hasDictationKey = true
        let keyboard = KeyboardInputView(frame: .zero, inputViewStyle: .keyboard)
        // Let UIKit draw the keyboard surface and its device-specific rounded edge.
        keyboard.isOpaque = false
        keyboard.backgroundColor = .clear
        inputView = keyboard
    }

    // Keys sit at the screen edges; let them win over the system edge gestures.
    override var preferredScreenEdgesDeferringSystemGestures: UIRectEdge { .all }

    override func viewDidLoad() {
        super.viewDidLoad()
        rowsView.translatesAutoresizingMaskIntoConstraints = false
        // Fast two-thumb typing overlaps touches; a single-touch view drops the second key.
        view.isMultipleTouchEnabled = true
        rowsView.isMultipleTouchEnabled = true
        // iOS passes touches on fully transparent keyboard pixels through, so taps in the
        // gaps never reached nearestKey. 1% black is invisible over the system surface.
        rowsView.backgroundColor = UIColor(white: 0, alpha: 0.01)
        view.addSubview(rowsView)
        swipeGesture.delegate = self
        rowsView.addGestureRecognizer(swipeGesture)
        NSLayoutConstraint.activate([
            rowsView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            rowsView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            rowsView.topAnchor.constraint(equalTo: view.topAnchor),
            rowsView.bottomAnchor.constraint(equalTo: view.bottomAnchor),
        ])
        heightConstraint = view.heightAnchor.constraint(equalToConstant: Self.portraitHeight)
        heightConstraint?.priority = .init(999)
        heightConstraint?.isActive = true
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitVerticalSizeClass.self]) {
            (controller: KeyboardViewController, _) in controller.refreshLayout()
        }
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        if hasFullAccess { KeyboardPreferences.markFullAccess() }
        super.hasDictationKey = true
        visible = true
        // Re-add the height once the view is in the window; iOS can skip a constraint set before that.
        heightConstraint?.isActive = false
        heightConstraint?.isActive = true
        applySettings(KeyboardPreferences.load())
        refreshLayout()
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(), Unmanaged.passUnretained(self).toOpaque(),
            { _, observer, _, _, _ in
                // Delivered on the main run loop; removed in viewDidDisappear, so self is alive.
                guard let observer else { return }
                let controller = Unmanaged<KeyboardViewController>.fromOpaque(observer).takeUnretainedValue()
                controller.applySettings(KeyboardPreferences.load())
                controller.refreshLayout()
            },
            KeyboardPreferences.changedNotification.rawValue, nil, .deliverImmediately
        )
        updateAutomaticShift()
        scheduleSuggestions()
        preloadSwipeWords()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        // iOS holds touches near the screen edges back while it checks for a system edge swipe, so
        // edge keys (q, p, shift, delete) and the toolbar buttons sometimes started late.
        view.window?.gestureRecognizers?.forEach { $0.delaysTouchesBegan = false }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        visible = false
        CFNotificationCenterRemoveObserver(
            CFNotificationCenterGetDarwinNotifyCenter(), Unmanaged.passUnretained(self).toOpaque(),
            KeyboardPreferences.changedNotification, nil
        )
        microphonePreview?.reset()
        clearFailure()
        setStripNoticeVisible(false)
        transfer = nil
        cursorDrag = nil
        cursorDocument = nil
        cursorGesture = nil
        pendingSwipe?.cancel()
        lastSwipe = nil
        clearSwipeTrail(animated: false)
        predictionTask?.cancel()
        clearSuggestions()
        stopDelete()
        clearAccents()
        lastSpaceAt = nil
        lastShiftTap = nil
        pendingUndo = nil
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let width = view.bounds.width
        let height = view.bounds.height
        if layout == nil || (width > 0 && layout?.width != width) || (height > 0 && layout?.height != height) {
            refreshLayout()
        }
    }

    override func textDidChange(_ textInput: UITextInput?) {
        super.textDidChange(textInput)
        hostConfirmedCursorMove()
        guard visible, cursorDrag == nil, !replacingText else { return }
        refreshLayout()
        updateAutomaticShift()
        scheduleSuggestions()
    }

    override func selectionDidChange(_ textInput: UITextInput?) {
        super.selectionDidChange(textInput)
        hostConfirmedCursorMove()
        guard visible, cursorDrag == nil, !replacingText else { return }
        updateAutomaticShift()
        scheduleSuggestions()
    }

    override func didReceiveMemoryWarning() {
        super.didReceiveMemoryWarning()
        swipeLexiconLoad?.cancel()
        loadingSwipeLocale = nil
        swipeLexicon = nil
        predictionTask?.cancel()
        clearSuggestions()
    }

    private func refreshLayout() {
        let proxy = textDocumentProxy
        let appearance = proxy.keyboardAppearance
        let dark = appearance == .dark || ((appearance == nil || appearance == .default) &&
            traitCollection.userInterfaceStyle == .dark)
        let next = Layout(
            width: view.bounds.width > 0 ? view.bounds.width : 390,
            height: view.bounds.height,
            compact: traitCollection.verticalSizeClass == .compact,
            dark: dark,
            globe: needsInputModeSwitchKey,
            keyboardType: proxy.keyboardType ?? .default,
            returnType: proxy.returnKeyType ?? .default
        )
        guard layout != next else { return }
        if layout?.keyboardType != next.keyboardType {
            page = next.keyboardType == .numbersAndPunctuation ? .symbols : .letters
            emojiMode = false
            emojiSearch = nil
        }
        layout = next
        isDark = dark
        rebuild()
    }

    private var keyColor: UIColor {
        isDark ? UIColor(white: 1, alpha: 0.16) : UIColor(white: 1, alpha: 0.94)
    }

    private var labelColor: UIColor { isDark ? .white : .black }

    /// Dimmer key ink for function keys (page switch, return).
    private var specialColor: UIColor {
        isDark ? UIColor(white: 0.24, alpha: 1)
            : UIColor(red: 0xAB / 255, green: 0xB1 / 255, blue: 0xBB / 255, alpha: 1)
    }

    // MARK: - Suggestions

    private var isAddressField: Bool {
        layout?.keyboardType == .URL || layout?.keyboardType == .emailAddress
    }

    private var isNumberField: Bool {
        guard let keyboardType = layout?.keyboardType else { return false }
        return [.numberPad, .decimalPad, .asciiCapableNumberPad].contains(keyboardType)
    }

    private var currentWord: String {
        guard !isAddressField, !isNumberField,
              textDocumentProxy.selectedText?.isEmpty != false,
              textDocumentProxy.documentContextAfterInput?.first?.isLetter != true,
              let before = textDocumentProxy.documentContextBeforeInput else { return "" }
        let suffix = before.reversed().prefix(29).prefix { $0.isLetter || $0 == "'" || $0 == "’" }
        return String(suffix.reversed())
    }

    private func clearSuggestions() {
        predictionTask?.cancel()
        scheduledSuggestion = nil
        suggestion = nil
        showSuggestions([])
    }

    private func scheduleSuggestions() {
        updateTransferAction()
        guard visible, page == .letters, !emojiMode, !isNumberField, !isAddressField,
              transfer == nil, settings.predictive || settings.autoCorrection else {
            clearSuggestions()
            return
        }
        if let swipe = validSwipe {
            predictionTask?.cancel()
            scheduledSuggestion = nil
            suggestion = nil
            if settings.predictive { showSuggestions([swipe.word] + swipe.alternatives) }
            return
        }
        lastSwipe = nil
        let (word, trailing) = wordAtCaret
        guard (2...28).contains(word.count) else {
            clearSuggestions()
            return
        }
        let proxy = textDocumentProxy
        let input = SuggestionInput(document: proxy.documentIdentifier, word: word, trailing: trailing,
                                    allowsCorrection: proxy.autocorrectionType != .no)
        guard input != scheduledSuggestion else { return }
        scheduledSuggestion = input
        suggestion = nil
        predictionTask?.cancel()
        predictionTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 42_000_000)
            guard !Task.isCancelled, let self, self.visible,
                  self.textDocumentProxy.documentIdentifier == input.document,
                  self.wordAtCaret.word == input.word, self.wordAtCaret.trailing == input.trailing else { return }
            self.updateSuggestions(for: input)
        }
    }

    private func correction(for word: String, language: String) -> String? {
        guard settings.autoCorrection, (3...28).contains(word.count) else { return nil }
        let range = NSRange(word.startIndex..., in: word)
        guard checker.rangeOfMisspelledWord(in: word, range: range, startingAt: 0, wrap: false, language: language) == range else { return nil }
        return checker.guesses(forWordRange: range, in: word, language: language)?.first { candidate in
            candidate.first?.lowercased() == word.first?.lowercased() &&
                abs(candidate.count - word.count) <= 1 && !candidate.contains(" ")
        }
    }

    private func updateSuggestions(for input: SuggestionInput) {
        guard let language = spellLanguage else {
            showSuggestions([])
            return
        }
        let word = input.word
        let correction = input.allowsCorrection ? correction(for: word, language: language) : nil
        suggestion = Suggestion(document: input.document, word: word, trailing: input.trailing, correction: correction)
        if input.trailing != 0 {
            // Editing an earlier or selected word: offer spelling replacements only.
            let range = NSRange(word.startIndex..., in: word)
            let guesses = checker.guesses(forWordRange: range, in: word, language: language) ?? []
            var replacements: [String] = []
            for candidate in [correction].compactMap({ $0 }) + guesses where !replacements.contains(candidate) {
                replacements.append(candidate)
            }
            showSuggestions(Array(replacements.prefix(predictionButtons.count)))
            return
        }
        guard settings.predictive else { return }
        let range = NSRange(word.startIndex..., in: word)
        // Inside an earlier word only corrections make sense, not completions.
        let completions = input.trailing > 0 ? [] : checker.completions(forPartialWordRange: range, in: word, language: language) ?? []
        var seen = Set<String>()
        var choices = ([correction].compactMap { $0 } + completions).filter {
            $0.caseInsensitiveCompare(word) != .orderedSame && seen.insert($0.lowercased()).inserted
        }
        // iOS offers the typed word in quotes whenever Space would correct it, and marks the correction.
        let spaceCorrects = correction != nil && input.trailing == 0
        if spaceCorrects { choices.insert(Self.quoted(word), at: 0) }
        if input.trailing == 0, let emoji = KeyboardEmojiPicker.suggestion(for: word) {
            choices = Array(choices.prefix(predictionButtons.count - 1)) + [emoji]
        }
        showSuggestions(choices, emphasized: spaceCorrects ? 1 : nil)
    }

    private func showSuggestions(_ choices: [String], emphasized: Int? = nil) {
        for (index, button) in predictionButtons.enumerated() {
            button.display(choices.indices.contains(index) ? choices[index] : nil)
            button.emphasized = index == emphasized
        }
    }

    /// The word the suggestions act on: the one being typed, or the earlier word the caret was placed inside.
    private var wordAtCaret: (word: String, trailing: Int) {
        let typed = currentWord
        let proxy = textDocumentProxy
        // A selected word gets replacements, since iOS's own Replace menu can't use this keyboard.
        if let selected = proxy.selectedText, !selected.isEmpty {
            guard !isAddressField, !isNumberField, (2...28).contains(selected.count),
                  selected.allSatisfy(Self.isWordCharacter) else { return ("", 0) }
            return (selected, Self.selectedWord)
        }
        guard typed.isEmpty, !isAddressField, !isNumberField,
              let before = proxy.documentContextBeforeInput,
              let after = proxy.documentContextAfterInput else { return (typed, 0) }
        let head = String(before.reversed().prefix(29).prefix(while: Self.isWordCharacter).reversed())
        let tail = String(after.prefix(29).prefix(while: Self.isWordCharacter))
        guard !head.isEmpty, !tail.isEmpty else { return (typed, 0) }
        return (head + tail, tail.count)
    }

    /// `trailing` value for a selected word: replace the selection rather than text before the caret.
    private static let selectedWord = -1

    private static func isWordCharacter(_ character: Character) -> Bool {
        character.isLetter || character == "'" || character == "’"
    }

    @objc private func predictionTapped(_ button: UIButton) {
        guard let replacement = button.title(for: .normal) else { return }
        if let swipe = validSwipe {
            guard replacement != swipe.word, swipe.alternatives.contains(replacement) else { return }
            replaceSwipe(swipe, with: replacement)
            return
        }
        let caret = wordAtCaret
        guard let suggestion, suggestion.document == textDocumentProxy.documentIdentifier,
              suggestion.word == caret.word, suggestion.trailing == caret.trailing else { return }
        if suggestion.trailing == Self.selectedWord {
            replacingText = true
            textDocumentProxy.insertText(replacement)
            replacingText = false
            pendingUndo = nil
            suggestionInsert = nil
        } else if suggestion.trailing > 0 {
            // Fix an earlier word in place: move to its end, swap it, keep the text after it.
            textDocumentProxy.adjustTextPosition(byCharacterOffset: suggestion.trailing)
            replacingText = true
            for _ in suggestion.word { textDocumentProxy.deleteBackward() }
            textDocumentProxy.insertText(replacement)
            replacingText = false
            pendingUndo = nil
            suggestionInsert = nil
        } else if replacement == Self.quoted(suggestion.word) {
            learn(suggestion.word)
            pendingUndo = nil
            textDocumentProxy.insertText(" ")
            suggestionInsert = suggestion.word + " "
        } else {
            if KeyboardEmojiPicker.suggestion(for: suggestion.word) == replacement { KeyboardEmojiPicker.remember(replacement) }
            replaceWord(suggestion.word, with: replacement)
            suggestionInsert = replacement + " "
        }
        lastSpaceAt = nil
        playClick()
        updateAutomaticShift()
        scheduleSuggestions()
    }

    static func quoted(_ word: String) -> String { "\u{201C}\(word)\u{201D}" }

    /// Adds a word to the keyboard's spelling dictionary so it is never autocorrected.
    private func learn(_ text: String) {
        let word = text.trimmingCharacters(in: CharacterSet.whitespaces.union(.punctuationCharacters))
        guard !word.isEmpty, !UITextChecker.hasLearnedWord(word) else { return }
        UITextChecker.learnWord(word)
        suggestion = nil
    }

    private func replaceWord(_ word: String, with replacement: String) {
        let proxy = textDocumentProxy
        let inserted = replacement + " "
        replacingText = true
        for _ in word { proxy.deleteBackward() }
        proxy.insertText(inserted)
        replacingText = false
        pendingUndo = (original: word, replacement: inserted)
    }

    // MARK: - Layout

    private func setKeyboardHeight(_ height: CGFloat) {
        guard heightConstraint?.constant != height else { return }
        heightConstraint?.constant = height
        view.setNeedsLayout()
    }

    private func rebuild() {
        guard let layout else { return }
        stopDelete()
        hidePopup()
        clearAccents()
        swipeGesture.isEnabled = false
        clearSuggestions()
        swipeGesture.isEnabled = settings.usesSwipeTyping
        clearSwipeTrail(animated: false)
        // A dictation in progress survives the rebuild: its view stays in the window, where the web mic runs.
        let dictating = microphonePreview.flatMap { $0.isDictating ? $0 : nil }
        rowsView.clear(keeping: dictating)
        // The emoji pages have no strip; it comes back with the letters.
        dictating?.alpha = emojiMode ? 0 : 1
        predictionButtons.removeAll(keepingCapacity: true)
        predictionDividers.removeAll(keepingCapacity: true)
        letterKeys.removeAll(keepingCapacity: true)
        shiftButton = nil

        let width = layout.width
        let pad: CGFloat = layout.compact ? 10 : 6
        let rowHeight: CGFloat = layout.compact ? 31 : Self.rowHeight
        let gap: CGFloat = layout.compact ? 6 : Self.rowGap
        let stripHeight: CGFloat = layout.compact ? 36 : Self.stripHeight
        let numberRow = settings.showsNumberRow && !isNumberField
        let numberHeight: CGFloat = layout.compact ? 26 : Self.numberRowHeight
        // Counted even in number fields, which spread it over their keys, so the height holds.
        let extra = settings.showsNumberRow ? numberHeight + gap : 0
        // One height for letters, symbols, emoji and emoji search: each change of the requested
        // height risked iOS keeping a larger one and drawing it as an empty band above the toolbar.
        let height = (layout.compact ? stripHeight + Self.stripGap + 4 * rowHeight + 3 * gap : Self.portraitHeight)
            + extra
        setKeyboardHeight(height)
        if emojiMode, let query = emojiSearch {
            addEmojiSearch(query: query, width: width, pad: pad, height: height, gap: gap)
            return
        }

        if emojiMode {
            addEmojiView(width: width, pad: pad, height: height, rowHeight: rowHeight)
            return
        }

        addPredictionRow(width: width, pad: pad, height: stripHeight)
        var y = stripHeight + Self.stripGap
        // Keys share what the strip and gaps leave; a number row takes its part from them below.
        var keyHeight = (height - y - 3 * gap) / 4
        // If iOS gives a different height than asked, grow or shrink the keys instead of leaving a band.
        let given = layout.height - height
        if !emojiMode, layout.height > 0, abs(given) <= 60 { keyHeight += given / 4 }
        if numberRow, page == .letters {
            placeRow("1234567890".map { (characterKey(String($0), cased: false), 1) },
                     y: y, height: numberHeight, width: width, pad: pad)
            y += numberHeight + gap
            keyHeight -= extra / 4
        }
        let step = keyHeight + gap
        if isNumberField {
            addNumberPad(y: y, step: step, height: keyHeight, width: width, pad: pad)
            return
        }
        switch page {
        case .letters:
            addLettersRow(keys: "QWERTYUIOP", y: y, h: keyHeight, width: width, pad: pad)
            let spanish = language == .spanish
            addLettersRow(keys: spanish ? "ASDFGHJKLÑ" : "ASDFGHJKL", y: y + step,
                          h: keyHeight, width: width, pad: pad, inset: spanish ? 0 : 0.5)
            addLettersRow(keys: "ZXCVBNM", y: y + 2 * step, h: keyHeight, width: width, pad: pad,
                          left: shiftKey(), right: deleteKey())
        case .symbols:
            addLettersRow(keys: "1234567890", y: y, h: keyHeight, width: width, pad: pad)
            addLettersRow(keys: "-/:;()\(Self.currency)&@\"", y: y + step, h: keyHeight, width: width, pad: pad)
            addPunctuationRow(y: y + 2 * step, h: keyHeight, width: width, pad: pad, left: pageKey("#+="))
        case .more:
            addLettersRow(keys: "[]{}#%^*+=", y: y, h: keyHeight, width: width, pad: pad)
            let currencies = ["€", "£", "$", "¥"].filter { $0 != Self.currency }.prefix(3).joined()
            addLettersRow(keys: "_\\|~<>\(currencies)•", y: y + step, h: keyHeight, width: width, pad: pad)
            addPunctuationRow(y: y + 2 * step, h: keyHeight, width: width, pad: pad, left: pageKey("123"))
        }
        addBottomRow(y: y + 3 * step, h: keyHeight, width: width, pad: pad)
    }

    private func addPredictionRow(width: CGFloat, pad: CGFloat, height: CGFloat) {
        let toolbarWidth = width - pad * 2
        let microphoneWidth = min(50, height)
        let side = settings.showsSideButton
        let available = toolbarWidth - microphoneWidth * (side ? 2 : 1)
        let suggestionsX = pad + (micDockedLeading || side ? microphoneWidth : 0)
        let slot = available / 3
        for index in 0..<3 {
            let x = suggestionsX + CGFloat(index) * slot
            let button = KeyboardSuggestionButton(ink: labelColor)
            button.frame = CGRect(x: x, y: 0, width: slot, height: height)
            button.isEnabled = false
            button.isAccessibilityElement = false
            button.addTarget(self, action: #selector(predictionTapped(_:)), for: .touchUpInside)
            rowsView.addSubview(button)
            predictionButtons.append(button)
            if index > 0 {
                let divider = UIView(frame: CGRect(x: x, y: height * 0.28, width: 1, height: height * 0.44))
                divider.backgroundColor = labelColor.withAlphaComponent(0.12)
                divider.isUserInteractionEnabled = false
                rowsView.addSubview(divider)
                predictionDividers.append(divider)
            }
        }

        let notice = UIButton(type: .custom)
        notice.frame = CGRect(x: suggestionsX, y: 0, width: available, height: height)
        notice.titleLabel?.font = .systemFont(ofSize: 14, weight: .medium)
        notice.titleLabel?.adjustsFontSizeToFitWidth = true
        notice.setTitleColor(accentColor, for: .normal)
        notice.setTitleColor(labelColor, for: .disabled)
        notice.addTarget(self, action: #selector(stripNoticeTapped), for: .touchUpInside)
        notice.isHidden = true
        rowsView.addSubview(notice)
        stripNotice = notice
        updateTransferAction()
        if side {
            let x = micDockedLeading ? pad + toolbarWidth - microphoneWidth : pad
            addSideButton(frame: CGRect(x: x, y: 0, width: microphoneWidth, height: height))
        }
        let toolbar = CGRect(x: pad, y: 0, width: toolbarWidth, height: height)
        if let dictating = microphonePreview, dictating.superview === rowsView {
            dictating.frame = toolbar
            rowsView.bringSubviewToFront(dictating)
            coverStrip(dictating.isRecording, animated: false)
            return
        }
        let preview = KeyboardMicPreview(
            frame: toolbar,
            dockedLeading: micDockedLeading,
            fullAccess: hasFullAccess,
            onUnavailable: { [weak self] in
                guard let self else { return }
                self.showNotice(self.hasFullAccess ? Self.micBlockedHint : Self.fullAccessHint)
            }
        ) { [weak self] leading in
            guard let self else { return }
            self.micDockedLeading = leading
            self.rebuild()
            self.scheduleSuggestions()
        }
        // Dragging the mic across moves the other button to the free side as it happens.
        preview.onDrag = { [weak self, weak preview] centerX in
            guard let self, let preview else { return }
            if self.moveSideButton(leading: centerX > preview.bounds.midX) { self.playHaptic() }
        }
        preview.haptic = { [weak self] hold in self?.playHaptic(hold: hold) }
        preview.dictation = hasFullAccess ? dictation : nil
        preview.onText = { [weak self] text in self?.insertDictation(text) }
        preview.onDictationError = { [weak self] failure in self?.showFailure(failure) }
        // The pill is translucent: suggestions under it would show through the bars.
        preview.onActive = { [weak self] active in
            // A new dictation replaces the failed one.
            if active { self?.clearFailure() }
            self?.coverStrip(active, animated: true)
        }
        rowsView.addSubview(preview)
        microphonePreview = preview
    }

    private func coverStrip(_ covered: Bool, animated: Bool) {
        let views = (predictionButtons as [UIView]) + predictionDividers + [stripNotice].compactMap { $0 }
        UIView.animate(withDuration: !animated || UIAccessibility.isReduceMotionEnabled ? 0 : 0.12, delay: 0,
                       options: [.beginFromCurrentState, .allowUserInteraction]) {
            views.forEach { $0.alpha = covered ? 0 : 1 }
        }
    }

    /// Returns whether the button changed sides.
    @discardableResult
    private func moveSideButton(leading: Bool) -> Bool {
        guard let button = sideButton, let toolbar = microphonePreview?.frame else { return false }
        let x = leading ? toolbar.minX : toolbar.maxX - button.bounds.width
        guard button.frame.minX != x else { return false }
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.32, delay: 0,
                       usingSpringWithDamping: 0.86, initialSpringVelocity: 0,
                       options: [.allowUserInteraction, .beginFromCurrentState]) {
            button.frame.origin.x = x
        }
        return true
    }

    /// The side button can be dragged too; the mic trades places live and both settle with a spring.
    @objc private func dragSideButton(_ pan: UIPanGestureRecognizer) {
        guard let button = pan.view, let preview = microphonePreview else { return }
        let toolbar = preview.frame
        let half = button.bounds.width / 2
        switch pan.state {
        case .began, .changed:
            button.center.x = min(max(pan.location(in: rowsView).x, toolbar.minX + half), toolbar.maxX - half)
            let micLeading = button.center.x > toolbar.midX
            if micLeading != preview.dockedLeading {
                playHaptic()
                preview.dock(leading: micLeading)
            }
        case .ended, .cancelled:
            let micLeading = button.center.x > toolbar.midX
            moveSideButton(leading: !micLeading)
            preview.dock(leading: micLeading) { [weak self] in
                guard let self, micLeading != self.micDockedLeading else { return }
                self.micDockedLeading = micLeading
                self.rebuild()
                self.scheduleSuggestions()
            }
        default:
            break
        }
    }

    /// Same face as the mic, on the other side: settings, or emoji when the emoji key types commas.
    /// Holding always opens settings without changing what a tap does.
    private func addSideButton(frame: CGRect) {
        let button = UIButton(type: .custom)
        button.frame = frame
        let face = UIView(frame: button.bounds.insetBy(dx: 1, dy: 1))
        face.backgroundColor = .white
        face.alpha = 0.65
        face.layer.borderWidth = 1
        face.layer.borderColor = UIColor.black.cgColor
        face.layer.cornerRadius = min(16, face.bounds.height / 2)
        face.isUserInteractionEnabled = false
        let icon = UIImageView(image: UIImage(
            systemName: emojiKeyIsComma ? "face.smiling" : "gearshape",
            withConfiguration: UIImage.SymbolConfiguration(pointSize: 20, weight: .medium)))
        icon.tintColor = .black
        icon.contentMode = .center
        icon.frame = face.bounds
        face.addSubview(icon)
        button.addSubview(face)
        button.accessibilityLabel = emojiKeyIsComma ? "Emoji" : keyboardText("Keyboard settings", "Ajustes del teclado")
        button.accessibilityHint = keyboardText("Hold to open keyboard settings", "Mantén pulsada la tecla para abrir los ajustes del teclado")
        button.addTarget(self, action: #selector(sideButtonTapped), for: .touchUpInside)
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(sideButtonHeld(_:)))
        hold.minimumPressDuration = Self.holdDelay
        button.addGestureRecognizer(hold)
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragSideButton(_:)))
        drag.maximumNumberOfTouches = 1
        button.addGestureRecognizer(drag)
        rowsView.addSubview(button)
        sideButton = button
    }

    @objc private func sideButtonTapped() {
        playHaptic()
        if emojiKeyIsComma { openEmojiPicker() } else { openMyWhisper("keyboard-settings", otherwise: Self.settingsHint) }
    }

    @objc private func sideButtonHeld(_ gesture: UILongPressGestureRecognizer) {
        guard gesture.state == .began else { return }
        playHaptic(hold: true)
        openMyWhisper("keyboard-settings", otherwise: Self.settingsHint)
    }

    // Said when iOS still refuses to open the app.
    private static let settingsHint = keyboardText(
        "Keyboard settings are in the MyWhisper app", "Los ajustes del teclado están en MyWhisper")
    private static let fullAccessHint = keyboardText(
        "Turn on Allow Full Access in Settings › Keyboards", "Ajustes › Teclados › Permitir acceso total")
    private static let micBlockedHint = keyboardText(
        "Allow the microphone for MyWhisper in Settings", "Activa el micrófono para MyWhisper en Ajustes")

    /// Keyboards can't show app screens: open MyWhisper's settings; iOS shows a back link to the previous app.
    private func openMyWhisper(_ destination: String, otherwise hint: String) {
        guard let url = NSURL(string: "mywhisper://" + destination) else { return }
        // iOS 26 refuses this from keyboards without Full Access (Wispr Flow needs it too).
        guard hasFullAccess else {
            showNotice(Self.fullAccessHint)
            return
        }
        // UIApplication.shared is unavailable to extensions: walk the responder chain, else ask the class.
        var application: UIApplication?
        var responder: UIResponder? = self
        while application == nil, let current = responder {
            application = current as? UIApplication
            responder = current.next
        }
        if application == nil {
            application = (UIApplication.self as AnyObject)
                .perform(NSSelectorFromString("sharedApplication"))?.takeUnretainedValue() as? UIApplication
        }
        let selector = NSSelectorFromString("openURL:options:completionHandler:")
        guard let application, application.responds(to: selector) else {
            showNotice(hint)
            return
        }
        typealias Completion = @convention(block) (Bool) -> Void
        typealias Open = @convention(c) (AnyObject, Selector, NSURL, NSDictionary, Completion?) -> Void
        let completion: Completion = { [weak self] opened in
            guard !opened else { return }
            DispatchQueue.main.async { self?.showNotice(hint) }
        }
        unsafeBitCast(application.method(for: selector), to: Open.self)(application, selector, url, NSDictionary(), completion)
    }

    /// A short message in place of the suggestions.
    private func showNotice(_ message: String) {
        clearFailure()
        guard let stripNotice, transfer == nil else { return }
        stripNotice.setTitle(message, for: .normal)
        stripNotice.isEnabled = false
        setStripNoticeVisible(true)
        UIAccessibility.post(notification: .announcement, argument: message)
        Task { @MainActor [weak self, weak stripNotice] in
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            guard let self, let stripNotice, self.stripNotice === stripNotice,
                  self.transfer == nil, self.failure == nil else { return }
            self.setStripNoticeVisible(false)
        }
    }

    /// Longer than a notice: tapping it sends the recording again or opens the setting that is missing.
    private func showFailure(_ failure: KeyboardDictationFailure) {
        guard failure.fix != .none else { return showNotice(failure.message) }
        clearFailure()
        self.failure = failure
        updateTransferAction()
        UIAccessibility.post(notification: .announcement, argument: failure.message)
        failureTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 10_000_000_000)
            guard !Task.isCancelled else { return }
            self?.clearFailure()
        }
    }

    private func clearFailure() {
        failureTask?.cancel()
        guard failure != nil else { return }
        failure = nil
        updateTransferAction()
    }

    @objc private func stripNoticeTapped() {
        guard transfer == nil, let failure else { return applyTransferredPreferences() }
        clearFailure()
        switch failure.fix {
        case .retry: microphonePreview?.retry()
        case .open(let destination): openMyWhisper(destination, otherwise: failure.message)
        case .none: break
        }
    }

    private func setStripNoticeVisible(_ visible: Bool) {
        stripNotice?.isHidden = !visible
        predictionButtons.forEach { $0.isHidden = visible }
        predictionDividers.forEach { $0.isHidden = visible }
    }

    private func applySettings(_ updated: KeyboardPreferences) {
        guard settings != updated else { return }
        if settings.defaultLanguage != updated.defaultLanguage || !updated.languages.contains(language) {
            language = updated.defaultLanguage
        }
        settings = updated
        lastSwipe = nil
        pendingSwipe?.cancel()
        rebuild()
        updateAutomaticShift()
        preloadSwipeWords()
    }

    private func updateTransferAction() {
        guard let stripNotice else { return }
        if KeyboardPreferences.sharedURL == nil, layout?.keyboardType == .asciiCapable,
           let text = textDocumentProxy.documentContextBeforeInput, text.hasPrefix(KeyboardPreferences.transferPrefix),
           textDocumentProxy.documentContextAfterInput?.isEmpty != false,
           textDocumentProxy.selectedText?.isEmpty != false {
            transfer = KeyboardPreferences(transferText: text)
        } else {
            transfer = nil
        }
        if transfer != nil {
            stripNotice.setTitle(keyboardText("Apply preferences", "Aplicar preferencias"), for: .normal)
            stripNotice.isEnabled = true
            setStripNoticeVisible(true)
        } else if let failure {
            stripNotice.setTitle(failure.message, for: .normal)
            stripNotice.isEnabled = true
            setStripNoticeVisible(true)
        } else if stripNotice.isEnabled {
            setStripNoticeVisible(false)
        }
    }

    private func applyTransferredPreferences() {
        updateTransferAction()
        guard let transfer else { return }
        transfer.saveLocally()
        applySettings(transfer)
        let message = keyboardText("Keyboard preferences applied", "Preferencias del teclado aplicadas")
        UIAccessibility.post(notification: .announcement, argument: message)
        // Leave the field empty so the app can collapse the temporary transfer controls.
        replacingText = true
        let proxy = textDocumentProxy
        for _ in transfer.transferText { proxy.deleteBackward() }
        replacingText = false
        scheduleSuggestions()
    }

    private var accentColor: UIColor {
        isDark ? UIColor(red: 128 / 255, green: 217 / 255, blue: 189 / 255, alpha: 1)
            : UIColor(red: 23 / 255, green: 102 / 255, blue: 87 / 255, alpha: 1)
    }

    private func placeRow(_ keys: [(KeyboardKeyButton, CGFloat)], y: CGFloat, height: CGFloat,
                          width: CGFloat, pad: CGFloat, inset: CGFloat = 0) {
        let spacing: CGFloat = 6
        let contentWidth = width - 2 * pad - CGFloat(keys.count - 1) * spacing
        let units = keys.reduce(2 * inset) { $0 + $1.1 }
        let unit = max(1, (contentWidth - 2 * inset * spacing) / units)
        var x = pad + inset * (unit + spacing)
        for (key, weight) in keys {
            key.frame = CGRect(x: x, y: y, width: unit * weight, height: height)
            rowsView.addKey(key)
            x += key.frame.width + spacing
        }
    }

    /// `keyWeight` widens the keys, like the system's wide . , ? ! ' row on the symbol pages.
    private func addLettersRow(keys: String, y: CGFloat, h: CGFloat, width: CGFloat, pad: CGFloat,
                               inset: CGFloat = 0, left: KeyboardKeyButton? = nil, right: KeyboardKeyButton? = nil,
                               keyWeight: CGFloat = 1) {
        var buttons: [(KeyboardKeyButton, CGFloat)] = []
        if let left { buttons.append((left, 1.35)) }
        for character in keys {
            buttons.append((characterKey(String(character), cased: page == .letters), keyWeight))
        }
        if let right { buttons.append((right, 1.35)) }
        placeRow(buttons, y: y, height: h, width: width, pad: pad, inset: inset)
    }

    /// Spanish needs the opening marks too; its seven keys take about the room of the usual five.
    private func addPunctuationRow(y: CGFloat, h: CGFloat, width: CGFloat, pad: CGFloat, left: KeyboardKeyButton) {
        let spanish = language == .spanish
        addLettersRow(keys: spanish ? ".,¿?¡!'" : ".,?!'", y: y, h: h, width: width, pad: pad,
                      left: left, right: deleteKey(), keyWeight: spanish ? 1.05 : 1.55)
    }

    private var fieldShortcuts: [String] {
        switch layout?.keyboardType {
        case .emailAddress: return ["@", "."]
        case .URL: return ["/", "."]
        case .webSearch: return ["@", "."]
        case .twitter: return ["@", "#"]
        default:
            switch layout?.returnType {
            case .search, .google, .yahoo: return ["@", "."]
            default: return []
            }
        }
    }

    private func addBottomRow(y: CGFloat, h: CGFloat, width: CGFloat, pad: CGFloat) {
        var keys: [(KeyboardKeyButton, CGFloat)] = [(pageKey(page == .letters ? "123" : "ABC"), 1.15)]
        if layout?.globe == true { keys.append((globeKey(), 1)) }
        keys.append((emojiKey(), 1))

        let space = makeKey(background: keyColor)
        let swipesLanguage = settings.switchesLanguageBySwipe && settings.languages.count > 1
        // Arrows hint that sliding the space bar sideways changes language.
        space.setTitle(swipesLanguage ? "‹  \(language.spaceTitle)  ›" : language.spaceTitle, for: .normal)
        space.setTitleColor(labelColor.withAlphaComponent(0.8), for: .normal)
        space.titleLabel?.font = .systemFont(ofSize: 14)
        space.titleLabel?.adjustsFontSizeToFitWidth = true
        space.accessibilityLabel = keyboardText("Space", "Espacio")
        space.accessibilityIdentifier = "space-key"
        space.accessibilityValue = language.title
        space.addTarget(self, action: #selector(spaceTapped), for: .touchUpInside)
        spaceKey = space

        let cursor = UILongPressGestureRecognizer(target: self, action: #selector(dragCursor(_:)))
        cursor.minimumPressDuration = Self.holdDelay
        space.addGestureRecognizer(cursor)
        let vertical = UIPanGestureRecognizer(target: self, action: #selector(dragSpacebarVertically(_:)))
        vertical.maximumNumberOfTouches = 1
        vertical.delegate = self
        vertical.require(toFail: cursor)
        space.addGestureRecognizer(vertical)
        if swipesLanguage {
            let slide = UIPanGestureRecognizer(target: self, action: #selector(slideLanguage(_:)))
            slide.maximumNumberOfTouches = 1
            slide.delegate = self
            slide.require(toFail: cursor)
            space.addGestureRecognizer(slide)
            languagePan = slide
            space.accessibilityCustomActions = [
                UIAccessibilityCustomAction(name: keyboardText("Next language", "Siguiente idioma"), target: self, selector: #selector(nextLanguage))
            ]
        }
        keys.append((space, 4.6))
        var periodKey = false
        let shortcuts = page == .letters ? fieldShortcuts : []
        keys.append(contentsOf: shortcuts.map { (characterKey($0, cased: false), 1) })
        // On every page, so the bottom row keeps its shape when switching to numbers and symbols.
        if settings.showsPeriodKey, shortcuts.isEmpty {
            let period = characterKey(".", cased: false)
            period.accessibilityIdentifier = "period-key"
            addHold(to: period)
            keys.append((period, 1))
            periodKey = true
        }
        keys.append((returnKey(), periodKey ? 1.5 : 2.1))
        placeRow(keys, y: y, height: h, width: width, pad: pad)
    }

    private func emojiKey() -> KeyboardKeyButton {
        let key: KeyboardKeyButton
        if emojiKeyIsComma {
            key = characterKey(",", cased: false)
        } else {
            key = symbolKey("face.smiling", label: "Emoji")
            key.addTarget(self, action: #selector(openEmojiPicker), for: .touchUpInside)
        }
        key.accessibilityIdentifier = "emoji-key"
        key.accessibilityHint = keyboardText("Hold to switch between emoji and comma", "Mantén pulsada la tecla para alternar entre los emojis y la coma")
        addHold(to: key)
        return key
    }

    private func chooseEmojiKey(comma: Bool) {
        if comma != emojiKeyIsComma {
            emojiKeyIsComma = comma
            UserDefaults.standard.set(comma, forKey: "mw.keyboard.emojiKeyComma")
            rebuild()
        }
        if comma { insert(",") } else { openEmojiPicker() }
    }

    private func addNumberPad(y: CGFloat, step: CGFloat, height: CGFloat, width: CGFloat, pad: CGFloat) {
        for (index, digits) in ["123", "456", "789"].enumerated() {
            let keys = digits.map { (characterKey(String($0), cased: false), CGFloat(1)) }
            placeRow(keys, y: y + CGFloat(index) * step, height: height, width: width, pad: pad)
        }
        var keys: [(KeyboardKeyButton, CGFloat)] = []
        if layout?.globe == true { keys.append((globeKey(), 0.55)) }
        let alternateWeight: CGFloat = layout?.globe == true ? 0.45 : 1
        let alternate = layout?.keyboardType == .decimalPad
            ? characterKey(Locale.current.decimalSeparator ?? ".", cased: false)
            : returnKey()
        keys.append((alternate, alternateWeight))
        keys.append((characterKey("0", cased: false), 1))
        keys.append((deleteKey(), 1))
        placeRow(keys, y: y + 3 * step, height: height, width: width, pad: pad)
    }

    private func globeKey() -> KeyboardKeyButton {
        let button = symbolKey("globe", label: keyboardText("Switch keyboard", "Cambiar de teclado"))
        button.addTarget(self, action: #selector(handleInputModeList(from:with:)), for: .allTouchEvents)
        button.activateWithVoiceOver = { [weak self] in self?.advanceToNextInputMode() }
        return button
    }

    private func makeKey(background: UIColor) -> KeyboardKeyButton {
        let key = KeyboardKeyButton(type: .custom)
        key.backgroundColor = background
        key.layer.cornerRadius = 8
        key.layer.cornerCurve = .continuous
        key.setTitleColor(labelColor, for: .normal)
        key.addTarget(self, action: #selector(keyPressed(_:)), for: .touchDown)
        key.addTarget(self, action: #selector(keyReleased(_:)),
                      for: [.touchUpInside, .touchUpOutside, .touchCancel, .touchDragExit])
        return key
    }

    private func symbol(_ name: String, size: CGFloat = 19) -> UIImage? {
        UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: .medium))
    }

    private func symbolKey(_ name: String, label: String) -> KeyboardKeyButton {
        let button = makeKey(background: specialColor)
        button.setImage(symbol(name), for: .normal)
        button.tintColor = labelColor
        button.accessibilityLabel = label
        return button
    }

    private func characterKey(_ value: String, cased: Bool) -> KeyboardKeyButton {
        let button = makeKey(background: keyColor)
        // The system keyboard's key size: SF at 25 pt in portrait.
        button.titleLabel?.font = .systemFont(ofSize: layout?.compact == true ? 21 : 25)
        button.accessibilityIdentifier = value.lowercased()
        if cased {
            letterKeys.append((button, value))
            button.setTitle(shift == .off ? value.lowercased() : value, for: .normal)
            if accents[value.lowercased()] != nil { addHold(to: button) }
        } else {
            button.setTitle(value, for: .normal)
        }
        button.addTarget(self, action: #selector(characterTapped(_:)), for: .touchUpInside)
        return button
    }

    private func shiftKey() -> KeyboardKeyButton {
        let button = symbolKey("shift", label: keyboardText("Shift", "Mayúsculas"))
        button.addTarget(self, action: #selector(shiftTapped), for: .touchUpInside)
        shiftButton = button
        updateShiftKeys()
        return button
    }

    private func updateShiftKeys() {
        for (button, letter) in letterKeys {
            button.setTitle(shift == .off ? letter.lowercased() : letter, for: .normal)
        }
        let image: String
        switch shift {
        case .off: image = "shift"
        case .on: image = "shift.fill"
        case .locked: image = "capslock.fill"
        }
        shiftButton?.setImage(symbol(image), for: .normal)
        shiftButton?.tintColor = shift == .off ? labelColor : accentColor
        shiftButton?.accessibilityValue = shift == .locked
            ? keyboardText("Caps Lock", "Bloqueo de mayúsculas")
            : (shift == .on ? keyboardText("On", "Activado") : keyboardText("Off", "Desactivado"))
    }

    private func deleteKey() -> KeyboardKeyButton {
        let button = symbolKey("delete.left", label: keyboardText("Delete", "Borrar"))
        button.accessibilityIdentifier = "delete-key"
        button.addTarget(self, action: #selector(deleteDown), for: .touchDown)
        button.activateWithVoiceOver = { [weak self] in
            self?.playClick()
            self?.performDelete()
        }
        button.addTarget(self, action: #selector(deleteTapped), for: .touchUpInside)
        button.addTarget(self, action: #selector(stopDelete), for: [.touchUpOutside, .touchCancel, .touchDragExit])
        let drag = UIPanGestureRecognizer(target: self, action: #selector(dragDelete(_:)))
        drag.maximumNumberOfTouches = 1
        drag.delegate = self
        button.addGestureRecognizer(drag)
        return button
    }

    private func pageKey(_ title: String) -> KeyboardKeyButton {
        let button = makeKey(background: specialColor)
        button.setTitle(title, for: .normal)
        button.titleLabel?.font = .systemFont(ofSize: 15, weight: .medium)
        button.addTarget(self, action: #selector(pageTapped(_:)), for: .touchUpInside)
        return button
    }

    private func returnKey() -> KeyboardKeyButton {
        let type = layout?.returnType ?? .default
        if type == .default {
            let button = symbolKey("return", label: keyboardText("Return", "Retorno"))
            button.addTarget(self, action: #selector(returnTapped), for: .touchUpInside)
            return button
        }
        let title: String
        switch type {
        case .go: title = "Go"
        case .search, .google, .yahoo: title = "Search"
        case .send: title = "Send"
        case .done: title = "Done"
        case .join: title = "Join"
        case .next: title = "Next"
        case .continue: title = "Continue"
        case .route: title = "Route"
        case .emergencyCall: title = "Call"
        default: title = "Return"
        }
        let button = makeKey(background: accentColor)
        button.setTitle(title, for: .normal)
        button.setTitleColor(isDark ? .black : .white, for: .normal)
        button.titleLabel?.font = .systemFont(ofSize: 15, weight: .semibold)
        button.titleLabel?.adjustsFontSizeToFitWidth = true
        button.addTarget(self, action: #selector(returnTapped), for: .touchUpInside)
        return button
    }

    // MARK: - Editing

    @objc private func keyPressed(_ button: UIButton) {
        playHaptic()
        showPopup(for: button)
    }

    /// Light tap on key down; a firmer second tap when a hold activates. Off unless enabled in settings.
    private func playHaptic(hold: Bool = false) {
        // Keyboards get no haptics without Full Access.
        guard settings.usesHaptics, hasFullAccess else { return }
        haptic.impactOccurred(intensity: hold ? 1 : 0.75)
        haptic.prepare()
    }

    /// iOS 17.5+ generators tied to a view play from extensions; the view-less init can stay silent there.
    /// Rigid: a short, crisp tap closer to the system keyboard's than the soft light style.
    private func makeHaptic() -> UIImpactFeedbackGenerator {
        let generator: UIImpactFeedbackGenerator
        if #available(iOS 17.5, *) {
            generator = UIImpactFeedbackGenerator(style: .rigid, view: view)
        } else {
            generator = UIImpactFeedbackGenerator(style: .rigid)
        }
        generator.prepare()
        // iOS mutes haptics and key clicks while the audio session can record, and the mic's web view
        // leaves it that way after dictating: typing then went silent until the keyboard reloaded.
        try? AVAudioSession.sharedInstance().setAllowHapticsAndSystemSoundsDuringRecording(true)
        return generator
    }

    @objc private func keyReleased(_ button: UIButton) {
        if pressedKey === button { hidePopup() }
    }

    @objc private func characterTapped(_ button: UIButton) {
        guard let character = button.title(for: .normal) else { return }
        insert(character)
    }

    private func insert(_ text: String) {
        if emojiMode, let query = emojiSearch {
            playClick()
            updateEmojiSearch(query + text)
            if shift == .on {
                shift = .off
                updateShiftKeys()
            }
            return
        }
        pendingSwipe?.cancel()
        let startsWord = text.first.map { $0.isLetter || $0.isNumber } == true
        let separator = startsWord && validSwipe != nil ? " " : ""
        let punctuation = text.count == 1 && ".,!?;:".contains(text)
        let word = punctuation && validSwipe == nil ? currentWord : ""
        let autoSpace = suggestionInsert
        lastSwipe = nil
        pendingUndo = nil
        suggestionInsert = nil
        lastSpaceAt = nil
        lastShiftTap = nil
        playClick()
        let proxy = textDocumentProxy
        let before = proxy.documentContextBeforeInput
        var inserted = separator + text
        var undo: (original: String, replacement: String)?
        replacingText = true
        if punctuation, let autoSpace, before?.hasSuffix(autoSpace) == true {
            // "word " + "." -> "word. ", as on the system keyboard.
            proxy.deleteBackward()
            inserted = text + " "
        } else if punctuation, let fixed = autocorrection(for: word) {
            for _ in word { proxy.deleteBackward() }
            proxy.insertText(fixed)
            undo = (original: word + text, replacement: fixed + text)
        }
        proxy.insertText(inserted)
        replacingText = false
        pendingUndo = undo
        // Keep chaining, so "..." or "?!" after a suggestion all land before its space.
        if punctuation, autoSpace != nil, inserted == text + " " { suggestionInsert = inserted }
        updateAutomaticShift(before: before.map { String($0.suffix(64)) + inserted } ?? inserted)
        scheduleSuggestions()
    }

    /// The correction Space or punctuation would apply to `word`, if any.
    private func autocorrection(for word: String) -> String? {
        guard settings.autoCorrection, !word.isEmpty else { return nil }
        let proxy = textDocumentProxy
        if let suggestion, suggestion.word == word, suggestion.document == proxy.documentIdentifier {
            return suggestion.correction
        }
        guard proxy.autocorrectionType != .no, let language = spellLanguage else { return nil }
        return correction(for: word, language: language)
    }

    private func updateAutomaticShift(before editedContext: String? = nil) {
        guard shift != .locked else { return }
        let next: Shift
        if !settings.autoCapitalization || isAddressField || isNumberField {
            next = .off
        } else if let before = editedContext ?? textDocumentProxy.documentContextBeforeInput ?? (textDocumentProxy.hasText ? nil : "") {
            switch textDocumentProxy.autocapitalizationType ?? .sentences {
            case .none: next = .off
            case .allCharacters: next = .on
            case .words: next = before.last?.isWhitespace != false ? .on : .off
            case .sentences:
                next = KeyboardTextEditing.startsSentence(after: before) ? .on : .off
            @unknown default: next = .off
            }
        } else {
            next = .off
        }
        guard next != shift else { return }
        shift = next
        updateShiftKeys()
    }

    @objc private func shiftTapped() {
        playClick()
        let now = ProcessInfo.processInfo.systemUptime
        if settings.enableCapsLock, let previous = lastShiftTap, now - previous < 0.34 {
            shift = .locked
            lastShiftTap = nil
        } else {
            shift = shift == .off ? .on : .off
            lastShiftTap = now
        }
        updateShiftKeys()
    }

    @objc private func pageTapped(_ button: UIButton) {
        playClick()
        emojiMode = false
        emojiSearch = nil
        switch button.title(for: .normal) {
        case "123": page = .symbols
        case "#+=": page = .more
        default: page = .letters
        }
        lastSpaceAt = nil
        lastShiftTap = nil
        rebuild()
        scheduleSuggestions()
    }

    @objc private func deleteDown() {
        stopDelete()
        deleteRepeated = false
        let delay = Timer(timeInterval: Self.holdDelay, repeats: false) { [weak self] _ in
            guard let self else { return }
            self.deleteRepeated = true
            self.playHaptic(hold: true)
            self.playClick()
            self.performDelete()
            var characters = 0
            self.repeatDelete(every: 0.07) { [weak self] in
                guard let self else { return }
                // A light tick for every character, like the system keyboard.
                self.playHaptic()
                self.performDelete()
                characters += 1
                // Held about two seconds: whole words from here on, like the system keyboard.
                if characters == 28 {
                    self.repeatDelete(every: 0.25) { [weak self] in
                        self?.playHaptic()
                        self?.deleteWord()
                    }
                }
            }
        }
        deleteTimer = delay
        RunLoop.main.add(delay, forMode: .common)
    }

    private func repeatDelete(every interval: TimeInterval, _ step: @escaping () -> Void) {
        deleteTimer?.invalidate()
        let timer = Timer(timeInterval: interval, repeats: true) { _ in
            MainActor.assumeIsolated { step() }
        }
        deleteTimer = timer
        RunLoop.main.add(timer, forMode: .common)
    }

    @objc private func deleteTapped() {
        stopDelete()
        if !deleteRepeated {
            playClick()
            performDelete()
        }
    }

    @objc private func dragDelete(_ gesture: UIPanGestureRecognizer) {
        if gesture.state == .began {
            stopDelete()
            hidePopup()
        } else if gesture.state == .ended, !deleteRepeated, gesture.translation(in: rowsView).x <= -22 {
            playClick()
            deleteWord()
        }
    }

    func deleteWord() {
        if emojiMode, let query = emojiSearch {
            updateEmojiSearch(String(query.dropLast(KeyboardTextEditing.trailingWordDeletionCount(in: query))))
            return
        }
        let proxy = textDocumentProxy
        if proxy.selectedText?.isEmpty == false {
            performDelete()
            return
        }
        // Hosts hand over only part of the text, and none right after a line break or a burst of
        // deletes; fall back to one character so a held delete never stalls.
        let count = KeyboardTextEditing.trailingWordDeletionCount(in: proxy.documentContextBeforeInput ?? "")
        guard count > 0 else {
            performDelete()
            return
        }
        pendingSwipe?.cancel()
        lastSwipe = nil
        pendingUndo = nil
        lastSpaceAt = nil
        lastShiftTap = nil
        for _ in 0..<count { proxy.deleteBackward() }
        updateAutomaticShift()
        scheduleSuggestions()
    }

    private func performDelete() {
        if emojiMode, let query = emojiSearch {
            updateEmojiSearch(String(query.dropLast()))
            return
        }
        pendingSwipe?.cancel()
        let proxy = textDocumentProxy
        if let swipe = validSwipe {
            lastSwipe = nil
            for _ in swipe.word { proxy.deleteBackward() }
            updateAutomaticShift()
            scheduleSuggestions()
            return
        }
        lastSwipe = nil
        let undo = pendingUndo
        pendingUndo = nil
        suggestionInsert = nil
        lastSpaceAt = nil
        lastShiftTap = nil
        if let undo, proxy.selectedText?.isEmpty != false,
           proxy.documentContextBeforeInput?.hasSuffix(undo.replacement) == true {
            for _ in undo.replacement { proxy.deleteBackward() }
            proxy.insertText(undo.original)
            // Like iOS: a reverted correction is learned so it isn't corrected again.
            learn(undo.original)
        } else {
            proxy.deleteBackward()
        }
        updateAutomaticShift()
        scheduleSuggestions()
    }

    @objc private func stopDelete() {
        deleteTimer?.invalidate()
        deleteTimer = nil
    }

    @objc private func spaceTapped() {
        if emojiMode, let query = emojiSearch {
            playClick()
            updateEmojiSearch(query + " ")
            return
        }
        pendingSwipe?.cancel()
        lastSwipe = nil
        playClick()
        let now = ProcessInfo.processInfo.systemUptime
        let proxy = textDocumentProxy
        let before = proxy.documentContextBeforeInput
        lastShiftTap = nil
        if settings.periodShortcut, !isAddressField, let last = lastSpaceAt, now - last < 0.4,
           proxy.selectedText?.isEmpty != false, let before,
           before.last == " ", let previous = before.dropLast().last,
           previous.isLetter || previous.isNumber {
            pendingUndo = nil
            lastSpaceAt = nil
            replacingText = true
            proxy.deleteBackward()
            proxy.insertText(". ")
            replacingText = false
            updateAutomaticShift(before: String(before.suffix(64).dropLast()) + ". ")
        } else {
            let word = currentWord
            suggestionInsert = nil
            if let replacement = autocorrection(for: word) {
                replaceWord(word, with: replacement)
            } else {
                pendingUndo = nil
                proxy.insertText(" ")
            }
            lastSpaceAt = now
            updateAutomaticShift(before: before.map { String($0.suffix(64)) + " " })
        }
        if page != .letters {
            page = .letters
            rebuild()
        }
        scheduleSuggestions()
    }

    private func insertDictation(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let before = textDocumentProxy.documentContextBeforeInput ?? ""
        let spaced = before.last.map { !$0.isWhitespace } ?? false
        // The text can land while typing: the last word is no longer the one to undo, swap or space.
        pendingSwipe?.cancel()
        lastSwipe = nil
        pendingUndo = nil
        suggestionInsert = nil
        lastSpaceAt = nil
        textDocumentProxy.insertText((spaced ? " " : "") + trimmed)
    }

    @objc private func returnTapped() {
        insert("\n")
    }

    @objc private func dragCursor(_ gesture: UILongPressGestureRecognizer) {
        moveCursor(for: gesture)
    }

    @objc private func dragSpacebarVertically(_ gesture: UIPanGestureRecognizer) {
        moveCursor(for: gesture, verticalOnly: true)
    }

    /// The space bar label follows the finger; the next language slides in beside it.
    @objc private func slideLanguage(_ pan: UIPanGestureRecognizer) {
        guard let space = pan.view as? KeyboardKeyButton else { return }
        let width = space.bounds.width
        let dx = pan.translation(in: space).x
        switch pan.state {
        case .began:
            showLanguageCarousel(in: space)
            layoutLanguageCarousel(offset: dx, width: width)
        case .changed:
            layoutLanguageCarousel(offset: dx, width: width)
        case .ended:
            let velocity = pan.velocity(in: space).x
            let commit = abs(dx) > width * 0.25 || (abs(velocity) > 450 && velocity * dx > 0)
            let slot = width * 0.55
            UIView.animate(withDuration: 0.18, delay: 0, options: [.curveEaseOut, .allowUserInteraction]) {
                self.layoutLanguageCarousel(offset: commit ? (dx > 0 ? slot : -slot) : 0, width: width)
            } completion: { _ in
                if commit { self.switchLanguage(movingRight: dx > 0) } else { self.hideLanguageCarousel() }
            }
        default:
            hideLanguageCarousel()
        }
    }

    private func showLanguageCarousel(in space: KeyboardKeyButton) {
        hideLanguageCarousel()
        let clip = UIView(frame: space.bounds)
        clip.clipsToBounds = true
        clip.isUserInteractionEnabled = false
        let titles = [
            settings.language(after: language, movingRight: true).spaceTitle,
            language.spaceTitle,
            settings.language(after: language, movingRight: false).spaceTitle,
        ]
        let labels = titles.map { title -> UILabel in
            let label = UILabel()
            label.text = title
            label.font = space.titleLabel?.font ?? .systemFont(ofSize: 14)
            label.textColor = labelColor.withAlphaComponent(0.8)
            label.textAlignment = .center
            label.sizeToFit()
            clip.addSubview(label)
            return label
        }
        space.addSubview(clip)
        space.titleLabel?.alpha = 0
        languageCarousel = (clip, labels)
    }

    private func layoutLanguageCarousel(offset: CGFloat, width: CGFloat) {
        guard let carousel = languageCarousel else { return }
        let slot = width * 0.55
        let clamped = min(max(offset, -slot), slot)
        for (index, label) in carousel.labels.enumerated() {
            let x = width / 2 + clamped + CGFloat(index - 1) * slot
            label.center = CGPoint(x: x, y: carousel.view.bounds.midY)
            label.alpha = 1 - min(1, abs(x - width / 2) / slot) * 0.75
        }
    }

    private func hideLanguageCarousel() {
        languageCarousel?.view.removeFromSuperview()
        languageCarousel = nil
        spaceKey?.titleLabel?.alpha = 1
    }

    @objc private func nextLanguage() -> Bool {
        switchLanguage(movingRight: false)
        return true
    }

    private func switchLanguage(movingRight: Bool) {
        let next = settings.language(after: language, movingRight: movingRight)
        guard next != language else { return }
        language = next
        UserDefaults.standard.set(next.rawValue, forKey: Self.lastLanguageKey)
        pendingSwipe?.cancel()
        lastSwipe = nil
        lastSpaceAt = nil
        playHaptic()
        languageCarousel = nil
        rebuild()
        updateAutomaticShift()
        scheduleSuggestions()
        preloadSwipeWords()
        UIAccessibility.post(notification: .announcement, argument: language.title)
    }

    private func moveCursor(for gesture: UIGestureRecognizer, verticalOnly: Bool = false) {
        let location = gesture.location(in: rowsView)
        let point = verticalOnly ? CGPoint(x: 0, y: location.y) : location
        switch gesture.state {
        case .began:
            hidePopup()
            cursorGesture = gesture
            let travel = (gesture as? UIPanGestureRecognizer)?.translation(in: rowsView).y ?? 0
            startCursorDrag(at: CGPoint(x: point.x, y: point.y - travel))
            continueCursorDrag(to: point, at: ProcessInfo.processInfo.systemUptime)
        case .changed:
            if cursorGesture === gesture { continueCursorDrag(to: point, at: ProcessInfo.processInfo.systemUptime) }
        case .ended, .cancelled, .failed:
            // No last step on lift: the finger rolls a few points as it leaves the glass.
            guard cursorGesture === gesture else { return }
            finishCursorDrag()
        default:
            break
        }
    }

    func startCursorDrag(at point: CGPoint) {
        cursorDocument = textDocumentProxy.documentIdentifier
        cursorDrag = KeyboardCursorDrag(origin: point)
        hostReportsCursor = false
        pendingSwipe?.cancel()
        predictionTask?.cancel()
        lastSwipe = nil
        lastSpaceAt = nil
        pendingUndo = nil
        clearSuggestions()
        setTrackpadMode(true)
    }

    /// Apple's trackpad look: blank key labels and the strip so the caret is the focus.
    private func setTrackpadMode(_ on: Bool) {
        if on { playHaptic(hold: true) }
        let alpha: CGFloat = on ? 0 : 1
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.15, delay: 0,
                       options: [.beginFromCurrentState, .allowUserInteraction]) {
            for view in self.rowsView.subviews {
                if let key = view as? KeyboardKeyButton {
                    key.titleLabel?.alpha = alpha
                    key.imageView?.alpha = alpha
                } else {
                    view.alpha = alpha
                }
            }
        }
    }

    func continueCursorDrag(to point: CGPoint, at time: TimeInterval? = nil) {
        guard var drag = cursorDrag else { return }
        let steps = drag.steps(towards: point, at: time)
        guard steps.characters != 0 || steps.lines != 0 else { return }

        let proxy = textDocumentProxy
        guard proxy.documentIdentifier == cursorDocument else {
            finishCursorDrag()
            return
        }
        var offset = steps.characters
        if steps.lines != 0, proxy.selectedText?.isEmpty != false, !isAddressField {
            let before = proxy.documentContextBeforeInput ?? ""
            let after = proxy.documentContextAfterInput ?? ""
            let move = KeyboardTextEditing.verticalCursorMove(
                before: before, after: after, lines: steps.lines, preferredColumn: drag.preferredColumn
            )
            if let move {
                offset += move.offset
                drag.preferredColumn = move.column
            } else if !before.isEmpty || !after.isEmpty || proxy.hasText {
                // No row past this one in the context: go to the line's start or end, so the last line
                // goes to the end. Exactly there: some hosts drop a move that overshoots the document.
                // Already there: step one character, across a paragraph edge the host hid from us.
                let edge = steps.lines < 0 ? before.suffix(512).count : after.prefix(512).count
                if edge < 512 {
                    let distance = edge == 0 ? 1 : edge
                    offset += steps.lines < 0 ? -distance : distance
                }
                drag.preferredColumn = nil
            }
        }
        if steps.characters != 0 { drag.preferredColumn = nil }
        cursorDrag = drag
        if offset != 0 {
            if steps.lines != 0 {
                // Line moves were measured against the current context: send them now, with any backlog.
                proxy.adjustTextPosition(byCharacterOffset: offset + cursorPending)
                cursorPending = 0
            } else {
                sendCursorOffset(offset)
            }
            if settings.usesHaptics, hasFullAccess {
                tick.selectionChanged()
                tick.prepare()
            }
        }
    }

    /// Each `adjustTextPosition` is a round trip to the host app; queued ones play out
    /// long after the finger stopped. Keep one in flight and merge the rest.
    private func sendCursorOffset(_ offset: Int) {
        cursorPending += offset
        guard !cursorInFlight, cursorPending != 0 else { return }
        let send = cursorPending
        cursorPending = 0
        cursorInFlight = true
        cursorFlight += 1
        let flight = cursorFlight
        textDocumentProxy.adjustTextPosition(byCharacterOffset: send)
        // Hosts that confirm moves get one at a time, so a slow host never builds a queue that plays
        // out after the finger stops. Hosts that never confirm get one move per frame.
        DispatchQueue.main.asyncAfter(deadline: .now() + (hostReportsCursor ? 0.1 : 0.016)) { [weak self] in
            guard let self, self.cursorFlight == flight else { return }
            self.cursorMoveLanded()
        }
    }

    private func hostConfirmedCursorMove() {
        if cursorInFlight { hostReportsCursor = true }
        cursorMoveLanded()
    }

    private func cursorMoveLanded() {
        guard cursorInFlight else { return }
        cursorInFlight = false
        sendCursorOffset(0)
    }

    func finishCursorDrag() {
        if cursorDrag != nil { setTrackpadMode(false) }
        cursorDrag = nil
        cursorDocument = nil
        cursorGesture = nil
        if visible {
            refreshLayout()
            updateAutomaticShift()
            scheduleSuggestions()
        }
    }

    private func addHold(to key: KeyboardKeyButton) {
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(holdForChoices(_:)))
        hold.minimumPressDuration = Self.holdDelay
        key.addGestureRecognizer(hold)
    }

    /// Press-and-hold popup: slide to a choice and release, like accents on the system keyboard.
    @objc private func holdForChoices(_ gesture: UILongPressGestureRecognizer) {
        guard let button = gesture.view as? KeyboardKeyButton else { return }
        let point = gesture.location(in: rowsView)
        switch gesture.state {
        case .began:
            hidePopup()
            guard let choices = holdChoices(for: button) else { return }
            showChoices(choices.rows, from: button, onSelect: choices.action)
            selectChoice(at: point)
        case .changed:
            selectChoice(at: point)
        case .ended:
            let value = selectedAccent.map { accentChoices[$0].1 }
            let action = popupAction
            clearAccents()
            if let value { action?(value) }
        case .cancelled, .failed:
            clearAccents()
        default:
            break
        }
    }

    private func holdChoices(for button: KeyboardKeyButton) -> (rows: [[String]], action: (String) -> Void)? {
        switch button.accessibilityIdentifier {
        case "period-key":
            return ([[":", "^", "%", "$", "#"], ["@", "'", "!", "?", ","]], { [weak self] in self?.insert($0) })
        case "emoji-key":
            return ([["🙂", ","]], { [weak self] in self?.chooseEmojiKey(comma: $0 == ",") })
        default:
            guard let key = button.accessibilityIdentifier, let variants = accents[key] else { return nil }
            // ª and º have no capitals; uppercased() would turn them into A and O.
            let values = variants.map { shift == .off || "ªº".contains($0) ? String($0) : String($0).uppercased() }
            return ([values], { [weak self] in self?.insert($0) })
        }
    }

    private func showChoices(_ rows: [[String]], from button: UIButton, onSelect: @escaping (String) -> Void) {
        clearAccents()
        var rows = rows
        let cell: CGFloat = 34
        let rowHeight: CGFloat = 40
        let width = CGFloat(rows.map(\.count).max() ?? 0) * cell
        let height = CGFloat(rows.count) * rowHeight
        var x = button.frame.midX - cell / 2
        // As on the system keyboard, the first choice sits over the key and the rest run away from
        // the nearer edge: a single row near the right edge is mirrored to run left.
        if x + width > rowsView.bounds.width - 4, rows.count == 1 {
            rows = [Array(rows[0].reversed())]
            x = button.frame.midX + cell / 2 - width
        }
        x = min(max(4, x), max(4, rowsView.bounds.width - width - 4))
        let strip = UIView(frame: CGRect(x: x, y: max(1, button.frame.minY - height - 2), width: width, height: height))
        strip.backgroundColor = isDark ? UIColor(white: 0.24, alpha: 1) : .white
        strip.layer.cornerRadius = 10
        strip.isUserInteractionEnabled = false
        for (row, values) in rows.enumerated() {
            for (column, value) in values.enumerated() {
                let label = UILabel(frame: CGRect(x: CGFloat(column) * cell, y: CGFloat(row) * rowHeight, width: cell, height: rowHeight))
                label.text = value
                label.font = .systemFont(ofSize: 23)
                label.textAlignment = .center
                label.textColor = labelColor
                label.clipsToBounds = true
                label.layer.cornerRadius = 8
                strip.addSubview(label)
                accentChoices.append((label, value))
            }
        }
        rowsView.addSubview(strip)
        accentStrip = strip
        popupAction = onSelect
        playHaptic(hold: true)
    }

    private func selectChoice(at point: CGPoint) {
        guard let strip = accentStrip else { return }
        let local = CGPoint(x: point.x - strip.frame.minX, y: point.y - strip.frame.minY)
        guard let index = KeyboardKeyGeometry.nearestIndex(at: local, in: accentChoices.map { $0.0.frame }),
              index != selectedAccent else { return }
        if let previous = selectedAccent {
            accentChoices[previous].0.backgroundColor = .clear
            accentChoices[previous].0.textColor = labelColor
            // A tick per choice crossed; the first highlight already got the hold haptic.
            if settings.usesHaptics, hasFullAccess {
                tick.selectionChanged()
                tick.prepare()
            }
        }
        selectedAccent = index
        accentChoices[index].0.backgroundColor = accentColor
        accentChoices[index].0.textColor = isDark ? .black : .white
    }

    private func clearAccents() {
        accentStrip?.removeFromSuperview()
        accentStrip = nil
        accentChoices.removeAll(keepingCapacity: true)
        selectedAccent = nil
        popupAction = nil
    }

    // MARK: - Popup and key clicks

    private func showPopup(for button: UIButton) {
        hidePopup()
        pressedKey = button
        let tint = UIView(frame: button.bounds)
        tint.backgroundColor = labelColor.withAlphaComponent(isDark ? 0.19 : 0.1)
        tint.layer.cornerRadius = button.layer.cornerRadius
        tint.isUserInteractionEnabled = false
        button.addSubview(tint)
        pressTint = tint
        guard settings.characterPreview, let title = button.title(for: .normal),
              title.count == 1, layout?.compact != true else { return }
        let width: CGFloat = max(button.frame.width, 48)
        let x = min(max(2, button.frame.midX - width / 2), max(2, rowsView.bounds.width - width - 2))
        let label = UILabel(frame: CGRect(x: x, y: max(1, button.frame.minY - 45), width: width, height: 42))
        label.text = title
        label.font = .systemFont(ofSize: 30)
        label.textAlignment = .center
        label.textColor = labelColor
        label.backgroundColor = isDark ? UIColor(white: 0.42, alpha: 1) : .white
        label.layer.cornerRadius = 9
        label.clipsToBounds = true
        rowsView.addSubview(label)
        popup = label
    }

    private func hidePopup() {
        popup?.removeFromSuperview()
        popup = nil
        pressTint?.removeFromSuperview()
        pressTint = nil
        pressedKey = nil
    }

    private func playClick() {
        guard settings.keyClicks else { return }
        UIDevice.current.playInputClick()
    }

    // MARK: - Swipe typing

    private var swipeLocale: String { language.rawValue }

    private func preloadSwipeWords() {
        guard settings.usesSwipeTyping else {
            swipeLexiconLoad?.cancel()
            loadingSwipeLocale = nil
            swipeLexicon = nil
            return
        }
        let locale = swipeLocale
        guard loadingSwipeLocale != locale else { return }
        swipeLexiconLoad?.cancel()
        guard swipeLexicon?.locale != locale else {
            loadingSwipeLocale = nil
            return
        }
        loadingSwipeLocale = locale
        let url = Bundle(for: KeyboardViewController.self).url(forResource: "swipe-" + locale, withExtension: "txt")
        swipeLexiconLoad = Task { @MainActor [weak self] in
            let words = await Task.detached(priority: .utility) {
                guard let url, let data = try? String(contentsOf: url, encoding: .utf8) else { return nil as KeyboardSwipeLexicon? }
                return KeyboardSwipeLexicon(data)
            }.value
            guard !Task.isCancelled, let self else { return }
            self.loadingSwipeLocale = nil
            if let words { self.swipeLexicon = (locale, words) }
        }
    }

    private var validSwipe: SwipeCommit? {
        let proxy = textDocumentProxy
        guard let swipe = lastSwipe, proxy.documentIdentifier == swipe.document,
              proxy.selectedText?.isEmpty != false,
              proxy.documentContextBeforeInput?.hasSuffix(swipe.prefix + swipe.word) == true,
              String((proxy.documentContextAfterInput ?? "").prefix(24)) == swipe.contextAfter else { return nil }
        return swipe
    }

    @objc private func handleSwipe(_ gesture: KeyboardSwipeGesture) {
        switch gesture.state {
        case .began, .changed:
            if gesture.state == .began {
                hidePopup()
                pendingSwipe?.cancel()
                predictionTask?.cancel()
                scheduledSuggestion = nil
            }
            addSwipeTrailPoints(gesture.points)
        case .ended:
            clearSwipeTrail(animated: true)
            completeSwipe(trace: gesture.points, pauses: gesture.pauses)
        case .cancelled, .failed:
            clearSwipeTrail(animated: true)
            scheduleSuggestions()
        default:
            break
        }
    }

    private func addSwipeTrailPoints(_ points: [CGPoint]) {
        if trailLink == nil {
            trailPoints = []
            trailConsumed = 0
            let link = CADisplayLink(target: self, selector: #selector(drawSwipeTrail))
            link.add(to: .main, forMode: .common)
            trailLink = link
        }
        let now = CACurrentMediaTime()
        for point in points.dropFirst(trailConsumed) { trailPoints.append((point, now)) }
        trailConsumed = points.count
        drawSwipeTrail()
    }

    @objc private func drawSwipeTrail() {
        let now = CACurrentMediaTime()
        trailPoints.removeAll { now - $0.time > Self.trailDuration }
        let layer: CAShapeLayer
        if let existing = trailLayer {
            layer = existing
        } else {
            layer = CAShapeLayer()
            rowsView.layer.addSublayer(layer)
            trailLayer = layer
        }
        let line = Self.smoothed(trailPoints.map(\.point))
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.fillColor = (isDark ? UIColor(white: 1, alpha: 0.9) : UIColor(white: 0.25, alpha: 0.75)).cgColor
        layer.path = line.count < 2 ? nil : Self.taperedRibbon(line, width: Self.trailWidth).cgPath
        CATransaction.commit()
    }

    /// Two rounds of Chaikin corner cutting: touch samples become a smooth curve, no visible joints.
    private static func smoothed(_ points: [CGPoint]) -> [CGPoint] {
        var line = points
        for _ in 0..<2 where line.count > 2 {
            var next = [line[0]]
            for index in 0..<(line.count - 1) {
                let a = line[index]
                let b = line[index + 1]
                next.append(CGPoint(x: a.x * 0.75 + b.x * 0.25, y: a.y * 0.75 + b.y * 0.25))
                next.append(CGPoint(x: a.x * 0.25 + b.x * 0.75, y: a.y * 0.25 + b.y * 0.75))
            }
            next.append(line[line.count - 1])
            line = next
        }
        return line
    }

    /// One filled outline, zero width at the tail and `width` at the finger with a round head.
    private static func taperedRibbon(_ line: [CGPoint], width: CGFloat) -> UIBezierPath {
        var lengths: [CGFloat] = [0]
        for index in 1..<line.count {
            lengths.append(lengths[index - 1] + hypot(line[index].x - line[index - 1].x, line[index].y - line[index - 1].y))
        }
        let total = max(lengths[lengths.count - 1], 1)
        var left: [CGPoint] = []
        var right: [CGPoint] = []
        for index in line.indices {
            let a = line[max(index - 1, 0)]
            let b = line[min(index + 1, line.count - 1)]
            let length = max(hypot(b.x - a.x, b.y - a.y), 0.001)
            let half = width * 0.5 * lengths[index] / total
            let normal = CGPoint(x: -(b.y - a.y) / length * half, y: (b.x - a.x) / length * half)
            left.append(CGPoint(x: line[index].x + normal.x, y: line[index].y + normal.y))
            right.append(CGPoint(x: line[index].x - normal.x, y: line[index].y - normal.y))
        }
        let path = UIBezierPath()
        path.move(to: left[0])
        for point in left.dropFirst() { path.addLine(to: point) }
        for point in right.reversed() { path.addLine(to: point) }
        path.close()
        path.append(UIBezierPath(arcCenter: line[line.count - 1], radius: width * 0.5,
                                 startAngle: 0, endAngle: .pi * 2, clockwise: true))
        return path
    }

    private func clearSwipeTrail(animated: Bool) {
        trailLink?.invalidate()
        trailLink = nil
        trailPoints = []
        trailConsumed = 0
        guard let layer = trailLayer else { return }
        trailLayer = nil
        guard animated, !UIAccessibility.isReduceMotionEnabled else {
            layer.removeFromSuperlayer()
            return
        }
        CATransaction.begin()
        CATransaction.setCompletionBlock { layer.removeFromSuperlayer() }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 1
        fade.toValue = 0
        fade.duration = 0.15
        layer.opacity = 0
        layer.add(fade, forKey: "fade")
        CATransaction.commit()
    }

    private func completeSwipe(trace: [CGPoint], pauses: [CGPoint]) {
        let centers: [UInt8: CGPoint] = Dictionary(uniqueKeysWithValues: letterKeys.compactMap { key in
            guard let character = key.letter.first, let letter = KeyboardSwipeLexicon.key(for: character) else { return nil }
            return (letter, CGPoint(x: key.button.frame.midX, y: key.button.frame.midY))
        })
        guard let q = centers[113], let w = centers[119] else { return }
        let pitch = w.x - q.x
        let locale = swipeLocale
        let proxy = textDocumentProxy
        let document = proxy.documentIdentifier
        let before = String((proxy.documentContextBeforeInput ?? "").suffix(48))
        let after = String((proxy.documentContextAfterInput ?? "").prefix(24))
        let selection = String((proxy.selectedText ?? "").prefix(24))
        guard !selection.isEmpty || before.last?.isLetter != true || after.first?.isLetter != true else { return }

        pendingSwipe?.cancel()
        if let lexicon = swipeLexicon, lexicon.locale == locale {
            insertSwipeCandidates(KeyboardSwipeDecoder.candidates(
                trace: trace, pauses: pauses, centers: centers, pitch: pitch, lexicon: lexicon.words
            ))
            return
        }

        preloadSwipeWords()
        let load = swipeLexiconLoad
        pendingSwipe = Task { @MainActor [weak self] in
            await load?.value
            guard !Task.isCancelled, let self, let lexicon = self.swipeLexicon, lexicon.locale == locale else { return }
            guard self.visible,
                  self.textDocumentProxy.documentIdentifier == document,
                  String((self.textDocumentProxy.documentContextBeforeInput ?? "").suffix(48)) == before,
                  String((self.textDocumentProxy.documentContextAfterInput ?? "").prefix(24)) == after,
                  String((self.textDocumentProxy.selectedText ?? "").prefix(24)) == selection else { return }
            self.insertSwipeCandidates(KeyboardSwipeDecoder.candidates(
                trace: trace, pauses: pauses, centers: centers, pitch: pitch, lexicon: lexicon.words
            ))
        }
    }

    func insertSwipeCandidates(_ words: [String]) {
        let proxy = textDocumentProxy
        let before = proxy.documentContextBeforeInput ?? ""
        let needsSpace = before.last.map { $0.isLetter || $0.isNumber || ",;:!?.".contains($0) } == true
        let separator = needsSpace && proxy.selectedText?.isEmpty != false ? " " : ""
        // The capital waits for the space after "."; a swipe types that space itself.
        if !separator.isEmpty, shift == .off { updateAutomaticShift(before: before + separator) }
        let cased = words.map { word in
            switch shift {
            case .off: return word
            case .on: return word.prefix(1).uppercased() + word.dropFirst()
            case .locked: return word.uppercased()
            }
        }
        guard let word = cased.first else { return }
        let prefix = String(before.suffix(24)) + separator
        let document = proxy.documentIdentifier
        let after = String((proxy.documentContextAfterInput ?? "").prefix(24))
        pendingUndo = nil
        lastSpaceAt = nil
        lastShiftTap = nil
        lastSwipe = nil
        playClick()
        proxy.insertText(separator + word)
        lastSwipe = SwipeCommit(document: document, prefix: prefix, word: word,
                                alternatives: Array(cased.dropFirst()), contextAfter: after)
        updateAutomaticShift()
        scheduleSuggestions()
    }

    private func replaceSwipe(_ swipe: SwipeCommit, with replacement: String) {
        let proxy = textDocumentProxy
        replacingText = true
        for _ in swipe.word { proxy.deleteBackward() }
        proxy.insertText(replacement)
        replacingText = false
        let alternatives = [swipe.word] + swipe.alternatives.filter { $0 != replacement }
        lastSwipe = SwipeCommit(document: swipe.document, prefix: swipe.prefix, word: replacement,
                                alternatives: alternatives, contextAfter: swipe.contextAfter)
        playClick()
        scheduleSuggestions()
    }

    // MARK: - Emoji picker

    @objc private func openEmojiPicker() {
        // The emoji page covers the mic: stop listening and transcribe what was said.
        microphonePreview?.finishRecording()
        playClick()
        predictionTask?.cancel()
        emojiMode = true
        rebuild()
    }

    private func addEmojiView(width: CGFloat, pad: CGFloat, height: CGFloat, rowHeight: CGFloat) {
        let bottomY = height - rowHeight - 6
        let letters = pageKey("ABC")
        let delete = deleteKey()
        let globe = layout?.globe == true ? globeKey() : nil
        let picker = KeyboardEmojiPicker(
            frame: CGRect(x: pad, y: 2, width: width - 2 * pad, height: bottomY + rowHeight - 2),
            accent: accentColor, ink: labelColor, footerHeight: rowHeight,
            letters: letters, delete: delete, globe: globe,
            onSearch: { [weak self] in self?.beginEmojiSearch() }
        ) { [weak self] emoji in
            self?.insert(emoji)
        }
        rowsView.addSubview(picker)
    }

    // MARK: - Emoji search

    private func beginEmojiSearch() {
        playClick()
        emojiSearch = ""
        shift = .off
        rebuild()
    }

    @objc private func endEmojiSearch() {
        playClick()
        emojiSearch = nil
        rebuild()
    }

    /// Done leaves emoji entirely, back to the letters, like the system keyboard.
    @objc private func closeEmojiSearch() {
        playClick()
        emojiSearch = nil
        emojiMode = false
        page = .letters
        rebuild()
        updateAutomaticShift()
        scheduleSuggestions()
    }

    private func updateEmojiSearch(_ query: String) {
        let trimmed = String(query.prefix(60))
        emojiSearch = trimmed
        emojiSearchBar?.show(query: trimmed, matches: Self.emojiMatches(for: trimmed))
    }

    private static func emojiMatches(for query: String) -> [String] {
        query.trimmingCharacters(in: .whitespaces).isEmpty
            ? KeyboardEmojiPicker.searchSuggestions
            : KeyboardEmojiPicker.searchEmoji(matching: query)
    }

    /// Apple's layout: search field, one row of results, then the normal letter keys.
    private func addEmojiSearch(query: String, width: CGFloat, pad: CGFloat, height: CGFloat, gap: CGFloat) {
        let compact = layout?.compact == true
        let fieldHeight: CGFloat = compact ? 30 : 38
        let resultsHeight: CGFloat = compact ? 34 : 50
        let top = fieldHeight + resultsHeight + 12
        // The keys give up height so the keyboard keeps its size with the search bar on top.
        let rowHeight = (height - top - 3 * gap - 10) / 4

        let bar = KeyboardEmojiSearchBar(
            frame: CGRect(x: pad, y: 4, width: width - 2 * pad, height: fieldHeight + 4 + resultsHeight),
            ink: labelColor, accent: accentColor, fieldHeight: fieldHeight,
            onClear: { [weak self] in self?.updateEmojiSearch("") },
            onPick: { [weak self] emoji in
                KeyboardEmojiPicker.remember(emoji)
                self?.playClick()
                self?.textDocumentProxy.insertText(emoji)
            }
        )
        rowsView.addSubview(bar)
        emojiSearchBar = bar
        bar.show(query: query, matches: Self.emojiMatches(for: query))

        let step = rowHeight + gap
        let spanish = language == .spanish
        addLettersRow(keys: "QWERTYUIOP", y: top, h: rowHeight, width: width, pad: pad)
        addLettersRow(keys: spanish ? "ASDFGHJKLÑ" : "ASDFGHJKL", y: top + step,
                      h: rowHeight, width: width, pad: pad, inset: spanish ? 0 : 0.5)
        addLettersRow(keys: "ZXCVBNM", y: top + 2 * step, h: rowHeight, width: width, pad: pad,
                      left: shiftKey(), right: deleteKey())

        let back = symbolKey("face.smiling", label: keyboardText("Back to emoji", "Volver a los emojis"))
        back.addTarget(self, action: #selector(endEmojiSearch), for: .touchUpInside)
        let space = makeKey(background: keyColor)
        space.setTitle(language.spaceTitle, for: .normal)
        space.setTitleColor(labelColor.withAlphaComponent(0.8), for: .normal)
        space.titleLabel?.font = .systemFont(ofSize: 14)
        space.accessibilityLabel = keyboardText("Space", "Espacio")
        space.addTarget(self, action: #selector(spaceTapped), for: .touchUpInside)
        let done = symbolKey("checkmark", label: keyboardText("Done", "OK"))
        done.backgroundColor = accentColor
        done.tintColor = isDark ? .black : .white
        done.addTarget(self, action: #selector(closeEmojiSearch), for: .touchUpInside)
        placeRow([(back, 1.15), (space, 5.6), (done, 2.1)], y: top + 3 * step, height: rowHeight, width: width, pad: pad)
    }
}

extension KeyboardViewController: UIGestureRecognizerDelegate {
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard gestureRecognizer === swipeGesture else { return true }
        guard settings.usesSwipeTyping, emojiSearch == nil,
              page == .letters, !emojiMode, !isNumberField, !isAddressField,
              let key = rowsView.nearestKey(at: touch.location(in: rowsView)) else { return false }
        return letterKeys.contains { $0.button === key }
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let pan = gestureRecognizer as? UIPanGestureRecognizer else { return true }
        let movement = pan.translation(in: rowsView)
        if pan === languagePan { return cursorDrag == nil && abs(movement.x) > abs(movement.y) }
        switch pan.view?.accessibilityIdentifier {
        case "space-key": return cursorDrag == nil && !isAddressField && abs(movement.y) > abs(movement.x) * 1.5
        case "delete-key": return !deleteRepeated && movement.x < -abs(movement.y)
        default: return true
        }
    }
}
