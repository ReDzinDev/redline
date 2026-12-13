use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

use crate::AppState;
use crate::ai::chat_client::{ChatClient, test_openrouter_key, validate_custom_model};
use crate::ai::models::{CURATED_MODELS, curated_model_dtos, reasoning_mode_for_model};
use crate::ai::prompts::{
    Action, build_prompt, postprocess_reply_lf, restore_line_endings, sanitize_output_text,
};
use crate::ai::provider::{AiError, ChatRequest, Provider};
use crate::app_info::{
    EDITOR_MAX_INPUT_CHARS, OPENROUTER_CREDITS_URL, OPENROUTER_KEYS_URL, POPUP_MAX_INPUT_CHARS,
    REPO_URL, WINDOW_MAIN, WINDOW_POPUP, sanitize_log_value,
};
use crate::capture::PasteOutcome;
use crate::dto::{
    AcceptHistoryMetaDto, AcceptResultDto, ActionRequestDto, ApiErrorDto, AppStatusDto,
    KeyTestResultDto, LintResponseDto, ModelOptionDto, PendingEditorDraft, RewriteStreamEvent,
    SettingsDto, UpdateCheckDto, UpdateDownloadEvent, UsageSummaryDto,
};
use crate::history::{HistoryEntry, NewHistoryEntry};
use crate::settings::{KeyHealth, Settings};
use crate::{secrets, settings, windows_mgr};

const MAX_API_KEY_LEN: usize = 512;

fn require_window(window: &tauri::WebviewWindow, expected: &str) -> Result<(), ApiErrorDto> {
    if window.label() != expected {
        return Err(ApiErrorDto::new("forbidden_window", None));
    }
    Ok(())
}

fn require_known_window(window: &tauri::WebviewWindow) -> Result<&str, ApiErrorDto> {
    let label = window.label();
    if label == WINDOW_MAIN || label == WINDOW_POPUP {
        Ok(label)
    } else {
        Err(ApiErrorDto::new("forbidden_window", None))
    }
}

