import Combine
import Darwin
import Foundation

// MARK: - Service identity (mirrors core/src/net.rs)

/// mDNS service type for `NetService` (core `MDNS_SERVICE` is
/// `"_mywhisper._tcp.local."`; `NetService` wants it without `.local`).
let syncServiceType = "_mywhisper._tcp."

/// TXT record keys written by `net::start_mdns`.
let syncTxtNodeKey = "node"
let syncTxtNameKey = "name"

// MARK: - Errors

enum SyncError: LocalizedError, Equatable {
    /// Core round trip is unwired: names the missing bridge symbol.
    case unavailable(String)
    case coreError(String)
    case badReply(String)

    var errorDescription: String? {
        switch self {
        case .unavailable(let symbol): return "Sync unavailable (missing bridge: \(symbol))."
        case .coreError(let message), .badReply(let message): return message
        }
    }
}

// MARK: - Peer model (mirrors sync_peers_json rows)

/// One row of `sync_ctl::sync_peers_json`: a stored contact annotated
/// with live discovery info, or a discovered-but-unknown candidate.
struct SyncPeer: Equatable {
    var nodeId: String
    var name: String
    var addresses: [String]
    var trusted: Bool
    var pending: Bool
    var outgoing: Bool
    var introducer: Bool
    var lastSeen: Int64
    var lastSync: Int64
    var discovered: Bool
    var discoveredName: String
    var discoveredAddrs: [String]

    init(dict: [String: Any]) {
        nodeId = dict["nodeId"] as? String ?? ""
        name = dict["name"] as? String ?? ""
        addresses = dict["addresses"] as? [String] ?? []
        trusted = dict["trusted"] as? Bool ?? false
        pending = dict["pending"] as? Bool ?? false
        outgoing = dict["outgoing"] as? Bool ?? false
        introducer = dict["introducer"] as? Bool ?? false
        lastSeen = (dict["lastSeen"] as? NSNumber)?.int64Value ?? 0
        lastSync = (dict["lastSync"] as? NSNumber)?.int64Value ?? 0
        discovered = dict["discovered"] as? Bool ?? false
        discoveredName = dict["discoveredName"] as? String ?? ""
        discoveredAddrs = dict["discoveredAddrs"] as? [String] ?? []
    }

    /// Display name with core `short_id` fallback (`first8…last4`).
    var displayName: String {
        if !name.isEmpty { return name }
        return SyncPeer.shortId(nodeId)
    }

    static func shortId(_ nodeId: String) -> String {
        if nodeId.count > 12 {
            let head = nodeId.prefix(8)
            let tail = nodeId.suffix(4)
            return "\(head)…\(tail)"
        }
        return nodeId
    }

    /// First live dial target, preferring fresh discovery observations
    /// over stored addresses (mirrors `sync_peer_now` ordering).
    var dialTarget: String {
        if let addr = discoveredAddrs.first { return addr }
        return addresses.first ?? ""
    }
}

// MARK: - Sections (mirrors Android Devices screen split)

/// Trusted, incoming, outgoing and nearby sections for Devices.
struct SyncSections {
    var trusted: [SyncPeer]
    var requests: [SyncPeer]
    var waiting: [SyncPeer]
    var nearby: [SyncPeer]

    /// Incoming requests take precedence when both devices have sent a request.
    static func split(_ peers: [SyncPeer]) -> SyncSections {
        SyncSections(
            trusted: peers.filter { $0.trusted },
            requests: peers.filter { !$0.trusted && $0.pending },
            waiting: peers.filter { !$0.trusted && !$0.pending && $0.outgoing },
            nearby: peers.filter { !$0.trusted && !$0.pending && !$0.outgoing && $0.discovered }
        )
    }
}

// MARK: - Node-ID validation (mirrors sync_add gate)

/// Trimmed, lowercased pairing ID as `sync_add` normalizes it.
func normalizeNodeId(_ raw: String) -> String {
    raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
}

/// Full 64-hex-char device ID. Error text matches the core gate so the
/// UI can show it verbatim.
func isValidNodeId(_ raw: String) -> Bool {
    let id = normalizeNodeId(raw)
    return id.utf8.count == 64 && id.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
}

let nodeIdHint = "enter the other device's full 64-character hexadecimal ID"

// MARK: - Verdict mapping (mirrors net.rs responder verdicts)

