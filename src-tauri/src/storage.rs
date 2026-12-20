use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::de::DeserializeOwned;

const RENAME_RETRY_DELAYS_MS: &[u64] = &[10, 20, 40, 80];

/// Result of loading a JSON state file with corrupt-file recovery.
pub enum JsonFileLoad<T> {
    Missing {
        /// True when a stale `*.bad.json` backup already exists beside the missing file.
        had_backup: bool,
    },
    Loaded {
        value: T,
        /// True when a `*.bad.json` backup exists beside the loaded file.
        had_backup: bool,
    },
    /// The file was oversized, unreadable, or invalid JSON; it was renamed to `*.bad.json`.
    Corrupt,
}

/// Sibling corrupt-recovery backup path (`foo.json` -> `foo.bad.json`).
pub fn corrupt_backup_path(path: &Path) -> PathBuf {
    path.with_extension("bad.json")
}

fn backup_corrupt_file(path: &Path) {
    if let Err(err) = fs::rename(path, corrupt_backup_path(path)) {
        log::warn!("could not rename corrupt file: {}", err.kind());
    }
}

/// Reads and parses `path` with a `max_bytes` cap. Oversized, unreadable, or invalid files are
/// renamed to `*.bad.json` and reported as `Corrupt`; a missing file reports whether a stale
/// backup already exists.
pub fn load_json_file<T: DeserializeOwned>(
    path: &Path,
    max_bytes: u64,
    label: &str,
) -> JsonFileLoad<T> {
    let had_backup = corrupt_backup_path(path).exists();
    if !path.exists() {
        return JsonFileLoad::Missing { had_backup };
    }
    if let Ok(meta) = fs::metadata(path)
        && meta.len() > max_bytes
    {
        log::warn!(
            "{label} file exceeds size cap ({} bytes); backing up corrupt file",
            meta.len()
        );
        backup_corrupt_file(path);
        return JsonFileLoad::Corrupt;
    }
    match fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<T>(&raw) {
            Ok(value) => JsonFileLoad::Loaded { value, had_backup },
            Err(err) => {
                log::warn!(
                    "{label} JSON invalid (kind={:?} line={} col={}); backing up corrupt file",
                    err.classify(),
                    err.line(),
                    err.column()
                );
                backup_corrupt_file(path);
                JsonFileLoad::Corrupt
            }
        },
        Err(err) => {
            log::warn!(
                "failed reading {label} file ({}); starting fresh",
                err.kind()
            );
            backup_corrupt_file(path);
            JsonFileLoad::Corrupt
        }
    }
}

/// Atomically writes `serialized` JSON to `path` via a sibling `.tmp` file with `sync_all()`
/// and a bounded retry on `fs::rename` to survive transient Windows Defender/indexer sharing locks.
pub fn write_atomic_json(path: &Path, serialized: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_path = path.with_extension("json.tmp");
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(serialized.as_bytes())?;
        file.sync_all()?;
    }

    let mut delays = RENAME_RETRY_DELAYS_MS.iter().copied();
    let err = loop {
        match fs::rename(&tmp_path, path) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = matches!(
                    err.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Other
                ) || err
                    .raw_os_error()
                    .is_some_and(|code| code == 5 || code == 32);

                if !retryable {
                    break err;
                }
                let Some(delay_ms) = delays.next() else {
                    break err;
                };
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
        }
    };

    let _ = fs::remove_file(&tmp_path);
    Err(err)
}

#[cfg(test)]
pub mod test_util {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_DIR: AtomicU64 = AtomicU64::new(1);

    /// Creates a unique temporary directory for a test; callers remove it when done.
    pub fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let seq = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("redline_{label}_{nanos}_{seq}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::test_util::temp_dir;

    #[test]
    fn write_atomic_json_creates_and_overwrites_cleanly() {
        let dir = temp_dir("storage");
        let target = dir.join("sample.json");

        write_atomic_json(&target, r#"{"a":1}"#).expect("first write");
        assert_eq!(fs::read_to_string(&target).expect("read 1"), r#"{"a":1}"#);

        write_atomic_json(&target, r#"{"a":2}"#).expect("overwrite");
        assert_eq!(fs::read_to_string(&target).expect("read 2"), r#"{"a":2}"#);
        assert!(!target.with_extension("json.tmp").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
