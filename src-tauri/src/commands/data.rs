use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

use crate::AppState;
use crate::app_info::{
    ANTHROPIC_KEYS_URL, GEMINI_KEYS_URL, OPENAI_KEYS_URL, OPENROUTER_CREDITS_URL,
    OPENROUTER_KEYS_URL, REPO_URL, WINDOW_MAIN, sanitize_log_value,
};
use crate::commands::require_window;
use crate::dto::{
    ApiErrorDto, DiagnosticsSummaryDto, UpdateCheckDto, UpdateDownloadEvent, UsageSummaryDto,
};
use crate::history::{HistoryEntry, NewHistoryEntry};
use crate::secrets;

#[tauri::command]
pub fn get_history(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<HistoryEntry>, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    Ok(state
        .history
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entries())
}

#[tauri::command]
pub fn clear_history(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    state
        .history
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear()
        .map_err(|err| ApiErrorDto::new("history_error", Some(err.to_string())))
}

#[tauri::command]
pub fn record_history_entry(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    entry: NewHistoryEntry,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let enabled = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .history_enabled;
    state
        .history
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .record(enabled, entry)
        .map_err(|err| ApiErrorDto::new("history_error", Some(err.to_string())))?;
    if enabled {
        let _ = app.emit_to(WINDOW_MAIN, "history:updated", ());
    }
    Ok(())
}

#[tauri::command]
pub fn get_usage_summary(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<UsageSummaryDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    Ok(state
        .usage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .summary())
}

#[tauri::command]
pub fn reset_usage(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<UsageSummaryDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let mut guard = state
        .usage
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .reset()
        .map_err(|err| ApiErrorDto::new("usage_error", Some(err.to_string())))?;
    log::info!("reset local usage statistics");
    Ok(guard.summary())
}

#[tauri::command]
pub fn get_diagnostics_summary(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<DiagnosticsSummaryDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let (
        active_provider,
        active_model,
        dialect,
        theme,
        hotkey,
        dictionary_word_count,
        disabled_rule_count,
        history_enabled,
    ) = {
        let guard = state
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            guard.active_provider(),
            sanitize_log_value(guard.active_model_id(), 128),
            guard.dialect.clone(),
            guard.theme.clone(),
            sanitize_log_value(&guard.hotkey, 64),
            guard.personal_dictionary.len(),
            guard.disabled_lint_rules.len(),
            guard.history_enabled,
        )
    };
    let has_api_key = secrets::has_api_key_for(active_provider).unwrap_or(false);
    let hotkey_conflict = state
        .hotkey_conflict
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let autostart_enabled = app.autolaunch().is_enabled().unwrap_or(false);
    let history_recovered = state
        .history
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .recovered_from_corrupt;

    Ok(DiagnosticsSummaryDto {
        app_version: app.package_info().version.to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        active_provider: active_provider.as_str().to_string(),
        active_model,
        dialect,
        theme,
        hotkey,
        hotkey_paused: state.hotkey_paused.load(Ordering::SeqCst),
        hotkey_conflict,
        autostart_enabled,
        has_api_key,
        dictionary_word_count,
        disabled_rule_count,
        history_enabled,
        settings_recovered: state.settings_recovered,
        history_recovered,
    })
}

