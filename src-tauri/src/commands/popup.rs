use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::ActiveCapture;
use crate::AppState;
use crate::ai::prompts::{restore_line_endings, sanitize_output_text};
use crate::app_info::{WINDOW_MAIN, WINDOW_POPUP, sanitize_log_value};
use crate::capture::PasteOutcome;
use crate::commands::{require_known_window, require_window};
use crate::dto::{AcceptHistoryMetaDto, AcceptResultDto, ApiErrorDto, PendingEditorDraft};
use crate::history::NewHistoryEntry;
use crate::windows_mgr;

/// Releases a re-entrancy flag when a command returns (success or error).
struct FlagGuard<'a>(&'a AtomicBool);

impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Claims a re-entrancy flag, returning a guard that releases it on drop; None if already held.
fn try_enter(flag: &AtomicBool) -> Option<FlagGuard<'_>> {
    if flag.swap(true, Ordering::SeqCst) {
        None
    } else {
        Some(FlagGuard(flag))
    }
}

/// Atomically claims the active capture only when it belongs to `session_id`; a stale/double
/// accept leaves another session's capture untouched and gets `None`.
fn claim_capture(
    active: &std::sync::Mutex<Option<ActiveCapture>>,
    session_id: u64,
) -> Option<ActiveCapture> {
    let mut guard = active
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match guard.as_ref() {
        Some(c) if c.session_id == session_id => guard.take(),
        _ => None,
    }
}

/// Always stores a draft for the main window, even when the window already exists: the renderer
/// may not have registered its `editor:load-draft` listener yet, in which case it picks the draft
/// up via `take_editor_draft` once ready. The frontend consumes the stash after handling the
/// live event so the same draft is not replayed on a later cold open.
fn stash_editor_draft(
    slot: &std::sync::Mutex<Option<PendingEditorDraft>>,
    draft: &PendingEditorDraft,
) {
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(draft.clone());
}

/// Rejects results that would paste nothing (for example an AI result edited down to blank).
fn validate_accept_text(text: &str) -> Result<(), ApiErrorDto> {
    if text.trim().is_empty() {
        Err(ApiErrorDto::new(
            "empty_accept",
            Some("There is nothing to paste.".to_string()),
        ))
    } else {
        Ok(())
    }
}

/// Restores the claimed capture and re-shows the popup when the paste worker failed after the
/// popup was hidden, so the user still sees the result and error notice instead of losing it.
fn restore_capture_after_failed_accept(
    app: &AppHandle,
    state: &AppState,
    capture: ActiveCapture,
    session_id: u64,
) {
    // Hold the active-capture lock across the session/hidden checks and the insert. A new hotkey
    // session clears active_capture before rotating session_counter and showing the popup, so it
    // either finishes first (and we see a mismatch / non-hidden phase) or waits for us and clears
    // the restored capture immediately afterwards. `reshow_popup_for_notice` also refuses to run
    // unless the phase is still Hidden, preventing focus theft from a newer capture session.
    let restored = {
        let mut active = state
            .active_capture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let still_current_session = state.session_counter.load(Ordering::SeqCst) == session_id;
        let popup_hidden = state
            .popup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_hidden();
        if still_current_session && popup_hidden && active.is_none() {
            *active = Some(capture);
            true
        } else {
            false
        }
    };
    if restored {
        windows_mgr::reshow_popup_for_notice(app);
    }
}

#[tauri::command]
pub fn resize_popup(
    app: AppHandle,
    window: tauri::WebviewWindow,
    expanded: bool,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    windows_mgr::resize_popup(&app, expanded)
        .map_err(|err| ApiErrorDto::new("window_error", Some(err.to_string())))
}

#[tauri::command]
pub fn set_popup_has_progress(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    has_progress: bool,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    state
        .popup
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .set_has_progress(has_progress);
    Ok(())
}

#[tauri::command]
pub fn minimize_popup(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    let has_capture = state.has_active_capture();
    let can_minimize = state
        .popup
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .can_minimize_manually(has_capture);
    if !can_minimize {
        return Ok(());
    }
    windows_mgr::minimize_popup(&app, true);
    Ok(())
}

#[tauri::command]
pub fn start_popup_drag(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    {
        let mut popup = state
            .popup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !popup.can_start_drag() {
            return Ok(());
        }
        popup.touch_activated(Instant::now());
    }
    window
        .start_dragging()
        .map_err(|err| ApiErrorDto::new("window_error", Some(err.to_string())))
}

