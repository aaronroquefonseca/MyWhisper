import SwiftUI

/// Displays peer state and runs manual rounds off the main thread.
struct DevicesView: View {
    @Environment(\.scenePhase) private var scenePhase
    @ObservedObject var sync: ForegroundSync
    private var core: SyncCore { sync.core }

    @State private var status: SyncStatus?
    @State private var peers: [SyncPeer] = []
    @State private var notes: [String: String] = [:]
    @State private var busy = false
    @State private var banner: String?
    @State private var addNodeId = ""
    @State private var addAddress = ""
    @State private var addName = ""

    @State private var workers = DispatchQueue(label: "devices-sync", qos: .userInitiated)

    @State private var syncEnabled = false
    @State private var deviceNameDraft = ""
    @State private var portDraft = ""
    @State private var advertise = true
    @State private var shownName = ""
    @State private var visible = false

    init(sync: ForegroundSync) {
        self.sync = sync
    }

    private var rows: [SyncPeer] {
        // Bonjour can resolve this phone's own service while sync restarts; never list it.
        let own = sync.status?.nodeId ?? status?.nodeId ?? sync.discovery.ownNodeId
        return SyncDiscovery.mergedRows(storePeers: peers, discovered: sync.discovery.discovered)
            .filter { own.isEmpty || $0.nodeId != own }
    }

    private var running: Bool { sync.status?.running == true }

