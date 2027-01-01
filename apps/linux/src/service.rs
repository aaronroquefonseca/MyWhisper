//! Background engine ownership: sync listener, hotkey loop, pill.
//!
//! Exactly one process owns the engine at a time, decided by an
//! `flock`'d lockfile (`engine.lock`). The `--service` process (or a
//! standalone GUI when no service runs) holds the lock and runs
//! everything; a GUI started while the lock is held runs frontend
//! only -- it reads the shared `state.db` (WAL, concurrent reads are
//! fine) and never binds ports or grabs hotkeys.
//!
//! Cross-process change propagation is poll-based, no IPC (yet):
//! every engine/GUI polls `PRAGMA data_version` and reloads when it
//! moves. Settings writes from the GUI are picked up by the
//! service's settings watcher the same way.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::device::DeviceIdentity;
use crate::hotkey::DictationHook;
use crate::net::Discovered;
use crate::paths::AppPaths;
use crate::store::Store;

/// Try to become the engine owner. `Some(file)` = lock held (keep it
/// alive for the whole process); `None` = another process owns it.
pub fn acquire_engine_lock(paths: &AppPaths) -> Option<std::fs::File> {
    try_acquire(paths, true)
}

fn try_acquire(paths: &AppPaths, loud: bool) -> Option<std::fs::File> {
    use fs2::FileExt;
    let path = paths.engine_lock_file();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .ok()?;
    match file.try_lock_exclusive() {
        Ok(()) => {
            if loud {
                eprintln!("[service] engine lock acquired");
            }
            Some(file)
        }
        Err(_) => {
            if loud {
                eprintln!("[service] engine owned elsewhere, frontend mode");
            }
            None
        }
    }
}

/// One-shot check: is another process holding the engine lock right
/// now? Used by the GUI (pure frontend) to report service status.
/// The probe lock is released immediately.
pub fn engine_running(paths: &AppPaths) -> bool {
    try_acquire(paths, false).is_none()
}

/// Same probe for a raw lock path (the GUI derives it from the db dir).
pub fn engine_running_paths(lock_path: &std::path::Path) -> bool {
    use fs2::FileExt;
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
    else {
        return false;
    };
    file.try_lock_exclusive().is_err()
}

/// Start/stop the user service (installs the unit first if needed).
pub fn set_service_running(running: bool) -> Result<String, String> {
    if running {
        ensure_unit_installed()?;
        systemctl(&["start", UNIT_NAME])?;
        Ok("background service started".to_string())
    } else {
        systemctl(&["stop", UNIT_NAME])?;
        Ok("background service stopped".to_string())
    }
}

/// Bound sync port, published in the heartbeat so frontends show
/// the real listener (0 = off).
static SYNC_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

pub fn set_sync_port(port: u16) {
    SYNC_PORT.store(port, std::sync::atomic::Ordering::SeqCst);
}

/// Actual listener in the service, or its latest heartbeat in frontends.
pub fn live_sync_port() -> u16 {
    let local = SYNC_PORT.load(std::sync::atomic::Ordering::SeqCst);
    if local != 0 {
        return local;
    }
    AppPaths::create()
        .ok()
        .and_then(|paths| read_heartbeat(&paths.state_dir))
        .filter(|status| {
            status.get("pid").and_then(|pid| pid.as_u64()) != Some(u64::from(std::process::id()))
        })
        .and_then(|status| status.get("sync_port")?.as_u64()?.try_into().ok())
        .unwrap_or(0)
}

/// Running sync stack. Drop stops everything: it waits for the
/// listener loop (so a restart can rebind the port at once), the
/// periodic threads exit within a second, the mDNS daemon unregisters.
/// In-flight syncs finish on their own.
pub struct SyncEngine {
    stop: Arc<AtomicBool>,
    mdns: Option<crate::net::MdnsHandles>,
    listener: Option<std::thread::JoinHandle<()>>,
}

