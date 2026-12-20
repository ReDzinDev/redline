mod ai;
mod app_info;
mod capture;
mod commands;
mod dto;
mod grammar;
mod history;
mod platform;
mod popup_state;
mod secrets;
mod settings;
mod storage;
mod tray;
mod usage;
mod windows_mgr;

use std::collections::HashMap;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tauri_plugin_autostart::MacosLauncher;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind};

use crate::ai::prompts::{LineEnding, normalize_line_endings};
use crate::app_info::{DEFAULT_HOTKEY, WINDOW_POPUP, sanitize_log_value};
use crate::capture::{CaptureError, PlatformWorker};
use crate::dto::{PendingEditorDraft, PopupSessionEvent};
use crate::grammar::GrammarEngine;
use crate::history::HistoryStore;
use crate::platform::focus::TargetWindow;
use crate::popup_state::{BlurAction, PopupLifecycle};
use crate::settings::Settings;
use crate::usage::UsageStore;

/// Holds the active inline capture target for the currently open popup session,
/// correlated to `session_id` so stale or raced accepts cannot target another window.
pub struct ActiveCapture {
    pub session_id: u64,
    pub target: TargetWindow,
    pub original_line_ending: LineEnding,
}

/// Shared application state managed by Tauri.
pub struct AppState {
    pub quitting: AtomicBool,
    pub hotkey_paused: AtomicBool,
    /// Re-entrancy guard for `accept_popup_result` so a double Enter/click cannot start a
    /// second paste while the first accept is still in flight.
    pub popup_accepting: AtomicBool,
    /// Re-entrancy guard for `open_in_editor` so Ctrl+E key-repeat/double-click cannot overlap
    /// draft stash + live-event emission with a stale `source_app: None` draft.
    pub open_editor_in_progress: AtomicBool,
    pub popup: Mutex<PopupLifecycle>,
    pub session_counter: AtomicU64,
    pub active_capture: Mutex<Option<ActiveCapture>>,
    pub pending_editor_draft: Mutex<Option<PendingEditorDraft>>,
    pub pending_too_long_draft: Mutex<Option<PendingEditorDraft>>,
    pub pending_main_tab: Mutex<Option<String>>,
    pub inflight_rewrites: Mutex<HashMap<String, (u64, tauri::async_runtime::JoinHandle<()>)>>,
    pub latest_lint_req: Mutex<HashMap<String, u64>>,
    pub settings: Mutex<Settings>,
    pub settings_path: PathBuf,
    pub settings_recovered: bool,
    pub hotkey_conflict: Mutex<Option<String>>,
    pub history: Mutex<HistoryStore>,
    pub usage: Mutex<UsageStore>,
    pub pending_update: Mutex<Option<tauri_plugin_updater::Update>>,
    pub worker: PlatformWorker,
    pub grammar: GrammarEngine,
}

impl AppState {
    pub fn has_active_capture(&self) -> bool {
        self.active_capture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    pub fn blur_action_now(&self) -> BlurAction {
        let has_capture = self.has_active_capture();
        self.popup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .blur_action(has_capture, Instant::now())
    }
}

/// Parses and validates a global hotkey string, requiring valid syntax and at least one modifier
/// key so bare keys (e.g. `A` or `Enter`) can never be registered system-wide.
pub fn validate_hotkey_shortcut(raw: &str) -> Result<Shortcut, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("Shortcut cannot be empty");
    }
    let shortcut = Shortcut::from_str(trimmed).map_err(|_| "Invalid shortcut format")?;
    if shortcut.mods.is_empty() {
        return Err("Shortcut must include at least one modifier key");
    }
    Ok(shortcut)
}

pub fn cancel_inflight(state: &AppState, window_id: &str) {
    if let Some((_, handle)) = state
        .inflight_rewrites
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(window_id)
    {
        handle.abort();
    }
}

pub fn cancel_all_inflight(state: &AppState) {
    let handles: Vec<_> = state
        .inflight_rewrites
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .drain()
        .map(|(_, (_, handle))| handle)
        .collect();
    for handle in handles {
        handle.abort();
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(location) = info.location() {
            log::error!(
                "panic at {}:{}:{}",
                location.file(),
                location.line(),
                location.column()
            );
        } else {
            log::error!("panic at unknown location");
        }
        previous(info);
    }));
}