#[tauri::command]
pub async fn accept_popup_result(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    session_id: u64,
    text: String,
    history_meta: Option<AcceptHistoryMetaDto>,
) -> Result<AcceptResultDto, ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;

    // Re-entrancy guard: a double Enter/click while the first accept is still running must not
    // hide/paste/copy twice or record duplicate history.
    let Some(_accept_guard) = try_enter(&state.popup_accepting) else {
        return Err(ApiErrorDto::new(
            "accept_in_progress",
            Some("A paste is already in progress.".to_string()),
        ));
    };

    validate_accept_text(&text)?;

    crate::cancel_inflight(&state, WINDOW_POPUP);
    *state
        .pending_too_long_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

    // Atomically claim the matching session's ActiveCapture BEFORE awaiting popup hide so a
    // concurrent hotkey press for another window cannot substitute a different target. A missing
    // or mismatched capture (stale/double accept) is rejected instead of falling back to copying
    // text to the clipboard, which would overwrite the clipboard and duplicate history.
    let Some(capture) = claim_capture(&state.active_capture, session_id) else {
        return Err(ApiErrorDto::new("accept_stale", None));
    };

    windows_mgr::hide_popup_and_wait(&app).await;

    let sanitized_text = sanitize_output_text(&text);
    let source_app = Some(sanitize_log_value(&capture.target.process_name, 128));
    let final_text = restore_line_endings(&sanitized_text, capture.original_line_ending);
    let target = capture.target.clone();
    let paste_app = app.clone();

    let paste_result = tauri::async_runtime::spawn_blocking(move || {
        paste_app
            .state::<AppState>()
            .worker
            .paste_result(target, final_text)
    })
    .await;

    let outcome = match paste_result {
        Ok(Ok(PasteOutcome::Pasted { rendered })) => {
            log::info!(
                "popup accepted and pasted: session={} app={:?} rendered={}",
                session_id,
                source_app.as_deref(),
                rendered
            );
            "pasted"
        }
        Ok(Ok(PasteOutcome::CopiedFallback)) => {
            log::info!(
                "popup accepted via clipboard fallback: session={} app={:?}",
                session_id,
                source_app.as_deref()
            );
            windows_mgr::reshow_popup_for_notice(&app);
            "copied_fallback"
        }
        Ok(Err(err)) => {
            log::warn!(
                "popup accept paste failed: session={} code={} app={:?}",
                session_id,
                err.code(),
                source_app.as_deref()
            );
            restore_capture_after_failed_accept(&app, &state, capture, session_id);
            return Err(ApiErrorDto::new(err.code(), Some(err.to_string())));
        }
        Err(err) => {
            log::error!("popup accept task join error: session={}", session_id);
            restore_capture_after_failed_accept(&app, &state, capture, session_id);
            return Err(ApiErrorDto::new("paste_failed", Some(err.to_string())));
        }
    };

    // Save history entry if history is enabled (covers both AI rewrites and Harper-only pastes).
    if let Some(meta) = history_meta {
        let enabled = state
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .history_enabled;
        match state
            .history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .record(
                enabled,
                NewHistoryEntry {
                    action: meta.action,
                    source_app,
                    model: meta.model,
                    cost_usd: meta.cost_usd,
                    original: meta.original,
                    result: sanitized_text,
                },
            ) {
            Ok(()) if enabled => {
                let _ = app.emit_to(WINDOW_MAIN, "history:updated", ());
            }
            Ok(()) => {}
            Err(err) => {
                log::warn!("failed saving history entry: {err}");
            }
        }
    }

    Ok(AcceptResultDto {
        outcome: outcome.to_string(),
    })
}

#[tauri::command]
pub async fn dismiss_popup(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    restore_focus: bool,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    crate::cancel_inflight(&state, WINDOW_POPUP);
    *state
        .pending_too_long_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

    let active = state
        .active_capture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();

    windows_mgr::hide_popup_and_wait(&app).await;

    if restore_focus && let Some(capture) = active {
        let focus_app = app.clone();
        let target = capture.target;
        let _ = tauri::async_runtime::spawn_blocking(move || {
            focus_app.state::<AppState>().worker.restore_focus(target)
        })
        .await;
    }

    Ok(())
}

#[tauri::command]
pub async fn copy_to_clipboard(
    app: AppHandle,
    window: tauri::WebviewWindow,
    text: String,
) -> Result<(), ApiErrorDto> {
    require_known_window(&window)?;
    let copy_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        copy_app.state::<AppState>().worker.copy_plain_text(text)
    })
    .await
    .map_err(|err| ApiErrorDto::new("clipboard_busy", Some(err.to_string())))?
    .map_err(|err| ApiErrorDto::new(err.code(), Some(err.to_string())))
}