impl Drop for SyncEngine {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(m) = self.mdns.take() {
            m.shutdown();
        }
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
        set_sync_port(0);
        eprintln!("[sync] engine stopped");
    }
}

static SYNC_ENGINE: Mutex<Option<SyncEngine>> = Mutex::new(None);

/// Start the sync stack: TCP listener, mDNS advertise+browse,
/// periodic auto-sync, startup catch-up, appear-watcher. Returns the
/// bound port (0 = listener off). Safe to call only as engine owner.
/// Replaces any running engine (single owner: the service).
pub fn start_sync_engine(
    paths: &AppPaths,
    store: &Store,
    identity: &DeviceIdentity,
    discovered: Arc<Mutex<HashMap<String, Discovered>>>,
) -> u16 {
    let saved = store.load_settings();
    let device_name = crate::device::display_name(&saved.sync.device_name, &identity.node_id);
    let stop = Arc::new(AtomicBool::new(false));
    // Fresh discovery: the new browser reports who is still around.
    discovered.lock().unwrap().clear();
    let port: u16 = match crate::net::listen(saved.sync.listen_port) {
        Ok(Some(listener)) => {
            let port = listener
                .local_addr()
                .map(|a| a.port())
                .unwrap_or(saved.sync.listen_port);
            eprintln!("[sync] listening on port {port}");
            let db_path = paths.db_file();
            let creds = identity.creds();
            let listener = {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    crate::net::serve(listener, db_path, creds, device_name, &stop)
                })
            };
            let mdns = match crate::net::start_mdns(
                &identity.node_id,
                &saved.sync.device_name.clone(),
                port,
                discovered.clone(),
                saved.sync.advertise,
            ) {
                Ok(handles) => {
                    eprintln!(
                        "[sync] mdns browsing on :{port}{}",
                        if saved.sync.advertise {
                            " (advertising)"
                        } else {
                            ""
                        }
                    );
                    Some(handles)
                }
                Err(e) => {
                    eprintln!("[sync] mdns off: {e}");
                    None
                }
            };
            {
                let db_path = paths.db_file();
                let creds = identity.creds();
                let stop = stop.clone();
                std::thread::spawn(move || crate::net::auto_sync_loop(db_path, creds, stop));
            }
            {
                let db_path = paths.db_file();
                crate::net::sync_on_startup_until(db_path, identity.creds(), stop.clone());
            }
            {
                let db_path = paths.db_file();
                crate::net::watch_discovered(
                    db_path.clone(),
                    identity.creds(),
                    discovered.clone(),
                    stop.clone(),
                );
                crate::net::watch_outgoing(
                    db_path,
                    identity.creds(),
                    crate::device::display_name(&saved.sync.device_name, &identity.node_id),
                    port,
                    discovered.clone(),
                    stop.clone(),
                );
            }
            *SYNC_ENGINE.lock().unwrap() = Some(SyncEngine {
                stop,
                mdns,
                listener: Some(listener),
            });
            port
        }
        Ok(None) => 0,
        Err(e) => {
            eprintln!("[sync] listener off: {e}");
            0
        }
    };
    set_sync_port(port);
    port
}

/// Stop the sync stack now (toggle off). Dropping the guard stops
/// the listener, the loops and mDNS; the heartbeat flips to 0.
pub fn stop_sync_engine() {
    SYNC_ENGINE.lock().unwrap().take();
}

