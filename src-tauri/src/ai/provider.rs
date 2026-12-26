use std::future::Future;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ai::prompts::sanitize_output_text;
use crate::app_info::{
    DEFAULT_MODEL, KEYRING_ANTHROPIC_USER, KEYRING_GEMINI_USER, KEYRING_OPENAI_USER,
    KEYRING_OPENROUTER_USER, sanitize_log_value,
};

const MAX_PROVIDER_MESSAGE_CHARS: usize = 256;

/// Supported LLM backends. OpenRouter stays the default; direct and local loopback providers
/// share `ChatClient` and Redline's prompt/postprocessing pipeline.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    #[default]
    OpenRouter,
    OpenAi,
    Anthropic,
    Gemini,
    Ollama,
    LmStudio,
}

impl ProviderKind {
    pub const ALL: [Self; 6] = [
        Self::OpenRouter,
        Self::OpenAi,
        Self::Anthropic,
        Self::Gemini,
        Self::Ollama,
        Self::LmStudio,
    ];

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "openai" => Self::OpenAi,
            "anthropic" => Self::Anthropic,
            "gemini" => Self::Gemini,
            "ollama" => Self::Ollama,
            "lmstudio" => Self::LmStudio,
            _ => Self::OpenRouter,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::Ollama => "ollama",
            Self::LmStudio => "lmstudio",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::OpenAi => "OpenAI",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Google Gemini",
            Self::Ollama => "Ollama (Local)",
            Self::LmStudio => "LM Studio (Local)",
        }
    }

    pub fn is_local(self) -> bool {
        matches!(self, Self::Ollama | Self::LmStudio)
    }

    pub fn requires_api_key(self) -> bool {
        !self.is_local()
    }

    pub fn keyring_user(self) -> Option<&'static str> {
        match self {
            Self::OpenRouter => Some(KEYRING_OPENROUTER_USER),
            Self::OpenAi => Some(KEYRING_OPENAI_USER),
            Self::Anthropic => Some(KEYRING_ANTHROPIC_USER),
            Self::Gemini => Some(KEYRING_GEMINI_USER),
            Self::Ollama | Self::LmStudio => None,
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::OpenRouter => DEFAULT_MODEL,
            Self::OpenAi => "gpt-6-luna",
            Self::Anthropic => "claude-haiku-5-5",
            Self::Gemini => "gemini-3.5-flash-lite",
            Self::Ollama => "llama3.2",
            Self::LmStudio => "local-model",
        }
    }
}

/// Controls how reasoning is disabled (or minimized when mandatory). The JSON below is OpenRouter's;
/// `ChatClient::build_request_body` has the direct OpenAI and Anthropic spellings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "effort", rename_all = "snake_case")]
pub enum ReasoningMode {
    /// Model has no `reasoning` catalog entry — omit the field completely.
    Omit,
    /// `supported_efforts` includes `"none"` — send `{ "effort": "none" }`.
    EffortNone,
    /// Reasoning is optional and not mandatory — send `{ "enabled": false }`.
    Disabled,
    /// Direct Claude Sonnet 5.5 only — its way to skip up-front thinking.
    BetweenTools,
    /// Reasoning is mandatory — send `{ "effort": "<lowest>" }`.
    LowestEffort(String),
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub user: String,
    pub max_tokens: u32,
    pub reasoning: ReasoningMode,
}

#[derive(Debug, Clone)]
pub struct Completion {
    pub text: String,
    pub model_used: String,
    pub cost_usd: Option<f64>,
    pub finish_reason: String,
    /// True only when the SSE stream ended with `[DONE]` AND `finish_reason == "stop"`.
    pub complete: bool,
    pub reasoning_tokens: Option<u64>,
}

/// Single streaming provider trait; returns an explicitly `Send` future so it can be spawned
/// on the Tauri async runtime without `dyn` or boxing.
pub trait Provider {
    fn stream(
        &self,
        req: ChatRequest,
        on_delta: impl FnMut(&str) + Send,
    ) -> impl Future<Output = Result<Completion, AiError>> + Send;
}

