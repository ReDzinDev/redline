use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::ai::models::replacement_for_retired_model;
use crate::ai::provider::{AiError, ProviderKind, ReasoningMode};
use crate::app_info::{
    CUSTOM_INSTRUCTION_MAX_CHARS, DEFAULT_HOTKEY, DEFAULT_LMSTUDIO_BASE_URL, DEFAULT_MODEL,
    DEFAULT_OLLAMA_BASE_URL,
};
use crate::storage::{JsonFileLoad, load_json_file, unreadable_file_error, write_atomic_json};

pub const SETTINGS_VERSION: u32 = 1;
pub const MAX_RECENT_CUSTOM_INSTRUCTIONS: usize = 5;
pub const MAX_DICTIONARY_WORDS: usize = 2_000;
pub const MAX_DICTIONARY_WORD_CHARS: usize = 64;
pub const MAX_DISABLED_LINT_RULES: usize = 500;
pub const MAX_LINT_RULE_CHARS: usize = 128;
const MAX_SETTINGS_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub hotkey: String,
    pub provider: String,
    pub model: String,
    pub custom_model_id: Option<String>,
    pub custom_model_reasoning: Option<ReasoningMode>,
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
    pub key_health: KeyHealth,
    /// The saved settings could not be read at startup, so these are defaults that must not
    /// replace them: `save_to_path` refuses.
    #[serde(skip)]
    pub file_unreadable: bool,
}

/// A key that has worked keeps being treated as "couldn't verify right now" on a persistent 401
/// until `KEY_REJECTED_AFTER_COUNT` such 401s, with no success between them, span at least
/// `KEY_REJECTED_AFTER_SECS`. OpenRouter's false 401 bursts for a valid key clear within ~90 s.
pub const KEY_REJECTED_AFTER_COUNT: u32 = 3;
pub const KEY_REJECTED_AFTER_SECS: u64 = 5 * 60;

/// What Redline has seen of the stored OpenRouter key; holds no part of the key itself.
/// Reset whenever the stored key is replaced or removed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyHealth {
    /// OpenRouter accepted the stored key at least once.
    pub worked: bool,
    /// Persistent 401s since the last success.
    pub unauthorized_count: u32,
    /// Unix seconds of the first of those 401s.
    pub first_unauthorized_at: Option<u64>,
}

impl KeyHealth {
    /// Records the outcome of a request made with the stored key and returns the result to
    /// report: a persistent 401 for a key that has worked becomes `AiError::KeyUnverified`
    /// unless the `KEY_REJECTED_AFTER_*` rule says the key is no longer accepted.
    pub fn record<T>(&mut self, result: Result<T, AiError>, now_secs: u64) -> Result<T, AiError> {
        match result {
            Ok(value) => {
                *self = Self {
                    worked: true,
                    ..Self::default()
                };
                Ok(value)
            }
            Err(AiError::Unauthorized { message }) if self.worked => {
                self.unauthorized_count = self.unauthorized_count.saturating_add(1);
                // A first 401 "in the future" (the clock went back) restarts the window.
                let first = match self.first_unauthorized_at {
                    Some(first) if first <= now_secs => first,
                    _ => *self.first_unauthorized_at.insert(now_secs),
                };
                if self.unauthorized_count >= KEY_REJECTED_AFTER_COUNT
                    && now_secs.saturating_sub(first) >= KEY_REJECTED_AFTER_SECS
                {
                    *self = Self::default();
                    Err(AiError::Unauthorized { message })
                } else {
                    Err(AiError::KeyUnverified { message })
                }
            }
            Err(err) => Err(err),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            hotkey: DEFAULT_HOTKEY.to_string(),
            provider: ProviderKind::OpenRouter.as_str().to_string(),
            model: DEFAULT_MODEL.to_string(),
            custom_model_id: None,
            custom_model_reasoning: None,
            provider_models: BTreeMap::new(),
            ollama_base_url: DEFAULT_OLLAMA_BASE_URL.to_string(),
            lmstudio_base_url: DEFAULT_LMSTUDIO_BASE_URL.to_string(),
            deny_data_collection: true,
            require_zdr: false,
            history_enabled: true,
            auto_run_action: None,
            dialect: "american".to_string(),
            theme: "system".to_string(),
            personal_dictionary: Vec::new(),
            disabled_lint_rules: Vec::new(),
            recent_custom_instructions: Vec::new(),
            welcome_completed: false,
            key_health: KeyHealth::default(),
            file_unreadable: false,
        }
    }
}

pub fn normalize_theme(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" => "light",
        "dark" => "dark",
        _ => "system",
    }
}

