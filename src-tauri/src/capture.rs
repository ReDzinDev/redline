use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::app_info::{EDITOR_MAX_INPUT_CHARS, POPUP_MAX_INPUT_CHARS};
use crate::platform::{clipboard, focus, input, uia};

const MODIFIER_WAIT_TIMEOUT: Duration = Duration::from_millis(300);
const CLIPBOARD_COPY_TIMEOUT: Duration = Duration::from_millis(500);
/// Extra watch after the normal copy wait for a busy target that handles Ctrl+C late.
const LATE_COPY_GRACE: Duration = Duration::from_millis(250);
const WORKER_JOB_TIMEOUT: Duration = Duration::from_secs(3);
const WORKER_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMethod {
    Uia,
    Clipboard,
}

#[derive(Debug, Clone)]
pub struct CapturedSelection {
    pub target: focus::TargetWindow,
    pub text: String,
    pub method: CaptureMethod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteOutcome {
    Pasted { rendered: bool },
    CopiedFallback,
}

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("platform worker is busy")]
    Busy,
    #[error("target app is running as administrator")]
    ElevatedTarget,
    #[error("no text selected")]
    NothingSelected,
    #[error("selection exceeds popup character limit ({char_count} chars)")]
    SelectionTooLong {
        char_count: usize,
        /// Captured text (when within `EDITOR_MAX_INPUT_CHARS`) so "Open in full editor" preloads it.
        text: Option<String>,
    },
    #[error("clipboard is busy")]
    ClipboardBusy,
    #[error("clipboard changed while capturing or pasting")]
    ClipboardChanged,
    #[error("platform worker stopped")]
    WorkerUnavailable,
    #[error("capture failed: {0}")]
    Failed(String),
}

impl CaptureError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Busy => "worker_busy",
            Self::NothingSelected => "nothing_selected",
            Self::ElevatedTarget => "elevated_target",
            Self::SelectionTooLong { .. } => "selection_too_long",
            Self::ClipboardBusy => "clipboard_busy",
            Self::ClipboardChanged => "clipboard_changed",
            Self::WorkerUnavailable | Self::Failed(_) => "capture_failed",
        }
    }
}

enum WorkerJob {
    Capture {
        target: focus::TargetWindow,
        cancel: Arc<AtomicBool>,
        reply: mpsc::Sender<Result<CapturedSelection, CaptureError>>,
    },
    Paste {
        target: focus::TargetWindow,
        text: String,
        cancel: Arc<AtomicBool>,
        reply: mpsc::Sender<Result<PasteOutcome, CaptureError>>,
    },
    RestoreFocus {
        target: focus::TargetWindow,
        cancel: Arc<AtomicBool>,
        reply: mpsc::Sender<bool>,
    },
    CopyPlain {
        text: String,
        reply: mpsc::Sender<Result<(), CaptureError>>,
    },
    Barrier {
        reply: mpsc::Sender<()>,
    },
    Shutdown {
        reply: mpsc::Sender<()>,
    },
}

/// Ensures `busy` is always released by the worker thread when a job finishes (even on panic),
/// never prematurely by a timed-out caller while a Win32/clipboard operation is still executing.
struct BusyResetGuard(Arc<AtomicBool>);

impl Drop for BusyResetGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Admission state shared by job callers and the exit paths. While draining/stopped no new job
/// may be queued, so a `Barrier` or `Shutdown` can never be overtaken by a fresh job carrying a
/// new cancel token.
#[derive(Default)]
struct GateState {
    draining: bool,
    stopped: bool,
}

/// Owns the single dedicated MTA COM platform worker thread for UIA capture and clipboard/paste.
pub struct PlatformWorker {
    tx: mpsc::Sender<WorkerJob>,
    busy: Arc<AtomicBool>,
    /// Cancellation token of the most recently admitted job. Timeouts cancel only their own job's
    /// token; `shutdown`/`drain_and_pause` cancel through this slot so a long paste or capture
    /// aborts at its next checkpoint and restores the clipboard.
    active_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    /// Serializes job admission and channel sends with draining/shutdown.
    gate: Mutex<GateState>,
}

impl PlatformWorker {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<WorkerJob>();
        let busy = Arc::new(AtomicBool::new(false));
        let busy_worker = Arc::clone(&busy);