#[tauri::command]
pub async fn open_in_editor(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    text: Option<String>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    // Ignore overlapping invocations (Ctrl+E key-repeat, double-click): the second call must not
    // observe an already-consumed active capture and overwrite the stash with source_app: None.
    let Some(_open_editor_guard) = try_enter(&state.open_editor_in_progress) else {
        return Ok(());
    };

    crate::cancel_inflight(&state, WINDOW_POPUP);

    let source_app = state
        .active_capture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .map(|c| sanitize_log_value(&c.target.process_name, 128));

    let stashed_too_long = state
        .pending_too_long_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();

    windows_mgr::hide_popup_and_wait(&app).await;

    let draft = match text {
        Some(t) => Some(PendingEditorDraft {
            text: t,
            source_app,
        }),
        None => stashed_too_long,
    };

    let main_already_open = app.get_webview_window(WINDOW_MAIN).is_some();
    if let Some(payload) = draft.as_ref() {
        stash_editor_draft(&state.pending_editor_draft, payload);
    }

    windows_mgr::open_main_on_tab(&app, "write")
        .map_err(|err| ApiErrorDto::new("window_error", Some(err.to_string())))?;

    if main_already_open && let Some(payload) = draft {
        let _ = app.emit_to(WINDOW_MAIN, "editor:load-draft", payload);
    }

    Ok(())
}

#[tauri::command]
pub async fn open_settings(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    crate::cancel_inflight(&state, WINDOW_POPUP);
    *state
        .active_capture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *state
        .pending_too_long_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    windows_mgr::hide_popup_and_wait(&app).await;
    windows_mgr::open_main_on_tab(&app, "settings")
        .map_err(|err| ApiErrorDto::new("window_error", Some(err.to_string())))?;
    Ok(())
}

#[tauri::command]
pub fn take_editor_draft(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Option<PendingEditorDraft>, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    Ok(state
        .pending_editor_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take())
}

#[tauri::command]
pub fn take_pending_main_tab(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Option<String>, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    Ok(state
        .pending_main_tab
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_capture(session_id: u64) -> ActiveCapture {
        ActiveCapture {
            session_id,
            target: crate::platform::focus::TargetWindow {
                hwnd: 1,
                process_name: "notepad.exe".to_string(),
                pid: 2,
                is_elevated: false,
            },
            original_line_ending: crate::ai::prompts::LineEnding::Lf,
        }
    }

    #[test]
    fn accept_rejects_empty_or_whitespace_only_text() {
        for empty in ["", "   ", "\n\t\r\n"] {
            let err = validate_accept_text(empty).expect_err("empty accept must be rejected");
            assert_eq!(err.code, "empty_accept");
        }
        validate_accept_text("Fixed text.").expect("non-empty accept is allowed");
    }

    #[test]
    fn stale_or_double_accept_cannot_claim_a_capture_and_leaves_other_sessions_intact() {
        let active = std::sync::Mutex::new(Some(test_capture(7)));

        // A stale session id (or a second Enter after the capture was claimed) gets nothing.
        assert!(claim_capture(&active, 6).is_none());
        assert_eq!(
            active
                .lock()
                .expect("active")
                .as_ref()
                .map(|c| c.session_id),
            Some(7),
            "a mismatched session must not consume the live capture"
        );

        let claimed = claim_capture(&active, 7).expect("matching capture");
        assert_eq!(claimed.session_id, 7);
        assert!(claimed.target.hwnd > 0);
        assert!(active.lock().expect("active").is_none());

        // Once claimed, a repeated accept for the same session cannot claim it again.
        assert!(claim_capture(&active, 7).is_none());
    }

    #[test]
    fn editor_draft_is_always_stashed_and_overwrites_previous_pending_draft() {
        let slot = std::sync::Mutex::new(None);
        let first = PendingEditorDraft {
            text: "first draft".to_string(),
            source_app: Some("notepad.exe".to_string()),
        };
        let second = PendingEditorDraft {
            text: "second draft".to_string(),
            source_app: Some("chrome.exe".to_string()),
        };
        stash_editor_draft(&slot, &first);
        assert_eq!(
            slot.lock().expect("slot").as_ref().map(|d| d.text.as_str()),
            Some("first draft")
        );
        stash_editor_draft(&slot, &second);
        let stashed = slot.lock().expect("slot");
        assert_eq!(
            stashed.as_ref().map(|d| d.text.as_str()),
            Some("second draft")
        );
        assert_eq!(
            stashed.as_ref().and_then(|d| d.source_app.as_deref()),
            Some("chrome.exe")
        );
    }

    #[test]
    fn reentrancy_guard_blocks_second_caller_and_releases_on_drop() {
        let flag = AtomicBool::new(false);
        let guard = try_enter(&flag).expect("first caller enters");
        assert!(try_enter(&flag).is_none(), "second caller must be blocked");
        drop(guard);
        let guard = try_enter(&flag).expect("guard releases on drop");
        assert!(flag.load(Ordering::SeqCst));
        drop(guard);
        assert!(!flag.load(Ordering::SeqCst));
    }
}