#[tauri::command]
pub fn get_app_status(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<AppStatusDto, ApiErrorDto> {
    require_known_window(&window)?;
    let has_api_key = secrets::has_api_key()
        .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    let (hotkey, welcome_completed) = {
        let guard = state
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (guard.hotkey.clone(), guard.welcome_completed)
    };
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

    Ok(AppStatusDto {
        has_api_key,
        hotkey,
        hotkey_conflict,
        hotkey_paused: state.hotkey_paused.load(Ordering::SeqCst),
        settings_recovered: state.settings_recovered,
        history_recovered,
        welcome_completed,
        autostart_enabled,
        app_version: app.package_info().version.to_string(),
    })
}

#[tauri::command]
pub fn get_settings(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<SettingsDto, ApiErrorDto> {
    require_known_window(&window)?;
    let guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn get_curated_models(
    window: tauri::WebviewWindow,
) -> Result<Vec<ModelOptionDto>, ApiErrorDto> {
    require_known_window(&window)?;
    Ok(curated_model_dtos())
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Forgets what was seen of the stored key, so a new key starts as never having worked.
fn reset_key_health(settings: &mut Settings, settings_path: &Path) {
    if settings.key_health != KeyHealth::default() {
        settings.key_health = KeyHealth::default();
        if let Err(err) = settings::save_to_path(settings_path, settings) {
            log::warn!("failed saving key health: {err}");
        }
    }
}

/// `save_api_key` once the key is checked: stores `key` with `set` and forgets key health when
/// `get` shows that a different key was stored. The key store is passed in so tests avoid it.
/// The settings lock is held throughout, so `record_key_health` sees the old key and its health
/// or the new key and reset health, never the new key with the old health.
fn replace_stored_key<E>(
    settings: &Mutex<Settings>,
    settings_path: &Path,
    key: &str,
    get: impl FnOnce() -> Option<String>,
    set: impl FnOnce(&str) -> Result<(), E>,
) -> Result<(), E> {
    let mut guard = settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = get();
    set(key)?;
    if previous.as_deref() != Some(key) {
        reset_key_health(&mut guard, settings_path);
    }
    Ok(())
}

/// `delete_api_key` once requests are cancelled: removes the stored key with `delete` and
/// forgets key health, under the settings lock like `replace_stored_key`.
fn remove_stored_key<E>(
    settings: &Mutex<Settings>,
    settings_path: &Path,
    delete: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    let mut guard = settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    delete()?;
    reset_key_health(&mut guard, settings_path);
    Ok(())
}

/// Records a request outcome in the stored key's `KeyHealth` when `used_key` is still the
/// stored key, and returns the result to report (see `KeyHealth::record`). `streamed` says the
/// provider streamed content for the request: it accepted the key, so an error after that (a
/// cut-off or mid-stream error) counts as a success for the key and is returned unchanged.
fn track_key_health<T>(
    state: &AppState,
    used_key: &str,
    result: Result<T, AiError>,
    streamed: bool,
) -> Result<T, AiError> {
    record_key_health(
        &state.settings,
        &state.settings_path,
        used_key,
        || secrets::get_api_key().ok().flatten(),
        result,
        streamed,
        unix_now_secs(),
    )
}

/// `track_key_health` with the key store read through `stored_key`, so tests avoid it.
/// `stored_key` is compared and the outcome recorded under one settings lock, the lock
/// `replace_stored_key` and `remove_stored_key` hold while they change the key.
fn record_key_health<T>(
    settings: &Mutex<Settings>,
    settings_path: &Path,
    used_key: &str,
    stored_key: impl FnOnce() -> Option<String>,
    result: Result<T, AiError>,
    streamed: bool,
    now_secs: u64,
) -> Result<T, AiError> {
    let counts = result.is_ok() || streamed || matches!(result, Err(AiError::Unauthorized { .. }));
    if !counts {
        return result;
    }
    let mut guard = settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if stored_key().as_deref() != Some(used_key) {
        return result;
    }
    let before = guard.key_health.clone();
    let result = match result {
        Err(err) if streamed => {
            let _ = guard.key_health.record(Ok(()), now_secs);
            Err(err)
        }
        result => guard.key_health.record(result, now_secs),
    };
    if guard.key_health != before
        && let Err(err) = settings::save_to_path(settings_path, &guard)
    {
        log::warn!("failed saving key health: {err}");
    }
    result
}

#[tauri::command]
pub fn save_api_key(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    key: String,
) -> Result<bool, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err(ApiErrorDto::new("ai_no_key", None));
    }
    if trimmed.len() > MAX_API_KEY_LEN || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ApiErrorDto::new(
            "ai_unauthorized",
            Some("API key contains invalid characters or exceeds maximum length".to_string()),
        ));
    }
    replace_stored_key(
        &state.settings,
        &state.settings_path,
        trimmed,
        || secrets::get_api_key().ok().flatten(),
        secrets::set_api_key,
    )
    .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    log::info!("saved OpenRouter API key to Credential Manager");
    Ok(true)
}

#[tauri::command]
pub fn delete_api_key(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<bool, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    crate::cancel_all_inflight(&state);
    remove_stored_key(
        &state.settings,
        &state.settings_path,
        secrets::delete_api_key,
    )
    .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    log::info!("removed OpenRouter API key from Credential Manager");
    Ok(false)
}

#[tauri::command]
pub async fn test_api_key(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    key: Option<String>,
) -> Result<KeyTestResultDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let candidate = match key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(provided) => {
            if provided.len() > MAX_API_KEY_LEN || !provided.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(ApiErrorDto::new(
                    "ai_unauthorized",
                    Some("API key contains invalid characters".to_string()),
                ));
            }
            provided.to_string()
        }
        None => secrets::get_api_key()
            .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?
            .ok_or_else(|| ApiErrorDto::new("ai_no_key", None))?,
    };

    let result = test_openrouter_key(&candidate).await;
    track_key_health(&state, &candidate, result, false).map_err(Into::into)
}

