//! Sync engine manager: listener + mDNS + periodic loops.
//!
//! Thin lifecycle wrapper over the verbatim-ported `net.rs` (same
//! Noise_XX protocol as desktop, so phone and desktop sync directly).
//! One manager per process; the config app and the IME each run their
//! own (same `state.db`, same `device.key` identity).
//!
//! Android note: mDNS needs a MulticastLock — the Kotlin side
//! acquires it before `nativeSyncStart` (see Sync UI).

use crate::device::DeviceIdentity;
use crate::net;
use crate::store::Store;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub struct SyncManager {
    creds: crate::device::SyncCreds,
    db_path: PathBuf,
    stop: Arc<AtomicBool>,
    mdns: Option<net::MdnsHandles>,
    discovered: Arc<Mutex<HashMap<String, net::Discovered>>>,
    port: u16,
    requested_port: u16,
    name: String,
    advertise: bool,
    reports: Arc<Mutex<Vec<String>>>,
    /// Joined on stop, so a restart can bind the same port again.
    listener: Option<std::thread::JoinHandle<()>>,
}

static SYNC: OnceLock<Mutex<Option<SyncManager>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<SyncManager>> {
    SYNC.get_or_init(|| Mutex::new(None))
}

/// Serializes start and stop. The slot itself is only locked briefly, so status
/// and peer queries from the UI never wait on a database open, bind or shutdown.
static LIFECYCLE: Mutex<()> = Mutex::new(());

fn push_report(reports: &Arc<Mutex<Vec<String>>>, line: String) {
    let mut r = reports.lock().unwrap();
    r.push(line);
    while r.len() > 20 {
        r.remove(0);
    }
}

/// Pre-dial authorization gate (desktop #18 `require_sync_authorized`
/// at the control layer): sync must be explicitly enabled in a fresh
/// settings read, and the peer must be trusted and unrevoked. The
/// responder re-checks inside its commit transaction — this gate only
/// fails fast locally so a revoked/disabled round never puts payload
/// on the wire. No permissive defaults: an unreadable settings blob
/// refuses.
fn require_dial_authorized(store: &Store, node_id: &str) -> Result<(), String> {
    // Strict parse (mirrors require_sync_authorized): a missing or
    // unreadable settings blob refuses. load_settings() defaults would
    // fail this gate open on fresh installs.
    if !store.sync_enabled_explicit() {
        return Err("sync is disabled in settings".to_string());
    }
    if store
        .is_revoked(node_id)
        .map_err(|e| format!("revocation lookup: {e}"))?
    {
        return Err("peer revoked".to_string());
    }
    let trusted = store
        .get_peer(node_id)
        .map_err(|e| format!("peer lookup: {e}"))?
        .map(|p| p.trusted)
        .unwrap_or(false);
    if !trusted {
        return Err("peer is not trusted".to_string());
    }
    Ok(())
}

