//! Recordings of dictations that produced no text, kept so they can be
//! retried from Activity. They live in the per-user runtime directory:
//! in memory, never on disk, gone at restart.

use crate::audio::wav_bytes_16k;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// About 50 minutes of speech; the oldest recordings go first.
const MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;
const WAV_HEADER: usize = 44;

/// A kept recording. `modified` moves when a retry fails again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub path: PathBuf,
    pub modified: SystemTime,
}

fn dir() -> Option<PathBuf> {
    // Unit tests must never touch the real recordings of this session.
    if cfg!(test) {
        return None;
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    Some(PathBuf::from(base).join("mywhisper/failed"))
}

/// Keep one 16 kHz mono recording. False when it could not be saved.
pub fn keep(samples: &[i16]) -> bool {
    let Some(dir) = dir() else { return false };
    match keep_in(&dir, samples, MAX_TOTAL_BYTES) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[stt] failed recording not kept: {e}");
            false
        }
    }
}

fn keep_in(dir: &Path, samples: &[i16], max_total: u64) -> io::Result<()> {
    crate::private_fs::directory(dir)?;
    let mut name = crate::store::now_ms();
    while dir.join(format!("{name}.wav")).exists() {
        name += 1;
    }
    crate::private_fs::replace(&dir.join(format!("{name}.wav")), &wav_bytes_16k(samples))?;
    let kept = list_in(dir);
    let size = |f: &Failed| std::fs::metadata(&f.path).map_or(0, |m| m.len());
    let mut total: u64 = kept.iter().map(size).sum();
    // The newest recording always stays.
    for old in &kept[..kept.len().saturating_sub(1)] {
        if total <= max_total {
            break;
        }
        total -= size(old);
        let _ = std::fs::remove_file(&old.path);
    }
    Ok(())
}

/// Kept recordings, oldest first.
pub fn list() -> Vec<Failed> {
    dir().map(|dir| list_in(&dir)).unwrap_or_default()
}

fn list_in(dir: &Path) -> Vec<Failed> {
    let mut found: Vec<Failed> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "wav"))
        .filter_map(|entry| {
            Some(Failed {
                path: entry.path(),
                modified: entry.metadata().ok()?.modified().ok()?,
            })
        })
        .collect();
    // Millisecond names: equal length, so name order is time order.
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

pub fn load(path: &Path) -> io::Result<Vec<f32>> {
    let bytes = std::fs::read(path)?;
    let (samples, _) = bytes.get(WAV_HEADER..).unwrap_or_default().as_chunks::<2>();
    Ok(samples
        .iter()
        .map(|s| f32::from(i16::from_le_bytes(*s)) / 32_768.0)
        .collect())
}

/// Tell Activity that a retry of this recording failed.
pub fn mark_failed_again(path: &Path) {
    if let Err(e) = std::fs::File::open(path).and_then(|f| f.set_modified(SystemTime::now())) {
        eprintln!("[stt] retry mark: {e}");
    }
}

pub fn delete_all() {
    for failed in list() {
        if let Err(e) = std::fs::remove_file(&failed.path) {
            eprintln!("[stt] delete failed recording: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn recordings_round_trip_privately_and_the_oldest_go_first() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("mywhisper/failed");
        keep_in(&dir, &[1; 100], u64::MAX).unwrap();
        keep_in(&dir, &[16_384; 100], u64::MAX).unwrap();
        let kept = list_in(&dir);
        assert_eq!(kept.len(), 2);
        assert_eq!(load(&kept[1].path).unwrap(), vec![0.5; 100]);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&dir), mode(&kept[0].path)), (0o700, 0o600));

        // A failed retry is visible as a changed entry, not a new one.
        std::thread::sleep(std::time::Duration::from_millis(20));
        mark_failed_again(&kept[0].path);
        let after = list_in(&dir);
        assert_eq!(after[0].path, kept[0].path);
        assert_ne!(after[0].modified, kept[0].modified);

        // Over the limit: only the newest survives.
        keep_in(&dir, &[7; 100], 300).unwrap();
        let left = list_in(&dir);
        assert_eq!(left.len(), 1);
        assert!(load(&left[0].path).unwrap()[0] > 0.0);
    }
}