pub fn normalize_dialect(raw: &str) -> &'static str {
    // Accept the same aliases as `grammar::parse_dialect` so load-time normalization never
    // changes a dialect the grammar engine would have honored.
    match raw.trim().to_ascii_lowercase().as_str() {
        "british" | "gb" | "uk" => "british",
        "canadian" | "ca" => "canadian",
        "australian" | "au" => "australian",
        "indian" | "in" => "indian",
        _ => "american",
    }
}

pub fn sanitize_dictionary_word(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Word cannot be empty");
    }
    let char_count = trimmed.chars().count();
    if char_count > MAX_DICTIONARY_WORD_CHARS {
        return Err("Word is too long");
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Dictionary entries must be a single word");
    }
    if !trimmed.chars().any(char::is_alphabetic) {
        return Err("Dictionary word must include letters");
    }
    Ok(trimmed.to_string())
}

pub fn sanitize_lint_rule_name(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_LINT_RULE_CHARS {
        return Err("Invalid lint rule name");
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("Invalid lint rule name");
    }
    Ok(trimmed.to_string())
}

impl Settings {
    pub fn active_provider(&self) -> ProviderKind {
        ProviderKind::parse(&self.provider)
    }

    /// Returns the active model ID for the currently selected provider.
    pub fn active_model_id(&self) -> &str {
        self.model_for_provider(self.active_provider())
    }

