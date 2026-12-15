use std::cmp::Reverse;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use harper_core::language_detection::is_doc_likely_english;
use harper_core::linting::{Lint, LintGroup, LintKind, Suggestion};
use harper_core::spell::{
    Dictionary, FstDictionary, MergedDictionary, MutableDictionary, suggest_correct_spelling,
};
use harper_core::{Dialect, DictWordMetadata, Document, LintContext, Span, TokenKind};

use crate::ai::prompts::normalize_line_endings;
use crate::dto::{LintDto, LintResponseDto, SuggestionDto};

struct GrammarConfig {
    dialect: Dialect,
    personal_dictionary: Vec<String>,
    disabled_rules: Vec<String>,
    revision: u64,
}

struct LinterState {
    revision: u64,
    curated_dict: Arc<FstDictionary>,
    merged_dict: Arc<MergedDictionary>,
    group: LintGroup,
}

/// Upstream `harper-core 3.2.0` rules that execute unguarded `eprintln!`/`println!` printing
/// verbatim user text clauses to stdout/stderr. Disabled to preserve Redline's zero-user-text
/// diagnostic guarantee.
const NOISY_STDIO_HARPER_RULES: &[&str] = &[
    "SeemsLikeAdjective",
    "ExpandIme",
    "ChickenAndEgg",
    "LookingForwardTo",
];

fn build_merged_dictionary(
    curated: &Arc<FstDictionary>,
    personal_words: &[String],
) -> Arc<MergedDictionary> {
    let mut merged = MergedDictionary::new();
    merged.add_dictionary(Arc::clone(curated) as Arc<dyn Dictionary>);
    if !personal_words.is_empty() {
        let mut personal = MutableDictionary::new();
        for word in personal_words {
            let trimmed = word.trim();
            if !trimmed.is_empty() {
                personal.append_word_str(trimmed, DictWordMetadata::default());
            }
        }
        merged.add_dictionary(Arc::new(personal) as Arc<dyn Dictionary>);
    }
    Arc::new(merged)
}

fn build_curated_lint_group(
    dict: Arc<MergedDictionary>,
    dialect: Dialect,
    disabled_rules: &[String],
) -> LintGroup {
    let mut group = LintGroup::new_curated(dict, dialect);
    for &rule in NOISY_STDIO_HARPER_RULES {
        group.config.set_rule_enabled(rule, false);
    }
    for rule in disabled_rules {
        group.config.set_rule_enabled(rule, false);
    }
    group
}

/// Manages a lazily built Harper `LintGroup` behind a `Mutex`.
/// Rebuilds cleanly when dialect, personal dictionary, or disabled rules change while reusing the
/// curated `FstDictionary`.
pub struct GrammarEngine {
    inner: Mutex<Option<LinterState>>,
    config: Mutex<GrammarConfig>,
}

impl GrammarEngine {
    pub fn new(
        initial_dialect: &str,
        personal_dictionary: Vec<String>,
        disabled_rules: Vec<String>,
    ) -> Self {
        Self {
            inner: Mutex::new(None),
            config: Mutex::new(GrammarConfig {
                dialect: parse_dialect(initial_dialect),
                personal_dictionary,
                disabled_rules,
                revision: 1,
            }),
        }
    }

    pub fn set_dialect(&self, dialect_name: &str) {
        let next = parse_dialect(dialect_name);
        let mut cfg = self
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cfg.dialect != next {
            cfg.dialect = next;
            cfg.revision = cfg.revision.saturating_add(1);
            log::info!("scheduled Harper rebuild for dialect={dialect_name}");
        }
    }

    pub fn set_personal_dictionary(&self, words: Vec<String>) {
        let mut cfg = self
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cfg.personal_dictionary != words {
            cfg.personal_dictionary = words;
            cfg.revision = cfg.revision.saturating_add(1);
            log::info!(
                "scheduled Harper rebuild for personal dictionary (words={})",
                cfg.personal_dictionary.len()
            );
        }
    }

    pub fn set_disabled_rules(&self, rules: Vec<String>) {
        let mut cfg = self
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cfg.disabled_rules != rules {
            cfg.disabled_rules = rules;
            cfg.revision = cfg.revision.saturating_add(1);
            log::info!(
                "scheduled Harper rebuild for disabled rules (count={})",
                cfg.disabled_rules.len()
            );
        }
    }