        thread::Builder::new()
            .name("platform-worker".to_string())
            .spawn(move || {
                uia::init_mta_com();
                let uia_reader = uia::UiaReader::new();

                while let Ok(job) = rx.recv() {
                    match job {
                        WorkerJob::Capture {
                            target,
                            cancel,
                            reply,
                        } => {
                            let _guard = BusyResetGuard(Arc::clone(&busy_worker));
                            let res = run_capture(&uia_reader, target, &cancel);
                            let _ = reply.send(res);
                        }
                        WorkerJob::Paste {
                            target,
                            text,
                            cancel,
                            reply,
                        } => {
                            let _guard = BusyResetGuard(Arc::clone(&busy_worker));
                            let res = run_paste(&target, &text, &cancel);
                            let _ = reply.send(res);
                        }
                        WorkerJob::RestoreFocus {
                            target,
                            cancel,
                            reply,
                        } => {
                            let _guard = BusyResetGuard(Arc::clone(&busy_worker));
                            let ok = if cancel.load(Ordering::SeqCst) {
                                false
                            } else {
                                focus::restore_focus(target.hwnd, target.pid)
                            };
                            let _ = reply.send(ok);
                        }
                        WorkerJob::CopyPlain { text, reply } => {
                            let _guard = BusyResetGuard(Arc::clone(&busy_worker));
                            let res =
                                clipboard::write_plain_unicode_text(&text).map_err(map_clip_err);
                            let _ = reply.send(res);
                        }
                        WorkerJob::Barrier { reply } => {
                            let _ = reply.send(());
                        }
                        WorkerJob::Shutdown { reply } => {
                            let _ = reply.send(());
                            break;
                        }
                    }
                }
            })
            .expect("failed to spawn platform-worker thread");

