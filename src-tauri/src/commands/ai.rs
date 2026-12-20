use std::time::Instant;

use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use crate::AppState;
use crate::ai::chat_client::ChatClient;
use crate::ai::models::reasoning_mode_for_model;
use crate::ai::prompts::{Action, build_prompt, postprocess_reply_lf, sanitize_output_text};
use crate::ai::provider::{AiError, ChatRequest, Provider, ProviderKind, ReasoningMode};
use crate::app_info::{
    EDITOR_MAX_INPUT_CHARS, POPUP_MAX_INPUT_CHARS, WINDOW_POPUP, sanitize_log_value,
};
use crate::commands::{require_known_window, track_key_health};
use crate::dto::{ActionRequestDto, ApiErrorDto, LintResponseDto, RewriteStreamEvent};
use crate::{secrets, settings};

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

    let (provider, model_id, reasoning, deny_data_collection, require_zdr, local_base_url) = {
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
        let active_provider = guard.active_provider();
        let model = guard.active_model_id().to_string();
        let reasoning = if active_provider == ProviderKind::OpenRouter {
            reasoning_mode_for_model(&model, guard.custom_model_reasoning.as_ref())
        } else {
            ReasoningMode::Omit
        };
        let local_url = guard.local_base_url(active_provider).to_string();
        (
            active_provider,
            model,
            reasoning,
            guard.deny_data_collection,
            guard.require_zdr,
            local_url,
        )
    };

    let api_key = if provider.requires_api_key() {
        let key = secrets::get_api_key_for(provider)
            .map_err(|err| ApiErrorDto::new("secret_store_error", Some(err.to_string())))?
            .ok_or_else(|| ApiErrorDto::new("ai_no_key", None))?;
        Some(key)
    } else {
        None
    };

    let client = match provider {
        ProviderKind::OpenRouter => ChatClient::openrouter(
            api_key.clone().unwrap_or_default(),
            deny_data_collection,
            require_zdr,
        )?,
        ProviderKind::OpenAi => ChatClient::openai(api_key.clone().unwrap_or_default())?,
        ProviderKind::Anthropic => ChatClient::anthropic(api_key.clone().unwrap_or_default())?,
        ProviderKind::Gemini => ChatClient::gemini(api_key.clone().unwrap_or_default())?,
        ProviderKind::Ollama | ProviderKind::LmStudio => {
            ChatClient::local(provider, &local_base_url)?
        }
    };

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

    // Hold `inflight_rewrites` across spawn + insert so immediate cancellation or instant
    // task completion can never race with handle registration.
    let mut inflight_guard = state
        .inflight_rewrites
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, prev)) = inflight_guard.remove(&window_id) {
        prev.abort();
    }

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

        let result = if provider == ProviderKind::OpenRouter
            && let Some(ref used_key) = api_key
        {
            track_key_health(
                &app_for_cleanup.state::<AppState>(),
                used_key,
                result,
                !accumulated.is_empty(),
            )
        } else {
            result
        };

        let elapsed_ms = started.elapsed().as_millis() as u64;

        let record_usage = |cost_usd: Option<f64>| {
            if let Err(err) = app_for_cleanup
                .state::<AppState>()
                .usage
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .record(cost_usd)
            {
                log::warn!("failed recording local usage entry: {err}");
            }
        };

        match result {
            Ok(completion) => {
                // Record before postprocessing: an empty or whitespace-only reply was still billed.
                record_usage(completion.cost_usd);
                let cleaned_lf = postprocess_reply_lf(&completion.text, &built);
                let safe_model_used = sanitize_log_value(&completion.model_used, 128);
                if cleaned_lf.trim().is_empty() {
                    log::warn!(
                        "rewrite empty after postprocessing: window={} provider={} model={} elapsed_ms={}",
                        stream_key,
                        provider.as_str(),
                        safe_model_used,
                        elapsed_ms
                    );
                    let _ = on_event.send(RewriteStreamEvent::Error {
                        request_id,
                        error: AiError::EmptyResult.into(),
                    });
                } else {
                    let unchanged = cleaned_lf == built.normalized_input;
                    log::info!(
                        "rewrite complete: window={} provider={} model={} finish={} cost_usd={:?} reasoning_tokens={:?} out_chars={} elapsed_ms={} unchanged={}",
                        stream_key,
                        provider.as_str(),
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
            Err(AiError::CutOff { cost_usd }) => {
                record_usage(cost_usd);
                log::warn!(
                    "rewrite cut off: window={} provider={} model={} partial_chars={} elapsed_ms={}",
                    stream_key,
                    provider.as_str(),
                    safe_requested_model,
                    accumulated.chars().count(),
                    elapsed_ms
                );
                let _ = on_event.send(cut_off_event(request_id, &accumulated, None));
            }
            Err(AiError::MidStream { message }) if !accumulated.is_empty() => {
                log::warn!(
                    "rewrite mid-stream cut off: window={} provider={} model={} partial_chars={} elapsed_ms={}",
                    stream_key,
                    provider.as_str(),
                    safe_requested_model,
                    accumulated.chars().count(),
                    elapsed_ms
                );
                let _ = on_event.send(cut_off_event(request_id, &accumulated, message));
            }
            Err(AiError::TimeoutOrNetwork { message }) if !accumulated.is_empty() => {
                log::warn!(
                    "rewrite network drop mid-stream: window={} provider={} model={} partial_chars={} elapsed_ms={}",
                    stream_key,
                    provider.as_str(),
                    safe_requested_model,
                    accumulated.chars().count(),
                    elapsed_ms
                );
                let _ = on_event.send(cut_off_event(request_id, &accumulated, message));
            }
            Err(err) => {
                log::warn!(
                    "rewrite error: window={} provider={} code={} model={} elapsed_ms={}",
                    stream_key,
                    provider.as_str(),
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

    inflight_guard.insert(window_id, (request_id, handle));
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
}
