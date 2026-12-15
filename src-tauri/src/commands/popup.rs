use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::AppState;
use crate::ai::prompts::{restore_line_endings, sanitize_output_text};
use crate::app_info::{WINDOW_MAIN, WINDOW_POPUP, sanitize_log_value};
use crate::capture::PasteOutcome;
use crate::commands::{require_known_window, require_window};
use crate::dto::{AcceptHistoryMetaDto, AcceptResultDto, ApiErrorDto, PendingEditorDraft};
use crate::history::NewHistoryEntry;
use crate::windows_mgr;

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
    crate::cancel_inflight(&state, WINDOW_POPUP);
    *state
        .pending_too_long_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

    // Atomically claim the matching session's ActiveCapture BEFORE awaiting popup hide so a
    // concurrent hotkey press for another window cannot substitute a different target.
    let active = {
        let mut guard = state
            .active_capture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.as_ref().is_some_and(|c| c.session_id == session_id) {
            guard.take()
        } else {
            None
        }
    };

    windows_mgr::hide_popup_and_wait(&app).await;

    let sanitized_text = sanitize_output_text(&text);
    let source_app = active
        .as_ref()
        .map(|c| sanitize_log_value(&c.target.process_name, 128));

    let outcome = if let Some(capture) = active {
        let final_text = restore_line_endings(&sanitized_text, capture.original_line_ending);
        let target = capture.target;
        let paste_app = app.clone();

        let res = tauri::async_runtime::spawn_blocking(move || {
            paste_app
                .state::<AppState>()
                .worker
                .paste_result(target, final_text)
        })
        .await
        .map_err(|err| ApiErrorDto::new("paste_failed", Some(err.to_string())))?
        .map_err(|err| ApiErrorDto::new(err.code(), Some(err.to_string())))?;

        match res {
            PasteOutcome::Pasted { rendered } => {
                log::info!(
                    "popup accepted and pasted: session={} app={:?} rendered={}",
                    session_id,
                    source_app,
                    rendered
                );
                "pasted"
            }
            PasteOutcome::CopiedFallback => {
                log::info!(
                    "popup accepted via clipboard fallback: session={} app={:?}",
                    session_id,
                    source_app
                );
                windows_mgr::reshow_popup_for_notice(&app);
                "copied_fallback"
            }
        }
    } else {
        let copy_app = app.clone();
        let copy_text = sanitized_text.clone();
        tauri::async_runtime::spawn_blocking(move || {
            copy_app
                .state::<AppState>()
                .worker
                .copy_plain_text(copy_text)
        })
        .await
        .map_err(|err| ApiErrorDto::new("clipboard_busy", Some(err.to_string())))?
        .map_err(|err| ApiErrorDto::new(err.code(), Some(err.to_string())))?;
        windows_mgr::reshow_popup_for_notice(&app);
        "copied_fallback"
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
    if !main_already_open {
        *state
            .pending_editor_draft
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = draft.clone();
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
