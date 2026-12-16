use std::sync::atomic::Ordering;

use tauri::{AppHandle, Emitter, State};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_global_shortcut::GlobalShortcutExt;

use crate::AppState;
use crate::ai::chat_client::{
    list_local_models as fetch_local_models, test_openrouter_key, test_provider_connection,
    validate_custom_model, validate_local_base_url,
};
use crate::ai::models::{CURATED_MODELS, curated_models_for_provider};
use crate::ai::provider::ProviderKind;
use crate::app_info::{WINDOW_MAIN, WINDOW_POPUP, sanitize_log_value};
use crate::commands::{
    MAX_API_KEY_LEN, remove_stored_key, replace_stored_key, require_known_window, require_window,
    track_key_health,
};
use crate::dto::{ApiErrorDto, AppStatusDto, KeyTestResultDto, ModelOptionDto, SettingsDto};
use crate::secrets;
use crate::settings::{self as settings_store, normalize_theme};

/// Transactionally applies `mutate` to a clone of the in-memory settings and persists it before
/// committing the clone. If persistence fails (or `mutate` returns an error), the live settings
/// and the on-disk file are left unchanged. `mutate` returns `(value, changed)`; when `changed`
/// is false no write occurs and `value` is returned alongside the current snapshot.
fn update_settings<T>(
    settings: &std::sync::Mutex<settings_store::Settings>,
    path: &std::path::Path,
    mutate: impl FnOnce(&mut settings_store::Settings) -> Result<(T, bool), ApiErrorDto>,
) -> Result<(T, SettingsDto), ApiErrorDto> {
    let mut guard = settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut draft = guard.clone();
    let (value, changed) = mutate(&mut draft)?;
    if changed {
        settings_store::save_to_path(path, &draft)
            .map_err(|err| ApiErrorDto::new("settings_save_failed", Some(err.to_string())))?;
        *guard = draft;
    }
    Ok((value, SettingsDto::from(&*guard)))
}

#[tauri::command]
pub fn get_app_status(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<AppStatusDto, ApiErrorDto> {
    require_known_window(&window)?;
    let (active_provider, hotkey, welcome_completed) = {
        let guard = state
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            guard.active_provider(),
            guard.hotkey.clone(),
            guard.welcome_completed,
        )
    };
    let provider_key_status = secrets::provider_key_status();
    let has_api_key = if active_provider.is_local() {
        true
    } else {
        provider_key_status
            .get(active_provider.as_str())
            .copied()
            .unwrap_or(false)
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
        active_provider: active_provider.as_str().to_string(),
        provider_key_status,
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
    provider: Option<String>,
) -> Result<Vec<ModelOptionDto>, ApiErrorDto> {
    require_known_window(&window)?;
    let target = provider
        .as_deref()
        .map(ProviderKind::parse)
        .unwrap_or(ProviderKind::OpenRouter);
    Ok(curated_models_for_provider(target))
}

#[tauri::command]
pub fn save_api_key(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    key: String,
    provider: Option<String>,
) -> Result<bool, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let target_provider = provider
        .as_deref()
        .map(ProviderKind::parse)
        .unwrap_or(ProviderKind::OpenRouter);
    if target_provider.is_local() {
        return Ok(true);
    }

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

    if target_provider == ProviderKind::OpenRouter {
        replace_stored_key(
            &state.settings,
            &state.settings_path,
            trimmed,
            || secrets::get_api_key().ok().flatten(),
            |k| secrets::set_api_key_for(ProviderKind::OpenRouter, k),
        )
        .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    } else {
        secrets::set_api_key_for(target_provider, trimmed)
            .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    }

    log::info!(
        "saved {} API key to Credential Manager",
        target_provider.as_str()
    );
    Ok(true)
}

#[tauri::command]
pub fn delete_api_key(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    provider: Option<String>,
) -> Result<bool, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let target_provider = provider
        .as_deref()
        .map(ProviderKind::parse)
        .unwrap_or(ProviderKind::OpenRouter);
    if target_provider.is_local() {
        return Ok(false);
    }

    crate::cancel_all_inflight(&state);
    if target_provider == ProviderKind::OpenRouter {
        remove_stored_key(&state.settings, &state.settings_path, || {
            secrets::delete_api_key_for(ProviderKind::OpenRouter)
        })
        .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    } else {
        secrets::delete_api_key_for(target_provider)
            .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?;
    }

    log::info!(
        "removed {} API key from Credential Manager",
        target_provider.as_str()
    );
    Ok(false)
}

