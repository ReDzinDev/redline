use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ai::prompts::{Action, Tone};
use crate::ai::provider::{AiError, ReasoningMode};
use crate::app_info::CUSTOM_INSTRUCTION_MAX_CHARS;
use crate::settings::Settings;

/// Current high-level app status returned to the UI.
/// Never contains any API key itself — only readiness flags.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatusDto {
    /// True when the active provider has a stored API key (or is a local loopback provider).
    pub has_api_key: bool,
    pub active_provider: String,
    pub provider_key_status: BTreeMap<String, bool>,
    pub hotkey: String,
    pub hotkey_conflict: Option<String>,
    pub hotkey_paused: bool,
    pub settings_recovered: bool,
    /// The settings file could not be read at startup: defaults are in use and nothing is saved.
    pub settings_unreadable: bool,
    pub history_recovered: bool,
    pub welcome_completed: bool,
    pub autostart_enabled: bool,
    pub app_version: String,
}

/// Settings snapshot exposed to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsDto {
    pub hotkey: String,
    pub provider: String,
    pub model: String,
    pub custom_model_id: Option<String>,
    pub provider_models: BTreeMap<String, String>,
    pub ollama_base_url: String,
    pub lmstudio_base_url: String,
    pub deny_data_collection: bool,
    pub require_zdr: bool,
    pub history_enabled: bool,
    pub auto_run_action: Option<String>,
    pub dialect: String,
    pub theme: String,
    pub personal_dictionary: Vec<String>,
    pub disabled_lint_rules: Vec<String>,
    pub recent_custom_instructions: Vec<String>,
    pub welcome_completed: bool,
}