/// Start listener, discovery and loops from stored sync settings.
/// The lifecycle lock is held through replacement and bind so start and stop serialize.
pub fn sync_start(dir: PathBuf) -> Result<String, String> {
    let _lifecycle = LIFECYCLE.lock().unwrap();
    let db_path = dir.join("state.db");
    let store = Store::open(&db_path).map_err(|e| format!("open db: {e}"))?;
    if !store.sync_enabled_explicit() {
        let old = {
            let mut active = slot().lock().unwrap();
            if active.as_ref().is_some_and(|m| m.db_path == db_path) {
                active.take()
            } else {
                None
            }
        };
        if let Some(m) = old {
            m.shutdown();
        }
        return Err("sync is disabled in settings".to_string());
    }
    let settings = store.load_settings();
    let identity = DeviceIdentity::load_or_create(&dir.join("device.key"))
        .map_err(|e| format!("identity: {e}"))?;
    let creds = identity.creds();
    let name = crate::device::display_name(&settings.sync.device_name, &identity.node_id);
    let requested_port = settings.sync.listen_port;
    let advertise = settings.sync.advertise;
    let unchanged = slot().lock().unwrap().as_ref().and_then(|m| {
        (m.db_path == db_path
            && m.creds.node_id == creds.node_id
            && m.requested_port == requested_port
            && m.name == name
            && m.advertise == advertise)
            .then_some(m.port)
    });
    if let Some(port) = unchanged {
        return Ok(format!("sync on (port {port})"));
    }
    let old = slot().lock().unwrap().take();
    if let Some(m) = old {
        m.shutdown();
    }
    let stop = Arc::new(AtomicBool::new(false));
    let discovered: Arc<Mutex<HashMap<String, net::Discovered>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let reports: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    // Listener (port 0 = disabled).
    let listener =
        net::listen(requested_port).map_err(|e| format!("listen {requested_port}: {e}"))?;
    let port = match &listener {
        Some(listener) => listener
            .local_addr()
            .map_err(|e| format!("listener address: {e}"))?
            .port(),
        None => 0,
    };
    let listener = if let Some(l) = listener {
        let db = db_path.clone();
        let c = creds.clone();
        let n = name.clone();
        let s = stop.clone();
        let r = reports.clone();
        push_report(&reports, format!("listening on port {port}"));
        Some(std::thread::spawn(move || {
            net::serve(l, db, c, n, &s);
            push_report(&r, "listener stopped".to_string());
        }))
    } else {
        push_report(&reports, "listening disabled (port 0)".to_string());
        None
    };

    // Bonjour owns all discovery on iOS and supplies snapshots over the C ABI.
    let mdns = if cfg!(target_os = "ios") {
        push_report(&reports, "using Bonjour discovery".to_string());
        None
    } else {
        match net::start_mdns(
            &identity.node_id,
            &name,
            port,
            discovered.clone(),
            advertise && port != 0,
        ) {
            Ok(handles) => {
                push_report(&reports, "mDNS discovery on".to_string());
                Some(handles)
            }
            Err(e) => {
                stop.store(true, Ordering::Release);
                if let Some(listener) = listener {
                    let _ = listener.join();
                }
                return Err(format!("mDNS: {e}"));
            }
        }
    };
    let mgr = SyncManager {
        creds,
        db_path,
        stop,
        mdns,
        discovered,
        port,
        requested_port,
        name,
        advertise,
        reports,
        listener,
    };
    mgr.spawn_loops();
    *slot().lock().unwrap() = Some(mgr);
    Ok(format!("sync on (port {port})"))
}

impl SyncManager {
    fn spawn_loops(&self) {
        let db = self.db_path.clone();
        let c = self.creds.clone();
        let s = self.stop.clone();
        let r = self.reports.clone();
        std::thread::spawn(move || {
            net::auto_sync_loop(db, c, s);
            push_report(&r, "auto-sync stopped".to_string());
        });
        net::watch_discovered(
            self.db_path.clone(),
            self.creds.clone(),
            self.discovered.clone(),
            self.stop.clone(),
        );
        net::watch_outgoing(
            self.db_path.clone(),
            self.creds.clone(),
            self.name.clone(),
            self.port,
            self.discovered.clone(),
            self.stop.clone(),
        );
        net::sync_on_startup_until(self.db_path.clone(), self.creds.clone(), self.stop.clone());
    }

    fn shutdown(self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.mdns {
            h.shutdown();
        }
        // Wait for the listener to drop its socket before replacement binds.
        if let Some(listener) = self.listener {
            let _ = listener.join();
        }
    }
}

pub fn sync_stop() {
    let _lifecycle = LIFECYCLE.lock().unwrap();
    let old = slot().lock().unwrap().take();
    if let Some(m) = old {
        m.shutdown();
    }
}

fn with_active<T>(db_path: &Path, f: impl FnOnce(&SyncManager) -> T) -> Option<T> {
    slot()
        .lock()
        .unwrap()
        .as_ref()
        .filter(|m| m.db_path == db_path)
        .map(f)
}