    pub fn lint(&self, raw_text: &str, request_id: u64) -> LintResponseDto {
        let started = Instant::now();
        let (normalized, _) = normalize_line_endings(raw_text);
        if normalized.trim().is_empty() {
            return LintResponseDto {
                request_id,
                english: true,
                lints: Vec::new(),
            };
        }

        let (target_revision, target_dialect, target_words, target_disabled) = {
            let cfg = self
                .config
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                cfg.revision,
                cfg.dialect,
                cfg.personal_dictionary.clone(),
                cfg.disabled_rules.clone(),
            )
        };

        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let state = guard.get_or_insert_with(|| {
            let init_start = Instant::now();
            let curated_dict = FstDictionary::curated();
            let merged_dict = build_merged_dictionary(&curated_dict, &target_words);
            let group = build_curated_lint_group(
                Arc::clone(&merged_dict),
                target_dialect,
                &target_disabled,
            );
            log::info!(
                "initialized Harper linter in {} ms",
                init_start.elapsed().as_millis()
            );
            LinterState {
                revision: target_revision,
                curated_dict,
                merged_dict,
                group,
            }
        });

        if state.revision != target_revision {
            let merged_dict = build_merged_dictionary(&state.curated_dict, &target_words);
            state.group = build_curated_lint_group(
                Arc::clone(&merged_dict),
                target_dialect,
                &target_disabled,
            );
            state.merged_dict = merged_dict;
            state.revision = target_revision;
        }

        let doc = Document::new_plain_english(&normalized, state.merged_dict.as_ref());
        if !is_text_likely_english(&doc, state.merged_dict.as_ref()) {
            log::debug!(
                "Harper skipped non-English text: chars={} elapsed_ms={}",
                normalized.chars().count(),
                started.elapsed().as_millis()
            );
            return LintResponseDto {
                request_id,
                english: false,
                lints: Vec::new(),
            };
        }

        let organized = state.group.organized_lints(&doc);
        let raw_lints = dedupe_overlapping_lints(organized);

        let source = doc.get_source();
        let char_to_utf16 = build_utf16_offset_table(source);

        let mut lints = Vec::with_capacity(raw_lints.len());
        let mut last_end = 0usize;

        for (rule_name, lint) in raw_lints {
            if lint.span.start < last_end || lint.span.end > source.len() {
                continue;
            }
            last_end = lint.span.end;

            let flagged = lint.get_str(source);
            let span_chars = &source[lint.span.start..lint.span.end];
            let suggestions = lint
                .suggestions
                .iter()
                .map(|sug| suggestion_to_dto(sug, span_chars))
                .collect();

            let id = LintContext::from_lint(&lint, &doc)
                .default_hash()
                .to_string();

            lints.push(LintDto {
                id,
                start: char_to_utf16[lint.span.start],
                end: char_to_utf16[lint.span.end],
                flagged,
                category: classify_lint_kind(lint.lint_kind).to_string(),
                kind: format!("{:?}", lint.lint_kind),
                rule_name: Some(rule_name),
                message: lint.message,
                suggestions,
            });
        }

        log::debug!(
            "Harper lint complete: chars={} lints={} elapsed_ms={}",
            normalized.chars().count(),
            lints.len(),
            started.elapsed().as_millis()
        );

        LintResponseDto {
            request_id,
            english: true,
            lints,
        }
    }
}

/// Resolves overlapping lints while preserving each lint's Harper rule name:
/// lower `priority` wins first, then earlier start, then longer span; final result is sorted
/// deterministically by ascending start offset.
fn dedupe_overlapping_lints(
    organized: std::collections::BTreeMap<String, Vec<Lint>>,
) -> Vec<(String, Lint)> {
    let mut flat: Vec<(String, Lint)> = organized
        .into_iter()
        .flat_map(|(rule, list)| list.into_iter().map(move |lint| (rule.clone(), lint)))
        .collect();

    flat.sort_by(|(rule_a, a), (rule_b, b)| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.span.start.cmp(&b.span.start))
            .then_with(|| Reverse(a.span.len()).cmp(&Reverse(b.span.len())))
            .then_with(|| rule_a.cmp(rule_b))
    });

    let mut kept: Vec<(String, Lint)> = Vec::with_capacity(flat.len());
    for (rule, lint) in flat {
        let overlaps = kept.iter().any(|(_, existing)| {
            lint.span.start < existing.span.end && existing.span.start < lint.span.end
        });
        if !overlaps {
            kept.push((rule, lint));
        }
    }

    kept.sort_by(|(_, a), (_, b)| {
        a.span
            .start
            .cmp(&b.span.start)
            .then_with(|| Reverse(a.span.len()).cmp(&Reverse(b.span.len())))
    });
    kept
}

pub fn parse_dialect(name: &str) -> Dialect {
    match name.trim().to_ascii_lowercase().as_str() {
        "british" | "gb" | "uk" => Dialect::British,
        "canadian" | "ca" => Dialect::Canadian,
        "australian" | "au" => Dialect::Australian,
        "indian" | "in" => Dialect::Indian,
        _ => Dialect::American,
    }
}

