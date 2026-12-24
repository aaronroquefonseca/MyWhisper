import SwiftUI

struct ActivityView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var model = HistoryViewModel()
    @State private var confirmingClear = false
    @State private var expandedID: String?
    @State private var lastCopied: String?
    @State private var issue: DictationIssue?
    @State private var retrying = false
    /// The text of a failed dictation that worked on a second try.
    @State private var recovered: String?
    @State private var setup = SetupState(keyboardAdded: true, fullAccess: true, micGranted: true, speechReady: true)
    @ObservedObject var flow: AppFlow
    let keyboardStrings: OnboardingStrings
    let onOpenProviders: () -> Void
    let onOpenSettings: (SettingsRoute) -> Void
    /// Bumped when the Activity tab is tapped again.
    var scrollToTop = 0

    /// Not observed here: a scroll redraws only the fast scroller.
    @State private var scrollTracker = HistoryScrollTracker()

    var body: some View {
        ScrollViewReader { proxy in
            list
                .overlay(alignment: .topTrailing) {
                    HistoryFastScroller(tracker: scrollTracker, model: model, proxy: proxy)
                        .padding(.top, 8)
                        .padding(.bottom, 24)
                }
                // Animated jumps through lazy rows land off; a final exact jump fixes that.
                .onChange(of: scrollToTop) { _, _ in
                    withAnimation { proxy.scrollTo(Self.topID, anchor: .top) } completion: {
                        proxy.scrollTo(Self.topID, anchor: .top)
                    }
                }
        }
        .confirmClearHistory($confirmingClear, clear: model.clearAll)
        .onAppear(perform: reload)
        .onChange(of: flow.storeGeneration) { _, _ in model.refresh() }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { reload() }
        }
        .sensoryFeedback(.success, trigger: lastCopied)
    }

    private var list: some View {
        List {
            inputSection
            if let expiry = AppSignature.endingSoon() { expirySection(expiry) }
            if let recovered { recoveredSection(recovered) }
            if let issue { issueSection(issue) }
            pagesSection
            historyHeader
            if let message = model.errorMessage {
                Section {
                    Text(message).font(.footnote).foregroundStyle(.secondary)
                    Button("Retry", action: model.refresh)
                } header: {
                    WhisperSectionHeading("History unavailable")
                }
            }
            historySections
        }
        .whisperListStyle()
        // The fast scroller replaces the system indicator, which jumps as lazy rows size.
        .scrollIndicators(.hidden)
    }

    private func reload() {
        model.applyRetention()
        issue = DictationIssue.load()
        flow.refreshMicPermission()
        setup = .current(settings: flow.settings)
    }

    private static let topID = "activity-top"

    /// Android's setup card until everything is in place; then a shortcut to the keyboard's settings.
    @ViewBuilder
    private var inputSection: some View {
        Section {
            Group {
                if let error = flow.coreError {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Couldn't start the speech engine.")
                        Text(error).font(.footnote).foregroundStyle(.secondary).textSelection(.enabled)
                        Button("Retry", action: flow.openCore).buttonStyle(.borderless)
                    }
                } else if !setup.isComplete {
                    Button { onOpenSettings(.finishSetup) } label: {
                        WhisperDestinationLabel(
                            title: String(localized: "Finish setup"),
                            summary: String(localized: "\(setup.doneCount) of 4 steps done"),
                            symbol: "checklist"
                        )
                    }
                    .foregroundStyle(.primary)
                } else {
                    Button { onOpenSettings(.keyboard) } label: {
                        WhisperDestinationLabel(
                            title: keyboardStrings.keyboardTitle,
                            summary: keyboardStrings.keyboardSummary,
                            symbol: "keyboard"
                        )
                    }
                    .foregroundStyle(.primary)
                }
            }
            .id(Self.topID)
        }
    }

    /// Android's last-dictation problem card: the likely cause, the raw detail, a fix and a dismiss.
    private func issueSection(_ issue: DictationIssue) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Label("Your last dictation didn’t work", systemImage: "exclamationmark.triangle.fill")
                    .font(.headline)
                    .foregroundStyle(WhisperColors.error)
                Text(Self.issueBody(issue.cause))
                if !issue.detail.isEmpty {
                    Text(issue.detail).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
                }
                if let rate = issue.sampleRate {
                    Button(retrying ? String(localized: "Transcribing…") : String(localized: "Retry")) { retry(sampleRate: rate) }
                        .buttonStyle(.bordered)
                }
                HStack {
                    Button("Check speech providers", action: onOpenProviders)
                    Spacer()
                    Button("Dismiss") {
                        DictationIssue.discardRecording()
                        DictationIssue.save(nil)
                        self.issue = nil
                    }
                }
                .buttonStyle(.borderless)
            }
            .disabled(retrying)
        }
    }

    private func retry(sampleRate: UInt32) {
        retrying = true
        Task { @MainActor in
            let text = await flow.retryLastDictation(sampleRate: sampleRate)
            retrying = false
            issue = DictationIssue.load()
            // The clipboard too: with history off the text is saved nowhere else.
            if let text, Delivery.copyToClipboard(text) {
                recovered = text
                model.refresh()
            }
        }
    }

    private func recoveredSection(_ text: String) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Text("Here’s your dictation").font(.headline)
                Text(text).textSelection(.enabled)
                Text("Copied to the clipboard.").font(.caption).foregroundStyle(.secondary)
                Button("Dismiss") { recovered = nil }.buttonStyle(.borderless)
            }
        }
    }

    private func expirySection(_ expiry: Date) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                Label("MyWhisper won’t open after \(expiry.formatted(date: .abbreviated, time: .shortened))", systemImage: "clock.badge.exclamationmark")
                    .font(.headline)
                Text("The app’s signature expires then. Renew it with the tool you used to install MyWhisper.")
            }
        }
    }

    private static func issueBody(_ cause: DictationIssue.Cause) -> LocalizedStringKey {
        switch cause {
        case .noProvider: return "There’s no speech provider set up yet, so nothing could be transcribed."
        case .signIn: return "Your speech provider refused the request. The API key may be missing or wrong."
        case .unreachable: return "MyWhisper couldn’t reach your speech provider. Check your internet connection or the server address."
        case .other: return "Something went wrong while turning your voice into text."
        }
    }

    /// The history starts right below; totals and saving options have their own pages.
    private var pagesSection: some View {
        Section {
            NavigationLink {
                StatisticsView(model: model)
            } label: {
                WhisperDestinationLabel(title: String(localized: "Statistics"), summary: statsSummary, symbol: "chart.bar")
            }
            NavigationLink {
                HistoryPrivacyView(model: model, flow: flow)
            } label: {
                WhisperDestinationLabel(
                    title: String(localized: "History and privacy"),
                    summary: model.policy.historyEnabled
                        ? String(localized: "Your dictations are saved on this device")
                        : String(localized: "History is off. Your dictations aren't saved."),
                    symbol: "lock"
                )
            }
        }
    }

    private var statsSummary: String {
        guard let stats = model.stats, stats.dictations > 0 else {
            return String(localized: "Your totals will appear after your first dictation.")
        }
        let words = stats.wordsSpoken == 1 ? String(localized: "1 word") : String(localized: "\(StatisticsView.compact(stats.wordsSpoken)) words")
        let dictations = stats.dictations == 1 ? String(localized: "1 dictation") : String(localized: "\(Int(stats.dictations)) dictations")
        return "\(words) · \(dictations)"
    }

    private var historyHeader: some View {
        Section {
            if !model.items.isEmpty || !model.searchText.isEmpty {
                WhisperSearchField(text: $model.searchText, prompt: "Search transcripts")
                    .onAppear { scrollTracker.header(shown: true) }
                    .onDisappear { scrollTracker.header(shown: false) }
            } else if model.isBusy {
                ProgressView()
            } else if model.errorMessage == nil {
                Text("Your dictations will show up here.").foregroundStyle(.secondary)
            }
        } header: {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    WhisperSectionHeading("History")
                    Text("Tap to copy · Hold to see the original")
                        .font(.caption).foregroundStyle(.secondary).textCase(nil)
                }
                Spacer()
                // The list holds only loaded pages; the total comes from the stats (Android #129).
                Text("\(Int(model.stats?.dictations ?? UInt64(model.items.count))) entries").font(.caption).foregroundStyle(.secondary).textCase(nil)
                if !model.items.isEmpty {
                    Menu {
                        Button("Clear history", systemImage: "trash", role: .destructive) { confirmingClear = true }
                    } label: {
                        Label("History actions", systemImage: "ellipsis.circle")
                            .labelStyle(.iconOnly)
                            .frame(minWidth: 44, minHeight: 44)
                            .foregroundStyle(WhisperColors.primary(colorScheme))
                    }
                    .disabled(model.isBusy)
                }
            }
        }
    }

    @ViewBuilder
    private var historySections: some View {
        if model.visibleItems.isEmpty && model.errorMessage == nil && !model.searchText.isEmpty {
            Section {
                Text("No matches.").foregroundStyle(.secondary)
            }
        }
        ForEach(model.days) { day in
            Section {
                ForEach(day.items) { item in
                    historyRow(item)
                        .id(item.id)
                        .onAppear {
                            scrollTracker.row(item.id, shown: true)
                            if item.id == model.items.last?.id { model.loadMore() }
                        }
                        .onDisappear { scrollTracker.row(item.id, shown: false) }
                }
            } header: {
                WhisperSectionHeading(verbatim: day.title)
            }
        }
        if model.searchText.isEmpty && !model.retentionFooter.isEmpty {
            Section {
                Text(model.retentionFooter)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .listRowBackground(Color.clear)
            }
        }
    }

    private func historyRow(_ item: HistoryItem) -> some View {
        let expanded = expandedID == item.id
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 8) {
                Button {
                    if Delivery.copyToClipboard(item.text) { lastCopied = item.id }
                } label: {
                    VStack(alignment: .leading, spacing: 5) {
                        Text(item.discarded ? String(localized: "Discarded recording") : item.text)
                            .foregroundStyle(.primary)
                            .lineLimit(expanded ? nil : 3)
                        Text(lastCopied == item.id ? String(localized: "Copied") : subtitle(for: item))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .disabled(item.text.isEmpty)
                .accessibilityHint("Copies the transcript")
                // A long text without its original can still be cut off.
                if item.rawText?.isEmpty == false || item.text.count > 100 {
                    Button {
                        toggle(item)
                    } label: {
                        Label(expanded ? "Show less" : "Show all", systemImage: expanded ? "chevron.up" : "chevron.down")
                            .labelStyle(.iconOnly)
                            .frame(width: 44, height: 44)
                    }
                }
            }
            if expanded, let raw = item.rawText, !raw.isEmpty {
                Divider()
                Text("Original").font(.subheadline.weight(.semibold))
                if raw == item.text {
                    Text("Same as the saved text: cleanup changed nothing.").font(.subheadline).foregroundStyle(.secondary)
                } else {
                    Text(raw).font(.subheadline).foregroundStyle(.secondary).textSelection(.enabled)
                }
            }
        }
        .buttonStyle(.borderless)
        .contextMenu {
            if item.rawText?.isEmpty == false {
                Button("Original transcription", systemImage: "doc.text.magnifyingglass") { toggle(item) }
            }
            if !item.text.isEmpty {
                Button("Copy", systemImage: "doc.on.doc") {
                    if Delivery.copyToClipboard(item.text) { lastCopied = item.id }
                }
            }
            if let raw = item.rawText, !raw.isEmpty {
                Button("Copy original", systemImage: "doc.on.clipboard") {
                    if Delivery.copyToClipboard(raw) { lastCopied = item.id }
                }
            }
        }
        .swipeActions {
            Button("Delete", systemImage: "trash", role: .destructive) { model.deleteItem(item) }
                .disabled(model.isBusy)
        }
    }

    private func toggle(_ item: HistoryItem) {
        expandedID = expandedID == item.id ? nil : item.id
    }

    private func subtitle(for item: HistoryItem) -> String {
        let words = item.wordCount == 1 ? String(localized: "1 word") : String(localized: "\(item.wordCount) words")
        guard item.recordedAt > 0 else { return item.dateLabel.isEmpty ? words : item.dateLabel }
        let date = Date(timeIntervalSince1970: TimeInterval(item.recordedAt))
        return "\(date.formatted(date: .omitted, time: .shortened)) · \(words)"
    }
}