#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<UpdateCheckDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let current_version = app.package_info().version.to_string();
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|err| ApiErrorDto::new("updater_error", Some(err.to_string())))?;

    let update = updater
        .check()
        .await
        .map_err(|err| ApiErrorDto::new("updater_error", Some(err.to_string())))?;

    match update {
        Some(found) => {
            if found.download_url.scheme() != "https" {
                return Err(ApiErrorDto::new(
                    "updater_error",
                    Some("Update download URL must use HTTPS".to_string()),
                ));
            }
            let dto = UpdateCheckDto {
                available: true,
                current_version,
                version: Some(found.version.clone()),
                notes: found.body.clone(),
                pub_date: found.date.map(|d| d.to_string()),
            };
            log::info!(
                "update available: version={}",
                sanitize_log_value(&found.version, 64)
            );
            *state
                .pending_update
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(found);
            Ok(dto)
        }
        None => {
            *state
                .pending_update
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            log::info!("no update available (current={current_version})");
            Ok(UpdateCheckDto {
                available: false,
                current_version,
                version: None,
                notes: None,
                pub_date: None,
            })
        }
    }
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    on_progress: Channel<UpdateDownloadEvent>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let pending = state
        .pending_update
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();

    let update = match pending {
        Some(u) => u,
        None => {
            let updater = app
                .updater_builder()
                .timeout(Duration::from_secs(15))
                .build()
                .map_err(|err| ApiErrorDto::new("updater_error", Some(err.to_string())))?;
            updater
                .check()
                .await
                .map_err(|err| ApiErrorDto::new("updater_error", Some(err.to_string())))?
                .ok_or_else(|| {
                    ApiErrorDto::new("updater_error", Some("No update available".to_string()))
                })?
        }
    };

    if update.download_url.scheme() != "https" {
        return Err(ApiErrorDto::new(
            "updater_error",
            Some("Update download URL must use HTTPS".to_string()),
        ));
    }

    let safe_version = sanitize_log_value(&update.version, 64);
    log::info!("downloading update version={safe_version}");

    let mut started = false;
    let mut downloaded: u64 = 0;
    let bytes = update
        .download(
            |chunk_len, total| {
                if !started {
                    started = true;
                    let _ = on_progress.send(UpdateDownloadEvent::Started { total_bytes: total });
                }
                downloaded = downloaded.saturating_add(chunk_len as u64);
                let _ = on_progress.send(UpdateDownloadEvent::Progress {
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                });
            },
            || {
                let _ = on_progress.send(UpdateDownloadEvent::Finished);
            },
        )
        .await
        .map_err(|err| ApiErrorDto::new("updater_error", Some(err.to_string())))?;

    log::info!("verified update signature for version={safe_version}; launching installer");

    // Allow the app to exit cleanly when the Windows NSIS installer takes over.
    crate::cancel_all_inflight(&state);
    // Block new hotkeys before draining, then pause job admission and cancel/drain any in-flight
    // capture or paste so the clipboard is restored before the installer launches. If launching
    // fails, re-open the worker so the app stays usable.
    state.quitting.store(true, Ordering::SeqCst);
    state.worker.drain_and_pause();

    if let Err(err) = update.install(bytes) {
        state.worker.resume();
        state.quitting.store(false, Ordering::SeqCst);
        return Err(ApiErrorDto::new("updater_error", Some(err.to_string())));
    }

    #[cfg(not(windows))]
    app.restart();

    Ok(())
}

#[tauri::command]
pub fn open_external_url(
    app: AppHandle,
    window: tauri::WebviewWindow,
    target: String,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let url = match target.as_str() {
        "repo" => REPO_URL,
        "openrouter_keys" => OPENROUTER_KEYS_URL,
        "openrouter_credits" => OPENROUTER_CREDITS_URL,
        "openai_keys" => OPENAI_KEYS_URL,
        "anthropic_keys" => ANTHROPIC_KEYS_URL,
        "gemini_keys" => GEMINI_KEYS_URL,
        _ => return Err(ApiErrorDto::new("invalid_url_target", None)),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|err| ApiErrorDto::new("opener_error", Some(err.to_string())))
}

#[tauri::command]
pub fn open_log_folder(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let log_dir = app
        .path()
        .app_log_dir()
        .map_err(|err| ApiErrorDto::new("opener_error", Some(err.to_string())))?;
    std::fs::create_dir_all(&log_dir)
        .map_err(|err| ApiErrorDto::new("opener_error", Some(err.to_string())))?;
    let meta = std::fs::symlink_metadata(&log_dir)
        .map_err(|err| ApiErrorDto::new("opener_error", Some(err.to_string())))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ApiErrorDto::new(
            "opener_error",
            Some("Log path is not a regular directory".to_string()),
        ));
    }
    app.opener()
        .open_path(log_dir.to_string_lossy().to_string(), None::<&str>)
        .map_err(|err| ApiErrorDto::new("opener_error", Some(err.to_string())))
}
