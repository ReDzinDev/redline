import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { LintResponseDto } from "./grammarLogic";
import type { ThemePreference } from "./theme";

/**
 * Typed wrappers around Tauri commands and events (mirrored from src-tauri/src/dto.rs).
 */
export type ProviderKind = "openrouter" | "openai" | "anthropic" | "gemini" | "ollama" | "lmstudio";

export type ErrorCode =
  | "nothing_selected"
  | "elevated_target"
  | "selection_too_long"
  | "clipboard_busy"
  | "clipboard_changed"
  | "accept_stale"
  | "accept_in_progress"
  | "empty_accept"
  | "focus_restore_failed"
  | "hotkey_conflict"
  | "hotkey_invalid"
  | "secret_store_error"
  | "settings_save_failed"
  | "invalid_model"
  | "invalid_provider"
  | "invalid_dictionary_word"
  | "invalid_lint_rule"
  | "invalid_action"
  | "autostart_error"
  | "opener_error"
  | "history_error"
  | "usage_error"
  | "updater_error"
  | "ai_no_key"
  | "ai_bad_request"
  | "ai_unauthorized"
  | "ai_key_unverified"
  | "ai_payment_required"
  | "ai_forbidden"
  | "ai_no_provider"
  | "ai_rate_limited"
  | "ai_bad_gateway"
  | "ai_network"
  | "ai_mid_stream"
  | "ai_cut_off"
  | "ai_empty"
  | "ai_unexpected";

export interface ApiErrorDto {
  code: ErrorCode | string;
  detail: string | null;
  retryAfterSecs: number | null;
}

export interface AppStatusDto {
  hasApiKey: boolean;
  activeProvider: ProviderKind;
  providerKeyStatus: Record<string, boolean>;
  hotkey: string;
  hotkeyConflict: string | null;
  hotkeyPaused: boolean;
  settingsRecovered: boolean;
  historyRecovered: boolean;
  welcomeCompleted: boolean;
  autostartEnabled: boolean;
  appVersion: string;
}

export interface SettingsDto {
  hotkey: string;
  provider: ProviderKind;
  model: string;
  customModelId: string | null;
  providerModels: Record<string, string>;
  ollamaBaseUrl: string;
  lmstudioBaseUrl: string;
  denyDataCollection: boolean;
  requireZdr: boolean;
  historyEnabled: boolean;
  autoRunAction: string | null;
  dialect: string;
  theme: ThemePreference;
  personalDictionary: string[];
  disabledLintRules: string[];
  recentCustomInstructions: string[];
  welcomeCompleted: boolean;
}

export interface ModelOptionDto {
  id: string;
  label: string;
  inputCostPerMillion: number;
  outputCostPerMillion: number;
  note: string;
}

export interface KeyTestResultDto {
  label: string | null;
  limitRemaining: number | null;
  usageDaily: number | null;
  usageWeekly: number | null;
  usageMonthly: number | null;
}

export interface UsagePeriodDto {
  requests: number;
  costUsd: number;
}

export interface UsageSummaryDto {
  today: UsagePeriodDto;
  last7Days: UsagePeriodDto;
  last30Days: UsagePeriodDto;
  recoveredFromCorrupt: boolean;
}

export interface DiagnosticsSummaryDto {
  appVersion: string;
  os: string;
  arch: string;
  activeProvider: string;
  activeModel: string;
  dialect: string;
  theme: string;
  hotkey: string;
  hotkeyPaused: boolean;
  hotkeyConflict: string | null;
  autostartEnabled: boolean;
  hasApiKey: boolean;
  dictionaryWordCount: number;
  disabledRuleCount: number;
  historyEnabled: boolean;
  settingsRecovered: boolean;
  historyRecovered: boolean;
}

export interface UpdateCheckDto {
  available: boolean;
  currentVersion: string;
  version: string | null;
  notes: string | null;
  pubDate: string | null;
}

export type UpdateDownloadEvent =
  | { event: "started"; totalBytes: number | null }
  | { event: "progress"; downloadedBytes: number; totalBytes: number | null }
  | { event: "finished" };

export interface HistoryEntryDto {
  id: string;
  timestampMs: number;
  action: string;
  sourceApp: string | null;
  model: string;
  costUsd: number | null;
  original: string;
  result: string;
}

export interface AcceptHistoryMetaDto {
  action: string;
  model: string;
  costUsd: number | null;
  original: string;
}

export type PopupSessionEvent =
  | {
      phase: "capturing";
      sessionId: number;
      sourceApp: string;
    }
  | {
      phase: "ready";
      sessionId: number;
      sourceApp: string;
      text: string;
      recentCustomInstructions: string[];
      autoRunAction: string | null;
    }
  | {
      phase: "error";
      sessionId: number;
      sourceApp: string;
      errorCode: string;
    };