private struct StatisticsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var typeSize
    @ObservedObject var model: HistoryViewModel

    var body: some View {
        List { usageSection }
            .whisperListStyle()
            .navigationTitle("Statistics")
            .navigationBarTitleDisplayMode(.inline)
    }

    private var usageSection: some View {
        Section {
            VStack(spacing: 8) {
                let columns = Array(repeating: GridItem(.flexible(), spacing: 8), count: typeSize.isAccessibilitySize ? 1 : 2)
                let stats = model.stats
                LazyVGrid(columns: columns, spacing: 8) {
                    usageMetric("Words spoken", Self.compact(stats?.wordsSpoken ?? 0), caption: "Saved history")
                    usageMetric("Words per minute", stats.flatMap {
                        $0.wordsPerMinute > 0 ? $0.wordsPerMinute.formatted(.number.precision(.fractionLength(0))) : nil
                    } ?? "–", caption: "Dictations with a recorded duration")
                    usageMetric("Dictations", (stats?.dictations ?? 0).formatted(), caption: "Saved history")
                    let streak = stats?.streakDays ?? 0
                    usageMetric("Current streak", streak == 1 ? String(localized: "1 day") : String(localized: "\(streak) days"),
                                caption: "Consecutive active days")
                }

                SpeakingActivityView(activity: model.activity)
                    .padding(16)
                    .background(WhisperColors.surface(colorScheme), in: RoundedRectangle(cornerRadius: 16))
            }
            .listRowInsets(EdgeInsets())
            .listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
        } footer: {
            Text("These totals are calculated on this device using your saved dictations. Deleting dictations also updates the totals.")
        }
    }

    /// 1.5K style, like Android, so large totals fit a half-width card.
    static func compact(_ value: UInt64) -> String {
        guard value >= 1_000 else { return value.formatted() }
        let thousands = Double(value) / 1_000
        return thousands >= 100 ? "\(Int(thousands))K" : thousands.formatted(.number.precision(.fractionLength(1))) + "K"
    }

    private func usageMetric(_ title: LocalizedStringKey, _ value: String, caption: LocalizedStringKey) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.subheadline).foregroundStyle(.secondary)
            Text(value)
                .font(.title2.weight(.semibold).monospacedDigit())
                .foregroundStyle(WhisperColors.primary(colorScheme))
            Text(caption).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .padding(12)
        .background(WhisperColors.surface(colorScheme), in: RoundedRectangle(cornerRadius: 16))
        .accessibilityElement(children: .combine)
    }
}