    var body: some View {
        List {
            Section("Status") {
                statusRow
                HStack {
                    Button("Start", action: sync.start)
                        .disabled(busy || sync.transitioning || running || !syncEnabled)
                    Button("Stop", action: sync.stop)
                        .disabled(busy || !running)
                    Spacer()
                    Button(busy ? "Syncing…" : "Sync now", action: syncAllTapped)
                        .disabled(busy || !running)
                }
                if running, let reports = status?.reports, !reports.isEmpty {
                    Text(reports.joined(separator: "\n"))
                        .font(.system(.caption, design: .monospaced))
                }
                if let advertiseError = sync.discovery.publishError {
                    Text(advertiseError).font(.footnote)
                }
            }
            settingsSection
            trustedSection
            requestsSection
            waitingSection
            nearbySection
            addSection
            if let banner = banner ?? sync.error {
                Section { Text(banner).font(.footnote) }
            }
        }
        .whisperListStyle()
        .navigationTitle(OnboardingStrings.current(languageCode: Locale.current.language.languageCode?.identifier).devices)
        .navigationBarTitleDisplayMode(.inline)
        .onAppear {
            visible = true
            loadSyncSettings()
            pullState()
        }
        .onDisappear {
            visible = false
        }
        // Android polls every 5 s while this screen is open, so requests, accepts and syncs
        // from other devices show up without a tap. Cancelled when the screen goes away.
        .task {
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .seconds(5))
                } catch {
                    return
                }
                if visible, !busy, scenePhase == .active { pullState(quiet: true) }
            }
        }
        .refreshable { pullState() }
        .onChange(of: sync.transitioning) { _, transitioning in
            if !transitioning && visible { pullState(quiet: true) }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active, visible { pullState(quiet: true) }
        }
    }

    // MARK: - Sections

    private var statusRow: some View {
        Group {
            if let status = sync.status ?? status {
                LabeledContent("Running", value: running ? "yes" : "no")
                LabeledContent("Device ID", value: status.nodeId.isEmpty ? "—" : status.nodeId)
                    .textSelection(.enabled)
                LabeledContent("Port", value: String(status.port))
                LabeledContent("LAN IP", value: status.lanIp.isEmpty ? "—" : status.lanIp)
            } else {
                Text("Sync is off. Turn it on below to pair with your other devices.")
                    .font(.footnote)
            }
        }
    }

    /// Android's sync settings (`sync.*`). iOS runs sync only while MyWhisper is open.
    private var settingsSection: some View {
        Section {
            Toggle("Sync", isOn: Binding(get: { syncEnabled }, set: { on in
                if saveSync({ $0["enabled"] = on }) { syncEnabled = on }
            }))
            TextField(shownName.isEmpty ? "Device name" : "Device name (\(shownName))", text: $deviceNameDraft)
                .onSubmit(saveNameAndPort)
            LabeledContent("Port") {
                TextField("42973", text: $portDraft)
                    .keyboardType(.numberPad)
                    .multilineTextAlignment(.trailing)
                    .frame(maxWidth: 90)
                    .onSubmit(saveNameAndPort)
            }
            Toggle(isOn: Binding(get: { advertise }, set: { on in
                if saveSync({ $0["advertise"] = on }) { advertise = on }
            })) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Visible on the network")
                    Text("You can still discover nearby devices when this is off.").font(.caption).foregroundStyle(.secondary)
                }
            }
            Button("Save name and port", action: saveNameAndPort)
        } header: {
            Text("Settings")
        } footer: {
            Text("iPhone syncs while MyWhisper is open; your other devices catch up when you return.")
        }
    }

    private func loadSyncSettings() {
        let sync = (try? CoreBridge.getSettings())?["sync"] as? [String: Any] ?? [:]
        syncEnabled = sync["enabled"] as? Bool ?? false
        deviceNameDraft = sync["device_name"] as? String ?? ""
        portDraft = String((sync["listen_port"] as? NSNumber)?.intValue ?? 42973)
        advertise = sync["advertise"] as? Bool ?? true
        shownName = core.displayName()
    }

    private func saveNameAndPort() {
        let name = deviceNameDraft.trimmingCharacters(in: .whitespaces)
        let port = min(Int(portDraft.filter(\.isNumber).prefix(5)) ?? 42973, 65_535)
        if saveSync({
            $0["device_name"] = name
            $0["listen_port"] = port
        }) {
            portDraft = String(port)
        }
    }

    private func saveSync(_ change: (inout [String: Any]) -> Void) -> Bool {
        do {
            var settings = try CoreBridge.getSettings()
            var syncSettings = settings["sync"] as? [String: Any] ?? [:]
            change(&syncSettings)
            settings["sync"] = syncSettings
            try CoreBridge.putSettings(settings)
            banner = nil
            sync.configure(settings)
            return true
        } catch {
            banner = CoreError.displayMessage(for: error)
            return false
        }
    }

    private var trustedSection: some View {
        let trusted = SyncSections.split(rows).trusted
        return Section("Trusted (\(trusted.count))") {
            if trusted.isEmpty {
                Text("No trusted devices yet.").font(.footnote)
            }
            ForEach(trusted, id: \.nodeId) { peer in
                VStack(alignment: .leading) {
                    Text(peer.displayName)
                    Text(peer.nodeId).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                    if let note = notes[peer.nodeId] {
                        Text(note).font(.footnote)
                    }
                    HStack {
                        Button("Sync") { syncOneTapped(peer) }.disabled(busy)
                        Button("Remove") { removeTapped(peer) }.disabled(busy)
                    }
                }
            }
        }
    }

    private var requestsSection: some View {
        let requests = SyncSections.split(rows).requests
        return Section("Pairing requests (\(requests.count))") {
            if requests.isEmpty {
                Text("None.").font(.footnote)
            }
            ForEach(requests, id: \.nodeId) { peer in
                VStack(alignment: .leading) {
                    Text(peer.displayName)
                    Text(peer.nodeId).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                    if let note = notes[peer.nodeId] {
                        Text(note).font(.footnote)
                    }
                    HStack {
                        Button("Accept") { acceptTapped(peer) }.disabled(busy)
                        Button("Reject") { removeTapped(peer) }.disabled(busy)
                    }
                }
            }
        }
    }

    private var waitingSection: some View {
        let waiting = SyncSections.split(rows).waiting
        return Section("Waiting (\(waiting.count))") {
            if waiting.isEmpty { Text("None.").font(.footnote) }
            ForEach(waiting, id: \.nodeId) { peer in
                VStack(alignment: .leading) {
                    Text(peer.displayName)
                    Text(peer.nodeId).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                    Text(notes[peer.nodeId] ?? "Waiting for pairing.").font(.footnote)
                    HStack {
                        Button("Retry") { requestTapped(peer) }.disabled(busy || !running)
                        Button("Cancel") { cancelTapped(peer) }.disabled(busy)
                    }
                    .buttonStyle(.borderless)
                }
            }
        }
    }

    private var nearbySection: some View {
        let nearby = SyncSections.split(rows).nearby
        return Section("Nearby (\(nearby.count))") {
            Text("Discovered on the LAN. Request pairing, then accept on the other device (works with desktops and other phones).")
                .font(.footnote)
            if nearby.isEmpty {
                Text("Nobody nearby.").font(.footnote)
            }
            ForEach(nearby, id: \.nodeId) { peer in
                VStack(alignment: .leading) {
                    Text(peer.displayName)
                    Text(peer.nodeId).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                    if let note = notes[peer.nodeId] {
                        Text(note).font(.footnote)
                    }
                    Button("Request") { requestTapped(peer) }.disabled(busy)
                }
            }
        }
    }

    private var addSection: some View {
        Section("Add device manually") {
            Text("Copy the Device ID from MyWhisper on your other device. Send a pairing request, then accept it there.")
                .font(.footnote)
            TextField("Device ID (64 hex chars)", text: $addNodeId)
                .font(.system(.caption, design: .monospaced))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            TextField("Address (optional, ip:port)", text: $addAddress)
                .font(.system(.caption, design: .monospaced))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            TextField("Name (optional)", text: $addName)
            Button("Send pairing request", action: addTapped).disabled(busy)
            if let note = notes["__add"] {
                Text(note).font(.footnote)
            }
        }
    }

    // MARK: - Actions (worker rounds, main commits)

    private func syncAllTapped() {
        busy = true
        banner = nil
        workers.async { [core = self.core, sync = self.sync] in
            let note: String
            do {
                sync.flushDiscovery()
                let lines = try core.syncAllNow()
                if lines.isEmpty {
                    note = "done"
                } else {
                    note = lines.joined(separator: "\n")
                }
            } catch {
                self.mainFail(error)
                return
            }
            DispatchQueue.main.async {
                self.banner = note
                self.pullState()
            }
        }
    }

    private func syncOneTapped(_ peer: SyncPeer) {
        busy = true
        banner = nil
        workers.async { [core = self.core, sync = self.sync] in
            let note: String
            do {
                sync.flushDiscovery()
                note = try core.syncNow(nodeId: peer.nodeId)
            } catch {
                note = "sync failed: \(self.userNote(for: error))"
            }
            DispatchQueue.main.async {
                self.notes[peer.nodeId] = note
                self.pullState()
            }
        }
    }

    private func removeTapped(_ peer: SyncPeer) {
        busy = true
        banner = nil
        workers.async { [core = self.core] in
            do {
                _ = try core.setTrust(nodeId: peer.nodeId, accept: false)
            } catch {
                self.mainFail(error)
                return
            }
            self.mainPull()
        }
    }

    private func cancelTapped(_ peer: SyncPeer) {
        busy = true
        banner = nil
        workers.async { [core = self.core] in
            do {
                try core.cancelOutgoing(nodeId: peer.nodeId)
                DispatchQueue.main.async {
                    self.notes[peer.nodeId] = nil
                    self.pullState()
                }
            } catch {
                self.mainFail(error)
            }
        }
    }

    /// Android `acceptPeer` parity: trust, then an immediate round so
    /// both sides converge without a second tap. A post-trust dial
    /// failure is the usual "they haven't accepted us yet" case, so
    /// it reads as waiting — not as an error.
    private func acceptTapped(_ peer: SyncPeer) {
        busy = true
        banner = nil
        workers.async { [core = self.core, sync = self.sync] in
            let trustMessage: String
            do {
                trustMessage = try core.setTrust(nodeId: peer.nodeId, accept: true)
            } catch {
                self.mainFail(error)
                return
            }
            let note: String
            do {
                sync.flushDiscovery()
                note = try core.syncNow(nodeId: peer.nodeId)
            } catch {
                note = trustMessage + "; " + self.waitingNote(for: error, peer: peer)
            }
            DispatchQueue.main.async {
                self.notes[peer.nodeId] = note
                self.pullState()
            }
        }
    }

    private func requestTapped(_ peer: SyncPeer) {
        requestPeer(nodeId: peer.nodeId, address: peer.dialTarget, name: peer.displayName, key: peer.nodeId)
    }

    private func addTapped() {
        guard isValidNodeId(addNodeId) else {
            notes["__add"] = nodeIdHint
            return
        }
        requestPeer(
            nodeId: normalizeNodeId(addNodeId),
            address: addAddress.trimmingCharacters(in: .whitespacesAndNewlines),
            name: addName.trimmingCharacters(in: .whitespacesAndNewlines),
            key: "__add"
        )
    }

    /// Manual pairing (`sync_add` parity): park the row and dial once.
    /// A mutual round means both sides already consented, so promote
    /// to trusted like Android does on the `"synced"` prefix.
    private func requestPeer(nodeId: String, address: String, name: String, key: String) {
        busy = true
        banner = nil
        workers.async { [core = self.core, sync = self.sync] in
            let note: String
            do {
                sync.flushDiscovery()
                let message = try core.addPeer(nodeId: nodeId, address: address, name: name)
                if message.hasPrefix("synced") {
                    do {
                        note = try core.setTrust(nodeId: nodeId, accept: true)
                    } catch {
                        note = message
                    }
                } else {
                    note = message
                }
            } catch {
                note = self.userNote(for: error)
            }
            DispatchQueue.main.async {
                self.notes[key] = note
                self.pullState()
            }
        }
    }

    /// A quiet poll leaves the buttons enabled.
    private func pullState(quiet: Bool = false) {
        if !quiet { busy = true }
        workers.async { [core = self.core] in
            let nextStatus = try? core.syncStatus()
            let nextPeers = try? core.syncPeers()
            DispatchQueue.main.async {
                self.status = nextStatus
                if let nextPeers { self.peers = nextPeers }
                if !quiet { self.busy = false }
            }
        }
    }

    private func mainFail(_ error: Error) {
        DispatchQueue.main.async {
            self.banner = self.userNote(for: error)
            self.busy = false
        }
    }

    private func mainPull() {
        DispatchQueue.main.async {
            self.pullState()
        }
    }

    private func waitingNote(for error: Error, peer: SyncPeer) -> String {
        if let sync = error as? SyncError {
            if case .coreError(let message) = sync {
                let verdict = SyncVerdict.classify(error: message)
                if verdict == .pairingRequestSent {
                    return "waiting for \(peer.displayName) — accept on that device"
                }
                return verdict.note
            }
        }
        return userNote(for: error)
    }

    private func userNote(for error: Error) -> String {
        if let sync = error as? SyncError {
            switch sync {
            case .unavailable(let symbol):
                return "sync unavailable on iOS yet (missing bridge: \(symbol))"
            case .coreError(let message):
                return SyncVerdict.classify(error: message).note
            case .badReply(let message):
                return message
            }
        }
        return error.localizedDescription
    }
}