#[derive(Debug, Error)]
pub enum AiError {
    #[error("no OpenRouter API key configured")]
    NoKey,
    #[error("bad request (400)")]
    BadRequest { message: Option<String> },
    #[error("unauthorized (401)")]
    Unauthorized { message: Option<String> },
    /// A persistent 401 for a key that has worked before; see `settings::KeyHealth`.
    #[error("key could not be verified right now (401 for a key that worked before)")]
    KeyUnverified { message: Option<String> },
    #[error("out of credits or key limit reached (402)")]
    PaymentRequired { message: Option<String> },
    #[error("request blocked (403)")]
    Forbidden { message: Option<String> },
    #[error("no matching provider or unavailable (404/503)")]
    NoProvider { message: Option<String> },
    #[error("rate limited (429)")]
    RateLimited {
        retry_after_secs: Option<u64>,
        message: Option<String>,
    },
    #[error("model unavailable (502)")]
    BadGateway { message: Option<String> },
    #[error("network error or request timed out")]
    TimeoutOrNetwork { message: Option<String> },
    #[error("stream interrupted by provider error")]
    MidStream { message: Option<String> },
    #[error("result was cut off before completion")]
    CutOff { cost_usd: Option<f64> },
    #[error("model returned an empty result")]
    EmptyResult,
    #[error("unexpected provider error (HTTP {status})")]
    Unexpected {
        status: u16,
        message: Option<String>,
    },
}

impl AiError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoKey => "ai_no_key",
            Self::BadRequest { .. } => "ai_bad_request",
            Self::Unauthorized { .. } => "ai_unauthorized",
            Self::KeyUnverified { .. } => "ai_key_unverified",
            Self::PaymentRequired { .. } => "ai_payment_required",
            Self::Forbidden { .. } => "ai_forbidden",
            Self::NoProvider { .. } => "ai_no_provider",
            Self::RateLimited { .. } => "ai_rate_limited",
            Self::BadGateway { .. } => "ai_bad_gateway",
            Self::TimeoutOrNetwork { .. } => "ai_network",
            Self::MidStream { .. } => "ai_mid_stream",
            Self::CutOff { .. } => "ai_cut_off",
            Self::EmptyResult => "ai_empty",
            Self::Unexpected { .. } => "ai_unexpected",
        }
    }

    pub fn provider_message(&self) -> Option<&str> {
        match self {
            Self::BadRequest { message }
            | Self::Unauthorized { message }
            | Self::KeyUnverified { message }
            | Self::PaymentRequired { message }
            | Self::Forbidden { message }
            | Self::NoProvider { message }
            | Self::RateLimited { message, .. }
            | Self::BadGateway { message }
            | Self::TimeoutOrNetwork { message }
            | Self::MidStream { message }
            | Self::Unexpected { message, .. } => message.as_deref(),
            Self::NoKey | Self::CutOff { .. } | Self::EmptyResult => None,
        }
    }

    pub fn retry_after_secs(&self) -> Option<u64> {
        match self {
            Self::RateLimited {
                retry_after_secs, ..
            } => *retry_after_secs,
            _ => None,
        }
    }
}

