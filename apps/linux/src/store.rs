//! Local state database: the single replicated file.
//!
//! `state.db` holds settings, dictionary, snippets, history and sync
//! metadata. WAL mode with a checkpoint on clean shutdown keeps it
//! safe to replicate with external file-sync tools, and it is the
//! unit the future node-based P2P sync exchanges.
//!
//! Sync model: every mutable record carries `(updated_at_ms,
//! updated_by, deleted)`. Two devices that diverged from a common
//! version exchange record sets; the union converges and concurrent
//! edits to the same key resolve Last-Writer-Wins on
//! `(updated_at_ms, updated_by)`. Deletes are tombstones so they win
//! over concurrent edits only when newer (same LWW rule). A local edit
//! takes a version past the one it replaces (Lamport-style), so it wins
//! even against a clock that runs ahead; incoming versions dated too
//! far ahead are refused. Every synced row also carries a local change
//! counter (`seq`) so rounds can send only what changed.

#[path = "../../../shared/sync_pairing_store.rs"]
mod sync_pairing_store;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::settings::{AppSettings, HistoryEntry, Snippet};

pub(crate) const RESET_DIRS: [&str; 3] = ["models", "bin", "audio"];

/// Milliseconds since the Unix epoch (wall clock). Sync conflict
/// resolution compares these; ties break on node id (total order).
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Incoming versions further ahead of our clock are refused and retried
/// on later rounds: a peer with a broken clock cannot pin a row forever.
const MAX_FUTURE_SKEW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Newest version a merge accepts right now.
fn skew_limit() -> i64 {
    now_ms().saturating_add(MAX_FUTURE_SKEW_MS)
}

fn note_refused(refused: usize) {
    if refused > 0 {
        eprintln!("[sync] refused {refused} versions dated over 7 days ahead; check system clocks");
    }
}

const PRAGMAS: &str = "
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA secure_delete = ON;
";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS words (
    word TEXT PRIMARY KEY,
    updated_at INTEGER NOT NULL DEFAULT 0,
    updated_by TEXT NOT NULL DEFAULT '',
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS snippets (
    trigger TEXT PRIMARY KEY,
    replacement TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL DEFAULT 0,
    updated_by TEXT NOT NULL DEFAULT '',
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS history (
    uuid TEXT PRIMARY KEY,
    text TEXT NOT NULL,
    raw_text TEXT NOT NULL DEFAULT '',
    words INTEGER NOT NULL DEFAULT 0,
    duration_secs INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    discarded INTEGER NOT NULL DEFAULT 0,
    recorded_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now'))
);
CREATE TABLE IF NOT EXISTS devices (
    node_id TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    address TEXT NOT NULL DEFAULT '',
    addresses TEXT NOT NULL DEFAULT '[]',
    trusted INTEGER NOT NULL DEFAULT 0,
    pending INTEGER NOT NULL DEFAULT 0,
    outgoing INTEGER NOT NULL DEFAULT 0,
    pairing_ticket TEXT NOT NULL DEFAULT '',
    pairing_address TEXT NOT NULL DEFAULT '',
    pairing_delivered INTEGER NOT NULL DEFAULT 0,
    introducer INTEGER NOT NULL DEFAULT 0,
    last_seen INTEGER NOT NULL DEFAULT 0,
    last_sync INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sync_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
-- Peers the user removed or rejected: gossip never re-adds them.
CREATE TABLE IF NOT EXISTS revoked (
    node_id TEXT PRIMARY KEY
);
-- Insights read pattern: per-day aggregates over a trailing window.
-- Indexed so it stays a single range scan at any realistic volume.
CREATE INDEX IF NOT EXISTS history_recorded ON history (recorded_at);
";

/// Monotonic data generation: bumped on every mutation (local CRUD
/// and incoming merges). UI pages poll it to refresh lists that
/// changed under them (e.g. words arriving from a sync round).
pub static DATA_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn data_gen() -> u64 {
    DATA_GEN.load(std::sync::atomic::Ordering::SeqCst)
}

fn bump_data_gen() {
    DATA_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Cross-process change token: an explicit counter in `sync_meta`,
/// bumped on every mutation (local CRUD and incoming merges), read
/// fresh on every poll. Unlike `PRAGMA data_version` (which proved
/// unreliable: stale on the writing connection, frozen on `:memory:`),
/// this is plain data and works identically everywhere. Pair with the
/// process-local `data_gen` in UI refresh polls.
pub fn read_gen(store: &Store) -> i64 {
    store
        .conn
        .query_row("SELECT value FROM sync_meta WHERE key = 'gen'", [], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn bump_gen(conn: &Connection) {
    let _ = conn.execute(
        "INSERT INTO sync_meta (key, value) VALUES ('gen', '1')
         ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
        [],
    );
}

/// Sync permission epoch: bumped whenever permission is withdrawn
/// (switch off, reset, peer distrusted or removed). A round captures
/// it before export and aborts if it moved, even if permission is back.
fn bump_epoch(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_meta (key, value) VALUES ('epoch', '1')
         ON CONFLICT (key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
        [],
    )?;
    Ok(())
}

/// Change tracking for incremental sync: every insert or update of a
/// synced row takes the next value of one counter, so a peer asks only
/// for rows changed after the last value it merged. Triggers keep this
/// true for writes by older builds sharing the database too.
fn ensure_change_seq(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "INSERT OR IGNORE INTO sync_meta (key, value) VALUES ('seq', '0');
         INSERT OR IGNORE INTO sync_meta (key, value)
           VALUES ('store_id', lower(hex(randomblob(16))));",
    )?;
    for table in ["words", "snippets", "history"] {
        if !has_column(conn, table, "seq") {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN seq INTEGER NOT NULL DEFAULT 0"),
                [],
            )?;
        }
        let bump = format!(
            "UPDATE sync_meta SET value = CAST(value AS INTEGER) + 1 WHERE key = 'seq';
             UPDATE {table} SET seq = (SELECT CAST(value AS INTEGER) FROM sync_meta
                                       WHERE key = 'seq')
             WHERE rowid = NEW.rowid;"
        );
        conn.execute_batch(&format!(
            "CREATE INDEX IF NOT EXISTS {table}_seq ON {table} (seq);
             CREATE TRIGGER IF NOT EXISTS {table}_seq_insert AFTER INSERT ON {table}
             BEGIN {bump} END;
             CREATE TRIGGER IF NOT EXISTS {table}_seq_update AFTER UPDATE ON {table}
             WHEN NEW.seq = OLD.seq BEGIN {bump} END;"
        ))?;
    }
    Ok(())
}

/// `PRAGMA user_version` once old tombstones are redacted. Older
/// builds write 2 on every open, so a downgrade and upgrade re-runs it.
const TOMBSTONES_REDACTED: i64 = 3;

pub struct Store {
    conn: Connection,
}

/// Databases with a background WAL truncate running, and whether a
/// request arrived during the current attempt.
static WAL_TRUNCATES: Mutex<BTreeMap<PathBuf, bool>> = Mutex::new(BTreeMap::new());

/// Use a short busy timeout because TRUNCATE can hold the write lock
/// while waiting for readers. Open only the existing encrypted DB.
fn truncate_wal_briefly(path: &Path, key: &[u8; 32]) -> rusqlite::Result<bool> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(Duration::from_millis(50))?;
    conn.execute_batch(&key_pragma(key))?;
    Store { conn }.truncate_wal()
}

static HISTORY_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn new_history_uuid(node_id: &str) -> String {
    let seq = HISTORY_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    format!("{}-{}-{seq}", &node_id[..node_id.len().min(16)], now_ms())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!("SELECT {column} FROM {table} LIMIT 0"))
        .is_ok()
}

/// Database encryption key (32 bytes). Order: explicit env override
/// (headless/testing) first, otherwise the OS keyring, creating and
/// storing a random key on first run.
///
/// Linux uses the D-Bus Secret Service via `dbus-secret-service-keyring-store`
/// (same collection and service/username attributes as the previous zbus
/// backend, so existing `mywhisper/state-db` credentials remain readable).
/// macOS and Windows use their native stores through `keyring-core`.
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
fn ensure_default_store() -> Result<(), String> {
    use std::sync::OnceLock;
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.get().is_none() {
        match dbus_secret_service_keyring_store::Store::new() {
            Ok(store) => {
                keyring_core::set_default_store(store);
                let _ = DONE.set(());
            }
            Err(e) => {
                return Err(format!(
                    "keyring unavailable: {e} (is a Secret Service running?)"
                ));
            }
        }
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn ensure_default_store() -> Result<(), String> {
    use std::sync::OnceLock;
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.get().is_none() {
        match apple_native_keyring_store::keychain::Store::new() {
            Ok(store) => {
                keyring_core::set_default_store(store);
                let _ = DONE.set(());
            }
            Err(e) => return Err(format!("keyring unavailable: {e}")),
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn ensure_default_store() -> Result<(), String> {
    use std::sync::OnceLock;
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.get().is_none() {
        match windows_native_keyring_store::Store::new() {
            Ok(store) => {
                keyring_core::set_default_store(store);
                let _ = DONE.set(());
            }
            Err(e) => return Err(format!("keyring unavailable: {e}")),
        }
    }
    Ok(())
}

#[cfg(not(any(
    all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ),
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
)))]
fn ensure_default_store() -> Result<(), String> {
    Err("keyring unavailable: unsupported platform".to_string())
}

fn db_key(db: &Path) -> Result<[u8; 32], String> {
    if let Ok(hexkey) = std::env::var("MYWHISPER_DB_KEY") {
        return hex_decode_key(&hexkey)
            .ok_or_else(|| "MYWHISPER_DB_KEY must be 64 hex chars".to_string());
    }
    ensure_default_store()?;
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    let entry = keyring_core::Entry::new("mywhisper", "state-db")
        .map_err(|e| format!("keyring unavailable: {e} (is a Secret Service running?)"))?;
    #[cfg(not(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )))]
    let entry = keyring_core::Entry::new("mywhisper", "state-db")
        .map_err(|e| format!("keyring unavailable: {e}"))?;
    get_or_create_key(
        db,
        || match entry.get_password() {
            Ok(stored) => Ok(Some(stored)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("keyring read failed: {e}")),
        },
        |hex| {
            entry
                .set_password(hex)
                .map_err(|e| format!("keyring store failed: {e}"))
        },
    )
}

/// Read the database key, or mint one on first run. `db-key.lock`
/// serializes racing first runs so a later key never overwrites one
/// that already encrypts the database, and a new key is returned only
/// after the keyring hands it back.
fn get_or_create_key(
    db: &Path,
    get: impl Fn() -> Result<Option<String>, String>,
    set: impl Fn(&str) -> Result<(), String>,
) -> Result<[u8; 32], String> {
    let _lock = crate::private_fs::lock(&db.with_file_name("db-key.lock"))
        .map_err(|e| format!("db key lock: {e}"))?;
    if let Some(stored) = get()? {
        return hex_decode_key(&stored)
            .ok_or_else(|| "keyring holds a malformed db key".to_string());
    }
    if holds_encrypted_data(db).map_err(|e| format!("inspect {}: {e}", db.display()))? {
        // A new key cannot open it, and storing one hides the loss.
        return Err("keyring has no key for the existing encrypted database".to_string());
    }
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| format!("rng: {e}"))?;
    let hex = hex_encode(&raw);
    set(&hex)?;
    match get()? {
        Some(stored) if stored == hex => Ok(raw),
        _ => Err("keyring did not keep the new db key".to_string()),
    }
}

/// A non-empty database file without the plaintext SQLite header.
fn holds_encrypted_data(db: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let file = match crate::private_fs::open_regular(db) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut header = Vec::new();
    file.take(16).read_to_end(&mut header)?;
    Ok(!header.is_empty() && header != b"SQLite format 3\0")
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0xf) as usize] as char);
    }
    out
}

fn hex_decode_key(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 {
        return None;
    }
    let b = s.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = (hex_val(b[2 * i])? << 4) | hex_val(b[2 * i + 1])?;
    }
    Some(out)
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn key_pragma(key: &[u8; 32]) -> String {
    format!("PRAGMA key = \"x'{}'\"", hex_encode(key))
}

fn is_not_a_database(e: &rusqlite::Error) -> bool {
    format!("{e:?}").contains("not a database")
}

/// Encrypt a legacy plaintext database in place via a temp file:
/// attach fresh encrypted db, export, atomically replace.
fn migrate_plaintext_to_encrypted(path: &Path, key: &[u8; 32]) -> rusqlite::Result<()> {
    let tmp = path.with_extension("db.migrating");
    let _ = std::fs::remove_file(&tmp);
    let plain = Connection::open(path)?;
    let attach = format!(
        "ATTACH DATABASE '{}' AS enc KEY \"x'{}'\"",
        tmp.to_string_lossy().replace('\'', "''"),
        hex_encode(key)
    );
    plain.execute_batch(&attach)?;
    plain.query_row("SELECT sqlcipher_export('enc')", [], |_| Ok(()))?;
    plain.execute_batch("DETACH enc")?;
    drop(plain);
    std::fs::rename(&tmp, path)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(format!("replace db: {e}").into()))?;
    Ok(())
}