#[tauri::command]
pub async fn test_api_key(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    key: Option<String>,
    provider: Option<String>,
    base_url: Option<String>,
) -> Result<KeyTestResultDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let (target_provider, saved_local_url) = {
        let guard = state
            .settings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let p = provider
            .as_deref()
            .map(ProviderKind::parse)
            .unwrap_or_else(|| guard.active_provider());
        (p, guard.local_base_url(p).to_string())
    };

    if target_provider.is_local() {
        let url_to_test = base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&saved_local_url);
        return test_provider_connection(target_provider, None, Some(url_to_test))
            .await
            .map_err(Into::into);
    }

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
        None => secrets::get_api_key_for(target_provider)
            .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?
            .ok_or_else(|| ApiErrorDto::new("ai_no_key", None))?,
    };

    if target_provider == ProviderKind::OpenRouter {
        let result = test_openrouter_key(&candidate).await;
        return track_key_health(&state, &candidate, result, false).map_err(Into::into);
    }

    test_provider_connection(target_provider, Some(&candidate), None)
        .await
        .map_err(Into::into)
}

#[tauri::command]
pub async fn list_local_models(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    provider: String,
    base_url: Option<String>,
) -> Result<Vec<String>, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let target_provider = ProviderKind::parse(&provider);
    if !target_provider.is_local() {
        return Err(ApiErrorDto::new(
            "invalid_provider",
            Some("Only local providers support local model discovery".to_string()),
        ));
    }

    let url_to_use = match base_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(u) => u.to_string(),
        None => {
            let guard = state
                .settings
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.local_base_url(target_provider).to_string()
        }
    };

    fetch_local_models(&url_to_use).await.map_err(Into::into)
}

#[tauri::command]
pub fn save_provider(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    provider: String,
    base_url: Option<String>,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let parsed = ProviderKind::parse(&provider);

    let validated_local_url = if parsed.is_local()
        && let Some(raw_url) = base_url.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        Some(validate_local_base_url(raw_url).map_err(ApiErrorDto::from)?)
    } else {
        None
    };

    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.provider = parsed.as_str().to_string();
        if let Some(url) = validated_local_url {
            match parsed {
                ProviderKind::Ollama => draft.ollama_base_url = url,
                ProviderKind::LmStudio => draft.lmstudio_base_url = url,
                _ => {}
            }
        }
        Ok(((), true))
    })?;
    log::info!("updated active provider={}", parsed.as_str());
    Ok(dto)
}

#[tauri::command]
pub fn save_model(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    model: String,
    provider: Option<String>,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let trimmed = model.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ApiErrorDto::new("invalid_model", None));
    }

    let (target_provider, dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        let target_provider = provider
            .as_deref()
            .map(ProviderKind::parse)
            .unwrap_or_else(|| draft.active_provider());

        if target_provider == ProviderKind::OpenRouter {
            if !CURATED_MODELS.iter().any(|m| m.id == trimmed) {
                return Err(ApiErrorDto::new("invalid_model", None));
            }
            draft.model = trimmed.to_string();
            draft.custom_model_id = None;
            draft.custom_model_reasoning = None;
        } else {
            draft
                .provider_models
                .insert(target_provider.as_str().to_string(), trimmed.to_string());
        }
        Ok((target_provider, true))
    })?;
    log::info!(
        "updated active model for provider={} to {}",
        target_provider.as_str(),
        sanitize_log_value(trimmed, 128)
    );
    Ok(dto)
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

    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.custom_model_id = trimmed;
        draft.custom_model_reasoning = derived_reasoning;
        Ok(((), true))
    })?;
    log::info!(
        "updated custom_model_id={:?}",
        dto.custom_model_id
            .as_deref()
            .map(|m| sanitize_log_value(m, 128))
    );
    Ok(dto)
}

#[tauri::command]
pub fn save_privacy(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    deny_data_collection: bool,
    require_zdr: bool,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.deny_data_collection = deny_data_collection;
        draft.require_zdr = require_zdr;
        Ok(((), true))
    })?;
    log::info!(
        "updated privacy settings: deny_data_collection={} require_zdr={}",
        dto.deny_data_collection,
        dto.require_zdr
    );
    Ok(dto)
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

    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.dialect = normalized.to_string();
        Ok(((), true))
    })?;
    state.grammar.set_dialect(normalized);
    log::info!("updated grammar dialect={normalized}");
    Ok(dto)
}

#[tauri::command]
pub fn save_theme(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    theme: String,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let normalized = normalize_theme(&theme);

    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.theme = normalized.to_string();
        Ok(((), true))
    })?;

    let _ = app.emit_to(WINDOW_POPUP, "settings:theme-changed", normalized);
    let _ = app.emit_to(WINDOW_MAIN, "settings:theme-changed", normalized);
    log::info!("updated theme={normalized}");
    Ok(dto)
}

#[tauri::command]
pub fn add_dictionary_word(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    word: String,
) -> Result<SettingsDto, ApiErrorDto> {
    require_known_window(&window)?;
    let (added, dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        let added = draft.add_dictionary_word(&word).map_err(|reason| {
            ApiErrorDto::new("invalid_dictionary_word", Some(reason.to_string()))
        })?;
        Ok((added, added))
    })?;
    if added {
        state
            .grammar
            .set_personal_dictionary(dto.personal_dictionary.clone());
    }
    Ok(dto)
}