/// Language rule:
/// - 0 words -> treat as English (nothing to flag).
/// - 8+ words -> Harper's `is_doc_likely_english`.
/// - 1..=7 words -> English if at least half of the words are in the dictionary ("Teh cat sat" passes).
/// - Single-word or two-word ASCII typos (e.g. `"definately"`, `"Teh quik"`) -> also accepted when
///   every unknown ASCII word has a close English spelling suggestion in `dict`.
pub fn is_text_likely_english(doc: &Document, dict: &impl Dictionary) -> bool {
    let source = doc.get_source();
    let mut total_words = 0usize;
    let mut valid_words = 0usize;
    let mut short_words: Vec<&[char]> = Vec::new();

    for token in doc.get_tokens() {
        if matches!(token.kind, TokenKind::Word(_)) {
            let chars = token.get_ch(source);
            total_words += 1;
            if dict.contains_word(chars) {
                valid_words += 1;
            }
            if total_words <= 2 {
                short_words.push(chars);
            }
        }
    }

    if total_words == 0 {
        return true;
    }

    if total_words >= 8 {
        return is_doc_likely_english(doc, dict);
    }

    if valid_words * 2 >= total_words {
        return true;
    }

    // Rescue 1–2 word pure-ASCII typo snippets (e.g. "definately" or "Teh quik") without
    // falsely classifying accented or multi-word non-English phrases as English.
    if total_words <= 2
        && short_words.iter().all(|w| {
            w.len() >= 3
                && w.iter()
                    .all(|&c| c.is_ascii_alphabetic() || c == '\'' || c == '’')
        })
        && (total_words == 1 || short_words.iter().any(|w| w.len() >= 4))
    {
        return short_words
            .iter()
            .all(|w| dict.contains_word(w) || !suggest_correct_spelling(w, 3, 2, dict).is_empty());
    }

    false
}

fn build_utf16_offset_table(source: &[char]) -> Vec<usize> {
    let mut table = Vec::with_capacity(source.len() + 1);
    let mut utf16 = 0usize;
    table.push(0);
    for &ch in source {
        utf16 += ch.len_utf16();
        table.push(utf16);
    }
    table
}

fn suggestion_to_dto(suggestion: &Suggestion, span_chars: &[char]) -> SuggestionDto {
    let mut buf = span_chars.to_vec();
    suggestion.apply(Span::new(0, buf.len()), &mut buf);
    let replacement: String = buf.into_iter().collect();

    let label = match suggestion {
        Suggestion::Remove => "Remove".to_string(),
        Suggestion::ReplaceWith(chars) => chars.iter().collect(),
        Suggestion::InsertAfter(_) => replacement.clone(),
    };

    SuggestionDto { label, replacement }
}

