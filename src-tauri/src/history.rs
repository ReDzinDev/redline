use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::app_info::{EDITOR_MAX_INPUT_CHARS, sanitize_log_value};
use crate::storage::{
    JsonFileLoad, corrupt_backup_path, load_json_file, unreadable_file_error, write_atomic_json,
};

pub const HISTORY_VERSION: u32 = 1;
pub const MAX_HISTORY_ENTRIES: usize = 20;
const MAX_HISTORY_FILE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_META_CHARS: usize = 128;

static NEXT_HISTORY_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewHistoryEntry {
    pub action: String,
    pub source_app: Option<String>,
    pub model: String,
    pub cost_usd: Option<f64>,
    pub original: String,
    pub result: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub timestamp_ms: u64,
    pub action: String,
    pub source_app: Option<String>,
    pub model: String,
    pub cost_usd: Option<f64>,
    pub original: String,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistoryFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    entries: Vec<HistoryEntry>,
}

fn default_version() -> u32 {
    HISTORY_VERSION
}

impl Default for HistoryFile {
    fn default() -> Self {
        Self {
            version: HISTORY_VERSION,
            entries: Vec::new(),
        }
    }
}

pub struct HistoryStore {
    path: PathBuf,
    entries: Vec<HistoryEntry>,
    pub recovered_from_corrupt: bool,
    /// The saved history could not be read at startup, so nothing may replace it except `clear`.
    file_unreadable: bool,
}

pub fn history_path(data_dir: &Path) -> PathBuf {
    data_dir.join("history.json")
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    value.chars().take(max_chars).collect()
}

impl HistoryStore {
    pub fn load_from_path(path: PathBuf) -> Self {
        let mut file_unreadable = false;
        let (entries, recovered_from_corrupt) =
            match load_json_file::<HistoryFile>(&path, MAX_HISTORY_FILE_BYTES, "history") {
                JsonFileLoad::Loaded {
                    mut value,
                    had_backup,
                } => {
                    value.entries.truncate(MAX_HISTORY_ENTRIES);
                    (value.entries, had_backup)
                }
                JsonFileLoad::Missing { had_backup } => (Vec::new(), had_backup),
                JsonFileLoad::Corrupt => (Vec::new(), true),
                JsonFileLoad::Unreadable => {
                    file_unreadable = true;
                    (Vec::new(), false)
                }
            };
        Self {
            path,
            entries,
            recovered_from_corrupt,
            file_unreadable,
        }
    }

    pub fn entries(&self) -> Vec<HistoryEntry> {
        self.entries.clone()
    }

    /// Records a new history entry when `enabled` is true, capping at `MAX_HISTORY_ENTRIES` and
    /// bounding field lengths.
    pub fn record(&mut self, enabled: bool, new_entry: NewHistoryEntry) -> std::io::Result<()> {
        if !enabled {
            return Ok(());
        }

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let seq = NEXT_HISTORY_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("{timestamp_ms}-{seq}");

        let action = sanitize_log_value(&new_entry.action, MAX_META_CHARS);
        let source_app = new_entry
            .source_app
            .as_deref()
            .map(|s| sanitize_log_value(s, MAX_META_CHARS))
            .filter(|s| !s.is_empty());
        let model = sanitize_log_value(&new_entry.model, MAX_META_CHARS);
        let cost_usd = new_entry.cost_usd.filter(|c| c.is_finite() && *c >= 0.0);

        self.entries.insert(
            0,
            HistoryEntry {
                id,
                timestamp_ms,
                action,
                source_app,
                model,
                cost_usd,
                original: truncate_chars(&new_entry.original, EDITOR_MAX_INPUT_CHARS),
                result: truncate_chars(&new_entry.result, EDITOR_MAX_INPUT_CHARS),
            },
        );
        self.entries.truncate(MAX_HISTORY_ENTRIES);
        self.persist()
    }

    /// Clears all in-memory and on-disk history, including any corrupt-recovery `history.bad.json`.
    pub fn clear(&mut self) -> std::io::Result<()> {
        self.entries.clear();
        self.recovered_from_corrupt = false;
        self.file_unreadable = false;
        let bad_path = corrupt_backup_path(&self.path);
        if bad_path.exists() {
            fs::remove_file(&bad_path)?;
        }
        self.persist()
    }

    fn persist(&self) -> std::io::Result<()> {
        if self.file_unreadable {
            return Err(unreadable_file_error());
        }
        let payload = HistoryFile {
            version: HISTORY_VERSION,
            entries: self.entries.clone(),
        };
        let serialized = serde_json::to_string_pretty(&payload)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        write_atomic_json(&self.path, &serialized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::test_util::temp_dir;

    #[test]
    fn enforces_twenty_entry_cap_and_persists_roundtrip() {
        let dir = temp_dir("cap");
        let path = history_path(&dir);
        let mut store = HistoryStore::load_from_path(path.clone());

        for i in 1..=25 {
            store
                .record(
                    true,
                    NewHistoryEntry {
                        action: format!("Action {i}"),
                        source_app: Some("notepad.exe".to_string()),
                        model: "Harper".to_string(),
                        cost_usd: Some(0.0),
                        original: format!("orig {i}"),
                        result: format!("res {i}"),
                    },
                )
                .expect("record");
        }

        assert_eq!(store.entries().len(), MAX_HISTORY_ENTRIES);
        assert_eq!(store.entries()[0].action, "Action 25");
        assert_eq!(store.entries()[19].action, "Action 6");
        let entries = store.entries();
        let unique_ids: std::collections::HashSet<&str> =
            entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(unique_ids.len(), MAX_HISTORY_ENTRIES);

        let reloaded = HistoryStore::load_from_path(path);
        assert!(!reloaded.recovered_from_corrupt);
        assert_eq!(reloaded.entries().len(), MAX_HISTORY_ENTRIES);
        assert_eq!(reloaded.entries()[0].action, "Action 25");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn respects_off_switch_and_clear() {
        let dir = temp_dir("off");
        let path = history_path(&dir);
        let mut store = HistoryStore::load_from_path(path);

        store
            .record(
                false,
                NewHistoryEntry {
                    action: "Improve".to_string(),
                    source_app: None,
                    model: "anthropic/claude-haiku-5.5".to_string(),
                    cost_usd: Some(0.00002),
                    original: "a".to_string(),
                    result: "b".to_string(),
                },
            )
            .expect("record off");
        assert!(store.entries().is_empty());

        store
            .record(
                true,
                NewHistoryEntry {
                    action: "Grammar fixes".to_string(),
                    source_app: Some("Slack.exe".to_string()),
                    model: "Harper".to_string(),
                    cost_usd: Some(0.0),
                    original: "Teh cat".to_string(),
                    result: "The cat".to_string(),
                },
            )
            .expect("record on");
        assert_eq!(store.entries().len(), 1);

        store.clear().expect("clear");
        assert!(store.entries().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_history_file_backs_up_and_clear_removes_backup() {
        let dir = temp_dir("corrupt");
        let path = history_path(&dir);
        fs::write(&path, "[[not valid json").expect("write");
        let mut store = HistoryStore::load_from_path(path.clone());
        assert!(store.recovered_from_corrupt);
        assert!(store.entries().is_empty());
        assert!(!path.exists());
        assert!(dir.join("history.bad.json").exists());

        store.clear().expect("clear should purge history.bad.json");
        assert!(!store.recovered_from_corrupt);
        assert!(!dir.join("history.bad.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
