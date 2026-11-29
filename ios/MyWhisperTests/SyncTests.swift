import Darwin
import XCTest
@testable import MyWhisper

/// T8 sync tests: trust-gate fakes, verdict mapping, peer sections.
/// Pure XCTest — no core FFI, no `NetService`, no I/O. The core net
/// loopback is covered by `cargo test` (`core/src/net.rs`); these
/// tests pin the iOS-side model, gates, and user-facing verdicts so a
/// bridge or UI change that alters pairing semantics fails loudly.
///
/// Fake model: `FakeSyncCore` replays the responder verdicts from
/// `net.rs` (trust gate, revoked refusal, `"not trusted"` pairing
/// handshake) so the trust → sync → revoke sequence is asserted
/// without a second device.
final class SyncTests: XCTestCase {
    // MARK: - Fake

    /// Replays core gates: disabled sync refuses, revoked/untrusted
    /// peers refuse, unknown manual IDs refuse (mirrors
    /// `require_dial_authorized` + `sync_add`). `addPeer` mirrors the
    /// real `Ok` shapes — a delivered pairing request and the parked
    /// no-address row are successes, never throws.
    final class FakeSyncCore: SyncCore {
        var syncEnabled = true
        var running = true
        var listenOnStart = true
        var starts = 0
        var stops = 0
        var revoked: Set<String> = []
        var trusted: Set<String> = []
        var pending: Set<String> = []
        var outgoing: Set<String> = []

        func syncStatus() throws -> SyncStatus {
            SyncStatus(dict: [
                "running": running,
                "nodeId": String(repeating: "a", count: 64),
                "port": 17499,
                "lanIp": "192.168.1.2",
                "reports": ["listening on port 17499"]
            ])
        }

        func syncPeers() throws -> [SyncPeer] {
            var rows: [[String: Any]] = []
            for id in trusted {
                rows.append(["nodeId": id, "name": "peer", "trusted": true, "pending": false, "discovered": true])
            }
            for id in pending.subtracting(outgoing) {
                rows.append(["nodeId": id, "name": "", "trusted": false, "pending": true, "discovered": true])
            }
            for id in outgoing {
                rows.append(["nodeId": id, "name": "", "outgoing": true, "pending": pending.contains(id)])
            }
            return rows.map(SyncPeer.init(dict:))
        }

        func setTrust(nodeId: String, accept: Bool) throws -> String {
            if accept {
                pending.remove(nodeId)
                outgoing.remove(nodeId)
                trusted.insert(nodeId)
                return "trusted; syncing now"
            }
            trusted.remove(nodeId)
            outgoing.remove(nodeId)
            pending.remove(nodeId)
            return "rejected"
        }

        func cancelOutgoing(nodeId: String) throws {
            guard !trusted.contains(nodeId), !pending.contains(nodeId), outgoing.remove(nodeId) != nil else {
                throw SyncError.coreError("no outgoing request to withdraw")
            }
        }

        func addPeer(nodeId: String, address: String, name: String) throws -> String {
            guard isValidNodeId(nodeId) else { throw SyncError.coreError(nodeIdHint) }
            let nid = normalizeNodeId(nodeId)
            if revoked.contains(nid) { throw SyncError.coreError("peer revoked") }
            if trusted.contains(nid) {
                return "synced \(name): 1 words in"
            }
            outgoing.insert(nid)
            if address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return "saved — syncs automatically once the device is discovered on the LAN"
            }
            return "pairing request sent — accept it on the other device, then sync"
        }

        func syncNow(nodeId: String) throws -> String {
            guard syncEnabled else { throw SyncError.coreError("sync is disabled in settings") }
            guard running else { throw SyncError.coreError("sync is not running") }
            if revoked.contains(nodeId) { throw SyncError.coreError("peer revoked") }
            guard trusted.contains(nodeId) else { throw SyncError.coreError("peer is not trusted") }
            return "synced peer: 3 words, 1 snippets, 2 history in, 0 introduced"
        }

        func syncAllNow() throws -> [String] {
            guard running else { return ["sync is not running"] }
            return trusted.sorted().map { "synced \($0.prefix(8)): ok" }
        }

        func startSync() throws -> String {
            starts += 1
            running = listenOnStart
            return "sync on (port 17499)"
        }

        func stopSync() {
            stops += 1
            running = false
        }

        func updateDiscovery(_ peers: [DiscoveredPeer]) throws {}