fn classify_lint_kind(kind: LintKind) -> &'static str {
    match kind {
        LintKind::Spelling | LintKind::Typo => "spelling",
        LintKind::Grammar
        | LintKind::Agreement
        | LintKind::BoundaryError
        | LintKind::Capitalization
        | LintKind::Punctuation
        | LintKind::Eggcorn
        | LintKind::Malapropism
        | LintKind::WordOrder
        | LintKind::Repetition => "grammar",
        _ => "style",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_handle_emoji_and_accents_accurately() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());
        let text = "🚀 Café teh quick brown fox.";
        let res = engine.lint(text, 1);
        assert!(res.english);
        let teh_lint = res
            .lints
            .iter()
            .find(|l| l.flagged.eq_ignore_ascii_case("teh"))
            .expect("expected lint for 'teh'");

        assert!(teh_lint.rule_name.is_some());
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let sliced = String::from_utf16(&utf16[teh_lint.start..teh_lint.end]).expect("valid utf16");
        assert_eq!(sliced, teh_lint.flagged);
        // 🚀 (2) + ' ' (1) + "Café" (4) + ' ' (1) = 8
        assert_eq!(teh_lint.start, 8);
        assert_eq!(teh_lint.end, 11);
    }

    #[test]
    fn suggestion_apply_converts_all_variants_to_span_replacements() {
        let span: Vec<char> = "teh".chars().collect();
        let replace = suggestion_to_dto(&Suggestion::ReplaceWith("the".chars().collect()), &span);
        assert_eq!(replace.replacement, "the");
        assert_eq!(replace.label, "the");

        let insert = suggestion_to_dto(&Suggestion::InsertAfter("!".chars().collect()), &span);
        assert_eq!(insert.replacement, "teh!");

        let remove = suggestion_to_dto(&Suggestion::Remove, &span);
        assert_eq!(remove.replacement, "");
        assert_eq!(remove.label, "Remove");
    }

    #[test]
    fn language_rule_accepts_short_english_and_single_word_typos_and_skips_non_english() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());

        let short_en = engine.lint("Teh cat sat", 1);
        assert!(short_en.english);
        assert!(
            short_en
                .lints
                .iter()
                .any(|l| l.flagged.eq_ignore_ascii_case("teh")),
            "expected typo lint for 'Teh cat sat'"
        );

        let single_typo = engine.lint("definately", 2);
        assert!(single_typo.english);
        assert!(
            single_typo
                .lints
                .iter()
                .any(|l| l.flagged.eq_ignore_ascii_case("definately")),
            "expected spelling lint for single-word typo"
        );

        let two_typos = engine.lint("Teh quik", 3);
        assert!(two_typos.english);
        assert!(!two_typos.lints.is_empty());

        let short_pt = engine.lint("Olá meu amigo", 4);
        assert!(!short_pt.english);
        assert!(short_pt.lints.is_empty());

        let long_es = engine.lint(
            "Esto es un texto en español para verificar que no se marque como inglés.",
            5,
        );
        assert!(!long_es.english);
        assert!(long_es.lints.is_empty());
    }

    #[test]
    fn personal_dictionary_suppresses_spelling_lint_dynamically() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());
        let before = engine.lint("We ship Redlinexyz on Windows.", 1);
        assert!(before.english);
        assert!(before.lints.iter().any(|l| l.flagged == "Redlinexyz"));

        engine.set_personal_dictionary(vec!["Redlinexyz".to_string()]);
        let after = engine.lint("We ship Redlinexyz on Windows.", 2);
        assert!(after.english);
        assert!(!after.lints.iter().any(|l| l.flagged == "Redlinexyz"));
    }

    #[test]
    fn disabled_rules_suppress_specific_rule_persistently() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());
        let before = engine.lint("Please review this this sentence.", 1);
        let repeat_lint = before
            .lints
            .iter()
            .find(|l| l.flagged.eq_ignore_ascii_case("this this"))
            .expect("expected repeated word lint");
        let rule_name = repeat_lint
            .rule_name
            .clone()
            .expect("rule_name should be populated");
        assert_eq!(rule_name, "RepeatedWords");

        engine.set_disabled_rules(vec![rule_name]);
        let after = engine.lint("Please review this this sentence.", 2);
        assert!(
            !after
                .lints
                .iter()
                .any(|l| l.flagged.eq_ignore_ascii_case("this this"))
        );
    }

    #[test]
    fn lint_id_survives_relint_after_earlier_edit() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());
        let first = engine.lint("Hello world. Teh cat sat on the mat.", 1);
        let second = engine.lint("Hi there, world. Teh cat sat on the mat.", 2);

        let id1 = first
            .lints
            .iter()
            .find(|l| l.flagged == "Teh")
            .expect("first Teh lint")
            .id
            .clone();
        let id2 = second
            .lints
            .iter()
            .find(|l| l.flagged == "Teh")
            .expect("second Teh lint")
            .id
            .clone();
        assert_eq!(id1, id2);
    }

    #[test]
    fn dialect_change_rebuilds_linter_cleanly() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());
        let us = engine.lint("The colour of the sky is blue.", 1);
        assert!(us.english);
        assert!(us.lints.iter().any(|l| l.flagged == "colour"));

        engine.set_dialect("british");
        let uk = engine.lint("The colour of the sky is blue.", 2);
        assert!(uk.english);
        assert!(!uk.lints.iter().any(|l| l.flagged == "colour"));
    }

    #[test]
    fn lint_12k_char_document_produces_valid_non_overlapping_utf16_spans() {
        let engine = GrammarEngine::new("american", Vec::new(), Vec::new());
        let paragraph = "The quick brown fox jumps over teh lazy dog near the quiet river. ";
        let mut text = String::with_capacity(12_100);
        while text.len() < 12_000 {
            text.push_str(paragraph);
        }
        text.truncate(12_000);

        let res = engine.lint(&text, 42);
        assert!(res.english);
        assert!(!res.lints.is_empty());

        let utf16: Vec<u16> = text.encode_utf16().collect();
        let mut prev_end = 0usize;
        for lint in &res.lints {
            assert!(lint.start >= prev_end, "lint spans must not overlap");
            assert!(lint.end <= utf16.len(), "lint end out of UTF-16 bounds");
            let sliced = String::from_utf16(&utf16[lint.start..lint.end]).expect("valid utf16");
            assert_eq!(sliced, lint.flagged);
            prev_end = lint.end;
        }
    }

    #[test]
    fn disables_noisy_stdio_harper_rules() {
        let curated = FstDictionary::curated();
        let dict = build_merged_dictionary(&curated, &[]);
        let group = build_curated_lint_group(dict, Dialect::American, &[]);
        for &rule in NOISY_STDIO_HARPER_RULES {
            assert!(
                !group.config.is_rule_enabled(rule),
                "expected noisy Harper rule {rule} to be disabled"
            );
        }
    }
}