        Self {
            tx,
            busy,
            active_cancel: Arc::new(Mutex::new(None)),
            gate: Mutex::new(GateState::default()),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    /// Creates a fresh cancellation token for a job and records it as the active one.
    /// Callers must hold the worker gate.
    fn new_job_cancel(&self) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        *self
            .active_cancel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&cancel));
        cancel
    }

    fn cancel_active(&self) {
        if let Some(cancel) = self
            .active_cancel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Captures the current selection from `target`. Ignores overlapping invocations when busy.
    pub fn capture_selection(
        &self,
        target: focus::TargetWindow,
    ) -> Result<CapturedSelection, CaptureError> {
        let (cancel, reply_rx) = {
            let gate = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if gate.draining || gate.stopped {
                return Err(CaptureError::WorkerUnavailable);
            }
            if self
                .busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return Err(CaptureError::Busy);
            }
            let cancel = self.new_job_cancel();
            let (reply_tx, reply_rx) = mpsc::channel();
            if self
                .tx
                .send(WorkerJob::Capture {
                    target,
                    cancel: Arc::clone(&cancel),
                    reply: reply_tx,
                })
                .is_err()
            {
                self.busy.store(false, Ordering::SeqCst);
                return Err(CaptureError::WorkerUnavailable);
            }
            (cancel, reply_rx)
        };

        reply_rx.recv_timeout(WORKER_JOB_TIMEOUT).map_err(|_| {
            // Signal cancellation of this job only; do NOT clear `busy` until cleanup finishes.
            cancel.store(true, Ordering::SeqCst);
            CaptureError::Failed("capture timed out".to_string())
        })?
    }

    /// Returns focus to `target` and pastes `text` via delayed rendering with clipboard restore.
    /// If focus cannot be restored or drifts, copies `text` normally so the user can Ctrl+V manually.
    pub fn paste_result(
        &self,
        target: focus::TargetWindow,
        text: String,
    ) -> Result<PasteOutcome, CaptureError> {
        let (cancel, reply_rx) = {
            let gate = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if gate.draining || gate.stopped {
                return Err(CaptureError::WorkerUnavailable);
            }
            if self
                .busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return Err(CaptureError::Busy);
            }
            let cancel = self.new_job_cancel();
            let (reply_tx, reply_rx) = mpsc::channel();
            if self
                .tx
                .send(WorkerJob::Paste {
                    target,
                    text,
                    cancel: Arc::clone(&cancel),
                    reply: reply_tx,
                })
                .is_err()
            {
                self.busy.store(false, Ordering::SeqCst);
                return Err(CaptureError::WorkerUnavailable);
            }
            (cancel, reply_rx)
        };

        reply_rx.recv_timeout(WORKER_JOB_TIMEOUT).map_err(|_| {
            // Signal cancellation so a stalled worker aborts before firing late SendInput(Ctrl+V).
            cancel.store(true, Ordering::SeqCst);
            CaptureError::Failed("paste timed out".to_string())
        })?
    }

    /// Returns focus to `target` without touching the clipboard.
    pub fn restore_focus(&self, target: focus::TargetWindow) -> bool {
        let (cancel, reply_rx) = {
            let gate = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if gate.draining || gate.stopped {
                return false;
            }
            if self
                .busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return false;
            }
            let cancel = self.new_job_cancel();
            let (reply_tx, reply_rx) = mpsc::channel();
            if self
                .tx
                .send(WorkerJob::RestoreFocus {
                    target,
                    cancel: Arc::clone(&cancel),
                    reply: reply_tx,
                })
                .is_err()
            {
                self.busy.store(false, Ordering::SeqCst);
                return false;
            }
            (cancel, reply_rx)
        };

        reply_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap_or_else(|_| {
                cancel.store(true, Ordering::SeqCst);
                false
            })
    }

    /// Serializes plain clipboard writes on the platform worker so they never race with an active
    /// `ClipboardSnapshot` capture or delayed-render paste.
    pub fn copy_plain_text(&self, text: String) -> Result<(), CaptureError> {
        let reply_rx = {
            let gate = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if gate.draining || gate.stopped {
                return Err(CaptureError::WorkerUnavailable);
            }
            if self
                .busy
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return Err(CaptureError::ClipboardBusy);
            }
            let (reply_tx, reply_rx) = mpsc::channel();
            if self
                .tx
                .send(WorkerJob::CopyPlain {
                    text,
                    reply: reply_tx,
                })
                .is_err()
            {
                self.busy.store(false, Ordering::SeqCst);
                return Err(CaptureError::WorkerUnavailable);
            }
            reply_rx
        };

        reply_rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| CaptureError::ClipboardBusy)?
    }

    /// Permanently stops admitting jobs, cancels the active job, and waits (bounded) for it to
    /// finish restoring the clipboard before the process exits.
    pub fn shutdown(&self) {
        let reply_rx = {
            let mut gate = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            gate.draining = true;
            gate.stopped = true;
            self.cancel_active();
            let (reply_tx, reply_rx) = mpsc::channel();
            if self
                .tx
                .send(WorkerJob::Shutdown { reply: reply_tx })
                .is_err()
            {
                return;
            }
            reply_rx
        };
        let _ = reply_rx.recv_timeout(WORKER_SHUTDOWN_TIMEOUT);
    }

    /// Pauses job admission, cancels the active job, and queues a FIFO `Barrier` behind it, waiting
    /// (bounded) for the clipboard to be restored. The worker thread stays alive so `resume()` can
    /// re-open admission if the caller's next step (launching the installer) fails.
    pub fn drain_and_pause(&self) {
        let reply_rx = {
            let mut gate = self
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            gate.draining = true;
            self.cancel_active();
            let (reply_tx, reply_rx) = mpsc::channel();
            if self
                .tx
                .send(WorkerJob::Barrier { reply: reply_tx })
                .is_err()
            {
                return;
            }
            reply_rx
        };
        let _ = reply_rx.recv_timeout(WORKER_SHUTDOWN_TIMEOUT);
    }

    /// Re-opens job admission after `drain_and_pause` when the installer launch failed.
    pub fn resume(&self) {
        let mut gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        gate.draining = false;
    }
}