        func displayName() -> String {
            return "test-phone"
        }
    }

    // MARK: - Node-ID gate (mirrors sync_add)

    func testNodeIdValidation() {
        let good = String(repeating: "ab", count: 32)
        XCTAssertTrue(isValidNodeId(good))
        XCTAssertTrue(isValidNodeId("  " + good.uppercased() + "\n"))
        XCTAssertFalse(isValidNodeId("abc"))
        XCTAssertFalse(isValidNodeId(String(repeating: "z", count: 64)))
        XCTAssertFalse(isValidNodeId(String(repeating: "a", count: 63)))
        XCTAssertFalse(isValidNodeId(""))
        XCTAssertEqual(normalizeNodeId("  AB12 \n"), "ab12")
    }

    // MARK: - Peer model + sections

    func testShortIdFallback() {
        let long = String(repeating: "a", count: 64)
        XCTAssertEqual(SyncPeer.shortId(long), "aaaaaaaa…aaaa")
        XCTAssertEqual(SyncPeer.shortId("abc"), "abc")
        let named = SyncPeer(dict: ["nodeId": long, "name": "desk"])
        XCTAssertEqual(named.displayName, "desk")
        let unnamed = SyncPeer(dict: ["nodeId": long, "name": ""])
        XCTAssertEqual(unnamed.displayName, "aaaaaaaa…aaaa")
    }

    func testSectionsSplit() {
        let peers = [
            SyncPeer(dict: ["nodeId": "t", "trusted": true, "pending": false, "discovered": true]),
            SyncPeer(dict: ["nodeId": "r", "trusted": false, "pending": true, "outgoing": true, "discovered": true]),
            SyncPeer(dict: ["nodeId": "w", "trusted": false, "pending": false, "outgoing": true, "discovered": true]),
            SyncPeer(dict: ["nodeId": "n", "trusted": false, "pending": false, "discovered": true]),
            SyncPeer(dict: ["nodeId": "s", "trusted": false, "pending": false, "discovered": false])
        ]
        let sections = SyncSections.split(peers)
        XCTAssertEqual(sections.trusted.map { $0.nodeId }, ["t"])
        XCTAssertEqual(sections.requests.map { $0.nodeId }, ["r"])
        XCTAssertEqual(sections.waiting.map { $0.nodeId }, ["w"])
        XCTAssertEqual(sections.nearby.map { $0.nodeId }, ["n"])
    }

    func testDialTargetPrefersDiscovered() {
        let peer = SyncPeer(dict: [
            "nodeId": "x", "addresses": ["10.0.0.1:1"],
            "discovered": true, "discoveredAddrs": ["192.168.1.9:17499"]
        ])
        XCTAssertEqual(peer.dialTarget, "192.168.1.9:17499")
        let stored = SyncPeer(dict: ["nodeId": "y", "addresses": ["10.0.0.2:2"], "discovered": false])
        XCTAssertEqual(stored.dialTarget, "10.0.0.2:2")
        XCTAssertEqual(SyncPeer(dict: ["nodeId": "z"]).dialTarget, "")
    }

    // MARK: - Verdict mapping (mirrors net.rs responder verdicts)

    func testVerdictMapping() {
        // Remote verdict: the responder recorded us before refusing —
        // the request WAS delivered.
        XCTAssertEqual(
            SyncVerdict.classify(error: "not trusted: request recorded, ask them to accept"),
            .pairingRequestSent
        )
        // Local pre-dial gate: nothing was sent — stays rejected.
        XCTAssertEqual(
            SyncVerdict.classify(error: "peer is not trusted"),
            .rejected("peer is not trusted")
        )
        XCTAssertEqual(
            SyncVerdict.classify(error: "peer not trusted"),
            .rejected("peer not trusted")
        )
        XCTAssertEqual(SyncVerdict.classify(error: "peer revoked"), .revoked)
        XCTAssertEqual(SyncVerdict.classify(error: "sync is disabled in settings"), .syncDisabled)
        XCTAssertEqual(SyncVerdict.classify(error: "sync is not running"), .syncNotRunning)
        XCTAssertEqual(
            SyncVerdict.classify(error: "desk: rejected — is the device online with sync running?").note.contains("online"),
            true
        )
        // The pairing verdict is guidance, not a failure.
        XCTAssertTrue(SyncVerdict.pairingRequestSent.note.contains("accept it on the other device"))
    }

    // MARK: - Trust gate via fake (pair → trust → sync)

    func testPairTrustSyncFlow() throws {
        let core = FakeSyncCore()
        let nid = String(repeating: "b", count: 64)

        // Manual add delivers the pairing request: an Ok carrying the
        // remote's verdict (mirrors sync_add — never a throw).
        let sent = try core.addPeer(nodeId: nid, address: "192.168.1.9:17499", name: "phone")
        XCTAssertEqual(sent, "pairing request sent — accept it on the other device, then sync")
        XCTAssertTrue(core.outgoing.contains(nid))
        XCTAssertFalse(core.pending.contains(nid))

        // They accept on the other side; our trust promotes the row.
        XCTAssertEqual(try core.setTrust(nodeId: nid, accept: true), "trusted; syncing now")
        let sections = SyncSections.split(try core.syncPeers())
        XCTAssertEqual(sections.trusted.map { $0.nodeId }, [nid])
        XCTAssertTrue(sections.requests.isEmpty)

        // Trusted round syncs words/snippets/history.
        let report = try core.syncNow(nodeId: nid)
        XCTAssertTrue(report.contains("words"))
        XCTAssertTrue(report.contains("history"))
        XCTAssertTrue(try core.syncAllNow().first?.contains("ok") ?? false)
    }

    func testAddWithoutAddressParksRow() throws {
        let core = FakeSyncCore()
        let nid = String(repeating: "b", count: 64)
        let saved = try core.addPeer(nodeId: nid, address: "  ", name: "phone")
        XCTAssertEqual(saved, "saved — syncs automatically once the device is discovered on the LAN")
        XCTAssertTrue(core.outgoing.contains(nid))
        XCTAssertFalse(core.pending.contains(nid))
        let sections = SyncSections.split(try core.syncPeers())
        XCTAssertTrue(sections.requests.isEmpty)
        XCTAssertEqual(sections.waiting.map { $0.nodeId }, [nid])
    }

    func testRevokedPeerRefused() throws {
        let core = FakeSyncCore()
        let nid = String(repeating: "c", count: 64)
        core.revoked.insert(nid)

        // Pre-dial gate: refused before any payload moves.
        do {
            _ = try core.addPeer(nodeId: nid, address: "192.168.1.9:17499", name: "old")
            XCTFail("revoked peer must be refused")
        } catch let error as SyncError {
            XCTAssertEqual(SyncVerdict.classify(error: verdictText(error)), .revoked)
        }
        do {
            _ = try core.syncNow(nodeId: nid)
            XCTFail("revoked peer must be refused")
        } catch let error as SyncError {
            XCTAssertEqual(SyncVerdict.classify(error: verdictText(error)), .revoked)
        }
        XCTAssertTrue(core.pending.isEmpty)
        XCTAssertTrue(core.trusted.isEmpty)
    }

    func testUntrustedSyncRefusedLocally() throws {
        let core = FakeSyncCore()
        let nid = String(repeating: "d", count: 64)
        do {
            _ = try core.syncNow(nodeId: nid)
            XCTFail("untrusted peer must be refused")
        } catch let error as SyncError {
            // Local gate sent nothing: rejected, NOT pairingRequestSent.
            XCTAssertEqual(SyncVerdict.classify(error: verdictText(error)), .rejected("peer is not trusted"))
        }
    }

    func testDisabledSyncRefusesFast() throws {
        let core = FakeSyncCore()
        core.syncEnabled = false
        let nid = String(repeating: "e", count: 64)
        core.trusted.insert(nid)
        do {
            _ = try core.syncNow(nodeId: nid)
            XCTFail("disabled sync must refuse")
        } catch let error as SyncError {
            XCTAssertEqual(SyncVerdict.classify(error: verdictText(error)), .syncDisabled)
        }
    }

    func testUnavailableCoreNamesBridgeSymbol() {
        let core = UnavailableSyncCore()
        assertUnavailable({ _ = try core.syncPeers() }, symbol: "mywhisper_sync_peers")
        assertUnavailable({ _ = try core.syncNow(nodeId: "x") }, symbol: "mywhisper_sync_now")
        assertUnavailable({ _ = try core.syncAllNow() }, symbol: "mywhisper_sync_all_now")
        assertUnavailable({ _ = try core.setTrust(nodeId: "x", accept: true) }, symbol: "mywhisper_sync_trust")
    }

    func testForegroundSyncRestartsForPortAndRespectsStop() {
        let core = FakeSyncCore()
        core.listenOnStart = false
        let sync = ForegroundSync(core: core)
        sync.configure(["sync": ["enabled": true, "listen_port": 42973, "advertise": true]])
        sync.flushDiscovery()
        XCTAssertEqual(core.starts, 0)

        sync.setForeground(true)
        sync.configure(["sync": ["enabled": true, "listen_port": 42973, "advertise": false]])
        sync.flushDiscovery()
        XCTAssertEqual(core.starts, 1)

        sync.configure(["sync": ["enabled": true, "listen_port": 42974, "advertise": false]])
        sync.flushDiscovery()
        XCTAssertEqual(core.starts, 2)

        sync.stop()
        sync.setForeground(false)
        sync.setForeground(true)
        sync.flushDiscovery()
        XCTAssertEqual(core.starts, 2)
        XCTAssertEqual(core.stops, 1)

        sync.start()
        sync.setForeground(false)
        sync.flushDiscovery()
        XCTAssertEqual(core.starts, 3)
        XCTAssertEqual(core.stops, 2)
    }

    func testOnlyAConfirmedPositivePortCanAdvertise() {
        XCTAssertFalse(SyncStatus(dict: ["running": false, "port": 42973]).listening)
        XCTAssertFalse(SyncStatus(dict: ["running": true, "port": 0]).listening)
        XCTAssertTrue(SyncStatus(dict: ["running": true, "port": 42973]).listening)
    }

    func testBonjourUsesFullIPv4Endpoint() {
        var ipv4 = sockaddr_in()
        ipv4.sin_family = sa_family_t(AF_INET)
        XCTAssertEqual(inet_pton(AF_INET, "192.168.2.23", &ipv4.sin_addr), 1)
        let bytes = withUnsafeBytes(of: &ipv4) { Data($0) }
        XCTAssertEqual(SyncDiscovery.sockAddrDescription(bytes, port: 42973), "192.168.2.23:42973")
        XCTAssertNil(SyncDiscovery.sockAddrDescription(bytes, port: 0))

        var ipv6 = sockaddr_in6()
        ipv6.sin6_family = sa_family_t(AF_INET6)
        XCTAssertNil(withUnsafeBytes(of: &ipv6) {
            SyncDiscovery.sockAddrDescription(Data($0), port: 42973)
        })
    }

    func testDiscoverySnapshotKeepsEveryAddress() throws {
        let peers = [DiscoveredPeer(
            nodeId: String(repeating: "a", count: 64),
            name: "peer",
            addresses: ["192.168.2.23:42973", "10.8.0.10:42973"]
        )]
        let data = try JSONEncoder().encode(peers)
        let rows = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        XCTAssertEqual(rows.first?["nodeId"] as? String, peers[0].nodeId)
        XCTAssertEqual(rows.first?["name"] as? String, peers[0].name)
        XCTAssertEqual(rows.first?["addresses"] as? [String], peers[0].addresses)
    }

    func testCancelWithdrawsOutgoingAndAllowsRetry() throws {
        let core = FakeSyncCore()
        let nodeId = String(repeating: "c", count: 64)
        _ = try core.addPeer(nodeId: nodeId, address: "", name: "peer")
        try core.cancelOutgoing(nodeId: nodeId)
        XCTAssertTrue(SyncSections.split(try core.syncPeers()).waiting.isEmpty)

        _ = try core.addPeer(nodeId: nodeId, address: "", name: "peer")
        XCTAssertEqual(SyncSections.split(try core.syncPeers()).waiting.map(\.nodeId), [nodeId])
        _ = try core.setTrust(nodeId: nodeId, accept: true)
        XCTAssertThrowsError(try core.cancelOutgoing(nodeId: nodeId))
        XCTAssertTrue(core.trusted.contains(nodeId))
    }

    // MARK: - Merge (mirrors sync_peers_json unknown candidates)

    func testMergedRows() {
        let stored = [SyncPeer(dict: ["nodeId": "k", "name": "known", "trusted": true, "discovered": false])]
        let live: [String: DiscoveredPeer] = [
            "k": DiscoveredPeer(nodeId: "k", name: "known", addresses: ["192.168.1.5:17499"]),
            "u": DiscoveredPeer(nodeId: String(repeating: "f", count: 64), name: "new", addresses: ["192.168.1.6:17499"])
        ]
        let rows = SyncDiscovery.mergedRows(storePeers: stored, discovered: live)
        XCTAssertEqual(rows.count, 2)
        let known = rows.first { $0.nodeId == "k" }
        XCTAssertEqual(known?.discovered, true)
        XCTAssertEqual(known?.dialTarget, "192.168.1.5:17499")
        let unknown = rows.first { $0.nodeId == String(repeating: "f", count: 64) }
        XCTAssertEqual(unknown?.discovered, true)
        XCTAssertEqual(SyncSections.split(rows).nearby.count, 1)
    }

    // MARK: - Helpers

    private func verdictText(_ error: SyncError) -> String {
        if case .coreError(let message) = error { return message }
        return ""
    }

    private func assertUnavailable(_ work: () throws -> Void, symbol: String, file: StaticString = #file, line: UInt = #line) {
        do {
            try work()
            XCTFail("expected unavailable(\(symbol))", file: file, line: line)
        } catch let error as SyncError {
            XCTAssertEqual(error, .unavailable(symbol), file: file, line: line)
        } catch {
            XCTFail("wrong error: \(error)", file: file, line: line)
        }
    }
}