/// User-facing reading of a core sync error.
///
/// The remote `"not trusted: request recorded, …"` verdict IS the
/// delivered pairing request (the responder recorded us as pending
/// before refusing — `net.rs` send path). The *local* pre-dial
/// `"peer is not trusted"` (`sync_ctl.rs` gate) sent nothing and must
/// NOT read as a delivered request — it stays `.rejected`. Only the
/// `"request recorded"` marker proves delivery.
enum SyncVerdict: Equatable {
    /// Pairing request delivered; they accept on the other device.
    case pairingRequestSent
    /// Peer is revoked: refused before any contact (pre-dial gate).
    case revoked
    case syncDisabled
    case syncNotRunning
    /// Peer unreachable: stored address stale / device offline.
    case offline(display: String)
    case rejected(String)
    case ok(String)

    static func classify(error: String) -> SyncVerdict {
        if error.contains("request recorded") { return .pairingRequestSent }
        if error.contains("revoked") { return .revoked }
        if error.contains("sync is disabled") { return .syncDisabled }
        if error.contains("sync is not running") { return .syncNotRunning }
        if error.contains("is the device online") { return .offline(display: error) }
        return .rejected(error)
    }

    /// One-line UI note for a verdict.
    var note: String {
        switch self {
        case .pairingRequestSent:
            return "pairing request sent — accept it on the other device, then sync"
        case .revoked:
            return "peer revoked — refused"
        case .syncDisabled:
            return "sync is disabled in settings"
        case .syncNotRunning:
            return "sync is not running"
        case .offline(let display):
            return display
        case .rejected(let message):
            return message
        case .ok(let message):
            return message
        }
    }
}

// MARK: - Status (mirrors sync_status_json)

struct SyncStatus: Equatable {
    var running: Bool
    var nodeId: String
    var port: Int
    var lanIp: String
    var reports: [String]

    var listening: Bool { running && (1...65_535).contains(port) }

    init(dict: [String: Any]) {
        running = dict["running"] as? Bool ?? false
        nodeId = dict["nodeId"] as? String ?? ""
        port = (dict["port"] as? NSNumber)?.intValue ?? 0
        lanIp = dict["lanIp"] as? String ?? ""
        reports = dict["reports"] as? [String] ?? []
    }
}

// MARK: - Core abstraction (bridge seam)

/// Core round trips. Start, stop and discovery updates share the lifecycle worker.
protocol SyncCore {
    func syncStatus() throws -> SyncStatus
    func syncPeers() throws -> [SyncPeer]
    func setTrust(nodeId: String, accept: Bool) throws -> String
    func cancelOutgoing(nodeId: String) throws
    func addPeer(nodeId: String, address: String, name: String) throws -> String
    func syncNow(nodeId: String) throws -> String
    func syncAllNow() throws -> [String]
    func startSync() throws -> String
    func stopSync()
    func updateDiscovery(_ peers: [DiscoveredPeer]) throws
    /// Device display name (Android `displayName` parity: "" on failure).
    func displayName() -> String
}

/// The live adapter over the core's sync controls (`CoreBridge` sync calls).
final class BridgeSyncCore: SyncCore {
    private func mapped<T>(_ body: () throws -> T) throws -> T {
        do {
            return try body()
        } catch let error as CoreError {
            throw SyncError.coreError(error.message)
        }
    }

    func syncStatus() throws -> SyncStatus { try mapped { SyncStatus(dict: try CoreBridge.syncStatus()) } }
    func syncPeers() throws -> [SyncPeer] { try mapped { try CoreBridge.syncPeers().map(SyncPeer.init(dict:)) } }
    func setTrust(nodeId: String, accept: Bool) throws -> String { try mapped { try CoreBridge.syncTrust(nodeId: nodeId, accept: accept) } }
    func cancelOutgoing(nodeId: String) throws {
        try mapped { try CoreBridge.syncCancelOutgoing(nodeId: nodeId) }
    }
    func addPeer(nodeId: String, address: String, name: String) throws -> String {
        try mapped { try CoreBridge.syncAdd(nodeId: nodeId, address: address, name: name) }
    }
    func syncNow(nodeId: String) throws -> String { try mapped { try CoreBridge.syncNow(nodeId: nodeId) } }
    func syncAllNow() throws -> [String] { try mapped { try CoreBridge.syncAllNow() } }
    func startSync() throws -> String { try mapped { try CoreBridge.syncStart() } }
    func stopSync() { CoreBridge.syncStop() }
    func updateDiscovery(_ peers: [DiscoveredPeer]) throws {
        let json = String(decoding: try JSONEncoder().encode(peers), as: UTF8.self)
        try mapped { try CoreBridge.syncUpdateDiscovery(json: json) }
    }
    func displayName() -> String { (try? CoreBridge.displayName()) ?? "" }
}