fn run_capture(
    uia_reader: &uia::UiaReader,
    target: focus::TargetWindow,
    cancel: &AtomicBool,
) -> Result<CapturedSelection, CaptureError> {
    if target.is_elevated {
        return Err(CaptureError::ElevatedTarget);
    }
    if cancel.load(Ordering::SeqCst) || !focus::is_foreground_target(target.hwnd, target.pid) {
        return Err(CaptureError::NothingSelected);
    }

    // 1. Try UI Automation on the focused element (never touching clipboard) unless skipped.
    if !focus::should_skip_uia(&target.process_name)
        && let Some(text) =
            uia_reader.read_focused_selection(EDITOR_MAX_INPUT_CHARS, target.pid, cancel)
        && !text.is_empty()
    {
        if cancel.load(Ordering::SeqCst) {
            return Err(CaptureError::Failed("capture cancelled".to_string()));
        }
        return validate_captured(target, text, CaptureMethod::Uia);
    }

    if cancel.load(Ordering::SeqCst) {
        return Err(CaptureError::Failed("capture cancelled".to_string()));
    }

    // 2. Clipboard fallback with full RAII snapshot and automatic restore.
    input::wait_for_modifiers_released(MODIFIER_WAIT_TIMEOUT);

    // Re-verify foreground target HWND + PID immediately before injecting synthetic Ctrl+C.
    if cancel.load(Ordering::SeqCst) || !focus::is_foreground_target(target.hwnd, target.pid) {
        return Err(CaptureError::NothingSelected);
    }

    let mut snapshot = clipboard::ClipboardSnapshot::capture().map_err(map_clip_err)?;

    // Re-verify cancellation and foreground target AFTER ClipboardSnapshot::capture() (which
    // may block on OpenClipboard retries or cross-process delayed rendering) and BEFORE SendInput.
    if cancel.load(Ordering::SeqCst) || !focus::is_foreground_target(target.hwnd, target.pid) {
        snapshot.disarm();
        return Err(if cancel.load(Ordering::SeqCst) {
            CaptureError::Failed("capture cancelled".to_string())
        } else {
            CaptureError::NothingSelected
        });
    }

    let seq_before = snapshot.captured_sequence();
    // Another app copied between our snapshot and synthetic Ctrl+C. Abort without touching the
    // clipboard (and without restoring the stale snapshot over that newer content).
    if clipboard::sequence_number() != seq_before {
        snapshot.disarm();
        return Err(CaptureError::ClipboardChanged);
    }

    let use_ctrl_shift_c = focus::is_terminal_process(&target.process_name);
    input::send_copy(use_ctrl_shift_c);

    // Once synthetic Ctrl+C has been sent, keep watching the full bounded copy + grace window even
    // if cancellation arrives: the target may still handle the copy late, and returning early
    // would drop the snapshot before restoring the original clipboard.
    let observed_copy_seq =
        wait_for_clipboard_change(seq_before, Instant::now() + CLIPBOARD_COPY_TIMEOUT)
            .or_else(|| wait_for_clipboard_change(seq_before, Instant::now() + LATE_COPY_GRACE));
    let Some(copy_seq) = observed_copy_seq else {
        // Ctrl+C never changed the clipboard: leave it untouched and skip restoring, which would
        // drop formats outside the allowlist.
        snapshot.disarm();
        return Err(if cancel.load(Ordering::SeqCst) {
            CaptureError::Failed("capture cancelled".to_string())
        } else {
            CaptureError::NothingSelected
        });
    };

    if cancel.load(Ordering::SeqCst) {
        // The target copy landed before cancellation: put the snapshot back, guarded by the
        // sequence we observed for that copy (if another app copied since, skip and keep its data).
        if let Err(err) = snapshot.restore_if_sequence(copy_seq) {
            log::warn!("failed restoring clipboard after cancelled capture: {err}");
        }
        return Err(CaptureError::Failed("capture cancelled".to_string()));
    }

    let (read_res, restore_guard, clipboard_changed) =
        match clipboard::read_unicode_text(EDITOR_MAX_INPUT_CHARS) {
            // The clipboard still held the target copy when we opened it. Delayed-rendered (OLE)
            // formats may bump the sequence while `GetClipboardData` renders them, so guard the
            // restore with the sequence observed after the read (no external writer could have
            // changed the clipboard while we held it open).
            Ok(read) if read.sequence_before_read == copy_seq => {
                let res = if read.too_large {
                    Err(clipboard::ClipboardError::TooLarge {
                        char_count: EDITOR_MAX_INPUT_CHARS.saturating_add(1),
                    })
                } else {
                    Ok(read.text)
                };
                (Some(res), read.sequence, false)
            }
            // Another app replaced the clipboard between the target copy and our read: never adopt
            // its content as the target selection; restoring with `copy_seq` will skip/keep it.
            Ok(_) => (None, copy_seq, true),
            Err(err) => (Some(Err(err)), copy_seq, false),
        };

    // Restore the original clipboard only while its sequence still equals the state we observed
    // for the target copy. If another app replaced the clipboard meanwhile,
    // `restore_if_sequence` skips and disarms so the newer content survives.
    if let Err(err) = snapshot.restore_if_sequence(restore_guard) {
        log::warn!("failed restoring clipboard after capture: {err}");
    }
    if clipboard_changed {
        return Err(CaptureError::ClipboardChanged);
    }

    let captured_text = match read_res {
        Some(Ok(text)) => text,
        Some(Err(err)) => return Err(map_clip_err(err)),
        None => None,
    };
    match captured_text {
        Some(text) if !text.is_empty() => validate_captured(target, text, CaptureMethod::Clipboard),
        _ => Err(CaptureError::NothingSelected),
    }
}