/// Watch the sync toggle (written by any frontend): applies changes
/// immediately — starts the engine when enabled, stops it when
/// disabled. First check runs at once (covers boot, no restart
/// needed). Engine owner only: call from the service.
pub fn spawn_sync_watcher(
    db_file: PathBuf,
    identity: DeviceIdentity,
    discovered: Arc<Mutex<HashMap<String, Discovered>>>,
) {
    std::thread::spawn(move || {
        let mut first = true;
        // Last applied (enabled, port, name, advertise): any move
        // restarts the engine, so all edits apply immediately.
        let mut applied: Option<(bool, u16, String, bool)> = None;
        // A port still held elsewhere: retry the same settings with backoff.
        let mut retry: Option<((bool, u16, String, bool), std::time::Instant)> = None;
        let mut backoff = Duration::from_secs(2);
        loop {
            if !first {
                std::thread::sleep(Duration::from_secs(2));
            }
            first = false;
            let Ok(store) = Store::open(&db_file) else {
                continue;
            };
            let settings = store.load_settings();
            let want = (
                store.sync_enabled(),
                settings.sync.listen_port,
                settings.sync.device_name.clone(),
                settings.sync.advertise,
            );
            if Some(want.clone()) == applied
                || retry
                    .as_ref()
                    .is_some_and(|(failed, at)| *failed == want && std::time::Instant::now() < *at)
            {
                continue;
            }
            if want.0 {
                eprintln!(
                    "[sync] applying engine (port {}, name {:?})",
                    want.1, want.2
                );
                stop_sync_engine();
                let Ok(paths) = AppPaths::create() else {
                    continue;
                };
                let Ok(store) = Store::open(&db_file) else {
                    continue;
                };
                if start_sync_engine(&paths, &store, &identity, discovered.clone()) == 0
                    && want.1 != 0
                {
                    retry = Some((want, std::time::Instant::now() + backoff));
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                    applied = None;
                    continue;
                }
                (retry, backoff) = (None, Duration::from_secs(2));
                applied = Some(want);
            } else {
                if applied.as_ref().map(|(on, _, _, _)| *on).unwrap_or(false) {
                    eprintln!("[sync] toggle off: stopping engine now");
                }
                stop_sync_engine();
                applied = Some(want);
            }
        }
    });
}

/// Apply saved input preferences before the listener accepts events.
pub fn apply_input_preferences(settings: &crate::settings::AppSettings) {
    crate::transcribe::set_hotkeys_listening(settings.hotkeys.hotkeys_enabled);
    crate::sound::set_enabled(settings.preferences.dictation_sounds);
    crate::media::set_enabled(settings.preferences.pause_media_on_dictation);
}

/// Watch the database for hotkey changes (written by any frontend)
/// and restart the listener with pill hooks when they move.
pub fn spawn_hotkey_watcher(
    db_path: PathBuf,
    initial: &crate::settings::HotkeySettings,
    down: DictationHook,
    up: DictationHook,
    cancel: DictationHook,
) {
    let signature = |settings: &crate::settings::HotkeySettings| {
        (
            settings
                .effective_hotkeys()
                .into_iter()
                .map(|binding| (binding.combo, binding.mode))
                .collect::<Vec<_>>(),
            settings.smart_tap_ms,
            settings.backend,
        )
    };
    // The service already started the listener with this snapshot.
    let mut last = signature(initial);
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let Ok(store) = Store::open(&db_path) else {
                continue;
            };
            let settings = store.load_settings();
            apply_input_preferences(&settings);
            let hotkeys = settings.hotkeys;
            let current = signature(&hotkeys);
            if current != last {
                last = current;
                eprintln!("[service] hotkeys changed, restarting listener");
                crate::hotkey::start_dictation(
                    hotkeys.effective_hotkeys(),
                    hotkeys.smart_tap_ms,
                    hotkeys.backend,
                    down.clone(),
                    up.clone(),
                    cancel.clone(),
                );
            }
        }
    });
}

