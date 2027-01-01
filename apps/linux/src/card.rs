//! Remembers which models the graphics card failed with, so a restart does
//! not try again at once. The card rests longer after each failure. A new
//! driver, a transcript from the card, or the Start button ends the rest.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::engine::lock;

pub const FILE: &str = "card-failures.json";
/// Rest after the first failure. Each one doubles it, up to 64 times.
pub const REST: Duration = Duration::from_secs(600);

static MEMORY: OnceLock<Memory> = OnceLock::new();

/// Keep the failures in `path` from now on. Without it nothing is remembered.
pub fn remember_in(path: PathBuf) {
    let _ = MEMORY.set(Memory::open(path, driver()));
}

/// How often the card failed with `model`, and how long it still rests.
pub fn failures(model: &str) -> (u32, Duration) {
    MEMORY
        .get()
        .map_or((0, Duration::ZERO), |memory| memory.failures(model, now()))
}

/// The card failed with `model`, now for the `count`th time.
pub fn failed(model: &str, count: u32) {
    if let Some(memory) = MEMORY.get() {
        memory.failed(model, count, now());
    }
}

/// The card did its work, or the user wants to try it again.
pub fn forget(model: &str) {
    if let Some(memory) = MEMORY.get() {
        memory.forget(model);
    }
}

/// The rest after the `count`th failure.
pub fn rest(count: u32) -> Duration {
    REST * (1 << count.saturating_sub(1).min(6))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Changes when the driver is updated. The open ones come with the kernel.
fn driver() -> String {
    ["/proc/sys/kernel/osrelease", "/sys/module/nvidia/version"]
        .map(|file| std::fs::read_to_string(file).unwrap_or_default())
        .map(|version| version.trim().to_string())
        .join(" ")
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Record {
    driver: String,
    /// By model: how often, and since when.
    failures: HashMap<String, (u32, u64)>,
}

struct Memory {
    path: PathBuf,
    record: Mutex<Record>,
}

impl Memory {
    fn open(path: PathBuf, driver: String) -> Self {
        let record = read(&path)
            .filter(|record| record.driver == driver)
            .unwrap_or(Record {
                driver,
                failures: HashMap::new(),
            });
        Self {
            path,
            record: Mutex::new(record),
        }
    }

    fn failures(&self, model: &str, now: u64) -> (u32, Duration) {
        let Some(&(count, since)) = lock(&self.record).failures.get(model) else {
            return (0, Duration::ZERO);
        };
        // A clock that was set back must not make it longer.
        let rested = Duration::from_secs(now.saturating_sub(since));
        (count, rest(count).saturating_sub(rested))
    }

    fn failed(&self, model: &str, count: u32, now: u64) {
        let mut record = lock(&self.record);
        record.failures.insert(model.to_string(), (count, now));
        self.write(&record);
    }

    fn forget(&self, model: &str) {
        let mut record = lock(&self.record);
        if record.failures.remove(model).is_some() {
            self.write(&record);
        }
    }

    fn write(&self, record: &Record) {
        let saved = serde_json::to_vec(record)
            .map_err(std::io::Error::from)
            .and_then(|json| crate::private_fs::replace(&self.path, &json));
        if let Err(e) = saved {
            eprintln!("[engine] remember the graphics card: {e}");
        }
    }
}

fn read(path: &Path) -> Option<Record> {
    let json = crate::private_fs::read_private(path, 64 * 1024).ok()?;
    serde_json::from_slice(&json).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_restart_remembers_the_failures_until_the_driver_changes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(FILE);
        let open = |driver: &str| Memory::open(path.clone(), driver.to_string());
        let minutes = |n: u64| Duration::from_secs(n * 60);

        let memory = open("1");
        assert_eq!(memory.failures("turbo", 0), (0, Duration::ZERO));
        memory.failed("turbo", 1, 1000);
        memory.failed("gemma", 2, 1000);

        let memory = open("1");
        assert_eq!(memory.failures("turbo", 1060), (1, minutes(9)));
        assert_eq!(memory.failures("gemma", 1060), (2, minutes(19)));
        assert_eq!(memory.failures("turbo", 1600), (1, Duration::ZERO));
        // The clock was set back.
        assert_eq!(memory.failures("turbo", 5), (1, minutes(10)));

        memory.forget("turbo");
        assert_eq!(open("1").failures("turbo", 1060), (0, Duration::ZERO));
        assert_eq!(open("2").failures("gemma", 1060), (0, Duration::ZERO));
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(open("1").failures("gemma", 1060), (0, Duration::ZERO));
    }

    #[test]
    fn the_rest_grows_up_to_a_limit() {
        assert_eq!([1, 2, 3].map(rest), [REST, REST * 2, REST * 4]);
        assert_eq!(rest(100), REST * 64);
    }
}