fn build_log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    let mut targets = vec![Target::new(TargetKind::LogDir { file_name: None })];
    if cfg!(debug_assertions) {
        targets.push(Target::new(TargetKind::Stdout));
    }

    tauri_plugin_log::Builder::new()
        .targets(targets)
        .max_file_size(1_048_576)
        .rotation_strategy(RotationStrategy::KeepSome(2))
        .level(if cfg!(debug_assertions) {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        })
        .build()
}

fn on_hotkey_pressed(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.hotkey_paused.load(Ordering::SeqCst) || state.quitting.load(Ordering::SeqCst) {
        return;
    }

    let (is_minimized_state, is_visible_state, is_capturing_state) = {
        let popup = state
            .popup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            popup.is_minimized(),
            popup.is_visible(),
            popup.is_capturing(),
        )
    };

    // If the popup is minimized with progress, pressing the hotkey restores it cleanly.
    if is_minimized_state || windows_mgr::is_popup_minimized(app) {
        windows_mgr::restore_popup(app);
        return;
    }

    // If the popup is already visible: minimize (preserving progress) when there is an active
    // session, or close cleanly if it was just showing an error/notice with no active capture.
    if is_visible_state || windows_mgr::is_popup_hwnd_visible(app) {
        if state.has_active_capture() && !is_capturing_state {
            windows_mgr::minimize_popup(app, true);
            return;
        }
        cancel_inflight(&state, WINDOW_POPUP);
        windows_mgr::hide_popup(app);
        *state
            .pending_too_long_draft
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        let active = state
            .active_capture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(capture) = active {
            let focus_app = app.clone();
            let target = capture.target;
            tauri::async_runtime::spawn_blocking(move || {
                focus_app.state::<AppState>().worker.restore_focus(target);
            });
        }
        return;
    }

    if state.worker.is_busy() {
        log::debug!("ignoring hotkey while platform worker is busy");
        return;
    }

    let started = Instant::now();
    let Some(target) = platform::focus::capture_foreground_window() else {
        log::debug!("hotkey pressed with no active foreground window");
        return;
    };

    // Never attempt to capture from Redline's own window (e.g. when Main Write tab is focused).
    if target.pid == std::process::id() {
        log::debug!("ignoring hotkey while Redline window is foreground");
        return;
    }

    // Clear any stale capture before starting a new session.
    *state
        .active_capture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *state
        .pending_too_long_draft
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;

    let session_id = state.session_counter.fetch_add(1, Ordering::SeqCst) + 1;
    let source_app = sanitize_log_value(&target.process_name, 128);

    if let Err(err) = windows_mgr::show_popup_for_capture(app) {
        log::error!("failed showing popup for capture: {err}");
        return;
    }

    log::info!(
        "popup shown (capturing): session={} app={} hotkey_to_popup_ms={}",
        session_id,
        source_app,
        started.elapsed().as_millis()
    );

    let _ = app.emit_to(
        WINDOW_POPUP,
        "popup:session",
        PopupSessionEvent::Capturing {
            session_id,
            source_app: source_app.clone(),
        },
    );

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let capture_app = app_handle.clone();
        let result = tauri::async_runtime::spawn_blocking(move || {
            capture_app
                .state::<AppState>()
                .worker
                .capture_selection(target)
        })
        .await;

        let state = app_handle.state::<AppState>();
        let still_visible = state
            .popup
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_visible();
        if !still_visible || state.session_counter.load(Ordering::SeqCst) != session_id {
            return;
        }

        match result {
            Ok(Ok(captured)) => {
                let (normalized_text, original_line_ending) =
                    normalize_line_endings(&captured.text);
                let (recent_custom_instructions, auto_run_action) = {
                    let guard = state
                        .settings
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    (
                        guard.recent_custom_instructions.clone(),
                        guard.auto_run_action.clone(),
                    )
                };

                let safe_app = sanitize_log_value(&captured.target.process_name, 128);
                log::info!(
                    "capture ready: session={} method={:?} app={} chars={} elapsed_ms={}",
                    session_id,
                    captured.method,
                    safe_app,
                    normalized_text.chars().count(),
                    started.elapsed().as_millis()
                );

                // Store the capture atomically with the Capturing -> Visible transition so a
                // hotkey hide or a newer session racing this task cannot leave the popup shown
                // with a Hidden phase or overwrite the newer session's capture.
                let activated = {
                    let mut active = state
                        .active_capture
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut popup = state
                        .popup
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if state.session_counter.load(Ordering::SeqCst) == session_id
                        && popup.is_capturing()
                    {
                        *active = Some(ActiveCapture {
                            session_id,
                            target: captured.target,
                            original_line_ending,
                        });
                        popup.activate_after_capture(Instant::now())
                    } else {
                        false
                    }
                };
                if !activated {
                    return;
                }

                windows_mgr::show_popup_and_focus(&app_handle);

                let _ = app_handle.emit_to(
                    WINDOW_POPUP,
                    "popup:session",
                    PopupSessionEvent::Ready {
                        session_id,
                        source_app,
                        text: normalized_text,
                        recent_custom_instructions,
                        auto_run_action,
                    },
                );
            }
            Ok(Err(err)) => {
                let code = err.code().to_string();
                // Under the same locks as the success path, verify this is still the current
                // capturing session before clearing capture state or stashing a long-selection
                // draft; a newer session's state must never be overwritten by a stale task.
                let activated = {
                    let mut active = state
                        .active_capture
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut popup = state
                        .popup
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if state.session_counter.load(Ordering::SeqCst) == session_id
                        && popup.is_capturing()
                    {
                        popup.activate_after_capture(Instant::now());
                        *active = None;
                        if let CaptureError::SelectionTooLong {
                            text: Some(raw_text),
                            ..
                        } = &err
                        {
                            let (normalized, _) = normalize_line_endings(raw_text);
                            *state
                                .pending_too_long_draft
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                                Some(PendingEditorDraft {
                                    text: normalized,
                                    source_app: Some(source_app.clone()),
                                });
                        }
                        true
                    } else {
                        false
                    }
                };
                if !activated {
                    return;
                }
                log::info!(
                    "capture ended with error: session={} code={} app={} elapsed_ms={}",
                    session_id,
                    code,
                    source_app,
                    started.elapsed().as_millis()
                );
                windows_mgr::show_popup_and_focus(&app_handle);

                let _ = app_handle.emit_to(
                    WINDOW_POPUP,
                    "popup:session",
                    PopupSessionEvent::Error {
                        session_id,
                        source_app,
                        error_code: code,
                    },
                );
            }
            Err(err) => {
                log::error!("capture task join error: {err}");
                windows_mgr::hide_popup(&app_handle);
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(windows)]
    platform::windows::harden_dll_search_order();
    install_panic_hook();

    let app = tauri::Builder::default()
        // Single-instance MUST be registered first so secondary launches are intercepted immediately.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Err(err) = windows_mgr::open_or_focus_main(app) {
                log::error!("failed to focus main window on second instance: {err}");
            }
        }))
        .plugin(build_log_plugin())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        on_hotkey_pressed(app);
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::settings::get_app_status,
            commands::settings::get_settings,
            commands::settings::get_curated_models,
            commands::settings::save_api_key,
            commands::settings::delete_api_key,
            commands::settings::test_api_key,
            commands::settings::list_local_models,
            commands::settings::save_provider,
            commands::settings::save_model,
            commands::settings::save_custom_model,
            commands::settings::save_privacy,
            commands::settings::save_dialect,
            commands::settings::save_theme,
            commands::settings::add_dictionary_word,
            commands::settings::remove_dictionary_word,
            commands::settings::toggle_lint_rule,
            commands::settings::save_hotkey,
            commands::settings::save_history_enabled,
            commands::settings::save_auto_run_action,
            commands::settings::set_autostart_enabled,
            commands::settings::complete_welcome,
            commands::data::get_history,
            commands::data::clear_history,
            commands::data::record_history_entry,
            commands::data::get_usage_summary,
            commands::data::reset_usage,
            commands::data::get_diagnostics_summary,
            commands::data::check_for_update,
            commands::data::install_update,
            commands::data::open_external_url,
            commands::data::open_log_folder,
            commands::ai::lint_text,
            commands::ai::rewrite_text,
            commands::ai::cancel_rewrite,
            commands::popup::resize_popup,
            commands::popup::set_popup_has_progress,
            commands::popup::minimize_popup,
            commands::popup::start_popup_drag,
            commands::popup::accept_popup_result,
            commands::popup::dismiss_popup,
            commands::popup::copy_to_clipboard,
            commands::popup::open_in_editor,
            commands::popup::open_settings,
            commands::popup::take_editor_draft,
            commands::popup::take_pending_main_tab,
        ])
        .setup(|app| {
            if let Err(err) = secrets::init_store() {
                log::error!("failed to initialize credential store: {err}");
            }

            let config_dir = app.path().app_config_dir()?;
            let data_dir = app.path().app_data_dir()?;
            let settings_file = settings::settings_path(&config_dir);
            let mut loaded = settings::load_from_path(&settings_file);
            let history_store = HistoryStore::load_from_path(history::history_path(&data_dir));
            let usage_store = UsageStore::load_from_path(usage::usage_path(&data_dir));

            if validate_hotkey_shortcut(&loaded.settings.hotkey).is_err() {
                log::warn!("loaded invalid hotkey from settings; resetting to default");
                loaded.settings.hotkey = DEFAULT_HOTKEY.to_string();
            }

            let hotkey = loaded.settings.hotkey.clone();
            let safe_hotkey = sanitize_log_value(&hotkey, 64);
            let first_launch = !loaded.settings.welcome_completed;

            let worker = PlatformWorker::spawn();
            let grammar = GrammarEngine::new(
                &loaded.settings.dialect,
                loaded.settings.personal_dictionary.clone(),
                loaded.settings.disabled_lint_rules.clone(),
            );
            let mut conflict: Option<String> = None;

            if let Err(err) = app.global_shortcut().register(hotkey.as_str()) {
                log::warn!("failed to register global shortcut '{safe_hotkey}': {err}");
                conflict = Some(hotkey.clone());
            } else {
                log::info!("registered global shortcut '{safe_hotkey}'");
            }

            let open_main_on_start = first_launch || conflict.is_some();
            let initial_nav = if conflict.is_some() {
                "settings"
            } else {
                "write"
            };

            app.manage(AppState {
                quitting: AtomicBool::new(false),
                hotkey_paused: AtomicBool::new(false),
                popup_accepting: AtomicBool::new(false),
                open_editor_in_progress: AtomicBool::new(false),
                popup: Mutex::new(PopupLifecycle::default()),
                session_counter: AtomicU64::new(0),
                active_capture: Mutex::new(None),
                pending_editor_draft: Mutex::new(None),
                pending_too_long_draft: Mutex::new(None),
                pending_main_tab: Mutex::new(None),
                inflight_rewrites: Mutex::new(HashMap::new()),
                latest_lint_req: Mutex::new(HashMap::new()),
                settings: Mutex::new(loaded.settings),
                settings_path: settings_file,
                settings_recovered: loaded.recovered_from_corrupt,
                hotkey_conflict: Mutex::new(conflict),
                history: Mutex::new(history_store),
                usage: Mutex::new(usage_store),
                pending_update: Mutex::new(None),
                worker,
                grammar,
            });

            windows_mgr::precreate_popup(app.handle())?;
            tray::setup(app)?;

            if open_main_on_start {
                let _ = windows_mgr::open_main_on_tab(app.handle(), initial_nav);
            }

            log::info!("{} started", app_info::APP_NAME);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build Redline application");

    app.run(|app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event
            && !app_handle
                .state::<AppState>()
                .quitting
                .load(Ordering::SeqCst)
        {
            api.prevent_exit();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_validator_requires_modifier_and_valid_syntax() {
        assert!(validate_hotkey_shortcut("Ctrl+Alt+G").is_ok());
        assert!(validate_hotkey_shortcut("Ctrl+Shift+Space").is_ok());

        assert!(validate_hotkey_shortcut("").is_err());
        assert!(validate_hotkey_shortcut("A").is_err());
        assert!(validate_hotkey_shortcut("Enter").is_err());
        assert!(validate_hotkey_shortcut("Ctrl+NotARealKeyName").is_err());
    }

    #[test]
    fn updater_config_requires_signed_version_and_parses_in_plugin_schema() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("valid tauri.conf.json");
        let updater = conf
            .pointer("/plugins/updater")
            .expect("plugins.updater config present");
        let parsed: tauri_plugin_updater::Config =
            serde_json::from_value(updater.clone()).expect("updater config matches plugin schema");
        assert!(parsed.require_signed_version);
        assert!(!parsed.pubkey.is_empty());
        assert!(!parsed.endpoints.is_empty());
    }
}