impl From<&Settings> for SettingsDto {
    fn from(s: &Settings) -> Self {
        Self {
            hotkey: s.hotkey.clone(),
            provider: s.provider.clone(),
            model: s.model.clone(),
            custom_model_id: s.custom_model_id.clone(),
            provider_models: s.provider_models.clone(),
            ollama_base_url: s.ollama_base_url.clone(),
            lmstudio_base_url: s.lmstudio_base_url.clone(),
            deny_data_collection: s.deny_data_collection,
            require_zdr: s.require_zdr,
            history_enabled: s.history_enabled,
            auto_run_action: s.auto_run_action.clone(),
            dialect: s.dialect.clone(),
            theme: s.theme.clone(),
            personal_dictionary: s.personal_dictionary.clone(),
            disabled_lint_rules: s.disabled_lint_rules.clone(),
            recent_custom_instructions: s.recent_custom_instructions.clone(),
            welcome_completed: s.welcome_completed,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOptionDto {
    pub id: String,
    pub label: String,
    pub input_cost_per_million: f64,
    pub output_cost_per_million: f64,
    pub note: String,
    pub reasoning: ReasoningMode,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyTestResultDto {
    pub label: Option<String>,
    /// `None` means no limit is set on this key (not account balance).
    pub limit_remaining: Option<f64>,
    pub usage_daily: Option<f64>,
    pub usage_weekly: Option<f64>,
    pub usage_monthly: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsagePeriodDto {
    pub requests: u64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSummaryDto {
    pub today: UsagePeriodDto,
    pub last_7_days: UsagePeriodDto,
    pub last_30_days: UsagePeriodDto,
    pub recovered_from_corrupt: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckDto {
    pub available: bool,
    pub current_version: String,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub pub_date: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum UpdateDownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started { total_bytes: Option<u64> },
    #[serde(rename_all = "camelCase")]
    Progress {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Finished,
}

/// Sanitized non-text diagnostics payload for bug reports ("Copy diagnostics" in About).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsSummaryDto {
    pub app_version: String,
    pub os: String,
    pub arch: String,
    pub active_provider: String,
    pub active_model: String,
    pub dialect: String,
    pub theme: String,
    pub hotkey: String,
    pub hotkey_paused: bool,
    pub hotkey_conflict: Option<String>,
    pub autostart_enabled: bool,
    pub has_api_key: bool,
    pub dictionary_word_count: usize,
    pub disabled_rule_count: usize,
    pub history_enabled: bool,
    pub settings_recovered: bool,
    pub history_recovered: bool,
}

/// Structured error returned from Rust commands to the UI.
/// User-facing prose lives in `src/lib/messages.ts`; Rust supplies only the code and details.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiErrorDto {
    pub code: String,
    pub detail: Option<String>,
    pub retry_after_secs: Option<u64>,
}

impl ApiErrorDto {
    pub fn new(code: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            code: code.into(),
            detail,
            retry_after_secs: None,
        }
    }
}

impl From<AiError> for ApiErrorDto {
    fn from(err: AiError) -> Self {
        Self {
            code: err.code().to_string(),
            detail: err.provider_message().map(ToOwned::to_owned),
            retry_after_secs: err.retry_after_secs(),
        }
    }
}

/// Events emitted from Rust to the inline popup window (`popup:session`).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum PopupSessionEvent {
    #[serde(rename_all = "camelCase")]
    Capturing { session_id: u64, source_app: String },
    #[serde(rename_all = "camelCase")]
    Ready {
        session_id: u64,
        source_app: String,
        text: String,
        recent_custom_instructions: Vec<String>,
        auto_run_action: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        session_id: u64,
        source_app: String,
        error_code: String,
    },
}

/// Action invocation payload sent from the UI to `rewrite_text`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRequestDto {
    pub kind: String,
    pub tone: Option<String>,
    pub custom_instruction: Option<String>,
}

impl ActionRequestDto {
    pub fn into_action(self) -> Result<Action, ApiErrorDto> {
        match self.kind.as_str() {
            "improve" => Ok(Action::Improve),
            "fix_grammar" => Ok(Action::FixGrammar),
            "shorten" => Ok(Action::Shorten),
            "make_clearer" => Ok(Action::MakeClearer),
            "change_tone" => {
                let tone = match self.tone.as_deref() {
                    Some("professional") => Tone::Professional,
                    Some("friendly") => Tone::Friendly,
                    Some("casual") => Tone::Casual,
                    Some("confident") => Tone::Confident,
                    _ => {
                        return Err(ApiErrorDto::new(
                            "invalid_action",
                            Some("Invalid tone".to_string()),
                        ));
                    }
                };
                Ok(Action::ChangeTone(tone))
            }
            "custom" => {
                let instruction = self
                    .custom_instruction
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        ApiErrorDto::new(
                            "invalid_action",
                            Some("Custom instruction cannot be empty".to_string()),
                        )
                    })?;
                if instruction.chars().count() > CUSTOM_INSTRUCTION_MAX_CHARS {
                    return Err(ApiErrorDto::new(
                        "invalid_action",
                        Some("Custom instruction is too long".to_string()),
                    ));
                }
                Ok(Action::Custom(instruction.to_string()))
            }
            _ => Err(ApiErrorDto::new("invalid_action", None)),
        }
    }
}

/// Streaming events sent over a Tauri `Channel` during `rewrite_text`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum RewriteStreamEvent {
    #[serde(rename_all = "camelCase")]
    Delta { request_id: u64, text: String },
    #[serde(rename_all = "camelCase")]
    Complete {
        request_id: u64,
        text: String,
        model_used: String,
        cost_usd: Option<f64>,
        elapsed_ms: u64,
        unchanged: bool,
    },
    #[serde(rename_all = "camelCase")]
    CutOff {
        request_id: u64,
        partial_text: String,
        detail: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Error { request_id: u64, error: ApiErrorDto },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptHistoryMetaDto {
    pub action: String,
    pub model: String,
    pub cost_usd: Option<f64>,
    pub original: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptResultDto {
    pub outcome: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingEditorDraft {
    pub text: String,
    pub source_app: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionDto {
    pub label: String,
    pub replacement: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LintDto {
    pub id: String,
    /// UTF-16 start offset into the LF-normalized text.
    pub start: usize,
    /// UTF-16 end offset into the LF-normalized text.
    pub end: usize,
    pub flagged: String,
    /// `"spelling" | "grammar" | "style"` for distinct underline styles.
    pub category: String,
    pub kind: String,
    /// Harper rule identifier (e.g. `"SpellCheck"`, `"OxfordComma"`), when known.
    pub rule_name: Option<String>,
    pub message: String,
    pub suggestions: Vec<SuggestionDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LintResponseDto {
    pub request_id: u64,
    pub english: bool,
    pub lints: Vec<LintDto>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: &str, tone: Option<&str>, custom: Option<&str>) -> ActionRequestDto {
        ActionRequestDto {
            kind: kind.to_string(),
            tone: tone.map(ToOwned::to_owned),
            custom_instruction: custom.map(ToOwned::to_owned),
        }
    }

    #[test]
    fn action_request_maps_kinds_tones_and_custom_instruction_limits() {
        let cases = [
            ("improve", Action::Improve),
            ("fix_grammar", Action::FixGrammar),
            ("shorten", Action::Shorten),
            ("make_clearer", Action::MakeClearer),
        ];
        for (kind, expected) in cases {
            assert_eq!(
                request(kind, None, None).into_action().expect(kind),
                expected
            );
        }
        for (tone, expected) in [
            ("professional", Tone::Professional),
            ("friendly", Tone::Friendly),
            ("casual", Tone::Casual),
            ("confident", Tone::Confident),
        ] {
            assert_eq!(
                request("change_tone", Some(tone), None)
                    .into_action()
                    .expect(tone),
                Action::ChangeTone(expected)
            );
        }
        assert_eq!(
            request("change_tone", Some("sarcastic"), None)
                .into_action()
                .expect_err("unknown tone")
                .code,
            "invalid_action"
        );
        assert_eq!(
            request("custom", None, Some("  Translate to French  "))
                .into_action()
                .expect("custom"),
            Action::Custom("Translate to French".to_string())
        );
        assert_eq!(
            request("custom", None, Some("   "))
                .into_action()
                .expect_err("blank custom instruction")
                .code,
            "invalid_action"
        );
        let too_long = "a".repeat(CUSTOM_INSTRUCTION_MAX_CHARS + 1);
        assert_eq!(
            request("custom", None, Some(&too_long))
                .into_action()
                .expect_err("overlong custom instruction")
                .code,
            "invalid_action"
        );
        assert_eq!(
            request("unknown", None, None)
                .into_action()
                .expect_err("unknown kind")
                .code,
            "invalid_action"
        );
    }
}