/// Keep the speech engine and the text cleanup engine in line with the
/// settings: load the chosen models ahead of time, replace them when the
/// choice changes and unload them when they are idle. Never during a
/// recording; the next poll does it then.
///
/// Engine owner only: call from the service.
pub fn spawn_engine_watcher(db_path: PathBuf) {
    /// A model that is only the fallback leaves the memory sooner.
    const FALLBACK_IDLE: Duration = Duration::from_secs(300);
    std::thread::spawn(move || {
        let data_dir = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        loop {
            if let Ok(store) = Store::open(&db_path)
                && !crate::transcribe::inference_active()
            {
                let settings = store.load_settings();
                let stt = &settings.stt;
                let target = crate::transcribe::engine_target(stt, &data_dir);
                let first = target.as_ref().is_some_and(|(_, first)| *first);
                let keep_warm = crate::transcribe::keep_warm_timeout(&stt.keep_warm);
                let idle = |first: bool| {
                    if first {
                        keep_warm
                    } else {
                        Some(keep_warm.map_or(FALLBACK_IDLE, |limit| limit.min(FALLBACK_IDLE)))
                    }
                };
                crate::engine::engine().tidy(
                    target.as_ref().map(|(spec, _)| spec),
                    first && stt.auto_start_server,
                    idle(first),
                );
                // Second, so the speech model gets the graphics card first.
                let lm = &settings.language_models;
                let target = crate::transcribe::cleanup_target(lm, &data_dir);
                let first = target.as_ref().is_some_and(|(_, first)| *first);
                let system = crate::transcribe::cleanup_system(lm, &settings.dictionary.words);
                let cleaner = crate::cleaner::cleaner();
                cleaner.tidy(
                    target.as_ref().map(|(spec, _)| spec),
                    first && stt.auto_start_server,
                    idle(first),
                    &system,
                );
                cleaner.practise(&system, crate::transcribe::inference_active);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Load the chosen local model now (the Start button).
pub fn start_engine(ticket: u64) {
    let loaded = crate::paths::AppPaths::create()
        .map_err(|e| e.to_string())
        .and_then(|paths| {
            let store = Store::open(&paths.db_file()).map_err(|e| e.to_string())?;
            let engine = crate::engine::engine();
            let (spec, _) =
                crate::transcribe::engine_target(&store.load_settings().stt, &paths.data_dir)
                    .ok_or("no local model is ready to run")?;
            engine.start(&spec, ticket)
        });
    if let Err(e) = loaded {
        eprintln!("[engine] start: {e}");
    }
}

/// Load the chosen text cleanup model now (its Start button).
pub fn start_cleaner(ticket: u64) {
    let loaded = crate::paths::AppPaths::create()
        .map_err(|e| e.to_string())
        .and_then(|paths| {
            let store = Store::open(&paths.db_file()).map_err(|e| e.to_string())?;
            let settings = store.load_settings();
            let lm = &settings.language_models;
            let (spec, _) = crate::transcribe::cleanup_target(lm, &paths.data_dir)
                .ok_or("no text cleanup model is ready to run")?;
            let system = crate::transcribe::cleanup_system(lm, &settings.dictionary.words);
            crate::cleaner::cleaner().prepare(&spec, ticket, &system, || {})
        });
    if let Err(e) = loaded {
        eprintln!("[cleanup] start: {e}");
    }
}

/// Commands from background threads to the service's GTK thread.
/// `VoiceOverlay` is `!Send`, so everything pill-related crosses as
/// a message and applies on the main loop.
#[derive(Debug, Clone)]
pub enum PillCmd {
    Show,
    /// Include time queued on the GTK thread in release-to-paste timing.
    Hide(std::time::Instant),
    /// This press could not start recording: say so (i18n tag) now.
    Failed(u64, &'static str),
    /// Escape midway: hide at once, discard worker lands the row.
    Cancel,
    /// The hotkey listener has stopped dispatching for this capture.
    ShortcutCaptureReady([u8; 16]),
    /// Worker finished (success/empty/fail): hide if generation matches,
    /// after showing the failure tag (i18n) when there is one.
    Done(u64, Option<&'static str>),
    Apply(crate::settings::PillPrefs),
}

/// Watch the database for pill preference changes (written by any
/// frontend) and forward snapshots to the GTK thread.
pub fn spawn_pill_watcher(db_path: PathBuf, tx: std::sync::mpsc::Sender<PillCmd>) {
    std::thread::spawn(move || {
        let mut last: Option<crate::settings::PillPrefs> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let Ok(store) = Store::open(&db_path) else {
                continue;
            };
            let current = store.load_settings().preferences.pill;
            if last.as_ref() != Some(&current) {
                last = Some(current.clone());
                eprintln!("[service] pill prefs changed: {current:?}");
                if tx.send(PillCmd::Apply(current)).is_err() {
                    return;
                }
            }
        }
    });
}

/// Service heartbeat file for the home banner (`<state>/service.json`,
/// 5 s cadence): pid, version, boot time, last beat, consecutive
/// engine failures, hotkey listening. Stale/missing = not running.
pub fn spawn_heartbeat(state_dir: PathBuf) {
    let path = state_dir.join("service.json");
    let boot = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let pid = std::process::id();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let body = serde_json::json!({
                "pid": pid,
                "version": crate::APP_VERSION,
                "boot": boot,
                "beat": now,
                    "engine_failures": crate::transcribe::engine_failures(),
                    "hotkeys_listening": crate::transcribe::hotkeys_listening(),
                    "hotkey_problem": crate::hotkey::problem(),
                    "sync_port": SYNC_PORT.load(std::sync::atomic::Ordering::SeqCst),
            });
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&path, body.to_string());
        }
    });
}

/// Read someone else's heartbeat (GUI side). Ok only when fresh
/// (< 15 s): stale or missing means not running.
pub fn read_heartbeat(state_dir: &std::path::Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(state_dir.join("service.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let beat = v.get("beat")?.as_i64()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if now - beat > 15 {
        return None;
    }
    Some(v)
}

// ---------------------------------------------------------------- systemd

const UNIT_NAME: &str = "mywhisper.service";

fn unit_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join(".config/systemd/user")
            .join(UNIT_NAME)
    })
}