pub(crate) fn active_routes(db_path: &Path) -> (u16, HashMap<String, net::Discovered>) {
    with_active(db_path, |m| (m.port, m.discovered.lock().unwrap().clone())).unwrap_or_default()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiscoveryEntry {
    node_id: String,
    name: String,
    addresses: Vec<String>,
}

/// Replace the live discovery snapshot. Discovery alone grants no consent.
pub fn sync_update_discovery(dir: &Path, json: &str) -> Result<(), String> {
    let entries: Vec<DiscoveryEntry> =
        serde_json::from_str(json).map_err(|e| format!("invalid discovery snapshot: {e}"))?;
    with_active(&dir.join("state.db"), |manager| {
        let snapshot = entries
            .into_iter()
            // Stored ids are lowercase; an uppercase id would never match its peer.
            .map(|mut d| {
                d.node_id.make_ascii_lowercase();
                d
            })
            .filter(|d| {
                crate::store::valid_node_id(&d.node_id) && d.node_id != manager.creds.node_id
            })
            .filter_map(|entry| {
                let addresses: Vec<_> = entry
                    .addresses
                    .into_iter()
                    .filter(|address| valid_discovery_address(address))
                    .collect();
                if addresses.is_empty() {
                    return None;
                }
                let node_id = entry.node_id;
                Some((
                    node_id.clone(),
                    net::Discovered {
                        node_id,
                        name: entry.name,
                        addresses,
                    },
                ))
            })
            .collect();
        *manager.discovered.lock().unwrap() = snapshot;
    })
    .ok_or_else(|| "sync is not running".to_string())
}

fn valid_discovery_address(address: &str) -> bool {
    if let Ok(socket) = address.parse::<std::net::SocketAddr>() {
        return socket.port() > 0 && !socket.ip().is_unspecified();
    }
    // Bonjour can supply interface names for scoped IPv6 literals.
    let Some((ip, tail)) = address.strip_prefix('[').and_then(|s| s.split_once('%')) else {
        return false;
    };
    let Some((zone, port)) = tail.split_once("]:") else {
        return false;
    };
    ip.parse::<std::net::Ipv6Addr>()
        .is_ok_and(|ip| !ip.is_unspecified())
        && !zone.is_empty()
        && zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && port.parse::<u16>().is_ok_and(|port| port > 0)
}

pub fn sync_status_json(dir: &std::path::Path) -> String {
    let guard = slot().lock().unwrap();
    let manager = guard.as_ref().filter(|m| m.db_path == dir.join("state.db"));
    let running = manager.is_some();
    let (node_id, port, lan) = if let Some(m) = manager {
        (
            m.creds.node_id.clone(),
            m.port,
            net::lan_ip().map(|ip| ip.to_string()).unwrap_or_default(),
        )
    } else {
        let node_id = DeviceIdentity::load_or_create(&dir.join("device.key"))
            .map(|i| i.node_id)
            .unwrap_or_default();
        (node_id, 0, String::new())
    };
    let reports: Vec<String> = manager
        .map(|m| m.reports.lock().unwrap().clone())
        .unwrap_or_default();
    serde_json::json!({
        "running": running,
        "nodeId": node_id,
        "port": port,
        "lanIp": lan,
        "reports": reports,
    })
    .to_string()
}

/// Peers from the store annotated with live discovery info.
pub fn sync_peers_json(dir: &std::path::Path) -> String {
    let db_path = dir.join("state.db");
    let stored = Store::open(&db_path)
        .ok()
        .and_then(|s| s.list_peers().ok())
        .unwrap_or_default();
    let (_, discovered) = active_routes(&db_path);
    let mut out = Vec::new();
    for p in stored {
        let disc = discovered.get(&p.node_id);
        out.push(serde_json::json!({
            "nodeId": p.node_id,
            "name": if p.name.is_empty() { short_id(&p.node_id) } else { p.name.clone() },
            "addresses": p.addresses,
            "trusted": p.trusted,
            "pending": p.pending,
            "outgoing": p.outgoing,
            "introducer": p.introducer,
            "lastSeen": p.last_seen,
            "lastSync": p.last_sync,
            "discovered": disc.is_some(),
            "discoveredName": disc.map(|d| d.name.clone()).unwrap_or_default(),
            "discoveredAddrs": disc.map(|d| d.addresses.clone()).unwrap_or_default(),
        }));
    }
    // Discovered but unknown: pairing candidates.
    for d in discovered.values() {
        if !out.iter().any(|v| v["nodeId"] == d.node_id.as_str()) {
            out.push(serde_json::json!({
                "nodeId": d.node_id,
                "name": if d.name.is_empty() { short_id(&d.node_id) } else { d.name.clone() },
                "addresses": [],
                "trusted": false,
                "pending": false,
                "outgoing": false,
                "introducer": false,
                "lastSeen": 0,
                "lastSync": 0,
                "discovered": true,
                "discoveredName": d.name,
                "discoveredAddrs": d.addresses,
            }));
        }
    }
    serde_json::to_string(&out).unwrap_or_else(|_| "[]".to_string())
}

fn short_id(id: &str) -> String {
    // Byte slicing is safe only on canonical (ASCII hex) ids.
    if crate::store::valid_node_id(id) {
        format!("{}…{}", &id[..8], &id[id.len() - 4..])
    } else {
        id.to_string()
    }
}

/// Withdraw only an outstanding outgoing request. If pairing completed
/// concurrently, this fails and leaves the trusted peer in place.
pub fn sync_cancel_outgoing(dir: &Path, node_id: &str) -> Result<String, String> {
    let store = Store::open(&dir.join("state.db")).map_err(|e| format!("open db: {e}"))?;
    store
        .withdraw_outgoing(node_id)
        .map_err(|e| format!("withdraw request: {e}"))?;
    Ok("request withdrawn".to_string())
}

/// Accept (trust + introducer, then sync), reject, or withdraw a peer.
/// Unknown-but-discovered nodes are recorded first so the accept
/// path has a row to promote (mirrors desktop trust flow).
/// Cancelling our own sent request (outgoing, no incoming pending)
/// withdraws it without revoking, so the id stays pairable; rejecting
/// an incoming request revokes durably.
pub fn sync_set_trust(
    dir: &std::path::Path,
    node_id: &str,
    accept: bool,
) -> Result<String, String> {
    let db_path = dir.join("state.db");
    let store = Store::open(&db_path).map_err(|e| format!("open db: {e}"))?;
    let peer = store
        .get_peer(node_id)
        .map_err(|e| format!("peer lookup: {e}"))?;
    if let Some(peer) = peer {
        if !accept && peer.outgoing && !peer.pending && !peer.trusted {
            store
                .withdraw_outgoing(node_id)
                .map_err(|e| format!("withdraw request: {e}"))?;
            return Ok("request withdrawn".to_string());
        }
    } else {
        let known = with_active(&db_path, |m| {
            m.discovered.lock().unwrap().get(node_id).cloned()
        })
        .flatten()
        .ok_or_else(|| "unknown peer (not discovered)".to_string())?;
        store
            .record_seen(&known.node_id, &known.name, &known.addresses)
            .map_err(|e| format!("record contact: {e}"))?;
    }
    store
        .decide_request(node_id, accept)
        .map_err(|e| format!("trust update: {e}"))?;
    if accept {
        if let Some((creds, stop)) = with_active(&db_path, |m| (m.creds.clone(), m.stop.clone())) {
            net::sync_after_change_until(db_path, creds, stop);
            return Ok("trusted; syncing now".to_string());
        }
        return Ok("trusted".to_string());
    }
    Ok("rejected".to_string())
}

/// Queue local outgoing consent and try delivery with current routes.
pub fn sync_add(
    dir: &std::path::Path,
    node_id: &str,
    address: &str,
    name: &str,
) -> Result<String, String> {
    let node_id = node_id.trim().to_lowercase();
    if node_id.len() != 64 || !node_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("enter the other device's full 64-character hexadecimal ID".to_string());
    }
    // Never pair with self: an outgoing row to our own id is a nonsense
    // WAITING entry that can never complete.
    let own = DeviceIdentity::load_or_create(&dir.join("device.key"))
        .map_err(|e| format!("identity: {e}"))?;
    if node_id == own.node_id {
        return Err("that is this device's own ID — pair with a different device".to_string());
    }
    let db_path = dir.join("state.db");
    let store = Store::open(&db_path).map_err(|e| format!("open db: {e}"))?;
    // Pairing dials an untrusted peer by design (the dial IS the
    // request), but a revoked id is refused before any contact.
    if store
        .is_revoked(&node_id)
        .map_err(|e| format!("revocation lookup: {e}"))?
    {
        return Err("peer revoked".to_string());
    }
    let address = address.trim();
    let explicit = if address.is_empty() {
        Vec::new()
    } else {
        vec![address.to_string()]
    };
    let live = with_active(&db_path, |m| {
        m.discovered.lock().unwrap().get(&node_id).cloned()
    })
    .flatten();
    let name = if name.trim().is_empty() {
        live.as_ref().map_or("", |d| d.name.as_str())
    } else {
        name.trim()
    };
    store
        .record_outgoing(&node_id, name, &explicit, &own.node_id)
        .map_err(|e| format!("record contact: {e}"))?;
    let peer = store
        .get_peer(&node_id)
        .map_err(|e| format!("peer lookup: {e}"))?
        .ok_or_else(|| "pairing request changed".to_string())?;
    if peer.trusted {
        return sync_peer_with_address(dir, &node_id, address);
    }
    let request = store
        .outgoing_delivery(&node_id)
        .map_err(|e| format!("request lookup: {e}"))?
        .ok_or_else(|| "pairing request changed".to_string())?;
    let Some((creds, own_name, port, stop)) = round_context(&db_path) else {
        return Ok("pairing request queued — start sync to deliver it".to_string());
    };
    let targets = net::ordered_targets(
        &request.explicit_address,
        live.as_ref().map_or(&[], |d| d.addresses.as_slice()),
        &peer.dial_targets(),
    );
    if targets.is_empty() {
        return Ok(
            "pairing request queued — waiting for the device to appear on the LAN".to_string(),
        );
    }
    match net::deliver_pairing(
        &targets,
        &db_path,
        &creds,
        net::SyncListener {
            name: &own_name,
            port,
        },
        &node_id,
        Some(&stop),
        &request.ticket,
    ) {
        Ok(net::PairingOutcome::Synced(r)) => {
            Ok(format!("synced {}: {} words in", r.peer_name, r.words_in))
        }
        Ok(net::PairingOutcome::Recorded) => {
            Ok("pairing request sent — accept it on the other device".to_string())
        }
        Err(e) => match store.outgoing_delivery(&node_id).ok().flatten() {
            Some(current) if current.ticket == request.ticket && current.delivered => {
                Ok("pairing request sent — accept it on the other device".to_string())
            }
            Some(current) if current.ticket == request.ticket => {
                Ok(format!("pairing request queued — retrying ({e})"))
            }
            _ => Err(e),
        },
    }
}