#[tauri::command]
pub fn save_model(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    model: String,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let trimmed = model.trim();
    if !CURATED_MODELS.iter().any(|m| m.id == trimmed) {
        return Err(ApiErrorDto::new("invalid_model", None));
    }

    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.model = trimmed.to_string();
    guard.custom_model_id = None;
    guard.custom_model_reasoning = None;
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    log::info!(
        "updated active model to {}",
        sanitize_log_value(&guard.model, 128)
    );
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub async fn save_custom_model(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    custom_model_id: Option<String>,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let trimmed = custom_model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let derived_reasoning = match trimmed.as_deref() {
        Some(model_id) => {
            let api_key = secrets::get_api_key().ok().flatten();
            let mode = validate_custom_model(model_id, api_key.as_deref()).await?;
            Some(mode)
        }
        None => None,
    };

    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.custom_model_id = trimmed;
    guard.custom_model_reasoning = derived_reasoning;
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    log::info!(
        "updated custom_model_id={:?}",
        guard
            .custom_model_id
            .as_deref()
            .map(|m| sanitize_log_value(m, 128))
    );
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn save_privacy(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    deny_data_collection: bool,
    require_zdr: bool,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.deny_data_collection = deny_data_collection;
    guard.require_zdr = require_zdr;
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    log::info!(
        "updated privacy settings: deny_data_collection={} require_zdr={}",
        guard.deny_data_collection,
        guard.require_zdr
    );
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn save_dialect(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    dialect: String,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let normalized = match dialect.trim().to_ascii_lowercase().as_str() {
        "british" => "british",
        "canadian" => "canadian",
        "australian" => "australian",
        "indian" => "indian",
        _ => "american",
    };

    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.dialect = normalized.to_string();
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    state.grammar.set_dialect(normalized);
    log::info!("updated grammar dialect={normalized}");
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn save_hotkey(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    hotkey: String,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let next = hotkey.trim();
    if let Err(reason) = crate::validate_hotkey_shortcut(next) {
        return Err(ApiErrorDto::new(
            "hotkey_conflict",
            Some(reason.to_string()),
        ));
    }
    let safe_next = sanitize_log_value(next, 64);

    let previous = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .hotkey
        .clone();

    let paused = state.hotkey_paused.load(Ordering::SeqCst);
    if !paused {
        let _ = app.global_shortcut().unregister(previous.as_str());
        if let Err(err) = app.global_shortcut().register(next) {
            // Re-register previous hotkey if the new one is unavailable.
            let _ = app.global_shortcut().register(previous.as_str());
            log::warn!("hotkey '{safe_next}' could not be registered: {err}");
            return Err(ApiErrorDto::new("hotkey_conflict", Some(safe_next)));
        }
    }

    *state
        .hotkey_conflict
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.hotkey = next.to_string();
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    log::info!("updated global hotkey to '{safe_next}'");
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn save_history_enabled(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.history_enabled = enabled;
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn save_auto_run_action(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    action: Option<String>,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let normalized = match action.as_deref() {
        Some("improve") => Some("improve".to_string()),
        Some("fix_grammar") => Some("fix_grammar".to_string()),
        Some("shorten") => Some("shorten".to_string()),
        Some("make_clearer") => Some("make_clearer".to_string()),
        _ => None,
    };

    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.auto_run_action = normalized;
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    Ok(SettingsDto::from(&*guard))
}

#[tauri::command]
pub fn set_autostart_enabled(
    app: AppHandle,
    window: tauri::WebviewWindow,
    enabled: bool,
) -> Result<bool, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let manager = app.autolaunch();
    let res = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    res.map_err(|err| ApiErrorDto::new("autostart_error", Some(err.to_string())))?;
    Ok(manager.is_enabled().unwrap_or(enabled))
}

#[tauri::command]
pub fn complete_welcome(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let mut guard = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.welcome_completed = true;
    settings::save_to_path(&state.settings_path, &guard)
        .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
    Ok(SettingsDto::from(&*guard))
}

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
    state.quitting.store(true, Ordering::SeqCst);

    if let Err(err) = update.install(bytes) {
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

#[tauri::command]
pub async fn lint_text(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    text: String,
    request_id: u64,
) -> Result<LintResponseDto, ApiErrorDto> {
    let window_id = require_known_window(&window)?.to_string();
    let max_chars = if window_id == WINDOW_POPUP {
        POPUP_MAX_INPUT_CHARS
    } else {
        EDITOR_MAX_INPUT_CHARS
    };
    if text.chars().count() > max_chars {
        return Err(ApiErrorDto::new("selection_too_long", None));
    }

    state
        .latest_lint_req
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(window_id.clone(), request_id);

    let lint_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let app_state = lint_app.state::<AppState>();
        let latest = app_state
            .latest_lint_req
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&window_id)
            .copied()
            .unwrap_or(0);
        if request_id < latest {
            return LintResponseDto {
                request_id,
                english: true,
                lints: Vec::new(),
            };
        }
        app_state.grammar.lint(&text, request_id)
    })
    .await
    .map_err(|err| ApiErrorDto::new("lint_failed", Some(err.to_string())))
}

/// The partial text of a cut-off rewrite can be copied, so it gets the same sanitizing as a
/// complete result.
fn cut_off_event(request_id: u64, partial: &str, detail: Option<String>) -> RewriteStreamEvent {
    RewriteStreamEvent::CutOff {
        request_id,
        partial_text: sanitize_output_text(partial),
        detail,
    }
}

#[tauri::command]
pub async fn rewrite_text(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    request_id: u64,
    text: String,
    action: ActionRequestDto,
    on_event: Channel<RewriteStreamEvent>,
) -> Result<(), ApiErrorDto> {
    let window_id = require_known_window(&window)?.to_string();
    let max_chars = if window_id == WINDOW_POPUP {
        POPUP_MAX_INPUT_CHARS
    } else {
        EDITOR_MAX_INPUT_CHARS
    };
    if text.chars().count() > max_chars {
        return Err(ApiErrorDto::new("selection_too_long", None));
    }

    let parsed_action = action.into_action()?;

    // Cancel any existing in-flight stream for this window before starting a new one.
    crate::cancel_inflight(&state, &window_id);

    let api_key = secrets::get_api_key()
        .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?
        .ok_or_else(|| ApiErrorDto::new("ai_no_key", None))?;

    let (model_id, reasoning, deny_data_collection, require_zdr) = {
        let mut guard = state
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Action::Custom(ref instruction) = parsed_action {
            guard.push_recent_custom_instruction(instruction);
            if let Err(err) = settings::save_to_path(&state.settings_path, &guard) {
                log::warn!("failed saving recent custom instruction: {err}");
            }
        }
        let model = guard.active_model_id().to_string();
        let reasoning = reasoning_mode_for_model(&model, guard.custom_model_reasoning.as_ref());
        (
            model,
            reasoning,
            guard.deny_data_collection,
            guard.require_zdr,
        )
    };

    let client = ChatClient::openrouter(api_key.clone(), deny_data_collection, require_zdr)?;
    let built = build_prompt(&parsed_action, &text);
    let req = ChatRequest {
        model: model_id.clone(),
        system: built.system.clone(),
        user: built.user.clone(),
        max_tokens: built.max_tokens,
        reasoning,
    };

    let safe_requested_model = sanitize_log_value(&model_id, 128);
    let stream_key = window_id.clone();
    let app_for_cleanup = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let started = Instant::now();
        let mut accumulated = String::new();

        let result = client
            .stream(req, |delta| {
                accumulated.push_str(delta);
                let _ = on_event.send(RewriteStreamEvent::Delta {
                    request_id,
                    text: delta.to_string(),
                });
            })
            .await;
        let result = track_key_health(
            &app_for_cleanup.state::<AppState>(),
            &api_key,
            result,
            !accumulated.is_empty(),
        );

        let elapsed_ms = started.elapsed().as_millis() as u64;

        match result {
            Ok(completion) => {
                let cleaned_lf = postprocess_reply_lf(&completion.text, &built);
                let safe_model_used = sanitize_log_value(&completion.model_used, 128);
                if cleaned_lf.trim().is_empty() {
                    log::warn!(
                        "rewrite empty after postprocessing: window={} model={} elapsed_ms={}",
                        stream_key,
                        safe_model_used,
                        elapsed_ms
                    );
                    let _ = on_event.send(RewriteStreamEvent::Error {
                        request_id,
                        error: AiError::EmptyResult.into(),
                    });
                } else {
                    let unchanged = cleaned_lf == built.normalized_input;
                    if let Err(err) = app_for_cleanup
                        .state::<AppState>()
                        .usage
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .record(completion.cost_usd)
                    {
                        log::warn!("failed recording local usage entry: {err}");
                    }
                    log::info!(
                        "rewrite complete: window={} model={} finish={} cost_usd={:?} reasoning_tokens={:?} out_chars={} elapsed_ms={} unchanged={}",
                        stream_key,
                        safe_model_used,
                        sanitize_log_value(&completion.finish_reason, 64),
                        completion.cost_usd,
                        completion.reasoning_tokens,
                        cleaned_lf.chars().count(),
                        elapsed_ms,
                        unchanged
                    );
                    let _ = on_event.send(RewriteStreamEvent::Complete {
                        request_id,
                        text: cleaned_lf,
                        model_used: safe_model_used,
                        cost_usd: completion.cost_usd,
                        elapsed_ms,
                        unchanged,
                    });
                }
            }
            Err(AiError::CutOff) => {
                log::warn!(
                    "rewrite cut off: window={} model={} partial_chars={} elapsed_ms={}",
                    stream_key,
                    safe_requested_model,
                    accumulated.chars().count(),
                    elapsed_ms
                );
                let _ = on_event.send(cut_off_event(request_id, &accumulated, None));
            }
            Err(AiError::MidStream { message }) if !accumulated.is_empty() => {
                log::warn!(
                    "rewrite mid-stream cut off: window={} model={} partial_chars={} elapsed_ms={}",
                    stream_key,
                    safe_requested_model,
                    accumulated.chars().count(),
                    elapsed_ms
                );
                let _ = on_event.send(cut_off_event(request_id, &accumulated, message));
            }
            Err(AiError::TimeoutOrNetwork { message }) if !accumulated.is_empty() => {
                log::warn!(
                    "rewrite network drop mid-stream: window={} model={} partial_chars={} elapsed_ms={}",
                    stream_key,
                    safe_requested_model,
                    accumulated.chars().count(),
                    elapsed_ms
                );
                let _ = on_event.send(cut_off_event(request_id, &accumulated, message));
            }
            Err(err) => {
                log::warn!(
                    "rewrite error: window={} code={} model={} elapsed_ms={}",
                    stream_key,
                    err.code(),
                    safe_requested_model,
                    elapsed_ms
                );
                let _ = on_event.send(RewriteStreamEvent::Error {
                    request_id,
                    error: err.into(),
                });
            }
        }

        // Remove our handle only if it is still the active request_id for this window.
        let app_state = app_for_cleanup.state::<AppState>();
        let mut inflight = app_state
            .inflight_rewrites
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inflight
            .get(&stream_key)
            .is_some_and(|(active_id, _)| *active_id == request_id)
        {
            inflight.remove(&stream_key);
        }
    });

    state
        .inflight_rewrites
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(window_id, (request_id, handle));

    Ok(())
}

#[tauri::command]
pub fn cancel_rewrite(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), ApiErrorDto> {
    let label = require_known_window(&window)?;
    crate::cancel_inflight(&state, label);
    Ok(())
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
pub fn minimize_popup(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<(), ApiErrorDto> {
    require_window(&window, WINDOW_POPUP)?;
    if !state.popup_visible.load(Ordering::SeqCst)
        || state.popup_capturing.load(Ordering::SeqCst)
        || !state.has_active_capture()
    {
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
    if !state.popup_visible.load(Ordering::SeqCst)
        || state.popup_capturing.load(Ordering::SeqCst)
        || state.popup_minimized.load(Ordering::SeqCst)
    {
        return Ok(());
    }
    *state
        .popup_activated_at
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now());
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
        if let Err(err) = state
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
            )
        {
            log::warn!("failed saving history entry: {err}");
        }
    }

    Ok(AcceptResultDto {
        outcome: outcome.to_string(),
    })
}

#[tauri::command]
pub fn record_history_entry(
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
        .map_err(|err| ApiErrorDto::new("history_error", Some(err.to_string())))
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

    windows_mgr::hide_popup_and_wait(&app).await;

    let draft = text.map(|t| PendingEditorDraft {
        text: t,
        source_app,
    });
    let main_already_open = app.get_webview_window(WINDOW_MAIN).is_some();
    if !main_already_open {
        *state
            .pending_editor_draft
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = draft.clone();
    }

    windows_mgr::open_or_focus_main(&app)
        .map_err(|err| ApiErrorDto::new("window_error", Some(err.to_string())))?;
    let _ = app.emit_to(WINDOW_MAIN, "main:navigate", "write");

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
    windows_mgr::hide_popup_and_wait(&app).await;
    windows_mgr::open_or_focus_main(&app)
        .map_err(|err| ApiErrorDto::new("window_error", Some(err.to_string())))?;
    let _ = app.emit_to(WINDOW_MAIN, "main:navigate", "settings");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_off_partial_text_is_sanitized() {
        let RewriteStreamEvent::CutOff { partial_text, .. } =
            cut_off_event(1, "ok\u{E0068}\u{E0069}\u{202e} done", None)
        else {
            panic!("expected a cut-off event");
        };
        assert_eq!(partial_text, "ok done");
    }

    fn temp_settings_path(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir()
            .join(format!("redline_commands_{label}_{nanos}"))
            .join("settings.json")
    }

    fn worked_settings() -> Mutex<Settings> {
        let mut settings = Settings::default();
        settings
            .key_health
            .record(Ok(()), 1_000)
            .expect("key accepted");
        assert!(settings.key_health.worked);
        Mutex::new(settings)
    }

    /// The code a persistent 401 is reported with under the key health in `settings`.
    fn persistent_401_code(settings: &Mutex<Settings>) -> &'static str {
        settings
            .lock()
            .expect("settings")
            .key_health
            .record(Err::<(), _>(AiError::Unauthorized { message: None }), 2_000)
            .expect_err("persistent 401")
            .code()
    }

    #[test]
    fn replacing_the_key_forgets_that_the_old_key_worked() {
        let path = temp_settings_path("replace_key");
        let stored = std::cell::RefCell::new(Some("old-test-key".to_string()));
        let get = || stored.borrow().clone();
        let set = |key: &str| {
            *stored.borrow_mut() = Some(key.to_string());
            Ok::<(), ()>(())
        };

        // Saving the key that is already stored keeps what was seen of it.
        let settings = worked_settings();
        replace_stored_key(&settings, &path, "old-test-key", get, set).expect("save");
        assert_eq!(persistent_401_code(&settings), "ai_key_unverified");

        // Saving a different key forgets it, in memory and on disk.
        let settings = worked_settings();
        settings::save_to_path(&path, &settings.lock().expect("settings")).expect("seed file");
        assert!(settings::load_from_path(&path).settings.key_health.worked);
        replace_stored_key(&settings, &path, "new-test-key", get, set).expect("save");
        assert_eq!(stored.borrow().as_deref(), Some("new-test-key"));
        assert_eq!(
            settings::load_from_path(&path).settings.key_health,
            KeyHealth::default()
        );
        assert_eq!(persistent_401_code(&settings), "ai_unauthorized");

        // Deleting the key forgets it too.
        let settings = worked_settings();
        remove_stored_key(&settings, &path, || {
            *stored.borrow_mut() = None;
            Ok::<(), ()>(())
        })
        .expect("delete");
        assert_eq!(*stored.borrow(), None);
        assert_eq!(persistent_401_code(&settings), "ai_unauthorized");

        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn an_error_after_streamed_text_counts_as_the_key_working() {
        let path = temp_settings_path("streamed_error");
        let record = |settings: &Mutex<Settings>, error: AiError, streamed: bool| {
            record_key_health::<()>(
                settings,
                &path,
                "test-key",
                || Some("test-key".to_string()),
                Err(error),
                streamed,
                1_000,
            )
            .expect_err("the error is reported unchanged")
            .code()
        };

        for (error, code) in [
            (AiError::CutOff, "ai_cut_off"),
            (AiError::MidStream { message: None }, "ai_mid_stream"),
            (AiError::TimeoutOrNetwork { message: None }, "ai_network"),
        ] {
            let settings = Mutex::new(Settings::default());
            assert_eq!(record(&settings, error, true), code);
            assert!(
                settings.lock().expect("settings").key_health.worked,
                "{code}"
            );
        }

        // With nothing streamed, the same error says nothing about the key.
        let settings = Mutex::new(Settings::default());
        assert_eq!(record(&settings, AiError::CutOff, false), "ai_cut_off");
        assert_eq!(
            settings.lock().expect("settings").key_health,
            KeyHealth::default()
        );

        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_result_for_the_old_key_is_not_recorded_against_a_key_saved_meanwhile() {
        let path = temp_settings_path("key_race");
        let settings = Mutex::new(Settings::default());
        let stored = Mutex::new(Some("old-test-key".to_string()));
        let (checked_tx, checked_rx) = std::sync::mpsc::channel();

        std::thread::scope(|scope| {
            scope.spawn(|| {
                // A request made with the old key succeeds, and the new key is saved right after
                // the stored key is read for the comparison.
                let _ = record_key_health(
                    &settings,
                    &path,
                    "old-test-key",
                    || {
                        let current = stored.lock().expect("store").clone();
                        checked_tx.send(()).expect("signal");
                        std::thread::sleep(Duration::from_millis(100));
                        current
                    },
                    Ok(()),
                    false,
                    1_000,
                );
            });
            checked_rx.recv().expect("checked");
            replace_stored_key(
                &settings,
                &path,
                "new-test-key",
                || stored.lock().expect("store").clone(),
                |key: &str| {
                    *stored.lock().expect("store") = Some(key.to_string());
                    Ok::<(), ()>(())
                },
            )
            .expect("save");
        });

        assert_eq!(
            stored.lock().expect("store").as_deref(),
            Some("new-test-key")
        );
        assert_eq!(
            settings.lock().expect("settings").key_health,
            KeyHealth::default()
        );

        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }
}