/// Placeholder while the iOS bridge has no sync FFI. Every mutating
/// call names the missing symbol so QA/logs point at the bridge gap,
/// not at the UI.
final class UnavailableSyncCore: SyncCore {
    func syncStatus() throws -> SyncStatus {
        throw SyncError.unavailable("mywhisper_sync_status")
    }

    func syncPeers() throws -> [SyncPeer] {
        throw SyncError.unavailable("mywhisper_sync_peers")
    }

    func setTrust(nodeId _: String, accept _: Bool) throws -> String {
        throw SyncError.unavailable("mywhisper_sync_trust")
    }

    func cancelOutgoing(nodeId _: String) throws {
        throw SyncError.unavailable("mywhisper_sync_cancel_outgoing")
    }

    func addPeer(nodeId _: String, address _: String, name _: String) throws -> String {
        throw SyncError.unavailable("mywhisper_sync_add")
    }

    func syncNow(nodeId _: String) throws -> String {
        throw SyncError.unavailable("mywhisper_sync_now")
    }

    func syncAllNow() throws -> [String] {
        throw SyncError.unavailable("mywhisper_sync_all_now")
    }

    func startSync() throws -> String {
        throw SyncError.unavailable("mywhisper_sync_start")
    }

    func stopSync() {}

    func updateDiscovery(_ peers: [DiscoveredPeer]) throws {
        throw SyncError.unavailable("mywhisper_sync_update_discovery")
    }

    func displayName() -> String {
        return ""
    }
}

// MARK: - LAN discovery (foreground only)

/// A live `_mywhisper._tcp.` observation: node id + name from the TXT
/// record, dial targets resolved from the service addresses.
struct DiscoveredPeer: Equatable, Encodable {
    var nodeId: String
    var name: String
    var addresses: [String]
}

/// Browses `_mywhisper._tcp.` via `NetServiceBrowser` and resolves TXT
/// `node`/`name` records (the same records `net::start_mdns` writes,
/// so desktop and phone find each other).
///
/// AppFlow owns the foreground lifetime. Devices observes the same results that
/// the coordinator passes to the core.
final class SyncDiscovery: NSObject {
    var discovered: [String: DiscoveredPeer] {
        var peers: [String: DiscoveredPeer] = [:]
        for observation in observations.sorted(by: { $0.key < $1.key }).map(\.value)
            where observation.nodeId != ownNodeId {
            if var peer = peers[observation.nodeId] {
                let newAddresses = observation.addresses.filter { !peer.addresses.contains($0) }
                peer.addresses.append(contentsOf: newAddresses)
                peers[peer.nodeId] = peer
            } else {
                peers[observation.nodeId] = observation
            }
        }
        return peers
    }
    /// Last advertise failure, if any. Surfaced so the UI can report it.
    private(set) var publishError: String?
    /// Own node id: resolved self-observations are dropped, mirroring
    /// the core (`net.rs` skips its own id in browse results).
    var ownNodeId: String = ""
    var onChange: (() -> Void)?

    private var browser: NetServiceBrowser?
    private var resolving: [String: NetService] = [:]
    private var observations: [String: DiscoveredPeer] = [:]
    private var ownService: NetService?
    private var published: (nodeId: String, name: String, port: Int32)?

    /// Merge store peers with live LAN observations. Discovered-but-
    /// unknown nodes become pairing candidates (mirrors
    /// `sync_peers_json`); fresh discovery addresses are prepended to
    /// known rows so dials prefer live observations.
    static func mergedRows(storePeers: [SyncPeer], discovered: [String: DiscoveredPeer]) -> [SyncPeer] {
        var rows = storePeers.map { peer -> SyncPeer in
            var row = peer
            if let live = discovered[peer.nodeId], !live.addresses.isEmpty {
                var addrs = live.addresses
                for addr in row.discoveredAddrs where !addrs.contains(addr) {
                    addrs.append(addr)
                }
                row.discovered = true
                row.discoveredAddrs = addrs
                if row.discoveredName.isEmpty { row.discoveredName = live.name }
            }
            return row
        }
        for live in discovered.values where !rows.contains(where: { $0.nodeId == live.nodeId }) {
            var row = SyncPeer(dict: [:])
            row.nodeId = live.nodeId
            row.name = live.name
            row.discovered = true
            row.discoveredName = live.name
            row.discoveredAddrs = live.addresses
            rows.append(row)
        }
        return rows.sorted { $0.displayName.lowercased() < $1.displayName.lowercased() }
    }