/// Bring any older schema up to date. Every step is idempotent and
/// runs inside the caller's transaction on each open.
fn migrate_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)?;
    // SQLite has no ADD COLUMN IF NOT EXISTS.
    for (table, column, ddl) in [
        ("words", "updated_at", "INTEGER NOT NULL DEFAULT 0"),
        ("words", "updated_by", "TEXT NOT NULL DEFAULT ''"),
        ("words", "deleted", "INTEGER NOT NULL DEFAULT 0"),
        ("snippets", "updated_at", "INTEGER NOT NULL DEFAULT 0"),
        ("snippets", "updated_by", "TEXT NOT NULL DEFAULT ''"),
        ("snippets", "deleted", "INTEGER NOT NULL DEFAULT 0"),
        ("snippets", "replacement", "TEXT NOT NULL DEFAULT ''"),
        ("history", "duration_secs", "INTEGER NOT NULL DEFAULT 0"),
        ("history", "raw_text", "TEXT NOT NULL DEFAULT ''"),
        ("history", "deleted", "INTEGER NOT NULL DEFAULT 0"),
        ("history", "discarded", "INTEGER NOT NULL DEFAULT 0"),
        ("history", "uuid", "TEXT"),
        ("devices", "address", "TEXT NOT NULL DEFAULT ''"),
        ("devices", "addresses", "TEXT NOT NULL DEFAULT '[]'"),
        ("devices", "trusted", "INTEGER NOT NULL DEFAULT 0"),
        ("devices", "pending", "INTEGER NOT NULL DEFAULT 0"),
        ("devices", "outgoing", "INTEGER NOT NULL DEFAULT 0"),
        ("devices", "pairing_ticket", "TEXT NOT NULL DEFAULT ''"),
        ("devices", "pairing_address", "TEXT NOT NULL DEFAULT ''"),
        ("devices", "pairing_delivered", "INTEGER NOT NULL DEFAULT 0"),
        ("devices", "introducer", "INTEGER NOT NULL DEFAULT 0"),
        ("devices", "last_sync", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !has_column(conn, table, column) {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {column} {ddl}"),
                [],
            )?;
        }
    }
    // History gained a uuid primary key after v1 (which used an integer
    // id). Backfill deterministic uuids for legacy rows, including rows an
    // older build left NULL when it stopped between ALTER and UPDATE.
    if has_column(conn, "history", "id") {
        conn.execute(
            "UPDATE history SET uuid = 'legacy-' || id || '-' || recorded_at
             WHERE uuid IS NULL",
            [],
        )?;
    }
    conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS history_uuid ON history (uuid)",
        [],
    )?;
    // Rows predating raw_text carry the final text as raw (the
    // pipeline was passthrough then, so this is exact).
    conn.execute(
        "UPDATE history SET raw_text = text WHERE raw_text = '' AND text <> ''",
        [],
    )?;
    ensure_change_seq(conn)
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        // Racing first runs and the plaintext rewrite must not interleave.
        let _init = crate::private_fs::lock(&path.with_extension("db.init.lock")).map_err(|e| {
            rusqlite::Error::ToSqlConversionFailure(format!("db init lock: {e}").into())
        })?;
        Self::open_locked(path)
    }

    fn open_locked(path: &Path) -> rusqlite::Result<Self> {
        let key = db_key(path)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(format!("db key: {e}").into()))?;
        let fresh = !path.exists();
        let conn = Connection::open(path)?;
        conn.execute_batch(&key_pragma(&key))?;
        // Probing a wrongly-keyed (or plaintext) file fails here.
        let probe = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        });
        if let Err(err) = probe
            && !fresh
        {
            if is_not_a_database(&err) {
                drop(conn);
                // Encrypted header + failed probe = wrong key, not plaintext.
                if holds_encrypted_data(path).unwrap_or(false) {
                    return Err(rusqlite::Error::ToSqlConversionFailure(
                        format!(
                            "db key does not open {} (keyring entry mywhisper/state-db replaced or lost?)",
                            path.display()
                        )
                        .into(),
                    ));
                }
                eprintln!("[store] plaintext database found, encrypting in place");
                migrate_plaintext_to_encrypted(path, &key)?;
                return Self::open_locked(path);
            }
            return Err(err);
        }
        conn.execute_batch(PRAGMAS)?;
        // One transaction: a crash or error mid-migration leaves the
        // previous schema intact, never a half-migrated one.
        let tx =
            rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate)?;
        migrate_schema(&tx)?;
        tx.commit()?;
        Ok(Self { conn })
    }

    /// One-time migration: older builds kept transcript text in
    /// tombstones; drop it. Slow on big histories, so the app runs it
    /// off the UI thread at startup; exports redact meanwhile.
    pub fn redact_old_tombstones(&self) -> rusqlite::Result<usize> {
        // The version check, scrub and bump commit together.
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version >= TOMBSTONES_REDACTED {
            return Ok(0);
        }
        let n = tx.execute(
            "UPDATE history SET text = '', raw_text = ''
             WHERE deleted = 1 AND (text <> '' OR raw_text <> '')",
            [],
        )?;
        tx.execute_batch(&format!("PRAGMA user_version = {TOMBSTONES_REDACTED}"))?;
        tx.commit()?;
        if n > 0 {
            self.truncate_wal_soon();
        }
        Ok(n)
    }

    /// Checkpoint the WAL back into the database file. Call on clean
    /// shutdown so replicators always see a complete file.
    pub fn checkpoint(&self) -> rusqlite::Result<()> {
        self.truncate_wal().map(|_| ())
    }

    /// `wal_checkpoint(TRUNCATE)`; false when readers kept it from
    /// finishing (the WAL may still hold old pages).
    pub fn truncate_wal(&self) -> rusqlite::Result<bool> {
        let busy: i64 = self
            .conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        Ok(busy == 0)
    }

    /// Deleted text can linger in WAL frames: truncate the WAL on a
    /// background thread, retrying while readers block it. One thread
    /// per database; requests made while it runs make it go once more.
    fn truncate_wal_soon(&self) {
        let Some(path) = self
            .conn
            .path()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
        else {
            return;
        };
        {
            let mut pending = WAL_TRUNCATES.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(again) = pending.get_mut(&path) {
                *again = true;
                return;
            }
            pending.insert(path.clone(), false);
        }
        std::thread::spawn(move || {
            loop {
                let done = (0..30).any(|attempt| {
                    if attempt > 0 {
                        std::thread::sleep(Duration::from_secs(2));
                    }
                    !path.exists()
                        || db_key(&path)
                            .is_ok_and(|key| truncate_wal_briefly(&path, &key).unwrap_or(false))
                });
                if !done {
                    eprintln!("[store] WAL truncate kept failing; next checkpoint retries");
                }
                let mut pending = WAL_TRUNCATES.lock().unwrap_or_else(|e| e.into_inner());
                if pending.get_mut(&path).is_some_and(std::mem::take) {
                    continue;
                }
                pending.remove(&path);
                return;
            }
        });
    }

    /// Authoritative sync switch for the engine. Fails closed: a
    /// settings row that cannot be read or decoded means off. Only a
    /// fresh store with no settings yet gets the default.
    pub fn sync_enabled(&self) -> bool {
        match self.saved_settings() {
            Ok(Some(settings)) => settings.sync.enabled,
            Ok(None) => crate::settings::SyncSettings::default().enabled,
            Err(_) => false,
        }
    }

    fn saved_settings(&self) -> rusqlite::Result<Option<AppSettings>> {
        self.conn
            .query_row("SELECT value FROM kv WHERE key = 'settings'", [], |row| {
                let json: String = row.get(0)?;
                decode_settings(&json)
                    .map(|(settings, _)| settings)
                    .map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })
            })
            .optional()
    }

    pub fn sync_epoch(&self) -> rusqlite::Result<i64> {
        let value: Option<String> = self
            .conn
            .query_row("SELECT value FROM sync_meta WHERE key = 'epoch'", [], |r| {
                r.get(0)
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?;
        Ok(value.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    pub(crate) fn capture_reset_stamp(&self) -> rusqlite::Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT value FROM sync_meta WHERE key = 'capture_reset'",
                [],
                |row| row.get(0),
            )
            .optional()
    }

    /// Read the provider config and its reset stamp from one snapshot.
    pub(crate) fn capture_settings(
        &self,
    ) -> rusqlite::Result<(crate::settings::SttSettings, Option<String>)> {
        let snapshot = self.conn.unchecked_transaction()?;
        let stamp = self.capture_reset_stamp()?;
        let stt = self.load_settings().stt;
        snapshot.commit()?;
        Ok((stt, stamp))
    }

    /// Take the write lock before checking permission for a merge batch.
    pub fn begin_merge(&self) -> rusqlite::Result<rusqlite::Transaction<'_>> {
        rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate)
    }

    // -- settings (JSON blob under kv['settings']) -------------------------

    pub fn load_settings(&self) -> AppSettings {
        let mut settings = match self.saved_settings() {
            Ok(settings) => settings.unwrap_or_else(|| {
                let mut settings = AppSettings::default();
                // Nothing saved, but the default model of earlier versions
                // is there: it is the one in use.
                let base = crate::stt::find_model("base");
                let data_dir = self.conn.path().and_then(|path| Path::new(path).parent());
                if let (Some(base), Some(data_dir)) = (base, data_dir)
                    && crate::stt::is_installed(data_dir, base)
                {
                    settings.stt.local_provider = crate::settings::LocalSttProvider::OpenAi;
                    settings.stt.whisper_model = base.id.to_string();
                }
                settings
            }),
            Err(_) => {
                let mut settings = AppSettings::default();
                settings.sync.enabled = false;
                settings
            }
        };
        // Old default left Ollama thinking unset: force off (new
        // default). Runs every load, so existing installs migrate.
        for e in &mut settings.language_models.entries {
            if matches!(e.kind, crate::settings::LlmKind::Ollama) && e.thinking.is_none() {
                e.thinking = Some(false);
            }
        }
        // Pre-list configs seed one entry from legacy fields.
        settings.language_models.ensure_seed();
        settings.stt.ensure_seed();
        // Typed tables are authoritative for dictionary content.
        settings.dictionary.words = self.load_words().unwrap_or_default();
        settings.dictionary.snippets = self.load_snippets().unwrap_or_default();
        // Pre-per-vendor databases stored Parakeet for everything
        // sherpa; Cohere gets its own vendor now.
        if matches!(
            settings.stt.local_provider,
            crate::settings::LocalSttProvider::Nvidia
        ) && settings.stt.parakeet_model == "cohere-transcribe-03-2026"
        {
            settings.stt.local_provider = crate::settings::LocalSttProvider::Cohere;
        }
        settings
    }

    /// Persist the settings blob. Versioned tables (words/snippets)
    /// are NOT touched here: they are authoritative and already carry
    /// their own timestamps from CRUD/merge paths. Rewriting them on
    /// every settings save would mint fresh versions and could clobber
    /// a peer's concurrent edit on the next sync.
    pub fn save_settings(&self, settings: &AppSettings) -> rusqlite::Result<()> {
        let mut value = serde_json::to_value(settings).map_err(|e| {
            rusqlite::Error::ToSqlConversionFailure(format!("settings serialize: {e}").into())
        })?;
        stash_local_vendor(&mut value);
        let json = value.to_string();
        // Switch-off and its epoch bump commit together, so no round
        // sees one without the other. `reset_all_data` already holds a
        // transaction; SQLite cannot nest them. Take the write lock before
        // reading the old blob so a concurrent writer cannot stale it.
        let tx = if self.conn.is_autocommit() {
            Some(rusqlite::Transaction::new_unchecked(
                &self.conn,
                rusqlite::TransactionBehavior::Immediate,
            )?)
        } else {
            None
        };
        // A blob this build could not read verbatim may hold fields a
        // newer build or a manual repair needs: keep it before rewriting.
        let stored: Option<String> = self
            .conn
            .query_row("SELECT value FROM kv WHERE key = 'settings'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(stored) = stored.filter(|raw| !matches!(decode_settings(raw), Ok((_, false)))) {
            self.conn.execute(
                "INSERT INTO kv (key, value) VALUES ('settings.backup', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [&stored],
            )?;
        }
        if !settings.sync.enabled {
            bump_epoch(&self.conn)?;
        }
        self.conn.execute(
            "INSERT INTO kv (key, value) VALUES ('settings', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [&json],
        )?;
        match tx {
            Some(tx) => tx.commit(),
            None => Ok(()),
        }
    }

    // -- dictionary ----------------------------------------------------------

    pub fn load_words(&self) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT word FROM words WHERE deleted = 0 ORDER BY word")?;
        stmt.query_map([], |row| row.get(0))?.collect()
    }

    /// Local write: add or resurrect a word.
    pub fn upsert_word(&self, word: &str, node_id: &str) -> rusqlite::Result<()> {
        self.put_word_local(word, false, node_id)
    }

    /// Local write: tombstone a word (propagates as a delete).
    pub fn delete_word(&self, word: &str, node_id: &str) -> rusqlite::Result<()> {
        self.put_word_local(word, true, node_id)
    }

    /// A local edit outranks the version it replaces: its version is
    /// past both our clock and the stored one, in one statement.
    fn put_word_local(&self, word: &str, deleted: bool, node_id: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO words (word, updated_at, updated_by, deleted)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (word) DO UPDATE SET
               updated_at = MAX(excluded.updated_at, MIN(updated_at, ?5) + 1),
               updated_by = excluded.updated_by,
               deleted = excluded.deleted",
            (word, now_ms(), node_id, deleted as i64, skew_limit()),
        )?;
        bump_data_gen();
        bump_gen(&self.conn);
        Ok(())
    }

    pub fn load_snippets(&self) -> rusqlite::Result<Vec<Snippet>> {
        let mut stmt = self.conn.prepare(
            "SELECT trigger, replacement FROM snippets WHERE deleted = 0 ORDER BY trigger",
        )?;
        stmt.query_map([], |row| {
            Ok(Snippet {
                trigger: row.get(0)?,
                replacement: row.get(1)?,
            })
        })?
        .collect()
    }

    /// Local write: add/update a snippet.
    pub fn upsert_snippet(
        &self,
        trigger: &str,
        replacement: &str,
        node_id: &str,
    ) -> rusqlite::Result<()> {
        self.put_snippet_local(trigger, replacement, false, node_id)
    }

    /// Local write: tombstone a snippet.
    pub fn delete_snippet(&self, trigger: &str, node_id: &str) -> rusqlite::Result<()> {
        self.put_snippet_local(trigger, "", true, node_id)
    }

    /// Same versioning as `put_word_local`.
    fn put_snippet_local(
        &self,
        trigger: &str,
        replacement: &str,
        deleted: bool,
        node_id: &str,
    ) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO snippets (trigger, replacement, updated_at, updated_by, deleted)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (trigger) DO UPDATE SET
               replacement = excluded.replacement,
               updated_at = MAX(excluded.updated_at, MIN(updated_at, ?6) + 1),
               updated_by = excluded.updated_by,
               deleted = excluded.deleted",
            (
                trigger,
                replacement,
                now_ms(),
                node_id,
                deleted as i64,
                skew_limit(),
            ),
        )?;
        bump_data_gen();
        bump_gen(&self.conn);
        Ok(())
    }

    // -- history (append-only, union by uuid) ---------------------------------

    pub fn load_history(
        &self,
        limit: usize,
        include_discarded: bool,
    ) -> rusqlite::Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT uuid, text, raw_text, datetime(recorded_at, 'unixepoch'), words,
                    duration_secs, recorded_at, discarded
             FROM history WHERE deleted = 0 AND (discarded = 0 OR ?1)
             ORDER BY recorded_at DESC LIMIT ?2",
        )?;
        stmt.query_map([include_discarded as i64, limit as i64], |row| {
            Ok(HistoryEntry {
                uuid: row.get(0)?,
                text: row.get(1)?,
                raw_text: row.get(2)?,
                date_label: row.get(3)?,
                word_count: row.get(4)?,
                duration_secs: row.get(5)?,
                recorded_at: row.get(6)?,
                discarded: row.get(7)?,
            })
        })?
        .collect()
    }

    /// Local delete: identity-only tombstone, so the row stays deleted
    /// across sync (union-by-uuid would otherwise resurrect it from a
    /// peer) while its transcript text is gone.
    pub fn delete_history(&self, uuid: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE history SET deleted = 1, text = '', raw_text = '' WHERE uuid = ?1",
            [uuid],
        )?;
        bump_data_gen();
        bump_gen(&self.conn);
        self.truncate_wal_soon();
        Ok(())
    }

    /// Undo of `delete_history`, from the entry as it was shown. A deleted
    /// uuid stays deleted on every synced device, so this is a new row
    /// with the old text and time. Returns its uuid.
    pub fn restore_history(
        &self,
        entry: &crate::settings::HistoryEntry,
        node_id: &str,
    ) -> rusqlite::Result<String> {
        let uuid = new_history_uuid(node_id);
        self.apply_history(&[HistoryRecord {
            uuid: uuid.clone(),
            text: entry.text.clone(),
            raw_text: entry.raw_text.clone(),
            words: entry.word_count,
            duration_secs: entry.duration_secs,
            deleted: false,
            discarded: entry.discarded,
            recorded_at: entry.recorded_at,
        }])?;
        Ok(uuid)
    }

    /// Delete history rows with no duration (pre-fix data that pins
    /// words-per-minute at 0). Returns rows removed.
    pub fn delete_zero_duration_history(&self) -> rusqlite::Result<usize> {
        self.conn
            .execute("DELETE FROM history WHERE duration_secs <= 0", [])
    }

    /// Clear all transcript history (tombstones survive: dropping
    /// them would resurrect peers' rows on next sync). Returns rows
    /// removed.
    pub fn clear_history(&self) -> rusqlite::Result<usize> {
        let n = self.conn.execute(
            "UPDATE history SET deleted = 1, text = '', raw_text = '' WHERE deleted = 0",
            [],
        )?;
        bump_data_gen();
        bump_gen(&self.conn);
        self.truncate_wal_soon();
        Ok(n)
    }

    /// Distinct local calendar days with at least one entry,
    /// newest first. Feeds the streak calculation.
    pub fn active_days(&self) -> rusqlite::Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT CAST(strftime('%s', recorded_at, 'unixepoch', 'localtime') AS INTEGER) / 86400 FROM history WHERE deleted = 0 AND discarded = 0 ORDER BY 1 DESC")?;
        stmt.query_map([], |row| row.get(0))?.collect()
    }

    /// Per-day aggregates for the insights heatmap: `(epoch_day,
    /// total_words, dictation_count)`, ascending, trailing `days`.
    /// Single indexed range scan -- no per-day queries.
    pub fn daily_aggregates(&self, days: u32) -> rusqlite::Result<Vec<(i64, i64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT CAST(strftime('%s', recorded_at, 'unixepoch', 'localtime') AS INTEGER) / 86400 AS day,
                    COALESCE(SUM(words), 0),
                    COUNT(*)
             FROM history
             WHERE deleted = 0 AND discarded = 0 AND recorded_at >= strftime('%s', 'now', ?1)
             GROUP BY day
             ORDER BY day",
        )?;
        stmt.query_map([format!("-{days} days")], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect()
    }

    /// Activity totals use the whole saved history. Zero-duration legacy
    /// entries count toward words/dictations but cannot measure speaking speed.
    pub fn usage_stats(&self) -> rusqlite::Result<crate::settings::UsageStats> {
        self.conn.query_row(
            "SELECT COALESCE(SUM(words), 0), COUNT(*),
                    COALESCE(SUM(CASE WHEN duration_secs > 0 THEN words ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN duration_secs > 0 THEN duration_secs ELSE 0 END), 0)
             FROM history WHERE deleted = 0 AND discarded = 0",
            [],
            |row| {
                let words = row.get::<_, i64>(0)?.max(0) as u64;
                let count = row.get::<_, i64>(1)?.max(0) as u64;
                let measured_words = row.get::<_, i64>(2)?.max(0) as u64;
                let seconds = row.get::<_, i64>(3)?.max(0) as u64;
                Ok(crate::settings::UsageStats {
                    words_spoken: words,
                    dictations: count,
                    words_per_minute: if seconds > 0 {
                        measured_words as f64 * 60.0 / seconds as f64
                    } else {
                        0.0
                    },
                    streak_days: 0,
                })
            },
        )
    }

    /// Local write: append one entry. The uuid embeds the node id so
    /// concurrently recorded entries never collide.
    pub fn add_history(
        &self,
        raw_text: &str,
        text: &str,
        words: u32,
        duration_secs: i64,
        node_id: &str,
    ) -> rusqlite::Result<String> {
        self.add_history_full(raw_text, text, words, duration_secs, false, node_id)
    }

    pub(crate) fn may_retain_audio(&self, uuid: &str) -> rusqlite::Result<bool> {
        if !self.saved_settings()?.is_some_and(|settings| {
            settings.privacy.history_enabled && settings.privacy.keep_audio_recordings
        }) {
            return Ok(false);
        }
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM history WHERE uuid = ?1 AND deleted = 0 AND discarded = 0)",
            [uuid],
            |row| row.get(0),
        )
    }

    /// Publish a prepared audio file under the same SQLite write lock
    /// as preference updates and history removal. The file body is
    /// written before taking this lock.
    pub(crate) fn publish_retained_audio(
        &self,
        uuid: &str,
        publish: impl FnOnce() -> std::io::Result<()>,
    ) -> Result<bool, String> {
        let _tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )
        .map_err(|e| e.to_string())?;
        if !self.may_retain_audio(uuid).map_err(|e| e.to_string())? {
            return Ok(false);
        }
        publish().map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// Discarded (cancelled-midway) row: no text, no words, but a real
    /// duration. No audio is ever stored (RAM-only capture posture —
    /// stricter than the reference, which keeps the clip).
    pub fn add_discarded(&self, duration_secs: i64, node_id: &str) -> rusqlite::Result<String> {
        self.add_history_full("", "", 0, duration_secs, true, node_id)
    }

    fn add_history_full(
        &self,
        raw_text: &str,
        text: &str,
        words: u32,
        duration_secs: i64,
        discarded: bool,
        node_id: &str,
    ) -> rusqlite::Result<String> {
        let uuid = new_history_uuid(node_id);
        self.apply_history(&[HistoryRecord {
            uuid: uuid.clone(),
            text: text.to_string(),
            raw_text: raw_text.to_string(),
            words,
            duration_secs,
            deleted: false,
            discarded,
            recorded_at: now_ms() / 1000,
        }])?;
        Ok(uuid)
    }

    /// Reset all user data: history, words, snippets, stored settings,
    /// replaced by `fresh` in the same transaction. Tombstones survive
    /// so paired devices cannot resurrect earlier deletions, and
    /// devices/sync_meta survive (topology, not data). Callers reset
    /// in-memory state to `fresh`.
    pub fn reset_all_data(&self, fresh: &AppSettings) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for table in ["history", "words", "snippets"] {
            tx.execute(&format!("DELETE FROM {table} WHERE deleted = 0"), [])?;
        }
        tx.execute("DELETE FROM kv", [])?;
        // Pull peers' full state again, as before incremental sync.
        tx.execute("DELETE FROM sync_meta WHERE key LIKE 'since:%'", [])?;
        self.save_settings(fresh)?;
        // Rounds already past their checks must not send pre-reset data.
        bump_epoch(&tx)?;
        tx.execute(
            "INSERT INTO sync_meta (key, value) VALUES ('capture_reset', hex(randomblob(16)))
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [],
        )?;
        for dir in RESET_DIRS {
            tx.execute(
                "INSERT OR IGNORE INTO sync_meta (key, value) VALUES (?1, '1')",
                [format!("reset_cleanup:{dir}")],
            )?;
        }
        tx.commit()?;
        bump_data_gen();
        bump_gen(&self.conn);
        self.truncate_wal_soon();
        Ok(())
    }

    pub(crate) fn pending_reset_dirs(&self) -> rusqlite::Result<Vec<&'static str>> {
        let mut query = self
            .conn
            .prepare("SELECT EXISTS(SELECT 1 FROM sync_meta WHERE key = ?1)")?;
        let mut pending = Vec::new();
        for dir in RESET_DIRS {
            if query.query_row([format!("reset_cleanup:{dir}")], |row| row.get(0))? {
                pending.push(dir);
            }
        }
        Ok(pending)
    }

    pub(crate) fn complete_reset_dir(&self, dir: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM sync_meta WHERE key = ?1",
            [format!("reset_cleanup:{dir}")],
        )?;
        Ok(())
    }

    /// Delete rows older than `days` (auto-delete transcripts).
    /// Tombstones survive: dropping them would resurrect peers' rows.
    pub fn purge_old_history(&self, days: u32) -> rusqlite::Result<usize> {
        let count = self.conn.execute(
            "UPDATE history SET deleted = 1, text = '', raw_text = ''
             WHERE deleted = 0 AND recorded_at < strftime('%s', 'now', ?1)",
            [format!("-{days} days")],
        )?;
        if count > 0 {
            bump_data_gen();
            bump_gen(&self.conn);
            self.truncate_wal_soon();
        }
        Ok(count)
    }

    // -- sync: export + LWW apply --------------------------------------------

    pub fn export_words(&self) -> rusqlite::Result<Vec<WordRecord>> {
        self.words_since(-1)
    }

    pub fn export_snippets(&self) -> rusqlite::Result<Vec<SnippetRecord>> {
        self.snippets_since(-1)
    }

    pub fn export_history(&self) -> rusqlite::Result<Vec<HistoryRecord>> {
        self.history_since(-1)
    }

    /// Rows changed after `since` (all rows when it names another store
    /// or a counter ahead of ours) and the mark they bring a peer up to.
    /// One snapshot, so the mark covers exactly the rows returned.
    pub fn export_changes(&self, since: Option<&SyncMark>) -> rusqlite::Result<Changes> {
        let snapshot = self.conn.unchecked_transaction()?;
        let mark: SyncMark = self.conn.query_row(
            "SELECT (SELECT value FROM sync_meta WHERE key = 'store_id'),
                    (SELECT CAST(value AS INTEGER) FROM sync_meta WHERE key = 'seq')",
            [],
            |r| {
                Ok(SyncMark {
                    store: r.get(0)?,
                    seq: r.get(1)?,
                })
            },
        )?;
        let from = match since {
            Some(s) if s.store == mark.store && s.seq <= mark.seq => s.seq,
            _ => -1,
        };
        let changes = Changes {
            words: self.words_since(from)?,
            snippets: self.snippets_since(from)?,
            history: self.history_since(from)?,
            mark,
        };
        snapshot.commit()?;
        Ok(changes)
    }

    /// The mark of the last complete merge from `node_id`, if any.
    pub fn peer_mark(&self, node_id: &str) -> rusqlite::Result<Option<SyncMark>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM sync_meta WHERE key = 'since:' || ?1",
                [node_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|raw| serde_json::from_str(&raw).ok()))
    }

    pub fn set_peer_mark(&self, node_id: &str, mark: &SyncMark) -> rusqlite::Result<()> {
        let raw = serde_json::to_string(mark)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
        self.conn.execute(
            "INSERT INTO sync_meta (key, value) VALUES ('since:' || ?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            (node_id, raw),
        )?;
        Ok(())
    }

    fn words_since(&self, since: i64) -> rusqlite::Result<Vec<WordRecord>> {
        let mut stmt = self
            .conn
            .prepare("SELECT word, updated_at, updated_by, deleted FROM words WHERE seq > ?1")?;
        stmt.query_map([since], |row| {
            Ok(WordRecord {
                word: row.get(0)?,
                updated_at: row.get(1)?,
                updated_by: row.get(2)?,
                deleted: row.get::<_, i64>(3)? != 0,
            })
        })?
        .collect()
    }

    fn snippets_since(&self, since: i64) -> rusqlite::Result<Vec<SnippetRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT trigger, replacement, updated_at, updated_by, deleted FROM snippets
             WHERE seq > ?1",
        )?;
        stmt.query_map([since], |row| {
            Ok(SnippetRecord {
                trigger: row.get(0)?,
                replacement: row.get(1)?,
                updated_at: row.get(2)?,
                updated_by: row.get(3)?,
                deleted: row.get::<_, i64>(4)? != 0,
            })
        })?
        .collect()
    }

    fn history_since(&self, since: i64) -> rusqlite::Result<Vec<HistoryRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT uuid,
                    CASE WHEN deleted THEN '' ELSE text END,
                    CASE WHEN deleted THEN '' ELSE raw_text END,
                    words, duration_secs, deleted, discarded, recorded_at
             FROM history WHERE seq > ?1",
        )?;
        stmt.query_map([since], |row| {
            Ok(HistoryRecord {
                uuid: row.get(0)?,
                text: row.get(1)?,
                raw_text: row.get(2)?,
                words: row.get(3)?,
                duration_secs: row.get(4)?,
                deleted: row.get(5)?,
                discarded: row.get(6)?,
                recorded_at: row.get(7)?,
            })
        })?
        .collect()
    }

    /// Merge remote word records. Union converges; concurrent edits to
    /// the same word resolve to the newer `(updated_at, updated_by)`,
    /// compared inside the upsert so no other writer can interleave.
    /// Returns how many records were refused as dated too far ahead.
    pub fn apply_words(&self, records: &[WordRecord]) -> rusqlite::Result<usize> {
        let limit = skew_limit();
        let mut refused = 0;
        for r in records {
            if r.updated_at > limit {
                refused += 1;
                continue;
            }
            self.conn.execute(
                "INSERT INTO words (word, updated_at, updated_by, deleted)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (word) DO UPDATE SET
                   updated_at = excluded.updated_at,
                   updated_by = excluded.updated_by,
                   deleted = excluded.deleted
                 WHERE (excluded.updated_at, excluded.updated_by)
                       > (words.updated_at, words.updated_by)",
                (&r.word, r.updated_at, &r.updated_by, r.deleted as i64),
            )?;
        }
        note_refused(refused);
        bump_data_gen();
        bump_gen(&self.conn);
        Ok(refused)
    }

    /// Same rule as `apply_words`.
    pub fn apply_snippets(&self, records: &[SnippetRecord]) -> rusqlite::Result<usize> {
        let limit = skew_limit();
        let mut refused = 0;
        for r in records {
            if r.updated_at > limit {
                refused += 1;
                continue;
            }
            self.conn.execute(
                "INSERT INTO snippets (trigger, replacement, updated_at, updated_by, deleted)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (trigger) DO UPDATE SET
                   replacement = excluded.replacement,
                   updated_at = excluded.updated_at,
                   updated_by = excluded.updated_by,
                   deleted = excluded.deleted
                 WHERE (excluded.updated_at, excluded.updated_by)
                       > (snippets.updated_at, snippets.updated_by)",
                (
                    &r.trigger,
                    &r.replacement,
                    r.updated_at,
                    &r.updated_by,
                    r.deleted as i64,
                ),
            )?;
        }
        note_refused(refused);
        bump_data_gen();
        bump_gen(&self.conn);
        Ok(refused)
    }

    /// Merge remote history: union on uuid. `deleted`/`discarded` only
    /// ever turn on (OR-merge, order-independent), and tombstones never
    /// keep transcript text, even when an older peer sends it.
    pub fn apply_history(&self, records: &[HistoryRecord]) -> rusqlite::Result<()> {
        for r in records {
            self.conn.execute(
                "INSERT INTO history (uuid, text, raw_text, words, duration_secs, deleted, discarded, recorded_at)
                 VALUES (?1, CASE WHEN ?6 THEN '' ELSE ?2 END, CASE WHEN ?6 THEN '' ELSE ?3 END,
                         ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (uuid) DO UPDATE
                 SET deleted = MAX(deleted, excluded.deleted),
                     discarded = MAX(discarded, excluded.discarded),
                     text = CASE WHEN excluded.deleted = 1 THEN '' ELSE text END,
                     raw_text = CASE WHEN excluded.deleted = 1 THEN '' ELSE raw_text END
                 WHERE excluded.deleted > deleted OR excluded.discarded > discarded",
                (
                    &r.uuid,
                    &r.text,
                    &r.raw_text,
                    r.words,
                    r.duration_secs,
                    r.deleted,
                    r.discarded,
                    r.recorded_at,
                ),
            )?;
        }
        bump_data_gen();
        bump_gen(&self.conn);
        Ok(())
    }

    pub fn open_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(PRAGMAS)?;
        conn.execute_batch(SCHEMA)?;
        ensure_change_seq(&conn)?;
        Ok(Self { conn })
    }
}