private struct HistoryPrivacyView: View {
    @ObservedObject var model: HistoryViewModel
    @ObservedObject var flow: AppFlow
    @State private var confirmingClear = false
    /// A shorter time waiting for the user's OK.
    @State private var pendingDays: Int?

    var body: some View {
        List {
            Section {
                Toggle(isOn: privacyBinding("history_enabled", default: true)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Save dictation history")
                        Text("When this is off, MyWhisper types what you dictate without saving it.").font(.caption).foregroundStyle(.secondary)
                    }
                }
                Toggle(isOn: privacyBinding("save_discarded_transcriptions", default: false)) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Keep cancelled dictations")
                        Text("Also saves the text of dictations you cancel.").font(.caption).foregroundStyle(.secondary)
                    }
                }
                Picker("Delete old dictations", selection: autoDeleteBinding) {
                    ForEach(Self.autoDeleteChoices(including: Int(model.policy.autoDeleteDays)), id: \.self) { days in
                        Text(Self.autoDeleteLabel(days)).tag(days)
                    }
                }
            }
            Section {
                Button("Clear all history", role: .destructive) { confirmingClear = true }
                    .disabled(model.items.isEmpty || model.isBusy)
            }
        }
        .whisperListStyle()
        .navigationTitle("History and privacy")
        .navigationBarTitleDisplayMode(.inline)
        .confirmClearHistory($confirmingClear, clear: model.clearAll)
        .confirmationDialog(
            "Delete older dictations?",
            isPresented: Binding(get: { pendingDays != nil }, set: { if !$0 { pendingDays = nil } }),
            titleVisibility: .visible,
            presenting: pendingDays
        ) { days in
            Button("Delete", role: .destructive) { setAutoDelete(days) }
        } message: { days in
            Text(days == 1
                ? "Dictations older than 1 day will be deleted now from this device and your other synced devices. This can't be undone."
                : "Dictations older than \(days) days will be deleted now from this device and your other synced devices. This can't be undone.")
        }
    }

    /// Android takes any number of days; offer the usual ones plus whatever is already set.
    static func autoDeleteChoices(including current: Int) -> [Int] {
        Array(Set([0, 1, 7, 30, 90, 365, current])).sorted { ($0 == 0 ? Int.max : $0) < ($1 == 0 ? Int.max : $1) }
    }

    static func autoDeleteLabel(_ days: Int) -> String {
        switch days {
        case 0: return String(localized: "Never")
        case 1: return String(localized: "1 day")
        case 365: return String(localized: "1 year")
        default: return String(localized: "\(days) days")
        }
    }

    private func privacyBinding(_ key: String, default fallback: Bool) -> Binding<Bool> {
        Binding {
            (flow.settings?["privacy"] as? [String: Any])?[key] as? Bool ?? fallback
        } set: { value in
            flow.updateSettings { settings in
                var privacy = settings["privacy"] as? [String: Any] ?? [:]
                privacy[key] = value
                settings["privacy"] = privacy
            }
            model.refresh()
        }
    }

    /// Applied on change; a shorter time deletes older rows right away, so it asks first.
    private var autoDeleteBinding: Binding<Int> {
        Binding {
            Int(model.policy.autoDeleteDays)
        } set: { days in
            let current = Int(model.policy.autoDeleteDays)
            if days > 0, current == 0 || days < current {
                pendingDays = days
            } else {
                setAutoDelete(days)
            }
        }
    }

    private func setAutoDelete(_ days: Int) {
        flow.updateSettings { settings in
            var privacy = settings["privacy"] as? [String: Any] ?? [:]
            privacy["transcript_auto_delete_days"] = days
            settings["privacy"] = privacy
        }
        model.applyRetention()
    }
}