/// Waits until the clipboard sequence differs from `seq_before` (returning the observed sequence)
/// or `deadline` passes (returning `None`).
fn wait_for_clipboard_change(seq_before: u32, deadline: Instant) -> Option<u32> {
    loop {
        let current = clipboard::sequence_number();
        if current != seq_before {
            return Some(current);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn validate_captured(
    target: focus::TargetWindow,
    text: String,
    method: CaptureMethod,
) -> Result<CapturedSelection, CaptureError> {
    let char_count = text.chars().count();
    if char_count > POPUP_MAX_INPUT_CHARS {
        let editor_draft = (char_count <= EDITOR_MAX_INPUT_CHARS).then_some(text);
        return Err(CaptureError::SelectionTooLong {
            char_count,
            text: editor_draft,
        });
    }
    Ok(CapturedSelection {
        target,
        text,
        method,
    })
}

/// Never auto-paste multi-line text directly into a terminal emulator (newlines execute commands).
fn refuses_terminal_multiline_paste(process_name: &str, text: &str) -> bool {
    focus::is_terminal_process(process_name) && (text.contains('\n') || text.contains('\r'))
}

fn run_paste(
    target: &focus::TargetWindow,
    text: &str,
    cancel: &AtomicBool,
) -> Result<PasteOutcome, CaptureError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(CaptureError::Failed("paste cancelled".to_string()));
    }

    if refuses_terminal_multiline_paste(&target.process_name, text) {
        log::info!(
            "refusing auto-paste of multi-line text into terminal pid={}; using clipboard fallback",
            target.pid
        );
        clipboard::write_plain_unicode_text(text).map_err(map_clip_err)?;
        return Ok(PasteOutcome::CopiedFallback);
    }

    if !focus::restore_focus(target.hwnd, target.pid) {
        if cancel.load(Ordering::SeqCst) {
            return Err(CaptureError::Failed("paste cancelled".to_string()));
        }
        log::warn!(
            "could not restore focus to pid={}; copying result as fallback",
            target.pid
        );
        clipboard::write_plain_unicode_text(text).map_err(map_clip_err)?;
        return Ok(PasteOutcome::CopiedFallback);
    }

    // Brief settle so WinUI/Electron/browser edit controls finish processing WM_ACTIVATE
    // before receiving Ctrl+V.
    std::thread::sleep(Duration::from_millis(30));

    if cancel.load(Ordering::SeqCst) {
        return Err(CaptureError::Failed("paste cancelled".to_string()));
    }

    if !focus::is_foreground_target(target.hwnd, target.pid) {
        log::warn!(
            "focus shifted before delayed paste for pid={}; copying result as fallback",
            target.pid
        );
        clipboard::write_plain_unicode_text(text).map_err(map_clip_err)?;
        return Ok(PasteOutcome::CopiedFallback);
    }

    match clipboard::paste_with_delayed_rendering(text, (target.hwnd, target.pid), cancel)
        .map_err(map_clip_err)?
    {
        clipboard::DelayedPasteOutcome::Pasted { rendered } => {
            if rendered {
                Ok(PasteOutcome::Pasted { rendered: true })
            } else {
                // The target never pulled the delayed text within the deadline (Ctrl+V may have
                // been ignored). Do not report a silent success: copy the result so the user can
                // paste it manually and get the normal fallback notice.
                log::warn!(
                    "target did not request pasted text before timeout pid={}; copying result as fallback",
                    target.pid
                );
                clipboard::write_plain_unicode_text(text).map_err(map_clip_err)?;
                Ok(PasteOutcome::CopiedFallback)
            }
        }
        clipboard::DelayedPasteOutcome::Cancelled => {
            Err(CaptureError::Failed("paste cancelled".to_string()))
        }
        clipboard::DelayedPasteOutcome::ClipboardTaken => {
            // Another app copied while we were pasting; never empty its newer clipboard with a
            // fallback copy. Surface the failure so the popup keeps the result visible.
            log::warn!(
                "clipboard was taken by another app during paste pid={}; not writing fallback copy",
                target.pid
            );
            Err(CaptureError::ClipboardChanged)
        }
        clipboard::DelayedPasteOutcome::FocusLost => {
            log::warn!(
                "focus drifted during delayed paste setup for pid={}; copying result as fallback",
                target.pid
            );
            clipboard::write_plain_unicode_text(text).map_err(map_clip_err)?;
            Ok(PasteOutcome::CopiedFallback)
        }
    }
}

fn map_clip_err(err: clipboard::ClipboardError) -> CaptureError {
    match err {
        clipboard::ClipboardError::Busy => CaptureError::ClipboardBusy,
        clipboard::ClipboardError::TooLarge { char_count } => CaptureError::SelectionTooLong {
            char_count,
            text: None,
        },
        clipboard::ClipboardError::Os(msg) => CaptureError::Failed(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> focus::TargetWindow {
        focus::TargetWindow {
            hwnd: 1,
            process_name: "notepad.exe".to_string(),
            pid: 2,
            is_elevated: false,
        }
    }

    #[test]
    fn validate_captured_enforces_popup_and_editor_boundaries() {
        let ok = validate_captured(
            target(),
            "a".repeat(POPUP_MAX_INPUT_CHARS),
            CaptureMethod::Uia,
        )
        .expect("exact popup limit is allowed");
        assert_eq!(ok.text.chars().count(), POPUP_MAX_INPUT_CHARS);

        let too_long = validate_captured(
            target(),
            "é".repeat(POPUP_MAX_INPUT_CHARS + 1),
            CaptureMethod::Clipboard,
        )
        .expect_err("over popup limit");
        match too_long {
            CaptureError::SelectionTooLong { char_count, text } => {
                assert_eq!(char_count, POPUP_MAX_INPUT_CHARS + 1);
                assert_eq!(
                    text.map(|t| t.chars().count()),
                    Some(POPUP_MAX_INPUT_CHARS + 1)
                );
            }
            other => panic!("unexpected error: {other:?}"),
        }

        let max_editor = validate_captured(
            target(),
            "a".repeat(EDITOR_MAX_INPUT_CHARS),
            CaptureMethod::Uia,
        )
        .expect_err("over popup limit but within editor draft limit");
        assert!(matches!(
            max_editor,
            CaptureError::SelectionTooLong { text: Some(ref t), .. }
                if t.chars().count() == EDITOR_MAX_INPUT_CHARS
        ));

        let beyond_editor = validate_captured(
            target(),
            "a".repeat(EDITOR_MAX_INPUT_CHARS + 1),
            CaptureMethod::Uia,
        )
        .expect_err("over editor limit");
        assert!(matches!(
            beyond_editor,
            CaptureError::SelectionTooLong { text: None, .. }
        ));
    }

    #[test]
    fn clipboard_too_large_maps_to_selection_too_long_without_draft() {
        let err = map_clip_err(clipboard::ClipboardError::TooLarge { char_count: 9 });
        assert!(matches!(
            err,
            CaptureError::SelectionTooLong {
                char_count: 9,
                text: None
            }
        ));
        assert_eq!(
            map_clip_err(clipboard::ClipboardError::Busy).code(),
            "clipboard_busy"
        );
    }

    #[test]
    fn terminal_multiline_paste_is_refused_but_single_line_and_editors_are_allowed() {
        assert!(refuses_terminal_multiline_paste(
            "pwsh.exe",
            "echo one\necho two"
        ));
        assert!(refuses_terminal_multiline_paste(
            "WindowsTerminal.exe",
            "echo one\recho two"
        ));
        assert!(!refuses_terminal_multiline_paste("pwsh.exe", "echo one"));
        assert!(!refuses_terminal_multiline_paste(
            "notepad.exe",
            "line one\nline two"
        ));
    }
}