/// Cleans a provider error message for the UI: each run of line breaks and tabs becomes one
/// space, the characters `sanitize_output_text` strips (controls, BiDi, invisible tags) are
/// removed, and the result is capped at `MAX_PROVIDER_MESSAGE_CHARS` characters.
pub fn sanitize_provider_message(raw: &str) -> String {
    let mut spaced = String::with_capacity(raw.len());
    let mut after_break = false;
    for ch in raw.chars() {
        let is_break = matches!(
            ch,
            '\n' | '\r' | '\t' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if !is_break {
            spaced.push(ch);
        } else if !after_break {
            spaced.push(' ');
        }
        after_break = is_break;
    }
    sanitize_log_value(&sanitize_output_text(&spaced), MAX_PROVIDER_MESSAGE_CHARS)
}

/// Extracts a provider's human-readable error message from a JSON response body, if present,
/// cleaned with `sanitize_provider_message` like mid-stream error messages.
pub fn extract_provider_message(body: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let root = parsed
        .as_array()
        .and_then(|arr| arr.first())
        .unwrap_or(&parsed);
    let msg = root
        .get("error")
        .and_then(|e| e.get("message").and_then(serde_json::Value::as_str))
        .or_else(|| root.get("message").and_then(serde_json::Value::as_str))
        .map(sanitize_provider_message)
        .filter(|s| !s.is_empty())?;
    Some(msg)
}

/// Maps an HTTP status code, response body, and optional `Retry-After` header into a typed `AiError`.
pub fn map_http_error(status: u16, body: &str, retry_after_header: Option<&str>) -> AiError {
    let message = extract_provider_message(body);
    match status {
        400 => AiError::BadRequest { message },
        401 => AiError::Unauthorized { message },
        402 => AiError::PaymentRequired { message },
        403 => AiError::Forbidden { message },
        404 | 503 => AiError::NoProvider { message },
        408 => AiError::TimeoutOrNetwork { message },
        429 => {
            let retry_after_secs = retry_after_header
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|&secs| secs > 0);
            AiError::RateLimited {
                retry_after_secs,
                message,
            }
        }
        502 => AiError::BadGateway { message },
        _ => AiError::Unexpected { status, message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_standard_openrouter_error_statuses() {
        let err = map_http_error(400, r#"{"error":{"message":"Invalid model ID"}}"#, None);
        assert_eq!(err.code(), "ai_bad_request");
        assert_eq!(err.provider_message(), Some("Invalid model ID"));

        let err = map_http_error(401, r#"{"error":{"message":"No auth credentials"}}"#, None);
        assert_eq!(err.code(), "ai_unauthorized");

        let err = map_http_error(402, r#"{"error":{"message":"Insufficient credits"}}"#, None);
        assert_eq!(err.code(), "ai_payment_required");
        assert_eq!(err.provider_message(), Some("Insufficient credits"));

        let err = map_http_error(403, r#"{"error":{"message":"Moderation blocked"}}"#, None);
        assert_eq!(err.code(), "ai_forbidden");

        let err = map_http_error(404, r#"{"error":{"message":"No endpoints found"}}"#, None);
        assert_eq!(err.code(), "ai_no_provider");

        let err = map_http_error(503, "", None);
        assert_eq!(err.code(), "ai_no_provider");

        let err = map_http_error(408, "", None);
        assert_eq!(err.code(), "ai_network");

        let err = map_http_error(502, "", None);
        assert_eq!(err.code(), "ai_bad_gateway");
    }

    #[test]
    fn provider_message_is_stripped_of_control_and_bidi_characters_and_capped() {
        let err = map_http_error(
            400,
            r#"{"error":{"message":" a\u202eb\nc\u001b[31m "}}"#,
            None,
        );
        assert_eq!(err.provider_message(), Some("ab c[31m"));

        let long = format!(r#"{{"error":{{"message":"{}"}}}}"#, "x".repeat(5000));
        let err = map_http_error(500, &long, None);
        assert_eq!(err.provider_message().map(str::len), Some(256));

        // The cap counts characters, not bytes.
        let long = format!(r#"{{"error":{{"message":"{}"}}}}"#, "é".repeat(5000));
        let err = map_http_error(500, &long, None);
        assert_eq!(err.provider_message().map(|m| m.chars().count()), Some(256));

        let err = map_http_error(400, r#"{"error":{"message":"\u0007\u202e"}}"#, None);
        assert_eq!(err.provider_message(), None);
    }

    #[test]
    fn provider_message_keeps_word_boundaries_and_drops_tag_characters() {
        assert_eq!(
            sanitize_provider_message("Invalid\r\n\r\nmodel\nID\u{2028}given"),
            "Invalid model ID given"
        );
        assert_eq!(
            sanitize_provider_message("\nBad\u{E0068}\u{E0069} key\n"),
            "Bad key"
        );
        assert_eq!(
            sanitize_provider_message("Rate\tlimit\t\r\n\texceeded"),
            "Rate limit exceeded"
        );
    }

    #[test]
    fn maps_429_with_and_without_retry_after() {
        let with_header = map_http_error(
            429,
            r#"{"error":{"message":"Too many requests"}}"#,
            Some("12"),
        );
        assert_eq!(with_header.code(), "ai_rate_limited");
        assert_eq!(with_header.retry_after_secs(), Some(12));
        assert_eq!(with_header.provider_message(), Some("Too many requests"));

        let without_header = map_http_error(429, "{}", None);
        assert_eq!(without_header.code(), "ai_rate_limited");
        assert_eq!(without_header.retry_after_secs(), None);

        let non_numeric = map_http_error(429, "{}", Some("Wed, 21 Oct 2026 07:28:00 GMT"));
        assert_eq!(non_numeric.retry_after_secs(), None);
    }
}