#[tauri::command]
pub fn remove_dictionary_word(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    word: String,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let (removed, dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        let removed = draft.remove_dictionary_word(&word);
        Ok((removed, removed))
    })?;
    if removed {
        state
            .grammar
            .set_personal_dictionary(dto.personal_dictionary.clone());
    }
    Ok(dto)
}

#[tauri::command]
pub fn toggle_lint_rule(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    rule_name: String,
    enabled: bool,
) -> Result<SettingsDto, ApiErrorDto> {
    require_known_window(&window)?;
    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft
            .set_lint_rule_disabled(&rule_name, !enabled)
            .map_err(|reason| ApiErrorDto::new("invalid_lint_rule", Some(reason.to_string())))?;
        Ok(((), true))
    })?;
    state
        .grammar
        .set_disabled_rules(dto.disabled_lint_rules.clone());
    Ok(dto)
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
        return Err(ApiErrorDto::new("hotkey_invalid", Some(reason.to_string())));
    }
    let safe_next = sanitize_log_value(next, 64);

    let previous = state
        .settings
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .hotkey
        .clone();

    let paused = state.hotkey_paused.load(Ordering::SeqCst);
    if !paused && previous != next {
        let _ = app.global_shortcut().unregister(previous.as_str());
        if let Err(err) = app.global_shortcut().register(next) {
            // Re-register previous hotkey if the new one is unavailable.
            let _ = app.global_shortcut().register(previous.as_str());
            log::warn!("hotkey '{safe_next}' could not be registered: {err}");
            return Err(ApiErrorDto::new("hotkey_conflict", Some(safe_next)));
        }
    }

    let save_result = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.hotkey = next.to_string();
        Ok(((), true))
    });

    match save_result {
        Ok(((), dto)) => {
            *state
                .hotkey_conflict
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            log::info!("updated global hotkey to '{safe_next}'");
            Ok(dto)
        }
        Err(err) => {
            if !paused && previous != next {
                let _ = app.global_shortcut().unregister(next);
                let _ = app.global_shortcut().register(previous.as_str());
            }
            Err(err)
        }
    }
}

#[tauri::command]
pub fn save_history_enabled(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<SettingsDto, ApiErrorDto> {
    require_window(&window, WINDOW_MAIN)?;
    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.history_enabled = enabled;
        Ok(((), true))
    })?;
    Ok(dto)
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

    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.auto_run_action = normalized;
        Ok(((), true))
    })?;
    Ok(dto)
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
    let ((), dto) = update_settings(&state.settings, &state.settings_path, |draft| {
        draft.welcome_completed = true;
        Ok(((), true))
    })?;
    Ok(dto)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("redline_settings_cmd_{label}_{nanos}"));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn failed_persist_leaves_in_memory_settings_and_disk_unchanged() {
        let dir = temp_dir("failed");
        // A regular file as the parent path makes write_atomic_json fail deterministically.
        let not_a_dir = dir.join("not_a_dir");
        std::fs::write(&not_a_dir, "x").expect("write blocker");
        let fail_path = not_a_dir.join("settings.json");
        let settings = std::sync::Mutex::new(Settings::default());

        let err = update_settings::<()>(&settings, &fail_path, |draft| {
            draft.provider = "openai".to_string();
            draft.deny_data_collection = false;
            draft.require_zdr = true;
            Ok(((), true))
        })
        .expect_err("save must fail");
        assert_eq!(err.code, "settings_save_failed");
        assert_eq!(*settings.lock().expect("settings"), Settings::default());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn successful_persist_commits_and_unchanged_mutation_is_not_written() {
        let dir = temp_dir("commit");
        let path = dir.join("settings.json");
        let settings = std::sync::Mutex::new(Settings::default());

        let ((), dto) = update_settings(&settings, &path, |draft| {
            draft.provider = "openai".to_string();
            draft.deny_data_collection = false;
            Ok(((), true))
        })
        .expect("save succeeds");
        assert_eq!(dto.provider, "openai");
        assert!(!dto.deny_data_collection);
        assert_eq!(settings.lock().expect("settings").provider, "openai");
        let reloaded = settings_store::load_from_path(&path);
        assert_eq!(reloaded.settings.provider, "openai");
        assert!(!reloaded.settings.deny_data_collection);

        // changed == false must not write (an unwritable path would surface if it tried).
        let not_a_dir = dir.join("blocker");
        std::fs::write(&not_a_dir, "x").expect("write blocker");
        let ((), _) = update_settings::<()>(&settings, &not_a_dir.join("settings.json"), |draft| {
            draft.provider = "gemini".to_string();
            Ok(((), false))
        })
        .expect("unchanged mutation skips persistence");
        assert_eq!(settings.lock().expect("settings").provider, "openai");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