    func startBrowsing() {
        guard browser == nil else { return }
        let browser = NetServiceBrowser()
        browser.delegate = self
        self.browser = browser
        browser.searchForServices(ofType: syncServiceType, inDomain: "")
    }

    func stopBrowsing() {
        let browser = self.browser
        self.browser = nil
        browser?.stop()
        let resolvers = resolving.values
        resolving.removeAll()
        for service in resolvers { service.stop() }
        observations.removeAll()
        unpublish()
    }

    /// Publish the listener using the same short instance name and TXT keys as Rust.
    func publish(nodeId: String, name: String, port: Int32) {
        if let current = published, current.nodeId == nodeId, current.name == name, current.port == port {
            return
        }
        unpublish()
        let instance = String(nodeId.prefix(8))
        let service = NetService(domain: "", type: syncServiceType, name: instance, port: port)
        service.delegate = self
        ownService = service
        let txt: [String: Data] = [
            syncTxtNodeKey: Data(nodeId.utf8),
            syncTxtNameKey: Data(name.utf8)
        ]
        published = (nodeId: nodeId, name: name, port: port)
        service.setTXTRecord(NetService.data(fromTXTRecord: txt))
        service.publish()
    }

    func unpublish() {
        let service = ownService
        ownService = nil
        published = nil
        publishError = nil
        service?.stop()
    }

    /// NetService delegate callbacks can arrive off the main queue;
    /// all state below is read on main, so hop first.
    private func onMain(_ body: @escaping () -> Void) {
        if Thread.isMainThread {
            body()
        } else {
            DispatchQueue.main.async(execute: body)
        }
    }

    private func key(for service: NetService) -> String {
        "\(service.name).\(service.type)\(service.domain)"
    }
}

extension SyncDiscovery: NetServiceBrowserDelegate {
    func netServiceBrowser(
        _ browser: NetServiceBrowser,
        didFind service: NetService,
        moreComing _: Bool
    ) {
        onMain { [weak self] in
            guard let self, self.browser === browser else { return }
            let key = self.key(for: service)
            self.resolving[key]?.stop()
            self.resolving[key] = service
            service.delegate = self
            service.resolve(withTimeout: 5)
        }
    }

    func netServiceBrowser(
        _ browser: NetServiceBrowser,
        didRemove service: NetService,
        moreComing _: Bool
    ) {
        onMain { [weak self] in
            guard let self, self.browser === browser else { return }
            let key = self.key(for: service)
            self.resolving.removeValue(forKey: key)?.stop()
            if self.observations.removeValue(forKey: key) != nil { self.onChange?() }
        }
    }
}

extension SyncDiscovery: NetServiceDelegate {
    func netServiceDidResolveAddress(_ sender: NetService) {
        onMain { [weak self] in
            guard let self else { return }
            let key = self.key(for: sender)
            guard self.resolving[key] === sender else { return }
            self.resolving.removeValue(forKey: key)
            guard let txt = sender.txtRecordData() else { return }
            let record = NetService.dictionary(fromTXTRecord: txt)
            guard let nodeData = record[syncTxtNodeKey],
                  let rawNodeId = String(data: nodeData, encoding: .utf8),
                  isValidNodeId(rawNodeId) else { return }
            let nodeId = normalizeNodeId(rawNodeId)
            guard nodeId != self.ownNodeId else { return }
            let name = record[syncTxtNameKey].flatMap { String(data: $0, encoding: .utf8) } ?? ""
            let addresses = Set((sender.addresses ?? []).compactMap {
                SyncDiscovery.sockAddrDescription($0, port: sender.port)
            }).sorted()
            guard !addresses.isEmpty else { return }
            self.observations[key] = DiscoveredPeer(nodeId: nodeId, name: name, addresses: addresses)
            self.onChange?()
        }
    }

    func netService(_ sender: NetService, didNotResolve _: [String: NSNumber]) {
        onMain { [weak self] in
            guard let self else { return }
            let key = self.key(for: sender)
            if self.resolving[key] === sender { self.resolving.removeValue(forKey: key) }
        }
    }

    func netService(_ sender: NetService, didNotPublish errorDict: [String: NSNumber]) {
        onMain { [weak self] in
            guard let strong = self, strong.ownService === sender else { return }
            let code = errorDict["NSNetServicesErrorCode"]
            if let code = code {
                strong.publishError = "advertise failed (code \(code.intValue))"
            } else {
                strong.publishError = "advertise failed"
            }
            strong.onChange?()
        }
    }