export type ActionKind =
  | "improve"
  | "fix_grammar"
  | "shorten"
  | "make_clearer"
  | "change_tone"
  | "custom";

export type ToneOption = "professional" | "friendly" | "casual" | "confident";

export interface ActionRequestDto {
  kind: ActionKind;
  tone?: ToneOption;
  customInstruction?: string;
}

export type RewriteStreamEvent =
  | { event: "delta"; requestId: number; text: string }
  | {
      event: "complete";
      requestId: number;
      text: string;
      modelUsed: string;
      costUsd: number | null;
      elapsedMs: number;
      unchanged: boolean;
    }
  | {
      event: "cutOff";
      requestId: number;
      partialText: string;
      detail: string | null;
    }
  | {
      event: "error";
      requestId: number;
      error: ApiErrorDto;
    };

export interface AcceptResultDto {
  outcome: "pasted" | "copied_fallback";
}

export interface PendingEditorDraft {
  text: string;
  sourceApp: string | null;
}

export type ExternalUrlTarget =
  | "repo"
  | "openrouter_keys"
  | "openrouter_credits"
  | "openai_keys"
  | "anthropic_keys"
  | "gemini_keys";
export type MainTab = "write" | "history" | "settings";

export function isApiError(value: unknown): value is ApiErrorDto {
  return (
    typeof value === "object" &&
    value !== null &&
    "code" in value &&
    typeof (value as { code: unknown }).code === "string"
  );
}

export function getAppStatus(): Promise<AppStatusDto> {
  return invoke<AppStatusDto>("get_app_status");
}

export function getSettings(): Promise<SettingsDto> {
  return invoke<SettingsDto>("get_settings");
}

export function getCuratedModels(provider?: ProviderKind): Promise<ModelOptionDto[]> {
  return invoke<ModelOptionDto[]>("get_curated_models", { provider: provider ?? null });
}

export function saveApiKey(key: string, provider?: ProviderKind): Promise<boolean> {
  return invoke<boolean>("save_api_key", { key, provider: provider ?? null });
}

export function deleteApiKey(provider?: ProviderKind): Promise<boolean> {
  return invoke<boolean>("delete_api_key", { provider: provider ?? null });
}

export function testApiKey(
  key?: string,
  provider?: ProviderKind,
  baseUrl?: string,
): Promise<KeyTestResultDto> {
  return invoke<KeyTestResultDto>("test_api_key", {
    key: key && key.trim().length > 0 ? key.trim() : null,
    provider: provider ?? null,
    baseUrl: baseUrl && baseUrl.trim().length > 0 ? baseUrl.trim() : null,
  });
}

export function listLocalModels(provider: ProviderKind, baseUrl?: string): Promise<string[]> {
  return invoke<string[]>("list_local_models", {
    provider,
    baseUrl: baseUrl && baseUrl.trim().length > 0 ? baseUrl.trim() : null,
  });
}

export function saveProvider(provider: ProviderKind, baseUrl?: string): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_provider", {
    provider,
    baseUrl: baseUrl && baseUrl.trim().length > 0 ? baseUrl.trim() : null,
  });
}

export function saveModel(model: string, provider?: ProviderKind): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_model", { model, provider: provider ?? null });
}

export function saveCustomModel(customModelId: string | null): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_custom_model", { customModelId });
}

export function savePrivacy(
  denyDataCollection: boolean,
  requireZdr: boolean,
): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_privacy", { denyDataCollection, requireZdr });
}

export function saveDialect(dialect: string): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_dialect", { dialect });
}

export function saveTheme(theme: ThemePreference): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_theme", { theme });
}

export function addDictionaryWord(word: string): Promise<SettingsDto> {
  return invoke<SettingsDto>("add_dictionary_word", { word });
}

export function removeDictionaryWord(word: string): Promise<SettingsDto> {
  return invoke<SettingsDto>("remove_dictionary_word", { word });
}

export function toggleLintRule(ruleName: string, enabled: boolean): Promise<SettingsDto> {
  return invoke<SettingsDto>("toggle_lint_rule", { ruleName, enabled });
}

export function saveHotkey(hotkey: string): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_hotkey", { hotkey });
}

export function saveHistoryEnabled(enabled: boolean): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_history_enabled", { enabled });
}

export function saveAutoRunAction(action: string | null): Promise<SettingsDto> {
  return invoke<SettingsDto>("save_auto_run_action", { action });
}

export function setAutostartEnabled(enabled: boolean): Promise<boolean> {
  return invoke<boolean>("set_autostart_enabled", { enabled });
}

export function completeWelcome(): Promise<SettingsDto> {
  return invoke<SettingsDto>("complete_welcome");
}

export function getHistory(): Promise<HistoryEntryDto[]> {
  return invoke<HistoryEntryDto[]>("get_history");
}

export function clearHistory(): Promise<void> {
  return invoke<void>("clear_history");
}

