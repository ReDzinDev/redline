use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::dto::{UsagePeriodDto, UsageSummaryDto};
use crate::storage::{
    JsonFileLoad, corrupt_backup_path, load_json_file, unreadable_file_error, write_atomic_json,
};

pub const USAGE_VERSION: u32 = 1;
pub const MAX_USAGE_DAYS: i64 = 90;
const MAX_USAGE_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyUsage {
    pub date: String,
    pub requests: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UsageFile {
    #[serde(default = "default_version")]
    version: u32,
    #[serde(default)]
    days: Vec<DailyUsage>,
}

fn default_version() -> u32 {
    USAGE_VERSION
}

impl Default for UsageFile {
    fn default() -> Self {
        Self {
            version: USAGE_VERSION,
            days: Vec::new(),
        }
    }
}

pub struct UsageStore {
    path: PathBuf,
    /// Keyed by local civil day number (days since 1970-01-01).
    days: BTreeMap<i64, (u64, f64)>,
    pub recovered_from_corrupt: bool,
    /// The saved usage could not be read at startup, so nothing may replace it except `reset`.
    file_unreadable: bool,
}

pub fn usage_path(data_dir: &Path) -> PathBuf {
    data_dir.join("usage.json")
}

fn sanitize_cost(cost: Option<f64>) -> f64 {
    match cost {
        Some(v) if v.is_finite() && v >= 0.0 => v,
        _ => 0.0,
    }
}

/// Howard Hinnant's civil-to-days algorithm: returns days since 1970-01-01.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// Inverse of `days_from_civil`: returns `(year, month, day)`.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32)
}

fn format_day(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

fn parse_day(s: &str) -> Option<i64> {
    let mut parts = s.trim().split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    if civil_from_days(days) != (y, m, d) {
        return None;
    }
    Some(days)
}

#[cfg(windows)]
pub fn today_local_days() -> i64 {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: `GetLocalTime` has no preconditions and returns a valid `SYSTEMTIME` by value.
    let st = unsafe { GetLocalTime() };
    days_from_civil(
        i32::from(st.wYear),
        u32::from(st.wMonth),
        u32::from(st.wDay),
    )
}

#[cfg(not(windows))]
pub fn today_local_days() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    (secs / 86_400) as i64
}

impl UsageStore {
    pub fn load_from_path(path: PathBuf) -> Self {
        let mut file_unreadable = false;
        let (days, recovered_from_corrupt) =
            match load_json_file::<UsageFile>(&path, MAX_USAGE_FILE_BYTES, "usage") {
                JsonFileLoad::Loaded { value, had_backup } => {
                    let mut days = BTreeMap::new();
                    for bucket in value.days {
                        if let Some(day) = parse_day(&bucket.date) {
                            let entry = days.entry(day).or_insert((0u64, 0.0f64));
                            entry.0 = entry.0.saturating_add(bucket.requests);
                            entry.1 += sanitize_cost(Some(bucket.cost_usd));
                        }
                    }
                    (days, had_backup)
                }
                JsonFileLoad::Missing { had_backup } => (BTreeMap::new(), had_backup),
                JsonFileLoad::Corrupt => (BTreeMap::new(), true),
                JsonFileLoad::Unreadable => {
                    file_unreadable = true;
                    (BTreeMap::new(), false)
                }
            };
        Self {
            path,
            days,
            recovered_from_corrupt,
            file_unreadable,
        }
    }

    pub fn record(&mut self, cost_usd: Option<f64>) -> std::io::Result<()> {
        self.record_on_day(today_local_days(), cost_usd)
    }

    pub fn record_on_day(&mut self, day: i64, cost_usd: Option<f64>) -> std::io::Result<()> {
        let entry = self.days.entry(day).or_insert((0, 0.0));
        entry.0 = entry.0.saturating_add(1);
        entry.1 += sanitize_cost(cost_usd);
        self.prune(day);
        self.save()
    }

    pub fn summary(&self) -> UsageSummaryDto {
        self.summary_for_day(today_local_days())
    }

    pub fn summary_for_day(&self, today: i64) -> UsageSummaryDto {
        let mut today_req = 0u64;
        let mut today_cost = 0.0f64;
        let mut week_req = 0u64;
        let mut week_cost = 0.0f64;
        let mut month_req = 0u64;
        let mut month_cost = 0.0f64;

        for (&day, &(req, cost)) in &self.days {
            if day > today + 1 {
                continue;
            }
            if day == today {
                today_req = today_req.saturating_add(req);
                today_cost += cost;
            }
            if (today - 6..=today).contains(&day) {
                week_req = week_req.saturating_add(req);
                week_cost += cost;
            }
            if (today - 29..=today).contains(&day) {
                month_req = month_req.saturating_add(req);
                month_cost += cost;
            }
        }

        UsageSummaryDto {
            today: UsagePeriodDto {
                requests: today_req,
                cost_usd: today_cost,
            },
            last_7_days: UsagePeriodDto {
                requests: week_req,
                cost_usd: week_cost,
            },
            last_30_days: UsagePeriodDto {
                requests: month_req,
                cost_usd: month_cost,
            },
            recovered_from_corrupt: self.recovered_from_corrupt,
        }
    }