fn unit_body(exe: &std::path::Path) -> String {
    format!(
        "[Unit]\n\
         Description=MyWhisper background service (hotkeys, sync, pill)\n\
         After=graphical-session.target\n\
         \n\
         [Service]\n\
         ExecStart={} --service\n\
         Restart=on-failure\n\
         RestartSec=3\n\
         CPUWeight=1000\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exe.display()
    )
}

fn systemctl(args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| format!("systemctl missing: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Install/remove the systemd user unit and enable/disable it.
/// Uses the current executable path, so run this from the binary you
/// want started at login (release install, not a dev target dir).
pub fn ensure_unit_installed() -> Result<String, String> {
    let path = unit_path().ok_or_else(|| "no HOME".to_string())?;
    if path.exists() {
        return Ok("unit already installed".to_string());
    }
    let exe = std::env::current_exe().map_err(|e| format!("own path: {e}"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("mkdir: {e}"))?;
    }
    std::fs::write(&path, unit_body(&exe)).map_err(|e| format!("write unit: {e}"))?;
    systemctl(&["daemon-reload"])?;
    Ok(format!("unit installed ({})", exe.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// R42: a restart rebinds the same port right after the stop.
    #[test]
    fn stopping_the_engine_frees_its_port_at_once() {
        let id = DeviceIdentity::ephemeral();
        let db = std::env::temp_dir().join(format!("mywhisper-engine-{}.db", std::process::id()));
        Store::open(&db).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let serve = {
            let stop = stop.clone();
            let creds = id.creds();
            let db = db.clone();
            std::thread::spawn(move || crate::net::serve(listener, db, creds, "a".into(), &stop))
        };
        drop(SyncEngine {
            stop,
            mdns: None,
            listener: Some(serve),
        });
        // Another test that starts a process can hold a copy for a moment.
        let free = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            TcpListener::bind(("127.0.0.1", port)).is_ok()
        });
        assert!(free, "port still held after stop");
        std::fs::remove_file(&db).ok();
    }
}