/// Versioned word row exchanged between nodes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WordRecord {
    pub word: String,
    pub updated_at: i64,
    pub updated_by: String,
    pub deleted: bool,
}

/// Versioned snippet row exchanged between nodes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SnippetRecord {
    pub trigger: String,
    pub replacement: String,
    pub updated_at: i64,
    pub updated_by: String,
    pub deleted: bool,
}

/// Append-only history row exchanged between nodes.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HistoryRecord {
    pub uuid: String,
    pub text: String,
    pub raw_text: String,
    pub words: u32,
    pub duration_secs: i64,
    pub deleted: bool,
    pub discarded: bool,
    pub recorded_at: i64,
}

/// Incremental sync position: a store's random id and a value of its
/// change counter.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SyncMark {
    pub store: String,
    pub seq: i64,
}

/// Rows for one outgoing payload and the mark they cover.
pub struct Changes {
    pub words: Vec<WordRecord>,
    pub snippets: Vec<SnippetRecord>,
    pub history: Vec<HistoryRecord>,
    pub mark: SyncMark,
}

/// Trusted peer row.
///
/// `address` is the legacy single last-known address; `addresses` is
/// the JSON list fed by mDNS, gossip and direct contact. Dial tries
/// all of them. `pending` marks an incoming request awaiting a
/// decision; `introducer` peers auto-add the devices they vouch for.
#[derive(Debug, Clone)]
pub struct Peer {
    pub node_id: String,
    pub name: String,
    pub address: String,
    pub addresses: Vec<String>,
    pub trusted: bool,
    pub pending: bool,
    pub outgoing: bool,
    pub introducer: bool,
    pub last_seen: i64,
    pub last_sync: i64,
}

