pub mod ai;
pub mod data;
pub mod popup;
pub mod settings;

use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::AppState;
use crate::ai::provider::AiError;
use crate::app_info::{WINDOW_MAIN, WINDOW_POPUP};
use crate::dto::ApiErrorDto;
use crate::secrets;
use crate::settings::{self as settings_store, KeyHealth, Settings};

pub(crate) const MAX_API_KEY_LEN: usize = 512;

pub(crate) fn require_window(
    window: &tauri::WebviewWindow,
    expected: &str,
) -> Result<(), ApiErrorDto> {
    if window.label() != expected {
        return Err(ApiErrorDto::new("forbidden_window", None));
    }
    Ok(())
}

pub(crate) fn require_known_window(window: &tauri::WebviewWindow) -> Result<&str, ApiErrorDto> {
    let label = window.label();
    if label == WINDOW_MAIN || label == WINDOW_POPUP {
        Ok(label)
    } else {
        Err(ApiErrorDto::new("forbidden_window", None))
    }
}

pub(crate) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Forgets what was seen of the stored OpenRouter key, so a new key starts as never having worked.
pub(crate) fn reset_key_health(settings: &mut Settings, settings_path: &Path) {
    if settings.key_health != KeyHealth::default() {
        settings.key_health = KeyHealth::default();
        if let Err(err) = settings_store::save_to_path(settings_path, settings) {
            log::warn!("failed saving key health: {err}");
        }
    }
}

/// `save_api_key` (OpenRouter) once the key is checked: stores `key` with `set` and forgets key
/// health when `get` shows that a different key was stored. The key store is passed in so tests
/// avoid it. The settings lock is held throughout, so `record_key_health` sees the old key and
/// its health or the new key and reset health, never the new key with the old health.
pub(crate) fn replace_stored_key<E>(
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

/// `delete_api_key` (OpenRouter) once requests are cancelled: removes the stored key with `delete`
/// and forgets key health, under the settings lock like `replace_stored_key`.
pub(crate) fn remove_stored_key<E>(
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

/// Records an OpenRouter request outcome in the stored key's `KeyHealth` when `used_key` is still
/// the stored key, and returns the result to report (see `KeyHealth::record`). `streamed` says the
/// provider streamed content for the request: it accepted the key, so an error after that (a
/// cut-off or mid-stream error) counts as a success for the key and is returned unchanged.
pub(crate) fn track_key_health<T>(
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
pub(crate) fn record_key_health<T>(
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
        && let Err(err) = settings_store::save_to_path(settings_path, &guard)
    {
        log::warn!("failed saving key health: {err}");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
        settings_store::save_to_path(&path, &settings.lock().expect("settings"))
            .expect("seed file");
        assert!(
            settings_store::load_from_path(&path)
                .settings
                .key_health
                .worked
        );
        replace_stored_key(&settings, &path, "new-test-key", get, set).expect("save");
        assert_eq!(stored.borrow().as_deref(), Some("new-test-key"));
        assert_eq!(
            settings_store::load_from_path(&path).settings.key_health,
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