private extension View {
    func confirmClearHistory(_ isPresented: Binding<Bool>, clear: @escaping () -> Void) -> some View {
        confirmationDialog("Clear all history?", isPresented: isPresented, titleVisibility: .visible) {
            Button("Delete everything", role: .destructive, action: clear)
        } message: {
            Text("This will delete all saved dictations from this device and your other synced devices. This can't be undone.")
        }
    }
}

/// Android's heatmap: weeks as columns (Sunday on top), shaded by words, month labels,
/// a Less → More key, and a tap for the day's totals. Wider screens show more weeks.
private struct SpeakingActivityView: View {
    @Environment(\.colorScheme) private var colorScheme
    let activity: [DailyBucket]
    @State private var tapped: DailyBucket?

    private static let gap: CGFloat = 3
    private static let labelHeight: CGFloat = 16

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack {
                Text("Speaking activity").font(.subheadline.weight(.semibold))
                Spacer()
                if !activity.isEmpty { legend }
            }
            if activity.isEmpty {
                Text("Nothing yet — dictate something first.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                GeometryReader { proxy in heatmap(width: proxy.size.width) }
                    .frame(height: Self.labelHeight + 7 * (12 + Self.gap))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .alert(tapped.map { Date(timeIntervalSince1970: TimeInterval($0.dayStart)).formatted(date: .abbreviated, time: .omitted) } ?? "",
               isPresented: Binding { tapped != nil } set: { if !$0 { tapped = nil } }) {
            Button("Close", role: .cancel) {}
        } message: {
            if let tapped {
                Text("\(tapped.words) words · \(tapped.utterances) dictations")
            }
        }
    }

    private var legend: some View {
        HStack(spacing: 3) {
            Text("Less").font(.caption2).foregroundStyle(.secondary)
            ForEach(0..<4) { level in
                RoundedRectangle(cornerRadius: 2).fill(shade(level)).frame(width: 10, height: 10)
            }
            Text("More").font(.caption2).foregroundStyle(.secondary)
        }
        .accessibilityHidden(true)
    }

    private func heatmap(width: CGFloat) -> some View {
        let calendar = Calendar.current
        let today = calendar.startOfDay(for: .now)
        // Columns end with the current week; rows run Sunday to Saturday.
        let weekday = calendar.component(.weekday, from: today) - 1
        let weeks = max(12, Int((width + Self.gap) / (12 + Self.gap)))
        let cell = (width - Self.gap * CGFloat(weeks - 1)) / CGFloat(weeks)
        let byDay = Dictionary(activity.map { ($0.dayStart, $0) }, uniquingKeysWith: { first, _ in first })
        let firstDay = calendar.date(byAdding: .day, value: -((weeks - 1) * 7 + weekday), to: today) ?? today
        func day(_ week: Int, _ row: Int) -> Date {
            calendar.date(byAdding: .day, value: week * 7 + row, to: firstDay) ?? today
        }
        let months: [(week: Int, name: String)] = {
            var labels: [(week: Int, name: String)] = []
            var lastMonth = -1
            var lastEnd: CGFloat = -.infinity
            for week in 0..<weeks {
                let month = calendar.component(.month, from: day(week, 0))
                defer { lastMonth = month }
                guard month != lastMonth else { continue }
                let x = CGFloat(week) * (cell + Self.gap)
                // Skip a cramped first label and any that would overlap the previous one.
                if week == 0, calendar.component(.month, from: day(1, 0)) != month { continue }
                guard x >= lastEnd else { continue }
                labels.append((week, day(week, 0).formatted(.dateTime.month(.abbreviated))))
                lastEnd = x + 30
            }
            return labels
        }()
        return ZStack(alignment: .topLeading) {
            ForEach(months.indices, id: \.self) { index in
                Text(months[index].name).font(.caption2).foregroundStyle(.secondary)
                    .offset(x: CGFloat(months[index].week) * (cell + Self.gap))
            }
            ForEach(0..<weeks, id: \.self) { week in
                ForEach(0..<7, id: \.self) { row in
                    let date = day(week, row)
                    if date <= today {
                        let key = Int64(date.timeIntervalSince1970)
                        let bucket = byDay[key]
                        RoundedRectangle(cornerRadius: cell * 0.2)
                            .fill(shade(Self.level(words: bucket?.words ?? 0)))
                            .frame(width: cell, height: cell)
                            .offset(x: CGFloat(week) * (cell + Self.gap), y: Self.labelHeight + CGFloat(row) * (cell + Self.gap))
                            .onTapGesture { tapped = bucket ?? DailyBucket(dayStart: key, words: 0, utterances: 0) }
                    }
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Speaking activity")
        .accessibilityValue("\(activity.reduce(0) { $0 + $1.words }) words in the last \(weeks) weeks")
    }

    /// Desktop thresholds: none, under 50 words, under 200, more.
    static func level(words: Int) -> Int {
        words <= 0 ? 0 : words < 50 ? 1 : words < 200 ? 2 : 3
    }

    private func shade(_ level: Int) -> Color {
        guard level > 0 else { return WhisperColors.onSurfaceVariant(colorScheme).opacity(0.14) }
        return WhisperColors.primary(colorScheme).opacity([0.35, 0.65, 1][level - 1])
    }
}

struct HistoryDay: Identifiable {
    let id: Date?
    let items: [HistoryItem]

    var title: String {
        guard let id else { return String(localized: "Unknown date") }
        if Calendar.current.isDateInToday(id) { return String(localized: "Today") }
        if Calendar.current.isDateInYesterday(id) { return String(localized: "Yesterday") }
        return id.formatted(date: .abbreviated, time: .omitted)
    }

    static func group(_ items: [HistoryItem], calendar: Calendar = .current) -> [HistoryDay] {
        let groups = Dictionary(grouping: items) { item -> Date? in
            guard item.recordedAt > 0 else { return nil }
            return calendar.startOfDay(for: Date(timeIntervalSince1970: TimeInterval(item.recordedAt)))
        }
        return groups.keys.sorted { ($0 ?? .distantPast) > ($1 ?? .distantPast) }.map { day in
            HistoryDay(id: day, items: groups[day, default: []])
        }
    }
}

/// History view model: bridge I/O off the main thread, commits on it.
///
/// Generation-guarded like the Android `histGen` jobs: every load or
/// destructive op claims a generation before running and commits only
/// when still current, so a slow worker never clobbers a newer committed
/// state. Failures keep an explicit retryable error (`errorMessage` +
/// `refresh`), mirroring the Android history jobs.
@MainActor
final class HistoryViewModel: ObservableObject {
    @Published private(set) var items: [HistoryItem] = []
    @Published private(set) var visibleItems: [HistoryItem] = []
    @Published private(set) var days: [HistoryDay] = []
    @Published private(set) var stats: UsageStats?
    @Published private(set) var activity: [DailyBucket] = []
    @Published private(set) var isBusy = false
    @Published private(set) var errorMessage: String?
    @Published private(set) var retentionFooter = ""
    @Published private(set) var policy = RetentionPolicy.defaults
    /// Searches the whole history in the database, a moment after typing stops (Android #129).
    @Published var searchText = "" {
        didSet {
            searchTask?.cancel()
            searchTask = Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: 250_000_000)
                guard !Task.isCancelled else { return }
                self?.refresh()
            }
        }
    }
    /// True once a page came back short: everything is loaded.
    @Published private(set) var reachedEnd = false

    /// Android loads history 100 rows at a time and the next 100 near the end of the list.
    static let pageSize = 100
    private let backend: HistoryBackend
    private let workers = DispatchQueue(label: "com.mywhisper.history", qos: .userInitiated)
    private var screenGen: Int64 = 0
    private var searchTask: Task<Void, Never>?
    @Published private(set) var loadingMore = false

    init(backend: HistoryBackend = BridgeHistoryBackend()) {
        self.backend = backend
    }

    /// Reload the list (and derived stats/activity) from the committed
    /// store state. Main-thread entry (SwiftUI actions); bridge I/O runs
    /// on the worker queue and commits back on main.
    func refresh() {
        let gen = CoreBridge.SettingsJobs.nextJobGen(screenGen)
        screenGen = gen
        isBusy = true
        errorMessage = nil
        // Reload as many rows as are showing, so a refresh keeps the scroll position.
        let limit = max(items.count, Self.pageSize)
        let query = searchText
        workers.async { [weak self] in
            guard let strongSelf = self else {
                return
            }
            do {
                let committed = try strongSelf.backend.page(limit: limit, before: nil, query: query)
                let policy = HistoryViewModel.loadPolicy()
                let core = strongSelf.backend.coreStats()
                DispatchQueue.main.async { [weak self] in
                    guard let inner = self,
                          CoreBridge.SettingsJobs.jobApplies(currentGen: inner.screenGen, jobGen: gen) else {
                        return
                    }
                    inner.commit(committed, limit: limit, policy: policy, core: core)
                }
            } catch {
                DispatchQueue.main.async { [weak self] in
                    guard let inner = self,
                          CoreBridge.SettingsJobs.jobApplies(currentGen: inner.screenGen, jobGen: gen) else {
                        return
                    }
                    inner.isBusy = false
                    inner.errorMessage = HistoryViewModel.describe(error)
                }
            }
        }
    }

    /// The core purges only on open and after a dictation, so History applies the committed
    /// auto-delete setting itself, then reloads (Android #139). 0 keeps everything.
    func applyRetention() {
        runMutation {
            let days = HistoryViewModel.loadPolicy().autoDeleteDays
            if days > 0 { _ = try CoreBridge.purgeHistory(olderThanDays: Int32(days)) }
        }
    }

    /// The next page when the list nears its end, or at least `count` more rows for the fast
    /// scroller in one go. False when it can't start (busy, already loading, or nothing left).
    @discardableResult
    func loadMore(atLeast count: Int = pageSize) -> Bool {
        guard !reachedEnd, !loadingMore, !isBusy, let last = items.last else { return false }
        let size = max(count, Self.pageSize)
        loadingMore = true
        let gen = screenGen
        let query = searchText
        let backend = backend
        workers.async { [weak self] in
            let more = (try? backend.page(limit: size, before: last, query: query)) ?? []
            DispatchQueue.main.async {
                guard let self else { return }
                self.loadingMore = false
                // A refresh or search since then replaced the list.
                guard CoreBridge.SettingsJobs.jobApplies(currentGen: self.screenGen, jobGen: gen) else { return }
                self.items += more
                self.reachedEnd = more.count < size
                self.applyFilter()
            }
        }
        return true
    }

    func deleteItem(_ item: HistoryItem) {
        let backend = backend
        let uuid = item.uuid
        runMutation { try backend.delete(uuid: uuid) }
    }

    func clearAll() {
        let backend = backend
        runMutation { _ = try backend.clear() }
    }

    // MARK: - Internals

    private func runMutation(_ work: @escaping () throws -> Void, done: (() -> Void)? = nil) {
        let gen = CoreBridge.SettingsJobs.nextJobGen(screenGen)
        screenGen = gen
        isBusy = true
        errorMessage = nil
        let limit = max(items.count, Self.pageSize)
        let query = searchText
        workers.async { [weak self] in
            guard let strongSelf = self else {
                return
            }
            do {
                try work()
                let committed = try strongSelf.backend.page(limit: limit, before: nil, query: query)
                let policy = HistoryViewModel.loadPolicy()
                let core = strongSelf.backend.coreStats()
                DispatchQueue.main.async { [weak self] in
                    guard let inner = self,
                          CoreBridge.SettingsJobs.jobApplies(currentGen: inner.screenGen, jobGen: gen) else {
                        return
                    }
                    inner.commit(committed, limit: limit, policy: policy, core: core)
                    done?()
                }
            } catch {
                DispatchQueue.main.async { [weak self] in
                    guard let inner = self,
                          CoreBridge.SettingsJobs.jobApplies(currentGen: inner.screenGen, jobGen: gen) else {
                        return
                    }
                    inner.isBusy = false
                    inner.errorMessage = HistoryViewModel.describe(error)
                }
            }
        }
    }

    private func commit(_ committed: [HistoryItem], limit: Int, policy: RetentionPolicy, core: (UsageStats, [DailyBucket])?) {
        items = committed
        reachedEnd = committed.count < limit
        stats = core?.0 ?? StatsStore.usageStats(committed)
        activity = core?.1 ?? StatsStore.recentActivity(committed, days: 371)
        self.policy = policy
        retentionFooter = Self.footer(policy: policy)
        applyFilter()
        isBusy = false
        errorMessage = nil
    }

    private func applyFilter() {
        visibleItems = items
        days = HistoryDay.group(visibleItems)
    }

    private static func loadPolicy() -> RetentionPolicy {
        guard let settings = try? CoreBridge.getSettings() else {
            return .defaults
        }
        return RetentionPolicy.parse(settings: settings)
    }

    nonisolated static func footer(policy: RetentionPolicy) -> String {
        var parts: [String] = []
        if policy.historyEnabled == false {
            parts.append("History is off — new dictations are not stored.")
        }
        if policy.autoDeleteDays > 0 {
            parts.append("Auto-deletes transcripts older than \(policy.autoDeleteDays) days.")
        }
        if policy.saveDiscarded {
            parts.append("Cancelled recordings are kept as discarded rows.")
        }
        if parts.isEmpty {
            return "Transcripts stay on this device until deleted."
        }
        return parts.joined(separator: " ")
    }

    static func describe(_ error: Error) -> String {
        if let core = error as? CoreError {
            return String(describing: core)
        }
        return error.localizedDescription
    }
}