impl Peer {
    /// Our request, not yet answered, and not also an incoming one.
    pub fn waiting(&self) -> bool {
        self.outgoing && !self.pending && !self.trusted
    }

    /// All known dial targets, most-recent-first guess: explicit list
    /// first, then the legacy single address.
    pub fn dial_targets(&self) -> Vec<String> {
        let mut out = self.addresses.clone();
        if !self.address.is_empty() && !out.contains(&self.address) {
            out.push(self.address.clone());
        }
        out
    }
}

fn parse_addresses(raw: &str, legacy: &str) -> Vec<String> {
    let mut out: Vec<String> = serde_json::from_str(raw).unwrap_or_default();
    if !legacy.is_empty() && !out.contains(&legacy.to_string()) {
        out.push(legacy.to_string());
    }
    out
}

fn dump_addresses(addresses: &[String]) -> String {
    serde_json::to_string(addresses).unwrap_or_else(|_| "[]".to_string())
}

/// Merge new observations into a stored address list (dedup, cap 8).
pub(crate) fn merge_addresses(current: &[String], seen: &[String]) -> Vec<String> {
    let mut out: Vec<String> = seen.to_vec();
    for a in current {
        if !out.contains(a) {
            out.push(a.clone());
        }
    }
    out.truncate(8);
    out
}

/// A revocation outranks the `trusted` flag: builds without the
/// `revoked` table can re-add a removed peer as trusted from gossip.
const PEER_COLUMNS: &str = "node_id, name, address, addresses,
    (trusted != 0 AND NOT EXISTS (SELECT 1 FROM revoked WHERE revoked.node_id = devices.node_id)),
    pending, outgoing, introducer, last_seen, last_sync";

impl Store {
    fn peer_from_row(row: &rusqlite::Row) -> rusqlite::Result<Peer> {
        let address: String = row.get(2)?;
        let addresses_raw: String = row.get(3)?;
        Ok(Peer {
            node_id: row.get(0)?,
            name: row.get(1)?,
            address: address.clone(),
            addresses: parse_addresses(&addresses_raw, &address),
            trusted: row.get::<_, i64>(4)? != 0,
            pending: row.get::<_, i64>(5)? != 0,
            outgoing: row.get::<_, i64>(6)? != 0,
            introducer: row.get::<_, i64>(7)? != 0,
            last_seen: row.get(8)?,
            last_sync: row.get(9)?,
        })
    }

    pub fn list_peers(&self) -> rusqlite::Result<Vec<Peer>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {PEER_COLUMNS} FROM devices ORDER BY name"))?;
        stmt.query_map([], Self::peer_from_row)?.collect()
    }

    pub fn get_peer(&self, node_id: &str) -> rusqlite::Result<Option<Peer>> {
        self.conn
            .query_row(
                &format!("SELECT {PEER_COLUMNS} FROM devices WHERE node_id = ?1"),
                [node_id],
                Self::peer_from_row,
            )
            .optional()
    }

    /// Insert or update a peer row (manual add / edits).
    pub fn upsert_peer(
        &self,
        node_id: &str,
        name: &str,
        address: &str,
        trusted: bool,
    ) -> rusqlite::Result<()> {
        let addresses = if address.is_empty() {
            "[]".to_string()
        } else {
            dump_addresses(&[address.to_string()])
        };
        // Distrust and its epoch bump commit together.
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO devices
               (node_id, name, address, addresses, trusted, pending, introducer,
                last_seen, last_sync)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?5, 0, 0)
             ON CONFLICT (node_id) DO UPDATE SET
               name = excluded.name,
               address = excluded.address,
               addresses = excluded.addresses,
               trusted = excluded.trusted,
               introducer = excluded.introducer,
               pending = 0,
               outgoing = 0",
            (node_id, name, address, addresses, trusted as i64),
        )?;
        if trusted {
            tx.execute("DELETE FROM revoked WHERE node_id = ?1", [node_id])?;
        } else {
            bump_epoch(&tx)?;
        }
        tx.commit()
    }

    /// Forget a peer and remember the revocation, so an introducer's
    /// gossip cannot bring it back as trusted.
    pub fn remove_peer(&self, node_id: &str) -> rusqlite::Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM devices WHERE node_id = ?1", [node_id])?;
        tx.execute(
            "INSERT OR IGNORE INTO revoked (node_id) VALUES (?1)",
            [node_id],
        )?;
        bump_epoch(&tx)?;
        tx.commit()
    }

    /// Rename without touching trust, pending, outgoing or introducer flags.
    pub fn rename_peer(&self, node_id: &str, name: &str) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE devices SET name = ?2 WHERE node_id = ?1",
            (node_id, name),
        )?;
        Ok(())
    }

    /// Replace the discovered address list for a peer.
    pub fn set_peer_addresses(&self, node_id: &str, addresses: &[String]) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE devices SET addresses = ?2 WHERE node_id = ?1",
            (node_id, dump_addresses(addresses)),
        )?;
        Ok(())
    }

    /// Record a successful exchange with a peer.
    pub fn touch_peer_synced(&self, node_id: &str, name: &str) -> rusqlite::Result<()> {
        let now = now_ms() / 1000;
        self.conn.execute(
            "INSERT INTO devices (node_id, name, last_seen, last_sync)
             VALUES (?1, ?2, ?3, ?3)
             ON CONFLICT (node_id) DO UPDATE SET
               name = excluded.name,
               last_seen = excluded.last_seen,
               last_sync = excluded.last_sync",
            (node_id, name, now),
        )?;
        Ok(())
    }

    /// Record inbound contact. Unknown nodes become pending requests
    /// (never auto-trusted); known nodes refresh addresses/last_seen.
    pub fn record_seen(
        &self,
        node_id: &str,
        name: &str,
        addresses: &[String],
    ) -> rusqlite::Result<bool> {
        let now = now_ms() / 1000;
        let existing = self.get_peer(node_id)?;
        match existing {
            None => {
                self.conn.execute(
                    "INSERT INTO devices
                       (node_id, name, addresses, trusted, pending, last_seen)
                     VALUES (?1, ?2, ?3, 0, 1, ?4)",
                    (node_id, name, dump_addresses(addresses), now),
                )?;
                Ok(true)
            }
            Some(peer) => {
                let merged = merge_addresses(&peer.addresses, addresses);
                let peer_name = if name.is_empty() {
                    peer.name
                } else {
                    name.to_string()
                };
                self.conn.execute(
                    "UPDATE devices SET name = ?2, addresses = ?3, last_seen = ?4
                     WHERE node_id = ?1",
                    (node_id, peer_name, dump_addresses(&merged), now),
                )?;
                Ok(false)
            }
        }
    }

    /// Responder-side ONLY latch for an incoming pairing dial: sets
    /// `pending` on a known untrusted row (`record_seen` parks only
    /// unknown dialers), so a known device asking again stays visible.
    /// Call only after the dialer's identity proof verified, and never
    /// on initiator paths: our own dial must not turn into a request we
    /// could accept ourselves.
    pub fn mark_incoming_request(&self, node_id: &str) -> rusqlite::Result<bool> {
        if !crate::device::valid_node_id(node_id) {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "invalid peer id".into(),
            ));
        }
        let n = self.conn.execute(
            "UPDATE devices SET pending = 1 WHERE node_id = ?1 AND trusted = 0 AND pending = 0",
            [node_id],
        )?;
        Ok(n > 0)
    }

    /// Record OUR pairing request. New rows park as untrusted
    /// `outgoing` with `pending` clear (pending stays incoming-only, so
    /// our own request never shows an Accept button). Known untrusted
    /// rows gain the marker and fresh addresses; trusted rows only
    /// refresh addresses. Our own id is refused: such a row could
    /// never complete. A revocation stays until the peer's dial-back
    /// completes the pairing (`decide_request` clears it).
    pub fn record_outgoing(
        &self,
        node_id: &str,
        name: &str,
        addresses: &[String],
        self_id: &str,
    ) -> rusqlite::Result<bool> {
        if !crate::device::valid_node_id(node_id) {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "invalid peer id".into(),
            ));
        }
        if node_id.eq_ignore_ascii_case(self_id) {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "cannot pair with this device itself".into(),
            ));
        }
        self.queue_outgoing(node_id, name, addresses, true)
    }

    /// Requeue an existing outgoing request without creating a new peer.
    pub(crate) fn retry_outgoing(&self, node_id: &str) -> rusqlite::Result<()> {
        let n = self.conn.execute(
            "UPDATE devices SET pairing_ticket = hex(randomblob(16)), pairing_delivered = 0
             WHERE node_id = ?1 AND outgoing = 1 AND trusted = 0",
            [node_id],
        )?;
        if n == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    /// Withdraw OUR request without revoking: the row goes and the id
    /// stays pairable (unlike a declined request). Refused unless the
    /// row is an untrusted outgoing request.
    pub fn withdraw_outgoing(&self, node_id: &str) -> rusqlite::Result<()> {
        let n = self.conn.execute(
            "DELETE FROM devices WHERE node_id = ?1 AND outgoing = 1 AND trusted = 0",
            [node_id],
        )?;
        if n == 0 {
            return Err(rusqlite::Error::ToSqlConversionFailure(
                "no outgoing request to withdraw".into(),
            ));
        }
        Ok(())
    }

    /// Promote a still-outgoing request after authenticated mutual consent.
    pub(crate) fn complete_outgoing(
        &self,
        node_id: &str,
        ticket: Option<&str>,
    ) -> rusqlite::Result<bool> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        if !Self::promote_outgoing(&tx, node_id, ticket)? {
            return Ok(false);
        }
        Self::finish_outgoing_promotion(&tx, node_id)?;
        tx.commit()?;
        bump_data_gen();
        Ok(true)
    }

    fn finish_outgoing_promotion(
        tx: &rusqlite::Transaction<'_>,
        node_id: &str,
    ) -> rusqlite::Result<()> {
        tx.execute("DELETE FROM revoked WHERE node_id = ?1", [node_id])?;
        bump_gen(tx);
        Ok(())
    }

    /// Decide a pairing request. Accepting trusts the peer, marks it
    /// an introducer (its vouched devices join automatically) and
    /// clears both request markers.
    pub fn decide_request(&self, node_id: &str, accept: bool) -> rusqlite::Result<()> {
        if accept {
            let tx = self.conn.unchecked_transaction()?;
            let updated = tx.execute(
                "UPDATE devices SET trusted = 1, pending = 0, outgoing = 0, introducer = 1
                 WHERE node_id = ?1",
                [node_id],
            )?;
            if updated != 0 {
                tx.execute("DELETE FROM revoked WHERE node_id = ?1", [node_id])?;
            }
            tx.commit()
        } else {
            self.remove_peer(node_id)
        }
    }

    fn is_revoked(&self, node_id: &str) -> rusqlite::Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM revoked WHERE node_id = ?1)",
            [node_id],
            |r| r.get(0),
        )
    }

    pub fn list_pending(&self) -> rusqlite::Result<Vec<Peer>> {
        Ok(self
            .list_peers()?
            .into_iter()
            .filter(|p| p.pending)
            .collect())
    }

    /// Our sent requests still waiting for the other side. A row that
    /// is also an incoming request lists as pending instead.
    pub fn list_outgoing(&self) -> rusqlite::Result<Vec<Peer>> {
        Ok(self
            .list_peers()?
            .into_iter()
            .filter(Peer::waiting)
            .collect())
    }

    /// Gossip payload: nodes we vouch for (trusted peers + self is
    /// added by the sender, not stored here).
    pub fn export_gossip(&self) -> rusqlite::Result<Vec<PeerGossip>> {
        Ok(self
            .list_peers()?
            .into_iter()
            .filter(|p| p.trusted)
            .map(|p| PeerGossip {
                node_id: p.node_id,
                name: p.name,
                addresses: p.addresses,
                last_seen: p.last_seen,
            })
            .collect())
    }

    /// Merge gossiped peers: refresh addresses of known nodes;
    /// auto-add strangers vouched by an introducer as trusted.
    pub fn apply_gossip(
        &self,
        gossip: &[PeerGossip],
        introducer: bool,
        self_id: &str,
    ) -> rusqlite::Result<usize> {
        let mut added = 0;
        for g in gossip {
            if g.node_id == self_id || !crate::device::valid_node_id(&g.node_id) {
                continue;
            }
            match self.get_peer(&g.node_id)? {
                Some(peer) => {
                    let merged = merge_addresses(&peer.addresses, &g.addresses);
                    self.conn.execute(
                        "UPDATE devices SET addresses = ?2, last_seen = MAX(last_seen, ?3)
                         WHERE node_id = ?1",
                        (g.node_id.clone(), dump_addresses(&merged), g.last_seen),
                    )?;
                    // Names ride along with gossip so renames propagate
                    // without waiting for a full sync round.
                    if !g.name.is_empty() && g.name != peer.name {
                        self.conn.execute(
                            "UPDATE devices SET name = ?2 WHERE node_id = ?1",
                            (g.node_id.clone(), g.name.clone()),
                        )?;
                    }
                }
                None if introducer && !self.is_revoked(&g.node_id)? => {
                    self.conn.execute(
                        "INSERT INTO devices
                           (node_id, name, addresses, trusted, pending, last_seen)
                         VALUES (?1, ?2, ?3, 1, 0, ?4)",
                        (
                            g.node_id.clone(),
                            g.name.clone(),
                            dump_addresses(&g.addresses),
                            g.last_seen,
                        ),
                    )?;
                    added += 1;
                }
                None => {}
            }
        }
        Ok(added)
    }
}