    /// Returns the configured model ID for a specific provider (falling back to its default).
    pub fn model_for_provider(&self, provider: ProviderKind) -> &str {
        if provider == ProviderKind::OpenRouter {
            return self
                .custom_model_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&self.model);
        }
        self.provider_models
            .get(provider.as_str())
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| provider.default_model())
    }

    pub fn local_base_url(&self, provider: ProviderKind) -> &str {
        match provider {
            ProviderKind::Ollama => &self.ollama_base_url,
            ProviderKind::LmStudio => &self.lmstudio_base_url,
            _ => "",
        }
    }

    /// Remembers the last 5 distinct custom instructions (newest first), capped in length.
    pub fn push_recent_custom_instruction(&mut self, instruction: &str) {
        let trimmed: String = instruction
            .trim()
            .chars()
            .take(CUSTOM_INSTRUCTION_MAX_CHARS)
            .collect();
        if trimmed.is_empty() {
            return;
        }
        self.recent_custom_instructions
            .retain(|existing| !existing.eq_ignore_ascii_case(&trimmed));
        self.recent_custom_instructions.insert(0, trimmed);
        self.recent_custom_instructions
            .truncate(MAX_RECENT_CUSTOM_INSTRUCTIONS);
    }

    /// Adds a word to the personal dictionary. If it is saved with other capitals, the lowercase
    /// word replaces that entry: the grammar check accepts every spelling of a lowercase entry, but
    /// only the exact spelling of any other. Returns `Ok(false)` if the word is already accepted.
    pub fn add_dictionary_word(&mut self, raw: &str) -> Result<bool, &'static str> {
        let mut word = sanitize_dictionary_word(raw)?;
        let lowercase = word.to_lowercase();
        if self
            .personal_dictionary
            .iter()
            .any(|existing| *existing == word || *existing == lowercase)
        {
            return Ok(false);
        }
        let before = self.personal_dictionary.len();
        self.personal_dictionary
            .retain(|existing| existing.to_lowercase() != lowercase);
        if self.personal_dictionary.len() != before {
            word = lowercase;
        }
        if self.personal_dictionary.len() >= MAX_DICTIONARY_WORDS {
            return Err("Personal dictionary limit reached");
        }
        self.personal_dictionary.push(word);
        self.personal_dictionary
            .sort_by_key(|a| a.to_ascii_lowercase());
        Ok(true)
    }

    /// Removes a word from the personal dictionary (case-insensitive match).
    pub fn remove_dictionary_word(&mut self, word: &str) -> bool {
        let trimmed = word.trim();
        let before = self.personal_dictionary.len();
        self.personal_dictionary
            .retain(|existing| !existing.eq_ignore_ascii_case(trimmed));
        self.personal_dictionary.len() != before
    }

    /// Enables (`disabled = false`) or disables (`disabled = true`) a Harper lint rule persistently.
    pub fn set_lint_rule_disabled(
        &mut self,
        raw: &str,
        disabled: bool,
    ) -> Result<(), &'static str> {
        let rule = sanitize_lint_rule_name(raw)?;
        if disabled {
            if !self.disabled_lint_rules.iter().any(|r| r == &rule) {
                if self.disabled_lint_rules.len() >= MAX_DISABLED_LINT_RULES {
                    return Err("Disabled lint rules limit reached");
                }
                self.disabled_lint_rules.push(rule);
                self.disabled_lint_rules.sort();
            }
        } else {
            self.disabled_lint_rules.retain(|r| r != &rule);
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct LoadedSettings {
    pub settings: Settings,
    /// True if a corrupt settings file was renamed to `settings.bad.json`.
    pub recovered_from_corrupt: bool,
}

pub fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

/// Loads settings from `path`. Never crashes on corrupt JSON: renames the broken file
/// to `settings.bad.json` and returns defaults with `recovered_from_corrupt = true`. A file that
/// stays locked gives defaults with `file_unreadable = true`.
pub fn load_from_path(path: &Path) -> LoadedSettings {
    let mut parsed = match load_json_file::<Settings>(path, MAX_SETTINGS_FILE_BYTES, "settings") {
        JsonFileLoad::Loaded { value, .. } => value,
        JsonFileLoad::Missing { .. } => {
            return LoadedSettings {
                settings: Settings::default(),
                recovered_from_corrupt: false,
            };
        }
        JsonFileLoad::Corrupt => {
            return LoadedSettings {
                settings: Settings::default(),
                recovered_from_corrupt: true,
            };
        }
        JsonFileLoad::Unreadable => {
            return LoadedSettings {
                settings: Settings {
                    // There is a settings file, so this is no first launch.
                    welcome_completed: true,
                    // History may have been turned off.
                    history_enabled: false,
                    file_unreadable: true,
                    ..Settings::default()
                },
                recovered_from_corrupt: false,
            };
        }
    };

    if parsed.version < SETTINGS_VERSION {
        parsed.version = SETTINGS_VERSION;
    }
    if parsed.hotkey.trim().is_empty() {
        parsed.hotkey = DEFAULT_HOTKEY.to_string();
    }
    if parsed.model.trim().is_empty() {
        parsed.model = DEFAULT_MODEL.to_string();
    }
    parsed.provider = ProviderKind::parse(&parsed.provider).as_str().to_string();
    for (provider, model) in &mut parsed.provider_models {
        if let Some(new) =
            replacement_for_retired_model(ProviderKind::parse(provider), model.trim())
        {
            *model = new.to_string();
        }
    }
    parsed.dialect = normalize_dialect(&parsed.dialect).to_string();
    parsed.theme = normalize_theme(&parsed.theme).to_string();
    if parsed.ollama_base_url.trim().is_empty() {
        parsed.ollama_base_url = DEFAULT_OLLAMA_BASE_URL.to_string();
    }
    if parsed.lmstudio_base_url.trim().is_empty() {
        parsed.lmstudio_base_url = DEFAULT_LMSTUDIO_BASE_URL.to_string();
    }
    parsed
        .recent_custom_instructions
        .truncate(MAX_RECENT_CUSTOM_INSTRUCTIONS);
    for item in &mut parsed.recent_custom_instructions {
        *item = item.chars().take(CUSTOM_INSTRUCTION_MAX_CHARS).collect();
    }
    let mut clean_dict = Vec::new();
    for word in parsed.personal_dictionary {
        if let Ok(valid) = sanitize_dictionary_word(&word)
            && !clean_dict
                .iter()
                .any(|w: &String| w.eq_ignore_ascii_case(&valid))
        {
            clean_dict.push(valid);
            if clean_dict.len() >= MAX_DICTIONARY_WORDS {
                break;
            }
        }
    }
    clean_dict.sort_by_key(|a| a.to_ascii_lowercase());
    parsed.personal_dictionary = clean_dict;

    let mut clean_rules = Vec::new();
    for rule in parsed.disabled_lint_rules {
        if let Ok(valid) = sanitize_lint_rule_name(&rule)
            && !clean_rules.contains(&valid)
        {
            clean_rules.push(valid);
            if clean_rules.len() >= MAX_DISABLED_LINT_RULES {
                break;
            }
        }
    }
    clean_rules.sort();
    parsed.disabled_lint_rules = clean_rules;

    LoadedSettings {
        settings: parsed,
        recovered_from_corrupt: false,
    }
}

pub fn save_to_path(path: &Path, settings: &Settings) -> std::io::Result<()> {
    if settings.file_unreadable {
        return Err(unreadable_file_error());
    }
    let serialized = serde_json::to_string_pretty(settings)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    write_atomic_json(path, &serialized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::test_util::temp_dir;
    use std::fs;

    #[test]
    fn missing_file_returns_defaults() {
        let dir = temp_dir("missing");
        let loaded = load_from_path(&settings_path(&dir));
        assert!(!loaded.recovered_from_corrupt);
        assert_eq!(loaded.settings, Settings::default());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = temp_dir("roundtrip");
        let path = settings_path(&dir);
        let original = Settings {
            provider: "openai".to_string(),
            model: "openai/gpt-6-luna".to_string(),
            provider_models: BTreeMap::from([("openai".to_string(), "gpt-6-luna".to_string())]),
            deny_data_collection: false,
            dialect: "british".to_string(),
            theme: "dark".to_string(),
            personal_dictionary: vec!["Redline".to_string(), "Tauri".to_string()],
            disabled_lint_rules: vec!["OxfordComma".to_string()],
            key_health: KeyHealth {
                worked: true,
                unauthorized_count: 1,
                first_unauthorized_at: Some(1_700_000_000),
            },
            ..Settings::default()
        };
        save_to_path(&path, &original).expect("save settings");
        let loaded = load_from_path(&path);
        assert!(!loaded.recovered_from_corrupt);
        assert_eq!(loaded.settings, original);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_older_version_and_fills_missing_fields() {
        let dir = temp_dir("migrate");
        let path = settings_path(&dir);
        fs::write(&path, r#"{"version": 0, "model": "qwen/qwen3.7-flash"}"#).expect("write");
        let loaded = load_from_path(&path);
        assert!(!loaded.recovered_from_corrupt);
        assert_eq!(loaded.settings.version, SETTINGS_VERSION);
        assert_eq!(loaded.settings.provider, "openrouter");
        assert_eq!(loaded.settings.model, "qwen/qwen3.7-flash");
        assert_eq!(loaded.settings.hotkey, DEFAULT_HOTKEY);
        assert_eq!(loaded.settings.theme, "system");
        assert!(loaded.settings.deny_data_collection);
        assert!(loaded.settings.personal_dictionary.is_empty());
        assert!(loaded.settings.disabled_lint_rules.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replaces_retired_models_and_keeps_every_other_choice() {
        let dir = temp_dir("retired-models");
        let path = settings_path(&dir);
        for (provider, saved, expected) in [
            ("openai", "gpt-4.1-mini", "gpt-6-luna"),
            ("openai", "gpt-4.1-nano", "gpt-6-luna"),
            ("openai", "gpt-4o-mini", "gpt-6-luna"),
            ("openai", "gpt-6.1-terra", "gpt-6.1-terra"),
            ("openai", "gpt-4.1-nano-2025-04-14", "gpt-6-luna"),
            ("anthropic", "claude-sonnet-4-5", "claude-sonnet-5-5"),
            (
                "anthropic",
                "claude-sonnet-4-5-20250929",
                "claude-sonnet-5-5",
            ),
            ("anthropic", "claude-haiku-4-5", "claude-haiku-4-5"),
            ("gemini", "gemini-2.5-flash", "gemini-3.5-flash-lite"),
            ("gemini", "gemini-2.5-flash-lite", "gemini-2.5-flash-lite"),
            ("ollama", "gpt-4o-mini", "gpt-4o-mini"),
        ] {
            let saved_settings = Settings {
                provider: provider.to_string(),
                provider_models: BTreeMap::from([(provider.to_string(), saved.to_string())]),
                ..Settings::default()
            };
            save_to_path(&path, &saved_settings).expect("save settings");
            let loaded = load_from_path(&path).settings;
            assert_eq!(loaded.active_model_id(), expected, "{provider}: {saved}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_defaults_apply_only_where_no_model_is_saved() {
        let dir = temp_dir("new-defaults");
        let path = settings_path(&dir);
        for (provider, saved, expected) in [
            ("anthropic", None, "claude-haiku-5-5"),
            ("gemini", None, "gemini-3.5-flash-lite"),
            ("anthropic", Some("claude-haiku-4-5"), "claude-haiku-4-5"),
            (
                "gemini",
                Some("gemini-2.5-flash-lite"),
                "gemini-2.5-flash-lite",
            ),
        ] {
            let saved_settings = Settings {
                provider: provider.to_string(),
                provider_models: saved
                    .map(|model| (provider.to_string(), model.to_string()))
                    .into_iter()
                    .collect(),
                ..Settings::default()
            };
            save_to_path(&path, &saved_settings).expect("save settings");
            let loaded = load_from_path(&path).settings;
            assert_eq!(loaded.active_model_id(), expected, "{provider}: {saved:?}");
            assert_eq!(loaded.provider_models, saved_settings.provider_models);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_renames_to_bad_and_falls_back() {
        let dir = temp_dir("corrupt");
        let path = settings_path(&dir);
        fs::write(&path, "{not valid json!!!").expect("write");
        let loaded = load_from_path(&path);
        assert!(loaded.recovered_from_corrupt);
        assert_eq!(loaded.settings, Settings::default());
        assert!(!path.exists());
        assert!(dir.join("settings.bad.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_settings_file_locked_during_startup_is_never_overwritten() {
        let dir = temp_dir("locked");
        let path = settings_path(&dir);
        let saved = Settings {
            theme: "dark".to_string(),
            personal_dictionary: vec!["Tauri".to_string()],
            welcome_completed: true,
            ..Settings::default()
        };
        save_to_path(&path, &saved).expect("save settings");

        let lock = crate::storage::test_util::lock_file(&path);
        let session = load_from_path(&path).settings;
        drop(lock);
        assert!(session.file_unreadable && session.welcome_completed && !session.history_enabled);
        assert!(save_to_path(&path, &session).is_err());

        assert_eq!(load_from_path(&path).settings, saved);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn key_health_restarts_the_401_window_when_the_clock_goes_back() {
        let mut health = KeyHealth {
            worked: true,
            ..KeyHealth::default()
        };
        let mut code_at =
            |now| health.record(Err::<(), _>(AiError::Unauthorized { message: None }), now);
        // A 401 recorded while the clock was far ahead, then the clock is corrected.
        assert_eq!(
            code_at(4_000_000_000).unwrap_err().code(),
            "ai_key_unverified"
        );
        let now = 1_800_000_000;
        assert_eq!(code_at(now).unwrap_err().code(), "ai_key_unverified");
        assert_eq!(code_at(now + 60).unwrap_err().code(), "ai_key_unverified");
        assert_eq!(
            code_at(now + KEY_REJECTED_AFTER_SECS).unwrap_err().code(),
            "ai_unauthorized"
        );
    }

    #[test]
    fn remembers_last_five_custom_instructions_deduplicated() {
        let mut s = Settings::default();
        for i in 1..=7 {
            s.push_recent_custom_instruction(&format!("Prompt {i}"));
        }
        assert_eq!(
            s.recent_custom_instructions,
            vec!["Prompt 7", "Prompt 6", "Prompt 5", "Prompt 4", "Prompt 3"]
        );
        s.push_recent_custom_instruction("prompt 4");
        assert_eq!(
            s.recent_custom_instructions,
            vec!["prompt 4", "Prompt 7", "Prompt 6", "Prompt 5", "Prompt 3"]
        );
    }

    #[test]
    fn adding_a_word_saved_with_other_capitals_makes_every_spelling_accepted() {
        let mut s = Settings::default();
        assert_eq!(s.add_dictionary_word("Redlinexyz"), Ok(true));
        assert_eq!(s.add_dictionary_word("REDLINEXYZ"), Ok(true));
        // One entry left, in lowercase.
        assert_eq!(s.personal_dictionary, vec!["redlinexyz"]);
        assert_eq!(s.add_dictionary_word("Redlinexyz"), Ok(false));

        let engine =
            crate::grammar::GrammarEngine::new("american", s.personal_dictionary, Vec::new());
        for word in ["redlinexyz", "Redlinexyz", "REDLINEXYZ"] {
            let lints = engine.lint(&format!("We ship {word} on Windows."), 1).lints;
            assert!(!lints.iter().any(|lint| lint.flagged == word), "{word}");
        }
    }

    #[test]
    fn personal_dictionary_and_rule_toggles_validate_and_deduplicate() {
        let mut s = Settings::default();
        assert_eq!(s.add_dictionary_word("Tauri"), Ok(true));
        assert_eq!(s.add_dictionary_word("Tauri"), Ok(false));
        assert_eq!(s.add_dictionary_word("OpenRouter"), Ok(true));
        assert!(s.add_dictionary_word("two words").is_err());
        assert!(s.add_dictionary_word("12345").is_err());
        assert_eq!(s.personal_dictionary, vec!["OpenRouter", "Tauri"]);

        assert!(s.remove_dictionary_word("TAURI"));
        assert_eq!(s.personal_dictionary, vec!["OpenRouter"]);

        s.set_lint_rule_disabled("OxfordComma", true)
            .expect("disable");
        s.set_lint_rule_disabled("OxfordComma", true)
            .expect("idempotent");
        assert_eq!(s.disabled_lint_rules, vec!["OxfordComma"]);
        assert!(s.set_lint_rule_disabled("bad rule!", true).is_err());
        s.set_lint_rule_disabled("OxfordComma", false)
            .expect("enable");
        assert!(s.disabled_lint_rules.is_empty());
    }
}
