use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationTextPattern,
    IUIAutomationTextPattern2, UIA_TextPattern2Id, UIA_TextPatternId,
};
use windows::core::Interface;

const MAX_UIA_RANGES: i32 = 64;
/// Per-call COM timeout. A slow provider can still burn several calls, so `read_focused_selection`
/// also checks an overall budget and cancellation before/after every call, returning `None`
/// (clipboard fallback) once exceeded.
const UIA_TIMEOUT_MS: u32 = 500;
const UIA_TOTAL_BUDGET: Duration = Duration::from_millis(1200);

/// Multi-range UIA selections above this cap are rejected (falling back to clipboard capture)
/// rather than concatenating a truncated prefix over the user's full selection.
fn selection_range_count_within_limit(count: i32) -> bool {
    (1..=MAX_UIA_RANGES).contains(&count)
}

/// UIA `GetText(maxLength)` counts UTF-16 code units, while `max_chars` is a Unicode-scalar cap.
/// Budgeting `(max_chars + 1) * 2` UTF-16 units holds at least `max_chars + 1` scalars worst case
/// (all surrogate pairs), so a selection that fills the budget is reliably detected as too long
/// instead of being truncated to a string that validates as under the limit.
fn selection_unit_budget(max_chars: usize) -> usize {
    max_chars.saturating_add(1).saturating_mul(2)
}

/// Initializes MTA COM on the current platform worker thread.
/// Safe to call even if COM was already initialized on this thread.
pub fn init_mta_com() {
    // SAFETY: Standard thread-local COM initialization for the dedicated platform worker thread.
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() {
        log::debug!("CoInitializeEx(COINIT_MULTITHREADED) returned {hr:?}");
    }
}

/// Holds a reusable `IUIAutomation` instance bound to the MTA COM worker thread.
pub struct UiaReader {
    automation: Option<IUIAutomation>,
}

impl UiaReader {
    pub fn new() -> Self {
        // SAFETY: Called on the MTA COM worker thread after `init_mta_com()`.
        // Prefer `CUIAutomation8` (supports `IUIAutomation2` timeouts) with fallback to legacy `CUIAutomation`.
        let automation = unsafe {
            CoCreateInstance::<_, IUIAutomation>(
                &CUIAutomation8,
                None::<&windows::core::IUnknown>,
                CLSCTX_INPROC_SERVER,
            )
            .or_else(|_| {
                CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation,
                    None::<&windows::core::IUnknown>,
                    CLSCTX_INPROC_SERVER,
                )
            })
        }
        .ok();
        if let Some(ref uia) = automation {
            // Bound cross-process UIA COM calls so a hung provider cannot stall the worker for 20s.
            if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
                unsafe {
                    let _ = uia2.SetConnectionTimeout(UIA_TIMEOUT_MS);
                    let _ = uia2.SetTransactionTimeout(UIA_TIMEOUT_MS);
                }
            }
        } else {
            log::warn!("failed to create IUIAutomation instance; will use clipboard fallback");
        }
        Self { automation }
    }

    /// Reads selected text from the focused UI Automation element ONLY, capped at `max_chars + 1`
    /// characters so an untrusted provider cannot trigger unbounded cross-process allocations.
    /// Deliberately never walks the UIA tree (walking Chromium/Electron trees can push them
    /// into a heavier accessibility mode).
    pub fn read_focused_selection(
        &self,
        max_chars: usize,
        target_pid: u32,
        cancel: &AtomicBool,
    ) -> Option<String> {
        let uia = self.automation.as_ref()?;
        // Headroom for the newline separators inserted between up to MAX_UIA_RANGES ranges, so
        // content alone always gets the full selection_unit_budget for limit detection.
        let unit_budget = selection_unit_budget(max_chars).saturating_add(MAX_UIA_RANGES as usize);
        let deadline = Instant::now() + UIA_TOTAL_BUDGET;
        let check_budget = || {
            if cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                None
            } else {
                Some(())
            }
        };

        // SAFETY: Standard UIA COM calls on the focused element only. The budget is checked
        // between every COM call so a slow provider cannot run far past the overall deadline.
        unsafe {
            check_budget()?;
            let element = uia.GetFocusedElement().ok()?;
            check_budget()?;

            // Focus can move during the UIA round-trip; only read a selection belonging to the
            // target process we captured. On mismatch fall back to the clipboard path, which
            // re-verifies foreground focus before copying.
            let element_pid = u32::try_from(element.CurrentProcessId().ok()?).ok()?;
            if element_pid != target_pid {
                log::debug!("UIA focused element process changed; falling back to clipboard");
                return None;
            }
            check_budget()?;

            // Try TextPattern2 first, then fall back to TextPattern.
            let pattern2 = element
                .GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
                .ok();
            check_budget()?;
            let mut ranges = None;
            if let Some(pattern) = pattern2 {
                ranges = pattern.GetSelection().ok();
                check_budget()?;
            }
            let ranges = match ranges {
                Some(ranges) => ranges,
                None => {
                    let pattern = element
                        .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                        .ok();
                    check_budget()?;
                    let selection = pattern?.GetSelection().ok();
                    check_budget()?;
                    selection?
                }
            };
            let count = ranges.Length().ok();
            check_budget()?;
            let count = count?;
            if !selection_range_count_within_limit(count) {
                if count > MAX_UIA_RANGES {
                    log::debug!(
                        "UIA selection has {count} ranges (limit {MAX_UIA_RANGES}); falling back to clipboard"
                    );
                }
                return None;
            }
            let mut collected = String::new();
            let mut collected_units: usize = 0;

            for i in 0..count {
                check_budget()?;
                let remaining_units = unit_budget.saturating_sub(collected_units);
                if remaining_units == 0 {
                    break;
                }
                let max_len = i32::try_from(remaining_units).unwrap_or(i32::MAX);
                // Any range that fails to read makes the concatenation incomplete; fall back to
                // clipboard capture instead of returning a partial selection.
                let Ok(range) = ranges.GetElement(i) else {
                    log::debug!("UIA GetElement({i}) failed; falling back to clipboard");
                    return None;
                };
                check_budget()?;
                let Ok(bstr) = range.GetText(max_len) else {
                    log::debug!("UIA GetText failed for range {i}; falling back to clipboard");
                    return None;
                };
                check_budget()?;
                let units = bstr.len();
                // Keep non-contiguous ranges separate instead of gluing words together.
                if !collected.is_empty() && units > 0 {
                    collected.push('\n');
                    collected_units = collected_units.saturating_add(1);
                }
                collected_units = collected_units.saturating_add(units);
                collected.push_str(&bstr.to_string());
            }

            if collected.is_empty() {
                None
            } else {
                Some(collected)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_and_more_than_max_uia_selection_ranges() {
        assert!(!selection_range_count_within_limit(0));
        assert!(!selection_range_count_within_limit(-1));
        assert!(selection_range_count_within_limit(1));
        assert!(selection_range_count_within_limit(MAX_UIA_RANGES));
        assert!(!selection_range_count_within_limit(MAX_UIA_RANGES + 1));
    }

    #[test]
    fn unit_budget_guarantees_more_than_max_scalars_when_filled() {
        assert_eq!(selection_unit_budget(40_000), 80_002);
        assert_eq!(selection_unit_budget(0), 2);
        // Filling the unit budget always yields at least max_chars + 1 Unicode scalars.
        let max_chars = 100;
        let budget = selection_unit_budget(max_chars);
        assert!(budget.div_ceil(2) > max_chars);
    }
}