/// Gossiped peer descriptor exchanged inside sync payloads.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PeerGossip {
    pub node_id: String,
    pub name: String,
    #[serde(default)]
    pub addresses: Vec<String>,
    pub last_seen: i64,
}

/// Rollback safety for `stt.local_provider`. Builds that predate a
/// provider fail the whole settings blob on its name and fall back to
/// defaults, so such providers persist as one those builds parse with the real name in `local_vendor`, a field old
/// builds ignore. Add new providers here; this build restores them on
/// load and, for names it does not know, keeps the stored fallback.
const LEGACY_LOCAL_PROVIDERS: &[(&str, &str)] = &[("Qwen", "OpenAi")];

/// Decode a stored settings blob. A part that no longer decodes (an
/// older or newer build's shape, a bad value) falls back to its default
/// alone instead of resetting every preference; `true` marks such a
/// lossy read. Only text that is not a JSON object fails outright.
fn decode_settings(json: &str) -> serde_json::Result<(AppSettings, bool)> {
    let mut saved: serde_json::Value = serde_json::from_str(json)?;
    let mut sync_enabled = saved.pointer("/sync/enabled").and_then(|v| v.as_bool());
    restore_local_vendor(&mut saved);
    let (mut settings, lossy) = match serde_json::from_value::<AppSettings>(saved.clone()) {
        Ok(settings) => (settings, false),
        Err(error) if !saved.is_object() => return Err(error),
        Err(_) => {
            let mut repaired = serde_json::to_value(AppSettings::default())?;
            overlay_decodable(&mut repaired, "", &saved);
            // Sync permission still needs a sync section read verbatim.
            if repaired.get("sync") != saved.get("sync") {
                sync_enabled = None;
            }
            (serde_json::from_value(repaired)?, true)
        }
    };
    // Saved settings require explicit permission even when an older
    // valid blob relies on serde's default for this field.
    settings.sync.enabled = sync_enabled == Some(true);
    Ok((settings, lossy))
}

/// Copy each field of `saved` into the decodable `repaired` settings at
/// `pointer` when the whole still decodes; descend into objects that
/// do not, so only the failing leaves keep their defaults.
fn overlay_decodable(repaired: &mut serde_json::Value, pointer: &str, saved: &serde_json::Value) {
    let Some(fields) = saved.as_object() else {
        return;
    };
    for (key, value) in fields {
        let Some(object) = repaired
            .pointer_mut(pointer)
            .and_then(|v| v.as_object_mut())
        else {
            return;
        };
        let previous = object.insert(key.clone(), value.clone());
        if serde_json::from_value::<AppSettings>(repaired.clone()).is_ok() {
            continue;
        }
        let object = repaired
            .pointer_mut(pointer)
            .and_then(|v| v.as_object_mut())
            .expect("parent object was just written");
        match previous {
            Some(previous) => {
                let descend = previous.is_object() && value.is_object();
                object.insert(key.clone(), previous);
                if descend {
                    let child = format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1"));
                    overlay_decodable(repaired, &child, value);
                }
            }
            None => {
                object.remove(key);
            }
        }
    }
}

fn stash_local_vendor(settings: &mut serde_json::Value) {
    let Some(stt) = settings.get_mut("stt").and_then(|v| v.as_object_mut()) else {
        return;
    };
    // Older builds cannot read the settings without this one.
    stt.insert("gpu_backend".into(), "Cpu".into());
    let current = stt.get("local_provider").and_then(|v| v.as_str());
    if let Some((name, legacy)) = LEGACY_LOCAL_PROVIDERS
        .iter()
        .find(|(name, _)| Some(*name) == current)
    {
        stt.insert("local_vendor".into(), (*name).into());
        stt.insert("local_provider".into(), (*legacy).into());
    }
}