export function getUsageSummary(): Promise<UsageSummaryDto> {
  return invoke<UsageSummaryDto>("get_usage_summary");
}

export function resetUsage(): Promise<UsageSummaryDto> {
  return invoke<UsageSummaryDto>("reset_usage");
}

export function getDiagnosticsSummary(): Promise<DiagnosticsSummaryDto> {
  return invoke<DiagnosticsSummaryDto>("get_diagnostics_summary");
}

export function checkForUpdate(): Promise<UpdateCheckDto> {
  return invoke<UpdateCheckDto>("check_for_update");
}

export function installUpdate(onProgress: (event: UpdateDownloadEvent) => void): Promise<void> {
  const channel = new Channel<UpdateDownloadEvent>();
  channel.onmessage = onProgress;
  return invoke<void>("install_update", { onProgress: channel });
}

export function recordHistoryEntry(entry: {
  action: string;
  sourceApp: string | null;
  model: string;
  costUsd: number | null;
  original: string;
  result: string;
}): Promise<void> {
  return invoke<void>("record_history_entry", { entry });
}

export function openExternalUrl(target: ExternalUrlTarget): Promise<void> {
  return invoke<void>("open_external_url", { target });
}

export function openLogFolder(): Promise<void> {
  return invoke<void>("open_log_folder");
}

export function lintText(text: string, requestId: number): Promise<LintResponseDto> {
  return invoke<LintResponseDto>("lint_text", { text, requestId });
}

export function rewriteText(
  requestId: number,
  text: string,
  action: ActionRequestDto,
  onEvent: (event: RewriteStreamEvent) => void,
): Promise<void> {
  const channel = new Channel<RewriteStreamEvent>();
  channel.onmessage = onEvent;
  return invoke<void>("rewrite_text", {
    requestId,
    text,
    action,
    onEvent: channel,
  });
}

export function cancelRewrite(): Promise<void> {
  return invoke<void>("cancel_rewrite");
}

export function resizePopup(expanded: boolean): Promise<void> {
  return invoke<void>("resize_popup", { expanded });
}

export function setPopupHasProgress(hasProgress: boolean): Promise<void> {
  return invoke<void>("set_popup_has_progress", { hasProgress });
}

export function minimizePopup(): Promise<void> {
  return invoke<void>("minimize_popup");
}

export function startPopupDrag(): Promise<void> {
  return invoke<void>("start_popup_drag");
}

export function acceptPopupResult(
  sessionId: number,
  text: string,
  historyMeta?: AcceptHistoryMetaDto,
): Promise<AcceptResultDto> {
  return invoke<AcceptResultDto>("accept_popup_result", {
    sessionId,
    text,
    historyMeta: historyMeta ?? null,
  });
}

export function dismissPopup(restoreFocus: boolean): Promise<void> {
  return invoke<void>("dismiss_popup", { restoreFocus });
}

export function copyToClipboard(text: string): Promise<void> {
  return invoke<void>("copy_to_clipboard", { text });
}

export function openInEditor(text?: string): Promise<void> {
  return invoke<void>("open_in_editor", { text: text ?? null });
}

export function openSettings(): Promise<void> {
  return invoke<void>("open_settings");
}

export function takeEditorDraft(): Promise<PendingEditorDraft | null> {
  return invoke<PendingEditorDraft | null>("take_editor_draft");
}

export function takePendingMainTab(): Promise<MainTab | null> {
  return invoke<string | null>("take_pending_main_tab").then((tab) =>
    tab === "write" || tab === "history" || tab === "settings" ? tab : null,
  );
}

export function listenPopupSession(
  handler: (event: PopupSessionEvent) => void,
): Promise<UnlistenFn> {
  return listen<PopupSessionEvent>("popup:session", (evt) => handler(evt.payload));
}

export function listenMainNavigate(handler: (tab: MainTab) => void): Promise<UnlistenFn> {
  return listen<string>("main:navigate", (evt) => {
    if (evt.payload === "write" || evt.payload === "history" || evt.payload === "settings") {
      handler(evt.payload);
    }
  });
}

export function listenEditorLoadDraft(
  handler: (draft: PendingEditorDraft) => void,
): Promise<UnlistenFn> {
  return listen<PendingEditorDraft>("editor:load-draft", (evt) => handler(evt.payload));
}

export function listenThemeChanged(handler: (theme: ThemePreference) => void): Promise<UnlistenFn> {
  return listen<string>("settings:theme-changed", (evt) => {
    if (evt.payload === "light" || evt.payload === "dark" || evt.payload === "system") {
      handler(evt.payload);
    }
  });
}

export function listenHistoryUpdated(handler: () => void): Promise<UnlistenFn> {
  return listen("history:updated", () => handler());
}

export function listenTrayStatusChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("tray:status-changed", () => handler());
}
