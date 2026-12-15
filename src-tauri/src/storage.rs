use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const RENAME_RETRY_DELAYS_MS: &[u64] = &[10, 20, 40, 80];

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

    let mut last_err = None;
    let mut delays = RENAME_RETRY_DELAYS_MS.iter().copied();
    loop {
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
                    last_err = Some(err);
                    break;
                }
                let Some(delay_ms) = delays.next() else {
                    last_err = Some(err);
                    break;
                };
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
        }
    }

    let _ = fs::remove_file(&tmp_path);
    Err(last_err.unwrap_or_else(|| std::io::Error::other("atomic rename failed")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn write_atomic_json_creates_and_overwrites_cleanly() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("redline_storage_{nanos}"));
        let target = dir.join("sample.json");

        write_atomic_json(&target, r#"{"a":1}"#).expect("first write");
        assert_eq!(fs::read_to_string(&target).expect("read 1"), r#"{"a":1}"#);

        write_atomic_json(&target, r#"{"a":2}"#).expect("overwrite");
        assert_eq!(fs::read_to_string(&target).expect("read 2"), r#"{"a":2}"#);
        assert!(!target.with_extension("json.tmp").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