fn restore_local_vendor(settings: &mut serde_json::Value) {
    let Some(stt) = settings.get_mut("stt").and_then(|v| v.as_object_mut()) else {
        return;
    };
    if let Some(vendor) = stt.remove("local_vendor")
        && serde_json::from_value::<crate::settings::LocalSttProvider>(vendor.clone()).is_ok()
    {
        stt.insert("local_provider".into(), vendor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history_content(store: &Store, uuid: &str) -> (String, String) {
        store
            .conn
            .query_row(
                "SELECT text, raw_text FROM history WHERE uuid = ?1",
                [uuid],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    fn record(uuid: &str, deleted: bool, discarded: bool) -> HistoryRecord {
        HistoryRecord {
            uuid: uuid.to_string(),
            text: "secret".to_string(),
            raw_text: "secret raw".to_string(),
            words: 1,
            duration_secs: 1,
            deleted,
            discarded,
            recorded_at: 1,
        }
    }

    #[test]
    fn undoing_a_delete_brings_the_entry_back_on_synced_devices() {
        let store = Store::open_memory().unwrap();
        let peer = Store::open_memory().unwrap();
        let sync = || {
            peer.apply_history(&store.export_history().unwrap())
                .unwrap()
        };
        store.apply_history(&[record("one", false, false)]).unwrap();
        sync();
        let entry = store.load_history(10, true).unwrap().remove(0);
        store.delete_history(&entry.uuid).unwrap();
        sync();
        store.restore_history(&entry, "node").unwrap();
        sync();
        for store in [&store, &peer] {
            let shown = store.load_history(10, true).unwrap();
            assert_eq!(shown.len(), 1);
            assert_eq!(
                (&shown[0].text, &shown[0].raw_text, shown[0].recorded_at),
                (&entry.text, &entry.raw_text, entry.recorded_at)
            );
        }
    }

    #[test]
    fn deletion_drops_transcript_content_locally_and_in_exports() {
        let store = Store::open_memory().unwrap();
        let one = store.add_history("raw one", "one", 2, 1, "node").unwrap();
        let two = store.add_history("raw two", "two", 2, 1, "node").unwrap();
        let three = store
            .add_history("raw three", "three", 2, 1, "node")
            .unwrap();
        store
            .conn
            .execute(
                "UPDATE history SET recorded_at = 1 WHERE uuid = ?1",
                [&three],
            )
            .unwrap();
        store.delete_history(&one).unwrap();
        store.purge_old_history(1).unwrap();
        store.clear_history().unwrap();
        for uuid in [&one, &two, &three] {
            assert_eq!(
                history_content(&store, uuid),
                (String::new(), String::new())
            );
        }
        let exported = store.export_history().unwrap();
        assert_eq!(exported.len(), 3);
        assert!(
            exported
                .iter()
                .all(|r| r.deleted && r.text.is_empty() && r.raw_text.is_empty())
        );
        // A tombstone arriving with content (older peer) is stored empty,
        // whether the row is new or already known.
        let peer = Store::open_memory().unwrap();
        peer.apply_history(&[record("known", false, false)])
            .unwrap();
        peer.apply_history(&[record("known", true, false), record("new", true, false)])
            .unwrap();
        for uuid in ["known", "new"] {
            assert_eq!(history_content(&peer, uuid), (String::new(), String::new()));
        }
    }

    fn user_version(store: &Store) -> i64 {
        store
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn old_tombstones_are_redacted_once_and_never_exported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let store = Store::open(&path).unwrap();
        let kept = store.add_history("raw kept", "kept", 1, 1, "node").unwrap();
        let gone = store.add_history("raw gone", "gone", 1, 1, "node").unwrap();
        // An older build only flipped the flag, and wrote user_version 2.
        let old_build_delete = |store: &Store, uuid: &str| {
            store
                .conn
                .execute_batch(&format!(
                    "UPDATE history SET deleted = 1 WHERE uuid = '{uuid}';
                     PRAGMA user_version = 2;"
                ))
                .unwrap()
        };
        old_build_delete(&store, &gone);
        // Opening stays cheap: the scrub is not part of `open`.
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(history_content(&store, &gone).0, "gone");
        // Exports redact even before the migration ran.
        let exported = store.export_history().unwrap();
        let tomb = exported.iter().find(|r| r.uuid == gone).unwrap();
        assert!(tomb.text.is_empty() && tomb.raw_text.is_empty());

        assert_eq!(store.redact_old_tombstones().unwrap(), 1);
        assert_eq!(user_version(&store), TOMBSTONES_REDACTED);
        assert_eq!(
            history_content(&store, &kept),
            ("kept".to_string(), "raw kept".to_string())
        );
        assert_eq!(
            history_content(&store, &gone),
            (String::new(), String::new())
        );
        // One-time: a second run does not rescan.
        store
            .conn
            .execute("UPDATE history SET text = 'x' WHERE uuid = ?1", [&gone])
            .unwrap();
        assert_eq!(store.redact_old_tombstones().unwrap(), 0);
        // An older build opened the file in between: it runs again.
        old_build_delete(&store, &kept);
        assert_eq!(store.redact_old_tombstones().unwrap(), 2);
        // Wait for the migration's checkpoint instead of racing it
        // with a second TRUNCATE, which can immediately return busy.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while WAL_TRUNCATES.lock().unwrap().contains_key(&path) {
            assert!(std::time::Instant::now() < deadline, "checkpoint timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        let wal = dir.path().join("state.db-wal");
        assert_eq!(std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0), 0);
    }

    #[test]
    fn sync_permission_fails_closed() {
        let store = Store::open_memory().unwrap();
        // Fresh store, nothing saved yet: the default.
        assert!(store.sync_enabled());
        let mut settings = AppSettings::default();
        store.save_settings(&settings).unwrap();
        assert!(store.sync_enabled());
        settings.sync.enabled = false;
        store.save_settings(&settings).unwrap();
        assert!(!store.sync_enabled());
        for blob in [
            "not json",
            "{}",
            r#"{"sync":{"enabled":"yes"}}"#,
            r#"{"sync":null}"#,
            r#"{"sync":[]}"#,
            r#"{"sync":{}}"#,
            r#"{"sync":{"enabled":true}}"#,
        ] {
            store
                .conn
                .execute("UPDATE kv SET value = ?1 WHERE key = 'settings'", [blob])
                .unwrap();
            assert!(!store.sync_enabled(), "{blob}");
            // The UI switch shows what the engine obeys.
            assert!(!store.load_settings().sync.enabled, "{blob}");
        }
        let mut invalid = serde_json::to_value(AppSettings::default()).unwrap();
        invalid["sync"]["listen_port"] = serde_json::json!("invalid");
        store
            .conn
            .execute(
                "UPDATE kv SET value = ?1 WHERE key = 'settings'",
                [invalid.to_string()],
            )
            .unwrap();
        assert!(!store.sync_enabled());
        assert!(!store.load_settings().sync.enabled);
        store.conn.execute_batch("DROP TABLE kv").unwrap();
        assert!(!store.sync_enabled());
    }

    #[test]
    fn revoked_peers_are_not_gossiped_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        // A store from a build before the revoked table existed.
        let store = Store::open(&path).unwrap();
        store.conn.execute_batch("DROP TABLE revoked").unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        let removed = "ab".repeat(32);
        let rejected = "cd".repeat(32);
        let gossip: Vec<PeerGossip> = [&removed, &rejected]
            .iter()
            .map(|id| PeerGossip {
                node_id: id.to_string(),
                name: "x".to_string(),
                addresses: vec![],
                last_seen: 0,
            })
            .collect();
        store.apply_gossip(&gossip[..1], true, "self").unwrap();
        store.remove_peer(&removed).unwrap();
        store.record_seen(&rejected, "x", &[]).unwrap();
        store.decide_request(&rejected, false).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.apply_gossip(&gossip, true, "self").unwrap(), 0);
        assert!(store.list_peers().unwrap().is_empty());
        // Simulate an older build restoring a removed peer via gossip.
        store
            .conn
            .execute(
                "INSERT INTO devices (node_id, trusted) VALUES (?1, 1)",
                [&removed],
            )
            .unwrap();
        assert!(!store.get_peer(&removed).unwrap().unwrap().trusted);
        assert!(store.list_peers().unwrap().iter().all(|p| !p.trusted));
        assert!(store.export_gossip().unwrap().is_empty());

        // Adding or accepting by hand lifts the revocation.
        store.upsert_peer(&removed, "x", "", true).unwrap();
        store.record_seen(&rejected, "x", &[]).unwrap();
        store.decide_request(&rejected, true).unwrap();
        assert_eq!(store.export_gossip().unwrap().len(), 2);
    }

    #[test]
    fn a_withdrawal_and_its_epoch_bump_commit_together() {
        let store = Store::open_memory().unwrap();
        store.save_settings(&AppSettings::default()).unwrap();
        store.upsert_peer("p", "p", "", true).unwrap();
        let epoch = store.sync_epoch().unwrap();
        // The setting write fails after the epoch bump: neither lands.
        store
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER no_settings BEFORE UPDATE ON kv
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
        let mut off = AppSettings::default();
        off.sync.enabled = false;
        assert!(store.save_settings(&off).is_err());
        assert!(store.sync_enabled());
        assert_eq!(store.sync_epoch().unwrap(), epoch);
        // The epoch bump fails after the distrust: neither lands.
        store
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER no_epoch BEFORE INSERT ON sync_meta
                 WHEN NEW.key = 'epoch'
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
        assert!(store.upsert_peer("p", "p", "", false).is_err());
        assert!(store.get_peer("p").unwrap().unwrap().trusted);
        assert_eq!(store.sync_epoch().unwrap(), epoch);
    }

    #[test]
    fn wal_truncate_gives_up_fast_behind_a_pinned_reader() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let store = Store::open(&path).unwrap();
        store.add_history("a", "a", 1, 1, "node").unwrap();
        // A reader holding an old snapshot blocks TRUNCATE.
        let reader = Store::open(&path).unwrap();
        reader.conn.execute_batch("BEGIN").unwrap();
        reader
            .conn
            .query_row("SELECT count(*) FROM history", [], |r| r.get::<_, i64>(0))
            .unwrap();
        store.add_history("b", "b", 1, 1, "node").unwrap();
        let key = db_key(&path).unwrap();
        let started = std::time::Instant::now();
        assert!(!truncate_wal_briefly(&path, &key).unwrap());
        assert!(started.elapsed() < Duration::from_secs(1));
        reader.conn.execute_batch("COMMIT").unwrap();
        assert!(truncate_wal_briefly(&path, &key).unwrap());
    }

    #[test]
    fn withdrawing_permission_moves_the_sync_epoch() {
        let store = Store::open_memory().unwrap();
        let mut epoch = store.sync_epoch().unwrap();
        let mut moved = |store: &Store| {
            let now = store.sync_epoch().unwrap();
            let changed = now != epoch;
            epoch = now;
            changed
        };
        let mut settings = AppSettings::default();
        store.save_settings(&settings).unwrap();
        store.upsert_peer("p", "p", "", true).unwrap();
        assert!(!moved(&store), "granting permission keeps the epoch");
        settings.sync.enabled = false;
        store.save_settings(&settings).unwrap();
        assert!(moved(&store));
        store.upsert_peer("p", "p", "", false).unwrap();
        assert!(moved(&store));
        store.remove_peer("p").unwrap();
        assert!(moved(&store));
        store.reset_all_data(&settings).unwrap();
        assert!(moved(&store));
    }

    #[test]
    fn history_flags_converge_in_any_order() {
        let snapshots = [
            record("x", false, false),
            record("x", false, true),
            record("x", true, false),
            record("x", true, true),
        ];
        for first in &snapshots {
            for second in &snapshots {
                for third in &snapshots {
                    let store = Store::open_memory().unwrap();
                    for r in [first, second, third, first] {
                        store.apply_history(std::slice::from_ref(r)).unwrap();
                    }
                    let (deleted, discarded): (bool, bool) = store
                        .conn
                        .query_row("SELECT deleted, discarded FROM history", [], |row| {
                            Ok((row.get(0)?, row.get(1)?))
                        })
                        .unwrap();
                    let seen = [first, second, third];
                    assert_eq!(deleted, seen.iter().any(|r| r.deleted));
                    assert_eq!(discarded, seen.iter().any(|r| r.discarded));
                }
            }
        }
    }

    #[test]
    fn gossip_ignores_malformed_node_ids() {
        let store = Store::open_memory().unwrap();
        let good = "ab".repeat(32);
        let gossip = |node_id: String| PeerGossip {
            node_id,
            name: "x".to_string(),
            addresses: vec![],
            last_seen: 0,
        };
        let added = store
            .apply_gossip(
                &[
                    gossip("界".repeat(20)),
                    gossip("AB".repeat(32)),
                    gossip(good.clone()),
                ],
                true,
                "self",
            )
            .unwrap();
        assert_eq!(added, 1);
        let peers = store.list_peers().unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].node_id, good);
    }

    #[test]
    fn reset_keeps_deletions_and_turns_sync_off() {
        let store = Store::open_memory().unwrap();
        let peer = Store::open_memory().unwrap();
        let word = |at, deleted| WordRecord {
            word: "gone".to_string(),
            updated_at: at,
            updated_by: "node".to_string(),
            deleted,
        };
        let snippet = |at, deleted| SnippetRecord {
            trigger: "t".to_string(),
            replacement: "r".to_string(),
            updated_at: at,
            updated_by: "node".to_string(),
            deleted,
        };
        let deleted = store.add_history("raw", "deleted", 1, 1, "node").unwrap();
        // The peer still holds live copies from before the deletions.
        peer.apply_history(&store.export_history().unwrap())
            .unwrap();
        peer.apply_words(&[word(10, false)]).unwrap();
        peer.apply_snippets(&[snippet(10, false)]).unwrap();
        store.delete_history(&deleted).unwrap();
        store.apply_words(&[word(20, true)]).unwrap();
        store.apply_snippets(&[snippet(20, true)]).unwrap();
        store.add_history("raw", "live", 1, 1, "node").unwrap();
        store.upsert_peer("peer", "peer", "", true).unwrap();
        let mut fresh = AppSettings::default();
        fresh.sync.enabled = false;
        store.reset_all_data(&fresh).unwrap();
        assert!(store.load_history(10, true).unwrap().is_empty());
        assert!(!store.load_settings().sync.enabled);
        // Pairing is kept, as the reset dialog promises.
        assert!(store.get_peer("peer").unwrap().unwrap().trusted);
        // Earlier deletions still win against the stale peer.
        store
            .apply_history(&peer.export_history().unwrap())
            .unwrap();
        store.apply_words(&peer.export_words().unwrap()).unwrap();
        store
            .apply_snippets(&peer.export_snippets().unwrap())
            .unwrap();
        assert!(
            store
                .load_history(10, true)
                .unwrap()
                .iter()
                .all(|h| h.uuid != deleted)
        );
        assert!(store.load_words().unwrap().is_empty());
        assert!(store.load_snippets().unwrap().is_empty());
    }

    #[test]
    fn activity_counts_all_history_and_only_measured_speed() {
        let store = Store::open_memory().unwrap();
        for _ in 0..205 {
            store.add_history("raw", "text", 10, 5, "node").unwrap();
        }
        store
            .add_history("legacy", "legacy", 100, 0, "node")
            .unwrap();
        store.add_discarded(30, "node").unwrap();
        let deleted = store
            .add_history("deleted", "deleted", 100, 2, "node")
            .unwrap();
        store.delete_history(&deleted).unwrap();
        let stats = store.usage_stats().unwrap();
        assert_eq!(stats.dictations, 206);
        assert_eq!(stats.words_spoken, 2150);
        assert_eq!(stats.words_per_minute, 120.0);
    }

    #[test]
    fn bulk_deletion_survives_sync_with_an_older_peer() {
        let a = Store::open_memory().unwrap();
        let b = Store::open_memory().unwrap();
        a.add_history("raw", "text", 10, 5, "node").unwrap();
        b.apply_history(&a.export_history().unwrap()).unwrap();
        assert_eq!(a.clear_history().unwrap(), 1);
        a.apply_history(&b.export_history().unwrap()).unwrap();
        b.apply_history(&a.export_history().unwrap()).unwrap();
        assert!(a.load_history(10, true).unwrap().is_empty());
        assert!(b.load_history(10, true).unwrap().is_empty());
        assert_eq!(a.usage_stats().unwrap().dictations, 0);
    }

    #[test]
    fn retained_history_deletion_survives_sync() {
        let a = Store::open_memory().unwrap();
        let b = Store::open_memory().unwrap();
        a.add_history("raw", "text", 10, 5, "node").unwrap();
        a.conn
            .execute(
                "UPDATE history SET recorded_at = strftime('%s','now','-60 days')",
                [],
            )
            .unwrap();
        b.apply_history(&a.export_history().unwrap()).unwrap();
        assert_eq!(a.purge_old_history(30).unwrap(), 1);
        a.apply_history(&b.export_history().unwrap()).unwrap();
        b.apply_history(&a.export_history().unwrap()).unwrap();
        assert!(a.load_history(10, true).unwrap().is_empty());
        assert!(b.load_history(10, true).unwrap().is_empty());
    }

    #[test]
    fn settings_stay_readable_by_older_builds() {
        use crate::settings::LocalSttProvider;
        let store = Store::open_memory().unwrap();
        let mut s = store.load_settings();
        s.stt.local_provider = LocalSttProvider::Qwen;
        s.stt.whisper_model = "small".to_string();
        store.save_settings(&s).unwrap();

        let raw: String = store
            .conn
            .query_row("SELECT value FROM kv WHERE key = 'settings'", [], |r| {
                r.get(0)
            })
            .unwrap();
        // An older reader: strict provider enum, unknown fields ignored,
        // and a graphics card setting it cannot do without.
        #[derive(serde::Deserialize, Debug, PartialEq)]
        enum OldProvider {
            OpenAi,
            Nvidia,
            Oruk,
            Cohere,
            Whistle,
        }
        #[derive(serde::Deserialize)]
        enum OldBackend {
            Cpu,
        }
        #[derive(serde::Deserialize)]
        struct OldStt {
            local_provider: OldProvider,
            #[serde(rename = "gpu_backend")]
            _gpu_backend: OldBackend,
        }
        #[derive(serde::Deserialize)]
        struct OldSettings {
            stt: OldStt,
        }
        let old: OldSettings = serde_json::from_str(&raw).unwrap();
        assert_eq!(old.stt.local_provider, OldProvider::OpenAi);

        let reloaded = store.load_settings();
        assert_eq!(reloaded.stt.local_provider, LocalSttProvider::Qwen);
        assert_eq!(reloaded.stt.whisper_model, "small");

        // A provider this build no longer has keeps its stored fallback.
        let mut bark: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let stt = bark["stt"].as_object_mut().unwrap();
        stt.insert("local_vendor".into(), "Bark".into());
        stt.insert("local_provider".into(), "Nvidia".into());
        write_settings_blob(&store, &bark.to_string());
        let loaded = store.load_settings();
        assert_eq!(loaded.stt.local_provider, LocalSttProvider::Nvidia);
        assert_eq!(loaded.stt.whisper_model, "small");
    }

    #[test]
    fn an_unused_ollama_default_without_thinking_becomes_a_model_of_ours() {
        use crate::settings::{DEFAULT_CLEANUP_MODEL, LlmEntry};
        let store = Store::open_memory().unwrap();
        let mut s = store.load_settings();
        s.language_models.entries = vec![LlmEntry::ollama("http://127.0.0.1:11434", "gemma4:e4b")];
        // As versions up to 0.9.2 saved it.
        s.language_models.entries[0].thinking = None;
        s.language_models.own_default_seen = false;
        store.save_settings(&s).unwrap();
        assert_eq!(
            store.load_settings().language_models.entries,
            [LlmEntry::local(DEFAULT_CLEANUP_MODEL)]
        );
    }

    fn write_settings_blob(store: &Store, blob: &str) {
        store
            .conn
            .execute(
                "INSERT INTO kv (key, value) VALUES ('settings', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [blob],
            )
            .unwrap();
    }

    fn settings_backup(store: &Store) -> Option<String> {
        store
            .conn
            .query_row(
                "SELECT value FROM kv WHERE key = 'settings.backup'",
                [],
                |r| r.get(0),
            )
            .optional()
            .unwrap()
    }

    #[test]
    fn one_bad_or_missing_setting_keeps_every_other_preference() {
        use crate::settings::Theme;
        let store = Store::open_memory().unwrap();
        let mut settings = AppSettings::default();
        settings.preferences.theme = Theme::Dark;
        settings.preferences.ui_language = "es".into();
        settings.stt.whisper_model = "small".into();
        settings.sync.device_name = "desk".into();
        let good = serde_json::to_value(&settings).unwrap();

        // A bad value in one field, and an older blob missing a section.
        let mut bad_field = good.clone();
        bad_field["preferences"]["mic_warm_hold_secs"] = "forever".into();
        let mut old_shape = good.clone();
        old_shape.as_object_mut().unwrap().remove("privacy");
        for blob in [&bad_field, &old_shape] {
            write_settings_blob(&store, &blob.to_string());
            let loaded = store.load_settings();
            assert_eq!(loaded.preferences.theme, Theme::Dark, "{blob}");
            assert_eq!(loaded.preferences.ui_language, "es");
            assert_eq!(loaded.stt.whisper_model, "small");
            assert_eq!(loaded.sync.device_name, "desk");
            // An intact sync section keeps its explicit permission.
            assert!(loaded.sync.enabled && store.sync_enabled());
        }
        let loaded = {
            write_settings_blob(&store, &bad_field.to_string());
            store.load_settings()
        };
        assert_eq!(
            loaded.preferences.mic_warm_hold_secs,
            AppSettings::default().preferences.mic_warm_hold_secs
        );
    }

    #[test]
    fn unreadable_settings_are_backed_up_before_any_rewrite() {
        let store = Store::open_memory().unwrap();
        let mut partial = serde_json::to_value(AppSettings::default()).unwrap();
        partial["hotkeys"] = "future shape".into();
        for blob in ["not json", &partial.to_string()] {
            write_settings_blob(&store, blob);
            let loaded = store.load_settings();
            // Loading never rewrites the stored blob.
            let stored: String = store
                .conn
                .query_row("SELECT value FROM kv WHERE key = 'settings'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(stored, blob);
            store.save_settings(&loaded).unwrap();
            assert_eq!(settings_backup(&store).as_deref(), Some(blob));
        }
        // Readable blobs are rewritten without touching the backup.
        let backup = settings_backup(&store);
        store.save_settings(&AppSettings::default()).unwrap();
        store.save_settings(&AppSettings::default()).unwrap();
        assert_eq!(settings_backup(&store), backup);
    }

    #[test]
    fn unknown_local_provider_keeps_the_rest_of_the_settings() {
        use crate::settings::LocalSttProvider;
        let store = Store::open_memory().unwrap();
        let mut s = store.load_settings();
        s.stt.whisper_model = "small".to_string();
        let mut value = serde_json::to_value(&s).unwrap();
        // A newer build's provider, stashed or written directly.
        value["stt"]["local_vendor"] = "FutureVendor".into();
        value["stt"]["local_provider"] = "Nvidia".into();
        let write = |v: &serde_json::Value| {
            store
                .conn
                .execute(
                    "INSERT INTO kv (key, value) VALUES ('settings', ?1)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    [v.to_string()],
                )
                .unwrap();
        };
        write(&value);
        let loaded = store.load_settings();
        assert_eq!(loaded.stt.local_provider, LocalSttProvider::Nvidia);
        assert_eq!(loaded.stt.whisper_model, "small");
        value["stt"]["local_provider"] = "FutureVendor".into();
        write(&value);
        let loaded = store.load_settings();
        assert_eq!(loaded.stt.local_provider, LocalSttProvider::OpenAi);
        assert_eq!(loaded.stt.whisper_model, "small");
    }

    #[test]
    fn settings_engine_switch_roundtrip() {
        use crate::settings::LocalSttProvider;
        let store = Store::open_memory().unwrap();
        let mut s = store.load_settings();
        // Scoped mutation, then a separate persist read (never nested
        // borrows). Seeded chain survives the round trip.
        {
            s.stt.local_provider = LocalSttProvider::Nvidia;
        }
        store.save_settings(&s).unwrap();
        let reloaded = store.load_settings();
        assert_eq!(reloaded.stt.local_provider, LocalSttProvider::Nvidia);
        assert!(!reloaded.stt.entries.is_empty());
        assert_eq!(reloaded.stt.chain().len(), 1);
    }

    #[test]
    fn discarded_rows_filter_and_sync() {
        let store = Store::open_memory().unwrap();
        let uuid = store.add_discarded(3, "node-x").unwrap();
        // Hidden by default, visible with the toggle, flagged.
        assert_eq!(store.load_history(10, false).unwrap().len(), 0);
        let shown = store.load_history(10, true).unwrap();
        assert_eq!(shown.len(), 1);
        assert!(shown[0].discarded);
        assert_eq!(shown[0].duration_secs, 3);
        assert_eq!(shown[0].word_count, 0);
        // Stats queries never see discards.
        assert!(store.active_days().unwrap().is_empty());
        assert!(store.daily_aggregates(30).unwrap().is_empty());
        // Tombstoning a discard keeps it hidden everywhere.
        store.delete_history(&uuid).unwrap();
        assert_eq!(store.load_history(10, true).unwrap().len(), 0);
    }

    #[test]
    fn auto_delete_keeps_tombstones() {
        let store = Store::open_memory().unwrap();
        let uuid = store.add_history("r", "t", 2, 5, "node-x").unwrap();
        store.delete_history(&uuid).unwrap();
        // Ancient live rows go; tombstones stay (delete-sync safety).
        let n = store.purge_old_history(0).unwrap();
        assert_eq!(n, 0, "tombstone must survive auto-delete");
        store.add_history("r2", "t2", 2, 5, "node-x").unwrap();
        // Backdate the live row 60 days.
        store
            .conn
            .execute(
                "UPDATE history SET recorded_at = strftime('%s','now','-60 days') WHERE deleted = 0",
                [],
            )
            .unwrap();
        let n = store.purge_old_history(30).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn shared_gen_moves_on_write() {
        let store = Store::open_memory().unwrap();
        let v0 = read_gen(&store);
        store.upsert_word("hello", "node-x").unwrap();
        let v1 = read_gen(&store);
        assert!(v1 != v0, "shared gen must move on write ({v0} -> {v1})");
    }

    /// Two connections, same file (two processes in miniature): a
    /// write through one is visible to the other on the next read.
    /// This is the exact property UI refresh polls rely on.
    #[test]
    fn shared_gen_visible_across_connections() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("state.db");
        // NOTE: Store::open needs the keyring; the test env has
        // a session keyring, same as production on this machine.
        // If the keyring is unavailable here, skip rather than fail:
        // crypto setup is covered by the app path, not this property.
        let Ok(a) = Store::open(&dir) else {
            return;
        };
        let v0 = read_gen(&a);
        {
            let b = Store::open(&dir).unwrap();
            b.upsert_word("cross-conn", "node-y").unwrap();
        }
        let v1 = read_gen(&a);
        assert!(v1 != v0, "gen write must be visible cross-connection");
        assert!(a.load_words().unwrap().contains(&"cross-conn".to_string()));
    }

    const A: &str = "node-aaaa";
    const B: &str = "node-bbbb";

    fn snippet(store: &Store, trigger: &str) -> Option<String> {
        store
            .load_snippets()
            .unwrap()
            .into_iter()
            .find(|s| s.trigger == trigger)
            .map(|s| s.replacement)
    }

    fn words(store: &Store) -> Vec<String> {
        let mut w = store.load_words().unwrap();
        w.sort();
        w
    }

    /// Full bidirectional exchange, as one sync round-trip would do.
    fn sync(a: &Store, b: &Store) {
        b.apply_words(&a.export_words().unwrap()).unwrap();
        a.apply_words(&b.export_words().unwrap()).unwrap();
        b.apply_snippets(&a.export_snippets().unwrap()).unwrap();
        a.apply_snippets(&b.export_snippets().unwrap()).unwrap();
        b.apply_history(&a.export_history().unwrap()).unwrap();
        a.apply_history(&b.export_history().unwrap()).unwrap();
    }

    #[test]
    fn divergent_edits_converge_with_newest_winning() {
        let a = Store::open_memory().unwrap();
        let b = Store::open_memory().unwrap();

        // Common base: same snippet on both (older version).
        for store in [&a, &b] {
            store
                .apply_snippets(&[SnippetRecord {
                    trigger: "omw".to_string(),
                    replacement: "On my way".to_string(),
                    updated_at: 1000,
                    updated_by: A.to_string(),
                    deleted: false,
                }])
                .unwrap();
            store
                .apply_words(&[WordRecord {
                    word: "gone".to_string(),
                    updated_at: 1000,
                    updated_by: A.to_string(),
                    deleted: false,
                }])
                .unwrap();
        }

        // Diverge with no contact: A edits the snippet at t=2000,
        // B edits the SAME snippet at t=3000. A adds w1, B adds w2,
        // A deletes "gone" at t=2500.
        a.apply_snippets(&[SnippetRecord {
            trigger: "omw".to_string(),
            replacement: "On my way home".to_string(),
            updated_at: 2000,
            updated_by: A.to_string(),
            deleted: false,
        }])
        .unwrap();
        b.apply_snippets(&[SnippetRecord {
            trigger: "omw".to_string(),
            replacement: "On my way!!".to_string(),
            updated_at: 3000,
            updated_by: B.to_string(),
            deleted: false,
        }])
        .unwrap();
        a.apply_words(&[WordRecord {
            word: "w1".to_string(),
            updated_at: 2000,
            updated_by: A.to_string(),
            deleted: false,
        }])
        .unwrap();
        b.apply_words(&[WordRecord {
            word: "w2".to_string(),
            updated_at: 3000,
            updated_by: B.to_string(),
            deleted: false,
        }])
        .unwrap();
        a.apply_words(&[WordRecord {
            word: "gone".to_string(),
            updated_at: 2500,
            updated_by: A.to_string(),
            deleted: true,
        }])
        .unwrap();
        a.apply_history(&[HistoryRecord {
            uuid: "a-1".to_string(),
            text: "hello from a".to_string(),
            raw_text: "hello from a".to_string(),
            words: 3,
            duration_secs: 5,
            deleted: false,
            discarded: false,
            recorded_at: 2000,
        }])
        .unwrap();
        b.apply_history(&[HistoryRecord {
            uuid: "b-1".to_string(),
            text: "hello from b".to_string(),
            raw_text: "raw from b".to_string(),
            words: 3,
            duration_secs: 5,
            deleted: false,
            discarded: false,
            recorded_at: 3000,
        }])
        .unwrap();

        // Reconnect and sync.
        sync(&a, &b);

        // Newer concurrent edit wins on BOTH sides...
        assert_eq!(snippet(&a, "omw").as_deref(), Some("On my way!!"));
        assert_eq!(snippet(&b, "omw").as_deref(), Some("On my way!!"));
        // ...disjoint adds union...
        assert_eq!(words(&a), ["w1", "w2"]);
        assert_eq!(words(&b), ["w1", "w2"]);
        // ...the newer tombstone deletes everywhere...
        assert!(!words(&a).contains(&"gone".to_string()));
        assert!(!words(&b).contains(&"gone".to_string()));
        // ...history unions by uuid, raw survives the round trip...
        assert_eq!(a.load_history(10, false).unwrap().len(), 2);
        assert_eq!(b.load_history(10, false).unwrap().len(), 2);
        let raws: Vec<String> = a
            .load_history(10, false)
            .unwrap()
            .iter()
            .map(|h| h.raw_text.clone())
            .collect();
        assert!(raws.contains(&"raw from b".to_string()));
        // ...a history tombstone deletes everywhere and never
        // resurrects from the peer that still holds the row...
        a.delete_history("b-1").unwrap();
        assert_eq!(a.load_history(10, false).unwrap().len(), 1);
        sync(&a, &b);
        assert_eq!(a.load_history(10, false).unwrap().len(), 1);
        assert_eq!(b.load_history(10, false).unwrap().len(), 1);

        // Sync is idempotent: a second round changes nothing.
        let before_a = a.export_snippets().unwrap();
        sync(&a, &b);
        assert_eq!(a.export_snippets().unwrap(), before_a);
        assert_eq!(snippet(&a, "omw").as_deref(), Some("On my way!!"));
    }

    #[test]
    fn older_write_does_not_resurrect() {
        let a = Store::open_memory().unwrap();
        a.apply_snippets(&[SnippetRecord {
            trigger: "k".to_string(),
            replacement: "new".to_string(),
            updated_at: 5000,
            updated_by: A.to_string(),
            deleted: false,
        }])
        .unwrap();
        // A delayed/duplicate older record must not win.
        a.apply_snippets(&[SnippetRecord {
            trigger: "k".to_string(),
            replacement: "stale".to_string(),
            updated_at: 4000,
            updated_by: B.to_string(),
            deleted: false,
        }])
        .unwrap();
        assert_eq!(snippet(&a, "k").as_deref(), Some("new"));
    }

    /// In-memory stand-in for the Secret Service entry. Reads are slow
    /// enough that unserialized first runs all see "no key".
    #[derive(Default)]
    struct FakeKeyring {
        stored: Mutex<Option<String>>,
        drop_writes: bool,
    }

    impl FakeKeyring {
        fn key(&self, db: &Path) -> Result<[u8; 32], String> {
            get_or_create_key(
                db,
                || {
                    std::thread::sleep(Duration::from_millis(20));
                    Ok(self.stored.lock().unwrap().clone())
                },
                |hex| {
                    if !self.drop_writes {
                        *self.stored.lock().unwrap() = Some(hex.to_string());
                    }
                    Ok(())
                },
            )
        }
    }

    #[test]
    fn racing_first_runs_share_one_stored_db_key() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        let keyring = FakeKeyring::default();
        let gate = std::sync::Barrier::new(6);
        let keys: Vec<_> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        gate.wait();
                        keyring.key(&db).unwrap()
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        let stored = hex_decode_key(keyring.stored.lock().unwrap().as_deref().unwrap()).unwrap();
        assert!(
            keys.iter().all(|key| *key == stored),
            "a key was overwritten"
        );
    }

    #[test]
    fn db_key_is_never_minted_for_an_existing_encrypted_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("state.db");
        let keyring = FakeKeyring::default();
        // Missing, empty and plaintext files may get a first key.
        for contents in [None, Some(&b""[..]), Some(&b"SQLite format 3\0rest"[..])] {
            if let Some(bytes) = contents {
                std::fs::write(&db, bytes).unwrap();
            }
            *keyring.stored.lock().unwrap() = None;
            keyring.key(&db).unwrap();
        }
        // Encrypted bytes whose key is gone: refuse, keyring untouched.
        std::fs::write(&db, [0x5a; 4096]).unwrap();
        *keyring.stored.lock().unwrap() = None;
        assert!(keyring.key(&db).is_err());
        assert!(keyring.stored.lock().unwrap().is_none());
        // A keyring that loses the write never yields a key to encrypt with.
        std::fs::remove_file(&db).unwrap();
        let lossy = FakeKeyring {
            drop_writes: true,
            ..Default::default()
        };
        assert!(lossy.key(&db).is_err());
    }

    /// A database in the v1 layout (integer history ids, bare words),
    /// encrypted with the test key.
    fn legacy_db(path: &Path, history_tail: &str) -> Connection {
        let key = hex_decode_key(&std::env::var("MYWHISPER_DB_KEY").unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(&key_pragma(&key)).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE words (word TEXT PRIMARY KEY);
             CREATE TABLE history (id INTEGER PRIMARY KEY, text TEXT NOT NULL,
                 words INTEGER NOT NULL DEFAULT 0,
                 recorded_at INTEGER NOT NULL DEFAULT 0);
             INSERT INTO history (id, text, recorded_at) VALUES (1, 'one', 10), (2, 'two', 20);
             {history_tail}"
        ))
        .unwrap();
        conn
    }

    #[test]
    fn interrupted_uuid_backfill_from_an_older_build_heals() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        // An older build added the column, then stopped before backfilling.
        drop(legacy_db(
            &path,
            "ALTER TABLE history ADD COLUMN uuid TEXT;",
        ));
        let store = Store::open(&path).unwrap();
        let mut uuids: Vec<_> = store
            .load_history(10, true)
            .unwrap()
            .into_iter()
            .map(|h| h.uuid)
            .collect();
        uuids.sort();
        assert_eq!(uuids, ["legacy-1-10", "legacy-2-20"]);
    }

    #[test]
    fn a_failed_migration_leaves_the_previous_schema_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        // Duplicate uuids make the late unique index fail.
        drop(legacy_db(
            &path,
            "ALTER TABLE history ADD COLUMN uuid TEXT; UPDATE history SET uuid = 'dup';",
        ));
        assert!(Store::open(&path).is_err());
        let conn = legacy_conn(&path);
        assert!(!has_column(&conn, "words", "deleted"));
        assert!(!has_column(&conn, "history", "raw_text"));
        let tables: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name IN ('kv', 'devices')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tables, 0);
    }

    fn legacy_conn(path: &Path) -> Connection {
        let key = hex_decode_key(&std::env::var("MYWHISPER_DB_KEY").unwrap()).unwrap();
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(&key_pragma(&key)).unwrap();
        conn
    }

    #[test]
    fn wrong_key_is_reported_not_treated_as_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let other = Connection::open(&path).unwrap();
        other.execute_batch(&key_pragma(&[0x11; 32])).unwrap();
        other.execute_batch("CREATE TABLE t (x)").unwrap();
        drop(other);
        let before = std::fs::read(&path).unwrap();
        let err = Store::open(&path).err().expect("wrong key must not open");
        assert!(format!("{err}").contains("db key does not open"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// `state.db` written by main at 2478adc (synthetic data, all-zero
    /// test key) keeps every record across the migration boundary.
    #[test]
    fn database_from_the_previous_release_opens_unchanged() {
        if std::env::var("MYWHISPER_DB_KEY").as_deref() != Ok(&"0".repeat(64)) {
            return; // The fixture is encrypted with the CI test key.
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/testdata/state-db-main-2478adc.db"
            ),
            &path,
        )
        .unwrap();
        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            assert_eq!(user_version(&store), TOMBSTONES_REDACTED);
            assert_eq!(store.redact_old_tombstones().unwrap(), 0);
            let settings = store.load_settings();
            assert_eq!(settings.stt.whisper_model, "small");
            assert_eq!(settings.preferences.ui_language, "es");
            assert_eq!(settings.sync.device_name, "fixture");
            assert!(settings.sync.enabled && store.sync_enabled());
            assert_eq!(store.load_words().unwrap(), ["Kubernetes"]);
            assert_eq!(snippet(&store, "addr").as_deref(), Some("1 Main St"));
            let history = store.load_history(10, true).unwrap();
            assert_eq!(history.len(), 1);
            assert_eq!(history[0].text, "one");
            assert_eq!(store.export_history().unwrap().len(), 2);
            let peer = store.get_peer(&"ab".repeat(32)).unwrap().unwrap();
            assert!(peer.trusted && !peer.outgoing);
        }
    }

    #[test]
    fn db_key_hex_helpers_roundtrip() {
        let raw = [0xabu8; 32];
        let hex = hex_encode(&raw);
        assert_eq!(hex.len(), 64);
        assert_eq!(hex_decode_key(&hex).unwrap(), raw);
        assert!(hex_decode_key("00").is_none());
        assert!(hex_decode_key(&"zz".repeat(32)).is_none());
        // Env override path parses the same 64-hex format.
        assert!(hex_decode_key(&"00".repeat(32)).is_some());
    }

    /// The Linux Secret Service backend (dbus, replacing zbus) must keep
    /// existing `mywhisper/state-db` credentials readable: both stores use
    /// the same collection and service/username attributes, and the same
    /// `keyring-core` Entry API. This exercises the new backend with a
    /// disposable entry and skips when no Secret Service is running
    /// (same policy as `shared_gen_visible_across_connections`).
    #[test]
    fn secret_service_backend_preserves_credentials() {
        if ensure_default_store().is_err() {
            return;
        }
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let service = format!(
            "mywhisper-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        );
        let entry = match keyring_core::Entry::new(&service, "state-db-compat") {
            Ok(entry) => entry,
            Err(_) => return,
        };
        let _ = entry.delete_credential();
        let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        entry.set_password(secret).unwrap();
        assert_eq!(entry.get_password().unwrap(), secret);
        entry.delete_credential().unwrap();
        assert!(matches!(
            entry.get_password(),
            Err(keyring_core::Error::NoEntry)
        ));
    }

    fn temp_store_path(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "mywhisper-store-{tag}-{}-{}.db",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ))
    }

    fn word_version(store: &Store, word: &str) -> (i64, String, bool) {
        store
            .conn
            .query_row(
                "SELECT updated_at, updated_by, deleted FROM words WHERE word = ?1",
                [word],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)),
            )
            .unwrap()
    }

    /// R19: a merge on one connection reads the stored version, then
    /// waits for the write lock while another connection commits a newer
    /// one. The newer version must survive.
    #[test]
    fn a_merge_waiting_for_the_lock_keeps_the_newer_version() {
        static WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn note_wait(_: i32) -> bool {
            WAITING.store(true, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
            true
        }
        let path = temp_store_path("lww-race");
        let holder = Store::open(&path).unwrap();
        let record = |at: i64, by: &str| WordRecord {
            word: "race".into(),
            updated_at: at,
            updated_by: by.into(),
            deleted: false,
        };
        holder.apply_words(&[record(10, A)]).unwrap();
        let mut store = Store::open(&path).unwrap();
        store.conn.busy_handler(Some(note_wait)).unwrap();
        let lock = holder.begin_merge().unwrap();
        let older = std::thread::spawn(move || {
            store.apply_words(&[record(20, B)]).unwrap();
        });
        while !WAITING.load(std::sync::atomic::Ordering::SeqCst) && !older.is_finished() {
            std::thread::yield_now();
        }
        holder.apply_words(&[record(30, A)]).unwrap();
        lock.commit().unwrap();
        older.join().unwrap();
        assert_eq!(word_version(&holder, "race").0, 30);
        drop(holder);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    /// R20: a local edit always supersedes the version it replaces, even
    /// within one millisecond, after a clock rollback, or against a peer
    /// whose clock runs a day ahead.
    #[test]
    fn local_edits_supersede_any_stored_version() {
        let store = Store::open_memory().unwrap();
        let day = 24 * 60 * 60 * 1000;
        // A peer one day ahead adds a word; we delete it locally.
        store
            .apply_words(&[WordRecord {
                word: "ahead".into(),
                updated_at: now_ms() + day,
                updated_by: B.into(),
                deleted: false,
            }])
            .unwrap();
        store.delete_word("ahead", A).unwrap();
        assert!(words(&store).is_empty(), "delete lost to a future version");
        // Our own clock went back (or two edits share a millisecond).
        store.upsert_snippet("sig", "old", A).unwrap();
        store
            .apply_snippets(&[SnippetRecord {
                trigger: "sig".into(),
                replacement: "rolled".into(),
                updated_at: now_ms() + 60_000,
                updated_by: A.into(),
                deleted: false,
            }])
            .unwrap();
        store.upsert_snippet("sig", "new", A).unwrap();
        assert_eq!(snippet(&store, "sig").as_deref(), Some("new"));
        for _ in 0..50 {
            store.upsert_word("tick", A).unwrap();
            store.delete_word("tick", A).unwrap();
        }
        assert!(words(&store).is_empty(), "same-millisecond delete lost");
        // The local version outranks the peer's on the other side too.
        let peer = Store::open_memory().unwrap();
        sync(&store, &peer);
        assert!(words(&peer).is_empty());
        assert_eq!(snippet(&peer, "sig").as_deref(), Some("new"));
    }

    /// R20: a version too far in the future would outrank every edit
    /// for its lifetime; it is refused (and retried on later rounds).
    #[test]
    fn far_future_versions_are_refused() {
        let store = Store::open_memory().unwrap();
        store.upsert_word("kept", A).unwrap();
        let far = now_ms() + 30 * 24 * 60 * 60 * 1000;
        for at in [far, i64::MAX] {
            store
                .apply_words(&[WordRecord {
                    word: "kept".into(),
                    updated_at: at,
                    updated_by: B.into(),
                    deleted: true,
                }])
                .unwrap();
            store
                .apply_snippets(&[SnippetRecord {
                    trigger: "poison".into(),
                    replacement: "x".into(),
                    updated_at: at,
                    updated_by: B.into(),
                    deleted: false,
                }])
                .unwrap();
        }
        assert_eq!(words(&store), vec!["kept".to_string()]);
        assert_eq!(snippet(&store, "poison"), None);
    }

    /// R44 compatibility: a database from before change tracking gains
    /// it on open, and writes made the way older builds write (no `seq`
    /// column named) are still picked up by incremental exports.
    #[test]
    fn change_tracking_upgrades_old_databases_and_sees_old_writers() {
        let path = temp_store_path("seq-upgrade");
        {
            let store = Store::open(&path).unwrap();
            for table in ["words", "snippets", "history"] {
                store
                    .conn
                    .execute_batch(&format!(
                        "DROP TRIGGER {table}_seq_insert; DROP TRIGGER {table}_seq_update;
                         DROP INDEX {table}_seq; ALTER TABLE {table} DROP COLUMN seq;"
                    ))
                    .unwrap();
            }
            store
                .conn
                .execute("DELETE FROM sync_meta WHERE key IN ('seq', 'store_id')", [])
                .unwrap();
            store
                .conn
                .execute(
                    "INSERT INTO words (word, updated_at, updated_by) VALUES ('old', 1, 'x')",
                    [],
                )
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let all = store.export_changes(None).unwrap();
        assert_eq!(all.words.len(), 1);
        assert!(
            store
                .export_changes(Some(&all.mark))
                .unwrap()
                .words
                .is_empty()
        );
        // An older build's upsert and tombstone.
        store
            .conn
            .execute_batch(
                "INSERT INTO words (word, updated_at, updated_by, deleted) VALUES ('old', 2, 'x', 1)
                   ON CONFLICT (word) DO UPDATE SET updated_at = excluded.updated_at,
                   deleted = excluded.deleted;
                 INSERT INTO history (uuid, text) VALUES ('h1', 'hi');",
            )
            .unwrap();
        let changed = store.export_changes(Some(&all.mark)).unwrap();
        assert_eq!((changed.words.len(), changed.history.len()), (1, 1));
        assert!(changed.words[0].deleted);
        // A mark from another database, or ahead of ours, means everything.
        let foreign = SyncMark {
            store: "other".into(),
            seq: changed.mark.seq,
        };
        assert_eq!(
            store.export_changes(Some(&foreign)).unwrap().history.len(),
            1
        );
        let ahead = SyncMark {
            seq: changed.mark.seq + 1,
            ..changed.mark.clone()
        };
        assert_eq!(store.export_changes(Some(&ahead)).unwrap().words.len(), 1);
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    /// Reset asks peers for their full state again.
    #[test]
    fn reset_forgets_peer_marks() {
        let store = Store::open_memory().unwrap();
        let mark = SyncMark {
            store: "s".into(),
            seq: 4,
        };
        store.set_peer_mark(B, &mark).unwrap();
        assert_eq!(store.peer_mark(B).unwrap(), Some(mark));
        store.reset_all_data(&AppSettings::default()).unwrap();
        assert_eq!(store.peer_mark(B).unwrap(), None);
    }

    fn node(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    #[test]
    fn outgoing_request_waits_and_never_shows_as_incoming() {
        let store = Store::open_memory().unwrap();
        let me = node(0xc4);
        let peer = node(0xc5);
        assert!(store.record_outgoing(&peer, "other", &[], &me).unwrap());
        let row = store.get_peer(&peer).unwrap().unwrap();
        assert!(row.waiting() && !row.pending && !row.trusted && !row.introducer);
        assert!(store.list_pending().unwrap().is_empty());
        assert_eq!(store.list_outgoing().unwrap().len(), 1);
        // Our request is not something we vouch for.
        assert!(store.export_gossip().unwrap().is_empty());
        // Inbound contact still lands as an incoming request beside it.
        let inbound = node(0xc6);
        store.record_seen(&inbound, "asker", &[]).unwrap();
        assert_eq!(store.list_pending().unwrap().len(), 1);
        assert_eq!(store.list_outgoing().unwrap().len(), 1);
        // Completing clears the marker and grants introduction.
        store.decide_request(&peer, true).unwrap();
        let row = store.get_peer(&peer).unwrap().unwrap();
        assert!(row.trusted && row.introducer && !row.pending && !row.outgoing);
        assert!(store.list_outgoing().unwrap().is_empty());
        // Re-requesting a trusted peer only refreshes it.
        assert!(!store.record_outgoing(&peer, "", &[], &me).unwrap());
        assert!(!store.get_peer(&peer).unwrap().unwrap().outgoing);
        // Cancelling withdraws without revoking: the id stays pairable.
        let cancel = node(0xc7);
        store.record_outgoing(&cancel, "c", &[], &me).unwrap();
        store.withdraw_outgoing(&cancel).unwrap();
        assert!(store.get_peer(&cancel).unwrap().is_none());
        assert!(!store.is_revoked(&cancel).unwrap());
        store.record_outgoing(&cancel, "c", &[], &me).unwrap();
        assert_eq!(store.list_outgoing().unwrap().len(), 1);
        // Only untrusted outgoing rows can be withdrawn.
        assert!(store.withdraw_outgoing(&peer).is_err());
        assert!(store.withdraw_outgoing(&inbound).is_err());
        assert!(store.get_peer(&peer).unwrap().unwrap().trusted);
    }

    #[test]
    fn record_outgoing_rejects_self_and_malformed_ids() {
        let store = Store::open_memory().unwrap();
        let me = node(0xca);
        assert!(store.record_outgoing(&me, "me", &[], &me).is_err());
        assert!(
            store
                .record_outgoing(&me.to_uppercase(), "me", &[], &me)
                .is_err()
        );
        assert!(store.record_outgoing("p", "p", &[], &me).is_err());
        assert!(store.list_peers().unwrap().is_empty());
        assert!(
            store
                .record_outgoing(&node(0xcb), "peer", &[], &me)
                .unwrap()
        );
    }

    #[test]
    fn mark_incoming_request_latches_only_untrusted() {
        let store = Store::open_memory().unwrap();
        // Unknown id: nothing to latch.
        assert!(!store.mark_incoming_request(&node(0xf5)).unwrap());
        // A known untrusted row latches pending (our waiting row when
        // they dial back, or a distrusted device asking again).
        let peer = node(0xf6);
        store
            .record_outgoing(&peer, "wanted", &[], &node(0xf4))
            .unwrap();
        assert!(store.mark_incoming_request(&peer).unwrap());
        let row = store.get_peer(&peer).unwrap().unwrap();
        assert!(row.pending && row.outgoing && !row.trusted && !row.waiting());
        // Trusted rows are untouched.
        let buddy = node(0xf7);
        store.upsert_peer(&buddy, "buddy", "", true).unwrap();
        assert!(!store.mark_incoming_request(&buddy).unwrap());
        assert!(!store.get_peer(&buddy).unwrap().unwrap().pending);
        assert!(store.mark_incoming_request("bad").is_err());
    }

    /// A database from before the `outgoing` column gains it on open;
    /// existing requests stay incoming and trusted peers stay trusted.
    #[test]
    fn database_without_outgoing_column_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let old_schema = SCHEMA.replace("    outgoing INTEGER NOT NULL DEFAULT 0,\n", "");
        assert!(!old_schema.contains("outgoing"));
        let asker = node(0xe5);
        let buddy = node(0xe6);
        {
            let conn = legacy_conn(&path);
            conn.execute_batch(&old_schema).unwrap();
            conn.execute(
                "INSERT INTO devices (node_id, name, trusted, pending, introducer)
                 VALUES (?1, 'asker', 0, 1, 0), (?2, 'buddy', 1, 0, 1)",
                (&asker, &buddy),
            )
            .unwrap();
            assert!(!has_column(&conn, "devices", "outgoing"));
        }
        let store = Store::open(&path).unwrap();
        assert!(has_column(&store.conn, "devices", "outgoing"));
        let row = store.get_peer(&asker).unwrap().unwrap();
        assert!(row.pending && !row.outgoing && !row.trusted);
        let row = store.get_peer(&buddy).unwrap().unwrap();
        assert!(row.trusted && row.introducer && !row.outgoing);
        assert_eq!(store.list_pending().unwrap().len(), 1);
        assert!(store.list_outgoing().unwrap().is_empty());
        let fresh = node(0xe7);
        store
            .record_outgoing(&fresh, "fresh", &[], &node(0xe4))
            .unwrap();
        assert_eq!(store.list_outgoing().unwrap().len(), 1);
    }

    #[test]
    fn an_installed_old_default_stays_in_use_until_something_is_saved() {
        use crate::settings::LocalSttProvider;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("mywhisper.db")).unwrap();
        let stt = store.load_settings().stt;
        assert_eq!(stt.local_provider, LocalSttProvider::Nvidia);
        crate::stt::fake_install(dir.path(), "base");
        let mut settings = store.load_settings();
        assert_eq!(settings.stt.local_provider, LocalSttProvider::OpenAi);
        assert_eq!(settings.stt.whisper_model, "base");
        settings.stt.local_provider = LocalSttProvider::Nvidia;
        store.save_settings(&settings).unwrap();
        let stt = store.load_settings().stt;
        assert_eq!(stt.local_provider, LocalSttProvider::Nvidia);
    }
}