fn round_context(
    db_path: &Path,
) -> Option<(crate::device::SyncCreds, String, u16, Arc<AtomicBool>)> {
    with_active(db_path, |m| {
        (m.creds.clone(), m.name.clone(), m.port, m.stop.clone())
    })
}

/// One manual round with a single peer (tries stored + discovered
/// addresses).
pub fn sync_peer_now(dir: &std::path::Path, node_id: &str) -> Result<String, String> {
    sync_peer_with_address(dir, node_id, "")
}

fn sync_peer_with_address(dir: &Path, node_id: &str, explicit: &str) -> Result<String, String> {
    let db_path = dir.join("state.db");
    let store = Store::open(&db_path).map_err(|e| format!("open db: {e}"))?;
    // Fail fast on disabled sync, revoked or untrusted peers before
    // any payload moves (the responder re-checks authoritatively).
    require_dial_authorized(&store, node_id)?;
    let peer = store
        .get_peer(node_id)
        .map_err(|e| format!("peer lookup: {e}"))?
        .ok_or_else(|| "unknown peer".to_string())?;
    let (_, live) = active_routes(&db_path);
    let fresh = live
        .get(node_id)
        .map_or(&[][..], |d| d.addresses.as_slice());
    let addrs = net::ordered_targets(explicit, fresh, &peer.dial_targets());
    let (creds, name, port, stop) =
        round_context(&db_path).ok_or_else(|| "sync is not running".to_string())?;
    let display = if peer.name.is_empty() {
        short_id(node_id)
    } else {
        peer.name.clone()
    };
    let r = net::sync_trusted_peer(&addrs, &db_path, &creds, &name, node_id, port, Some(&stop))
        .map_err(|e| format!("{display}: {e} — is the device online with sync running?"))?;
    Ok(format!(
        "synced {}: {} words, {} snippets, {} history in, {} introduced",
        r.peer_name, r.words_in, r.snippets_in, r.history_in, r.introduced
    ))
}

