use super::{Discovered, Store, SyncCreds, SyncReport, dial, own_listen_addrs, sync_enabled};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(super) const REQUEST_RECORDED: &str = "not trusted: request recorded, ask them to accept";

#[derive(Clone, Copy)]
pub(super) enum DialAuthorization<'a> {
    Legacy,
    Trusted,
    Outgoing(&'a str),
}

#[derive(Clone, Copy)]
pub(super) struct DialControl<'a> {
    pub authorization: DialAuthorization<'a>,
    pub stop: Option<&'a AtomicBool>,
}

impl DialControl<'_> {
    pub fn check(&self, store: &Store, node_id: &str) -> Result<(), String> {
        if stopped(self.stop) || !sync_enabled(store) {
            return Err("sync is off".to_string());
        }
        let allowed = match self.authorization {
            DialAuthorization::Legacy => true,
            DialAuthorization::Trusted => store
                .get_peer(node_id)
                .map_err(|e| format!("peer lookup: {e}"))?
                .is_some_and(|peer| peer.trusted),
            DialAuthorization::Outgoing(ticket) => store
                .outgoing_delivery(node_id)
                .map_err(|e| format!("request lookup: {e}"))?
                .is_some_and(|entry| entry.ticket == ticket && !entry.delivered),
        };
        if !allowed {
            return Err("sync authorization changed".to_string());
        }
        Ok(())
    }
}

pub(super) fn stopped(stop: Option<&AtomicBool>) -> bool {
    stop.is_some_and(|stop| stop.load(Ordering::Acquire))
}

pub(crate) enum PairingOutcome {
    Recorded,
    Synced(SyncReport),
}

pub(crate) fn ordered_targets(explicit: &str, live: &[String], stored: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for address in std::iter::once(explicit).chain(live.iter().chain(stored).map(String::as_str)) {
        if !address.is_empty() && !out.iter().any(|current| current == address) {
            out.push(address.to_string());
        }
    }
    out
}

pub(crate) struct SyncListener<'a> {
    pub name: &'a str,
    pub port: u16,
}

pub(crate) fn deliver_pairing(
    addresses: &[String],
    db_path: &Path,
    creds: &SyncCreds,
    listener: SyncListener<'_>,
    node_id: &str,
    stop: Option<&AtomicBool>,
    ticket: &str,
) -> Result<PairingOutcome, String> {
    let store = Store::open(db_path).map_err(|e| format!("open db: {e}"))?;
    if store
        .outgoing_delivery(node_id)
        .map_err(|e| format!("request lookup: {e}"))?
        .is_some_and(|entry| entry.ticket == ticket && entry.delivered)
    {
        return Ok(PairingOutcome::Recorded);
    }
    let fallback = own_listen_addrs(listener.port);
    let result = dial(
        addresses,
        db_path,
        creds,
        listener,
        node_id,
        &fallback,
        DialControl {
            authorization: DialAuthorization::Outgoing(ticket),
            stop,
        },
    )?;
    if let Some(report) = result {
        return Ok(PairingOutcome::Synced(report));
    }
    Ok(PairingOutcome::Recorded)
}

/// Consecutive failed deliveries of one unchanged request before the watcher
/// stops dialing it (about 6 minutes of backoff). A declined request fails the
/// same way as an unreachable peer, so without a limit it is redialed forever.
/// A new address, a new ticket (Retry) or a restart of sync tries again.
const MAX_FAILURES: u32 = 10;

struct Retry {
    ticket: String,
    addresses: Vec<String>,
    delay: Duration,
    next: Instant,
    failures: u32,
}

impl Retry {
    fn after_failure(
        previous: Option<&Self>,
        ticket: String,
        addresses: Vec<String>,
        now: Instant,
    ) -> Self {
        let previous = previous.filter(|retry| retry.matches(&ticket, &addresses));
        let delay = previous.map_or(Duration::from_secs(2), |retry| {
            (retry.delay * 2).min(Duration::from_secs(60))
        });
        Self {
            ticket,
            addresses,
            delay,
            next: now + delay,
            failures: previous.map_or(1, |retry| retry.failures + 1),
        }
    }

    fn waiting(&self, ticket: &str, addresses: &[String], now: Instant) -> bool {
        self.matches(ticket, addresses) && (now < self.next || self.failures >= MAX_FAILURES)
    }