    pub fn reset(&mut self) -> std::io::Result<()> {
        self.days.clear();
        self.recovered_from_corrupt = false;
        self.file_unreadable = false;
        let backup = corrupt_backup_path(&self.path);
        if backup.exists() {
            let _ = fs::remove_file(backup);
        }
        self.save()
    }

    /// Counts back from the day being recorded, never from the newest stored day: a day recorded
    /// while the clock was ahead would make every later day look too old to keep.
    fn prune(&mut self, reference_day: i64) {
        let oldest_keep = reference_day - (MAX_USAGE_DAYS - 1);
        self.days.retain(|&day, _| day >= oldest_keep);
    }

    fn save(&self) -> std::io::Result<()> {
        if self.file_unreadable {
            return Err(unreadable_file_error());
        }
        let days = self
            .days
            .iter()
            .map(|(&day, &(requests, cost_usd))| DailyUsage {
                date: format_day(day),
                requests,
                cost_usd,
            })
            .collect();
        let file = UsageFile {
            version: USAGE_VERSION,
            days,
        };
        let serialized = serde_json::to_string_pretty(&file)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        write_atomic_json(&self.path, &serialized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::test_util::temp_dir;

    #[test]
    fn civil_date_roundtrip_and_validation() {
        let samples = [(1970, 1, 1), (2024, 2, 29), (2026, 12, 1), (2027, 1, 31)];
        for (y, m, d) in samples {
            let days = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(days), (y, m, d));
            assert_eq!(parse_day(&format_day(days)), Some(days));
        }
        assert_eq!(parse_day("2026-02-30"), None);
        assert_eq!(parse_day("not-a-date"), None);
    }

    #[test]
    fn summarizes_daily_weekly_and_monthly_windows() {
        let dir = temp_dir("windows");
        let path = usage_path(&dir);
        let mut store = UsageStore::load_from_path(path.clone());
        let today = days_from_civil(2026, 12, 1);

        store.record_on_day(today, Some(0.01)).expect("today 1");
        store.record_on_day(today, Some(0.02)).expect("today 2");
        store.record_on_day(today - 6, Some(0.05)).expect("day -6");
        store.record_on_day(today - 7, Some(0.10)).expect("day -7");
        store
            .record_on_day(today - 29, Some(0.20))
            .expect("day -29");
        store
            .record_on_day(today - 30, Some(1.00))
            .expect("day -30");

        let reloaded = UsageStore::load_from_path(path);
        let s = reloaded.summary_for_day(today);
        assert_eq!(s.today.requests, 2);
        assert!((s.today.cost_usd - 0.03).abs() < 1e-9);
        assert_eq!(s.last_7_days.requests, 3);
        assert!((s.last_7_days.cost_usd - 0.08).abs() < 1e-9);
        assert_eq!(s.last_30_days.requests, 5);
        assert!((s.last_30_days.cost_usd - 0.38).abs() < 1e-9);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prunes_days_older_than_90_and_sanitizes_costs() {
        let dir = temp_dir("prune");
        let path = usage_path(&dir);
        let mut store = UsageStore::load_from_path(path);
        let today = days_from_civil(2026, 12, 1);

        store.record_on_day(today - 100, Some(9.0)).expect("old");
        store.record_on_day(today, Some(f64::NAN)).expect("nan");
        store.record_on_day(today, Some(-5.0)).expect("neg");
        store.record_on_day(today, Some(0.0025)).expect("valid");

        assert!(!store.days.contains_key(&(today - 100)));
        let s = store.summary_for_day(today);
        assert_eq!(s.today.requests, 3);
        assert!((s.today.cost_usd - 0.0025).abs() < 1e-9);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_day_recorded_with_the_clock_ahead_does_not_hide_later_usage() {
        let dir = temp_dir("future");
        let mut store = UsageStore::load_from_path(usage_path(&dir));
        let today = days_from_civil(2026, 12, 1);

        store.record_on_day(today + 400, Some(1.0)).expect("ahead");
        store.record_on_day(today, Some(0.01)).expect("today");
        store.record_on_day(today + 1, Some(0.02)).expect("next");

        let s = store.summary_for_day(today + 1);
        assert_eq!(s.today.requests, 1);
        assert_eq!(s.last_7_days.requests, 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_usage_recovers_and_reset_clears() {
        let dir = temp_dir("corrupt");
        let path = usage_path(&dir);
        fs::write(&path, "not json").expect("write corrupt");
        let mut store = UsageStore::load_from_path(path);
        assert!(store.recovered_from_corrupt);
        assert!(dir.join("usage.bad.json").exists());

        store.reset().expect("reset");
        assert!(!store.recovered_from_corrupt);
        assert!(!dir.join("usage.bad.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