/// Manual round with all trusted peers.
pub fn sync_all_now(dir: &std::path::Path) -> Vec<String> {
    let db_path = dir.join("state.db");
    let Some((creds, _, _, stop)) = round_context(&db_path) else {
        return vec!["sync is not running".to_string()];
    };
    net::sync_all_active(&db_path, &creds, Some(&stop))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static N: AtomicU64 = AtomicU64::new(0);

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mywhisper-syncctl-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn manager_serializes_replacement_and_keeps_unchanged_starts() {
        use std::net::TcpListener;
        let dir = temp_dir();
        let db_path = dir.join("state.db");
        let store = crate::store::open_test_db(&db_path).unwrap();
        let mut settings = store.load_settings();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        settings.sync.enabled = true;
        settings.sync.advertise = false;
        settings.sync.listen_port = port;
        store.save_settings(&settings).unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(3));
        let start = || {
            let barrier = barrier.clone();
            let dir = dir.clone();
            std::thread::spawn(move || {
                barrier.wait();
                sync_start(dir).unwrap()
            })
        };
        let a = start();
        let b = start();
        barrier.wait();
        assert_eq!(a.join().unwrap(), b.join().unwrap());
        let (creds, _, live_port, old_stop) = round_context(&db_path).unwrap();
        assert_eq!(live_port, port);
        assert!(TcpListener::bind(("127.0.0.1", port)).is_err());

        let peer = DeviceIdentity::ephemeral();
        let snapshot = serde_json::json!([{
            "nodeId": peer.node_id, "name": "Bonjour",
            "addresses": ["192.168.1.5:12345", "[fe80::1%en0]:12345", "0.0.0.0:0"],
        }]);
        sync_update_discovery(&dir, &snapshot.to_string()).unwrap();
        sync_start(dir.clone()).unwrap();
        assert!(Arc::ptr_eq(&old_stop, &round_context(&db_path).unwrap().3));
        assert_eq!(
            active_routes(&db_path).1[&peer.node_id].addresses,
            ["192.168.1.5:12345", "[fe80::1%en0]:12345"]
        );
        assert!(store.get_peer(&peer.node_id).unwrap().is_none());
        sync_update_discovery(&dir, "[]").unwrap();
        assert!(active_routes(&db_path).1.is_empty());

        // Stop a deliberately scheduled catch-up before its delay elapses.
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        store
            .upsert_peer(
                &peer.node_id,
                "Bonjour",
                &target.local_addr().unwrap().to_string(),
                true,
            )
            .unwrap();
        assert!(sync_cancel_outgoing(&dir, &peer.node_id).is_err());
        assert!(store.get_peer(&peer.node_id).unwrap().unwrap().trusted);
        let delayed = net::sync_on_startup_until(db_path.clone(), creds, old_stop.clone());
        settings.sync.device_name = "renamed".into();
        store.save_settings(&settings).unwrap();
        sync_start(dir.clone()).unwrap();
        assert!(old_stop.load(Ordering::Acquire));
        delayed.join().unwrap();
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(round_context(&db_path).unwrap().2, port);
        sync_stop();
        assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
        assert!(round_context(&db_path).is_none());
        assert!(sync_update_discovery(&dir, "[]").is_err());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Pairing with our own id is refused before anything parks: no
    /// nonsense WAITING row, whatever the spelling (case/padding).
    #[test]
    fn sync_add_rejects_own_id_without_parking() {
        crate::store::ensure_test_db_key();
        let dir = temp_dir();
        let own = DeviceIdentity::load_or_create(&dir.join("device.key"))
            .unwrap()
            .node_id;
        let err = sync_add(&dir, &own, "", "").unwrap_err();
        assert!(err.contains("own ID"), "unexpected error: {err}");
        let spelled = format!("  {}  ", own.to_uppercase());
        let err = sync_add(&dir, &spelled, "", "").unwrap_err();
        assert!(err.contains("own ID"), "unexpected error: {err}");
        let store = crate::store::open_test_db(&dir.join("state.db")).unwrap();
        assert!(store.get_peer(&own).unwrap().is_none());
        assert!(store.list_outgoing().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