    fn matches(&self, ticket: &str, addresses: &[String]) -> bool {
        self.ticket == ticket && self.addresses == addresses
    }
}

/// Retry undelivered requests independently of periodic trusted sync.
/// A new address or explicitly requeued request can run immediately.
pub(crate) fn watch_outgoing(
    db_path: PathBuf,
    creds: SyncCreds,
    name: String,
    listen_port: u16,
    discovered: Arc<Mutex<HashMap<String, Discovered>>>,
    stop: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut retries = HashMap::new();
        // Opening the store takes the init lock and runs migrations, so keep one
        // open instead of reopening every second; refresh it in case the
        // database file was replaced (reset, restore).
        let mut store: Option<(Store, Instant)> = None;
        while !stopped(Some(&stop)) {
            if store
                .as_ref()
                .is_none_or(|(_, opened)| opened.elapsed() >= Duration::from_secs(30))
            {
                store = Store::open(&db_path)
                    .ok()
                    .map(|store| (store, Instant::now()));
            }
            if let Some((store, _)) = &store {
                retry_outgoing(
                    store,
                    &db_path,
                    &creds,
                    &name,
                    listen_port,
                    &discovered,
                    &stop,
                    &mut retries,
                );
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn retry_outgoing(
    store: &Store,
    db_path: &Path,
    creds: &SyncCreds,
    name: &str,
    listen_port: u16,
    discovered: &Mutex<HashMap<String, Discovered>>,
    stop: &AtomicBool,
    retries: &mut HashMap<String, Retry>,
) {
    if !sync_enabled(store) {
        return;
    }
    let Ok(peers) = store.list_outgoing() else {
        return;
    };
    retries.retain(|id, _| peers.iter().any(|p| &p.node_id == id));
    for peer in peers {
        if stopped(Some(stop)) {
            return;
        }
        let id = &peer.node_id;
        let Some(request) = store
            .outgoing_delivery(id)
            .ok()
            .flatten()
            .filter(|request| !request.delivered)
        else {
            retries.remove(id);
            continue;
        };
        let ticket = request.ticket;
        let live = discovered
            .lock()
            .unwrap()
            .get(id)
            .map(|d| d.addresses.clone())
            .unwrap_or_default();
        let targets = ordered_targets(&request.explicit_address, &live, &peer.dial_targets());
        let previous = retries.get(id);
        if targets.is_empty()
            || previous.is_some_and(|retry| retry.waiting(&ticket, &targets, Instant::now()))
        {
            continue;
        }
        if deliver_pairing(
            &targets,
            db_path,
            creds,
            SyncListener {
                name,
                port: listen_port,
            },
            id,
            Some(stop),
            &ticket,
        )
        .is_err()
        {
            let retry = Retry::after_failure(previous, ticket, targets, Instant::now());
            retries.insert(id.clone(), retry);
        } else {
            retries.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::device::DeviceIdentity;
    use std::net::TcpListener;

    #[test]
    fn failed_pairing_retries_on_discovery_and_cancel_blocks_stale_tickets() {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mywhisper-pairing-retry-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // Linux uses dev/inode-independent test keys. Core's helper primes
        // the same fixed process-wide key as its other SQLCipher tests.
        let local_db = dir.join("local.db");
        let remote_db = dir.join("remote.db");
        let local_store = super::super::open_sync_test_db(&local_db);
        let remote_store = super::super::open_sync_test_db(&remote_db);
        let local = DeviceIdentity::ephemeral();
        let remote = DeviceIdentity::ephemeral();
        let node = &remote.node_id;
        let local_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = local_listener.local_addr().unwrap().port();
        let address = listener.local_addr().unwrap().to_string();
        local_store
            .record_outgoing(node, "remote", &["missing-port".into()], &local.node_id)
            .unwrap();
        let ticket = local_store.outgoing_delivery(node).unwrap().unwrap().ticket;

        let mut retries = HashMap::new();
        let discovered = Mutex::new(HashMap::new());
        let stop = Arc::new(AtomicBool::new(false));
        let pass = |retries: &mut HashMap<String, Retry>| {
            retry_outgoing(
                &local_store,
                &local_db,
                &local.creds(),
                "local",
                port,
                &discovered,
                &stop,
                retries,
            )
        };
        pass(&mut retries);
        assert!(retries.contains_key(node));
        assert!(
            !local_store
                .outgoing_delivery(node)
                .unwrap()
                .unwrap()
                .delivered
        );
        assert!(remote_store.get_peer(&local.node_id).unwrap().is_none());
        let server = {
            let db = remote_db.clone();
            let creds = remote.creds();
            let stop = stop.clone();
            std::thread::spawn(move || {
                super::super::serve(listener, db, creds, "remote".into(), &stop)
            })
        };
        discovered.lock().unwrap().insert(
            node.clone(),
            Discovered {
                node_id: node.clone(),
                name: "remote".into(),
                addresses: vec![address.clone()],
            },
        );
        pass(&mut retries);
        assert!(!retries.contains_key(node));
        assert!(
            local_store
                .outgoing_delivery(node)
                .unwrap()
                .unwrap()
                .delivered
        );
        let peer = remote_store.get_peer(&local.node_id).unwrap().unwrap();
        assert!(peer.pending && !peer.trusted);
        assert_eq!(peer.dial_targets(), [format!("127.0.0.1:{port}")]);
        stop.store(true, Ordering::Release);
        server.join().unwrap();

        local_store.withdraw_outgoing(node).unwrap();
        stop.store(false, Ordering::Release);
        pass(&mut retries);
        assert!(local_store.get_peer(node).unwrap().is_none());
        let target = TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let targets = [target.local_addr().unwrap().to_string()];
        assert!(
            deliver_pairing(
                &targets,
                &local_db,
                &local.creds(),
                SyncListener {
                    name: "local",
                    port
                },
                node,
                None,
                &ticket
            )
            .is_err()
        );
        assert_eq!(
            target.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(local_store.get_peer(node).unwrap().is_none());

        local_store
            .record_outgoing(node, "remote", &targets, &local.node_id)
            .unwrap();
        let new_ticket = local_store.outgoing_delivery(node).unwrap().unwrap().ticket;
        assert_ne!(ticket, new_ticket);
        assert!(!local_store.mark_pairing_delivered(node, &ticket).unwrap());
        assert!(!local_store.complete_outgoing(node, Some(&ticket)).unwrap());
        assert!(!local_store.get_peer(node).unwrap().unwrap().trusted);
        drop((local_store, remote_store));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn retry_backoff_is_bounded_and_resets_on_new_targets_or_consent() {
        let now = Instant::now();
        let targets = vec!["live".into()];
        let mut retry = Retry::after_failure(None, "1".into(), targets.clone(), now);
        assert_eq!(retry.next - now, Duration::from_secs(2));
        for _ in 0..10 {
            retry = Retry::after_failure(Some(&retry), "1".into(), targets.clone(), now);
        }
        assert_eq!(retry.next - now, Duration::from_secs(60));
        let next = Retry::after_failure(Some(&retry), "2".into(), targets, now);
        assert_eq!(next.next - now, Duration::from_secs(2));
        let next = Retry::after_failure(Some(&retry), "1".into(), vec!["new".into()], now);
        assert_eq!(next.next - now, Duration::from_secs(2));
    }

    #[test]
    fn retry_gives_up_on_an_unchanged_request_until_targets_or_ticket_change() {
        let now = Instant::now();
        let targets: Vec<String> = vec!["live".into()];
        let mut retry = Retry::after_failure(None, "1".into(), targets.clone(), now);
        for _ in 1..MAX_FAILURES {
            assert!(!retry.waiting("1", &targets, retry.next));
            retry = Retry::after_failure(Some(&retry), "1".into(), targets.clone(), now);
        }
        let later = retry.next + Duration::from_secs(3600);
        assert!(retry.waiting("1", &targets, later));
        assert!(!retry.waiting("2", &targets, later));
        assert!(!retry.waiting("1", &["new".to_string()], later));
    }

    #[test]
    fn pairing_targets_prioritize_explicit_then_live_then_stored() {
        let live = ["live".into(), "explicit".into()];
        let stored = ["old".into(), "live".into()];
        assert_eq!(
            ordered_targets("explicit", &live, &stored),
            ["explicit", "live", "old"]
        );
    }
}