    /// Rust's sync listener binds IPv4. Keep the full resolved endpoint.
    static func sockAddrDescription(_ data: Data, port: Int) -> String? {
        guard (1...65_535).contains(port), data.count >= MemoryLayout<sockaddr_in>.size else { return nil }
        var address = sockaddr_in()
        _ = withUnsafeMutableBytes(of: &address) { data.copyBytes(to: $0) }
        guard address.sin_family == sa_family_t(AF_INET) else { return nil }
        var host = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
        guard inet_ntop(AF_INET, &address.sin_addr, &host, socklen_t(host.count)) != nil else { return nil }
        return "\(String(cString: host)):\(port)"
    }
}

/// Owns the listener and Bonjour for the application's foreground session.
final class ForegroundSync: ObservableObject {
    private struct Configuration: Equatable {
        let name: String
        let port: Int
    }

    let discovery = SyncDiscovery()
    let core: SyncCore
    @Published private(set) var status: SyncStatus?
    @Published private(set) var error: String?
    @Published private(set) var transitioning = false

    private let worker = DispatchQueue(label: "foreground-sync", qos: .utility)
    private var foreground = false
    private var enabled = false
    private var pausedByUser = false
    private var advertise = true
    private var configuration = Configuration(name: "", port: 42973)
    private var requested: Configuration?
    private var generation = 0
    private var displayName = ""

    init(core: SyncCore = BridgeSyncCore()) {
        self.core = core
        discovery.onChange = { [weak self] in
            guard let self else { return }
            self.objectWillChange.send()
            self.sendDiscovery()
        }
    }

    func configure(_ settings: [String: Any]) {
        let sync = settings["sync"] as? [String: Any] ?? [:]
        let wasEnabled = enabled
        enabled = sync["enabled"] as? Bool ?? false
        if enabled && !wasEnabled { pausedByUser = false }
        advertise = sync["advertise"] as? Bool ?? true
        configuration = Configuration(
            name: sync["device_name"] as? String ?? "",
            port: (sync["listen_port"] as? NSNumber)?.intValue ?? 42973
        )
        reconcile()
    }

    func setForeground(_ foreground: Bool) {
        self.foreground = foreground
        reconcile()
    }

    func start() {
        if error != nil { requested = nil }
        pausedByUser = false
        reconcile()
    }

    func stop() {
        pausedByUser = true
        reconcile()
    }

    /// Wait for queued observations before a user-initiated dial on a separate worker.
    func flushDiscovery() {
        worker.sync {}
    }

    private func reconcile() {
        let next = foreground && enabled && !pausedByUser ? configuration : nil
        guard requested != next else {
            applyAdvertise()
            return
        }

        requested = next
        generation += 1
        let revision = generation
        status = nil
        error = nil
        transitioning = true
        if next == nil {
            discovery.stopBrowsing()
        } else {
            discovery.unpublish()
        }

        worker.async { [weak self] in
            guard let self else { return }
            let result: Result<SyncStatus?, Error>
            var name = ""
            if next != nil {
                result = Result {
                    _ = try self.core.startSync()
                    name = self.core.displayName()
                    return try self.core.syncStatus()
                }
                if case .failure = result { self.core.stopSync() }
            } else {
                self.core.stopSync()
                result = .success(nil)
            }
            DispatchQueue.main.async {
                guard self.generation == revision else { return }
                self.transitioning = false
                switch result {
                case .success(let status):
                    self.status = status
                    self.displayName = name
                    if let status, status.running {
                        self.discovery.ownNodeId = status.nodeId
                        self.discovery.startBrowsing()
                        self.applyAdvertise()
                        self.sendDiscovery()
                    }
                case .failure(let error):
                    self.discovery.stopBrowsing()
                    self.error = CoreError.displayMessage(for: error)
                }
            }
        }
    }

    private func applyAdvertise() {
        guard advertise, let status, status.listening, !status.nodeId.isEmpty else {
            discovery.unpublish()
            return
        }
        discovery.publish(nodeId: status.nodeId, name: displayName, port: Int32(status.port))
    }

    private func sendDiscovery() {
        guard status?.running == true else { return }
        let peers = discovery.discovered.values.sorted(by: { $0.nodeId < $1.nodeId })
        worker.async { [weak self] in
            guard let self else { return }
            do {
                try self.core.updateDiscovery(peers)
            } catch {
                // A resume or settings change can replace the manager while this update is queued.
                NSLog("MyWhisper discovery update failed: %@", String(describing: error))
            }
        }
    }
}
