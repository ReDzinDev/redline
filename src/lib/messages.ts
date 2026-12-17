import type {
  ActionKind,
  ActionRequestDto,
  ApiErrorDto,
  ExternalUrlTarget,
  KeyTestResultDto,
  ProviderKind,
  ToneOption,
} from "./ipc";
import type { ThemePreference } from "./theme";

export interface ProviderMeta {
  id: ProviderKind;
  label: string;
  isLocal: boolean;
  keyLabel?: string;
  keyPlaceholder?: string;
  keysUrlTarget?: ExternalUrlTarget;
  defaultModel: string;
  description: string;
}

export const PROVIDERS: readonly ProviderMeta[] = [
  {
    id: "openrouter",
    label: "OpenRouter",
    isLocal: false,
    keyLabel: "OpenRouter API key",
    keyPlaceholder: "sk-or-v1-…",
    keysUrlTarget: "openrouter_keys",
    defaultModel: "anthropic/claude-haiku-5.5",
    description: "One key for Claude, GPT, Gemini, DeepSeek, and Qwen with privacy routing.",
  },
  {
    id: "openai",
    label: "OpenAI (Direct)",
    isLocal: false,
    keyLabel: "OpenAI API key",
    keyPlaceholder: "sk-…",
    keysUrlTarget: "openai_keys",
    defaultModel: "gpt-4.1-mini",
    description: "Connect directly to api.openai.com using your own OpenAI key.",
  },
  {
    id: "anthropic",
    label: "Anthropic (Direct)",
    isLocal: false,
    keyLabel: "Anthropic API key",
    keyPlaceholder: "sk-ant-…",
    keysUrlTarget: "anthropic_keys",
    defaultModel: "claude-haiku-4-5",
    description: "Connect directly to api.anthropic.com using your own Anthropic key.",
  },
  {
    id: "gemini",
    label: "Google Gemini (Direct)",
    isLocal: false,
    keyLabel: "Google Gemini API key",
    keyPlaceholder: "AIza…",
    keysUrlTarget: "gemini_keys",
    defaultModel: "gemini-2.5-flash-lite",
    description: "Connect directly to Google's Gemini API using your AI Studio key.",
  },
  {
    id: "ollama",
    label: "Ollama (Local)",
    isLocal: true,
    defaultModel: "llama3.2",
    description: "100% local, offline rewrites via your local Ollama server (localhost only).",
  },
  {
    id: "lmstudio",
    label: "LM Studio (Local)",
    isLocal: true,
    defaultModel: "local-model",
    description: "100% local, offline rewrites via your local LM Studio server (localhost only).",
  },
] as const;

export function getProviderMeta(provider: ProviderKind): ProviderMeta {
  return PROVIDERS.find((p) => p.id === provider) ?? PROVIDERS[0]!;
}

/**
 * Centralized user-facing copy.
 * Rust returns structured error codes; all wording lives here so tone stays consistent.
 */
export const MESSAGES = {
  app: {
    name: "Redline",
    tagline: "Lightweight writing assistant running in your system tray.",
  },
  tabs: {
    write: "Write",
    history: "History",
    settings: "Settings",
  },
  a11y: {
    mainSections: "Main sections",
    aiActions: "AI actions",
    chooseTone: "Choose tone",
    refineResult: "Refine AI result",
    editResult: "Edit AI result",
    writeEditor: "Write editor",
    customInstruction: "Custom instruction",
    selectIssue: (category: string, flagged: string) =>
      `Highlight ${category} suggestion for "${flagged}"`,
  },
  welcome: {
    heading: "Welcome to Redline",
    hotkeySummary: (hotkey: string) =>
      `Select text in any app and press ${hotkey} to check grammar or rewrite in place.`,
    offlineReassurance: "Offline English grammar checking works right now — no API key needed.",
    optionalKeyHeading: "Optional: Connect OpenRouter for AI rewrites",
    startAtLogin: "Start Redline when I sign in to Windows",
    doneButton: "Done",
  },
  actions: [
    { key: "1", kind: "improve" as ActionKind, label: "Improve" },
    { key: "2", kind: "fix_grammar" as ActionKind, label: "Fix grammar" },
    { key: "3", kind: "shorten" as ActionKind, label: "Shorten" },
    { key: "4", kind: "make_clearer" as ActionKind, label: "Clearer" },
    { key: "5", kind: "change_tone" as ActionKind, label: "Tone" },
    { key: "6", kind: "custom" as ActionKind, label: "Custom" },
  ],
  tones: [
    { key: "1", tone: "professional" as ToneOption, label: "Professional" },
    { key: "2", tone: "friendly" as ToneOption, label: "Friendly" },
    { key: "3", tone: "casual" as ToneOption, label: "Casual" },
    { key: "4", tone: "confident" as ToneOption, label: "Confident" },
  ],
  themes: [
    { value: "system" as ThemePreference, label: "System (follow Windows)" },
    { value: "light" as ThemePreference, label: "Light" },
    { value: "dark" as ThemePreference, label: "Dark" },
  ],
  dialects: [
    { value: "american", label: "American English" },
    { value: "british", label: "British English" },
    { value: "canadian", label: "Canadian English" },
    { value: "australian", label: "Australian English" },
    { value: "indian", label: "Indian English" },
  ],
  autoRunOptions: [
    { value: "", label: "Off (wait for key press)" },
    { value: "improve", label: "Improve" },
    { value: "fix_grammar", label: "Fix grammar" },
    { value: "shorten", label: "Shorten" },
    { value: "make_clearer", label: "Make clearer" },
  ],
  grammar: {
    sectionLabel: "Grammar suggestions",
    checking: "Checking…",
    checkFailed: "Couldn't check grammar right now.",
    englishOnly: "Grammar check: English only",
    fixAll: "Fix all",
    fixAllTitle: "Apply all spelling and grammar fixes (skips style suggestions)",
    undo: "Undo",
    ignore: "Ignore",
    addToDictionary: "+ Dict",
    addToDictionaryTitle: (word: string) => `Add "${word}" to your personal dictionary`,
    hideRule: "Hide rule",
    hideRuleTitle: (rule: string) => `Always disable the "${rule}" grammar rule`,
    noIssues: "No grammar issues",
    harperHistoryAction: "Grammar fixes",
    harperHistoryModel: "Harper",
    issuesCount: (n: number) => (n === 1 ? "1 suggestion" : `${n} suggestions`),
    moreCount: (n: number) => `+${n} more`,
    showSuggestions: "Show",
    hideSuggestions: "Hide",
    dialectLabel: "English dialect",
    sectionTitle: "Grammar",
    personalDictionaryLabel: "Personal dictionary",
    personalDictionaryPlaceholder: "Add word (e.g. Redline, Tauri)…",
    addWordButton: "Add",
    removeWordLabel: (word: string) => `Remove "${word}" from personal dictionary`,
    personalDictionaryEmpty: "No custom words added yet.",
    disabledRulesLabel: "Disabled grammar rules",
    reEnableRuleButton: "Re-enable",
    disabledRulesEmpty: "All default Harper rules are active.",
  },
  write: {
    placeholder: "Type or paste text to check grammar or run AI actions (Ctrl+1–Ctrl+6)…",
    charLimitExceeded: "Over the 40,000-character limit for AI actions.",
    useThis: "Use this",
    clear: "Clear",
    fromApp: (app: string) => `From ${app}`,
    wordCount: (words: number) => (words === 1 ? "1 word" : `${words.toLocaleString()} words`),
  },
  history: {
    empty: "No rewrites or grammar fixes recorded yet.",
    disabledNotice: "History is turned off in Settings. Turn it on to keep the last 20 entries.",
    clearButton: "Clear history",
    copyOriginal: "Copy original",
    copyResult: "Copy result",
    openInWrite: "Open in Write",
    copied: "Copied",
    showDiff: "Show diff",
    hideDiff: "Hide diff",
  },
  usage: {
    title: "AI consumption",
    today: "Today",
    last7Days: "Last 7 days",
    last30Days: "Last 30 days",
    resetButton: "Reset stats",
    recoveredNotice:
      "Your previous usage file couldn't be read, so totals were reset (backup saved as usage.bad.json).",
    formatSpend: (costUsd: number): string => {
      if (!Number.isFinite(costUsd) || costUsd <= 0) return "$0.00";
      if (costUsd < 0.0001) return "< $0.0001";
      if (costUsd < 1) return `$${costUsd.toFixed(4)}`;
      return `$${costUsd.toFixed(2)}`;
    },
    formatRequests: (count: number): string => (count === 1 ? "1 rewrite" : `${count} rewrites`),
  },
  popup: {
    capturing: "Capturing…",
    headerFrom: (appLabel: string) => (appLabel ? `Redline · from ${appLabel}` : "Redline"),
    dragTitle: "Drag to move",
    minimizeLabel: "Minimize",
    minimizeTitle: "Minimize (keep progress)",
    closeLabel: "Close",
    closeTitle: "Close and discard (Esc)",
    openInEditor: "Open in editor",
    openSettings: "Open Settings",
    tryAnotherModel: "Try another model",
    openCredits: "Open OpenRouter credits",
    paste: "Replace ↵",
    replaceTitle: "Replace the selected text in the source app (Enter)",
    copyTitle: "Copy result to your clipboard without replacing",
    stop: "Stop",
    edit: "Edit",
    doneEditing: "Done",
    refineLabel: "Refine",
    refineChips: [
      { label: "Shorter", request: { kind: "shorten" } as ActionRequestDto },
      { label: "Clearer", request: { kind: "make_clearer" } as ActionRequestDto },
      {
        label: "More formal",
        request: { kind: "change_tone", tone: "professional" } as ActionRequestDto,
      },
      {
        label: "More casual",
        request: { kind: "change_tone", tone: "casual" } as ActionRequestDto,
      },
    ],
    retry: "Retry",
    copy: "Copy",
    copied: "Copied",
    resultTab: "Result",
    diffTab: "Diff",
    copiedFallbackNotice:
      "Couldn't paste into the original app — copied to your clipboard instead (press Ctrl+V).",
    noChanges: "No changes",
    resultReadyAnnouncement: "Result ready",
    streamingLabel: "Streaming…",
    cutOffHeadline: "The result was cut off.",
    customPlaceholder: "Describe how to edit this text…",
    customSubmit: "Run",
    recentCustomLabel: "Recent",
    hints: {
      paste: "↵ Replace",
      close: "↵ Close",
      streaming: "Esc Stop",
      cutOffOrError: "Retry or Copy · Esc Close",
      diff: "D Diff",
      editor: "Ctrl+E Editor",
      esc: "Esc Close",
    },
  },
  captureErrors: {
    nothing_selected: "Select some text first.",
    elevated_target:
      "Redline can't read from apps running as administrator. Use the editor instead.",
    selection_too_long: "Too long for the popup.",
    clipboard_busy: "The clipboard is busy. Try again.",
    clipboard_changed: "Your clipboard changed. Try again.",
    default: "Couldn't capture the selected text.",
  },
  settings: {
    heading: "Settings",
    generalSectionTitle: "General",
    themeLabel: "Appearance",
    hotkeyLabel: "Global hotkey",
    hotkeyRecordButton: "Record shortcut",
    hotkeyRecordingPrompt: "Press a shortcut (Esc to cancel)…",
    hotkeyPausedNote: "Hotkey is currently paused from the tray menu.",
    hotkeyConflict: (hotkey: string) => `${hotkey} is used by another app. Pick another shortcut.`,
    hotkeyInvalid:
      "Shortcut must include a modifier key (Ctrl, Alt, Shift, or Super) and a valid key.",
    autostartLabel: "Start at login",
    historyEnabledLabel: "Save last 20 entries in History",
    autoRunLabel: "Run this action automatically when the popup opens",
    settingsRecovered:
      "Your previous settings file couldn't be read, so defaults were restored (backup saved as settings.bad.json).",
    historyRecovered:
      "Your previous history file couldn't be read, so a fresh list was started (backup saved as history.bad.json).",
    aiSectionTitle: "AI",
    providerLabel: "AI provider",
    localReadyBadge: "Local loopback (no key required)",
    localBaseUrlLabel: "Local server URL (localhost only)",
    localBaseUrlHelp: "Must point to 127.0.0.1, localhost, or [::1] over HTTP.",
    saveUrlButton: "Save URL",
    refreshModelsButton: "Refresh models",
    refreshingModelsButton: "Refreshing…",
    localNoModels: "No local models discovered yet — enter a model name or click Refresh models.",
    localModelLabel: "Model name",
    localModelPlaceholder: "e.g. llama3.2, qwen2.5:7b",
    saveModelButton: "Save model",
    modelOverriddenByCustom: (customId: string) => `Overridden by custom model: ${customId}`,
    apiKeyLabel: "OpenRouter API key",
    apiKeyPlaceholder: "sk-or-v1-…",
    apiKeySavedBadge: "Saved in Windows Credential Manager",
    apiKeyMissingBadge: "No key saved",
    getKeyButton: "Get a key",
    saveKeyButton: "Save",
    removeKeyButton: "Remove",
    testKeyButton: "Test",
    testingKeyButton: "Testing…",
    keySavedNotice: "Key saved to Windows Credential Manager.",
    keyRemovedNotice: "Key removed from Windows Credential Manager.",
    providerSavedNotice: (label: string) => `Switched AI provider to ${label}.`,
    modelSavedNotice: (model: string) => `Using model ${model}.`,
    modelLabel: "Model",
    customModelLabel: "Custom model ID (optional)",
    customModelPlaceholder: "e.g. openai/gpt-6-luna",
    customModelCheckButton: "Verify & use",
    customModelCheckingButton: "Checking…",
    customModelClearButton: "Use curated",
    customModelSavedNotice: (id: string) => `Using custom model ${id}.`,
    privacyLabel: "Don't use providers that train on your text",
    privacyHelp: "Sends data_collection: deny to exclude providers that retain and train on text.",
    zdrLabel: "Require Zero Data Retention (ZDR) providers",
    zdrHelp:
      "Sends zdr: true so OpenRouter only routes to endpoints that do not retain prompts or outputs. Some models have fewer or no ZDR providers.",
    aboutSectionTitle: "About",
    versionLabel: (v: string) => `Redline v${v}`,
    licensesText: "MIT License · Offline grammar powered by Harper (Apache-2.0).",
    openLogFolderButton: "Open log folder",
    copyDiagnosticsButton: "Copy diagnostics",
    diagnosticsCopied: "Diagnostics copied",
    repoLinkButton: "GitHub repository",
    updater: {
      checkButton: "Check for updates",
      checkingButton: "Checking…",
      upToDate: (version: string) => `You're on the latest version (v${version}).`,
      available: (version: string) => `Redline v${version} is available.`,
      installButton: "Download & install",
      downloading: (pct: number | null) =>
        pct !== null ? `Downloading update (${pct}%)…` : "Downloading update…",
      installing: "Signature verified — launching installer…",
    },
    formatKeyTestSuccess: (res: KeyTestResultDto): string => {
      const name = res.label ? `${res.label} · ` : "";
      const limit =
        res.limitRemaining === null
          ? "no limit on this key"
          : `key limit remaining: $${res.limitRemaining.toFixed(4)}`;
      const usageParts: string[] = [];
      if (res.usageDaily !== null) {
        usageParts.push(`$${res.usageDaily.toFixed(4)} today`);
      }
      if (res.usageWeekly !== null) {
        usageParts.push(`$${res.usageWeekly.toFixed(4)} week`);
      }
      if (res.usageMonthly !== null) {
        usageParts.push(`$${res.usageMonthly.toFixed(4)} month`);
      }
      const usageSuffix = usageParts.length > 0 ? ` · key spend: ${usageParts.join(" / ")}` : "";
      return `Key valid — ${name}${limit}${usageSuffix}`;
    },
    formatConnectionTestSuccess: (provider: ProviderKind, res: KeyTestResultDto): string => {
      if (provider === "openrouter") {
        return MESSAGES.settings.formatKeyTestSuccess(res);
      }
      return res.label ? `Connected — ${res.label}` : "Connection verified.";
    },
  },
} as const;

export function formatCaptureError(code: string): string {
  switch (code) {
    case "nothing_selected":
      return MESSAGES.captureErrors.nothing_selected;
    case "elevated_target":
      return MESSAGES.captureErrors.elevated_target;
    case "selection_too_long":
      return MESSAGES.captureErrors.selection_too_long;
    case "clipboard_busy":
      return MESSAGES.captureErrors.clipboard_busy;
    case "clipboard_changed":
      return MESSAGES.captureErrors.clipboard_changed;
    default:
      return MESSAGES.captureErrors.default;
  }
}

export type ErrorNextStep =
  | "settings"
  | "try_another_model"
  | "retry"
  | "retry_or_model"
  | "credits"
  | "none";

export function formatApiError(err: ApiErrorDto): {
  headline: string;
  detail: string | null;
  nextStep: ErrorNextStep;
} {
  switch (err.code) {
    case "ai_no_key":
      return {
        headline: "Add an API key in Settings to use AI actions. Grammar checks work without one.",
        detail: null,
        nextStep: "settings",
      };
    case "ai_bad_request":
      return {
        headline: "The AI provider couldn't run this request.",
        detail: err.detail,
        nextStep: "settings",
      };
    case "ai_unauthorized":
      return {
        headline:
          "The provider didn't accept the key. If the key is correct, try again in a minute.",
        detail: err.detail,
        nextStep: "settings",
      };
    case "ai_key_unverified":
      return {
        headline: "Couldn't verify the OpenRouter key right now. Try again in a minute.",
        detail: err.detail,
        nextStep: "retry",
      };
    case "ai_payment_required":
      return {
        headline: "Out of credits or over this key's limit.",
        detail: err.detail,
        nextStep: "credits",
      };
    case "ai_forbidden":
      return {
        headline: "The provider blocked this request.",
        detail: err.detail,
        nextStep: "try_another_model",
      };
    case "ai_no_provider":
      return {
        headline: "No provider for this model meets your privacy settings, or it's unavailable.",
        detail: err.detail,
        nextStep: "settings",
      };
    case "ai_rate_limited":
      return {
        headline:
          err.retryAfterSecs !== null
            ? `Rate limited. Try again in ${err.retryAfterSecs} s.`
            : "Rate limited. Try again in a moment.",
        detail: err.detail,
        nextStep: "retry",
      };
    case "ai_bad_gateway":
      return {
        headline: "This model isn't responding right now.",
        detail: err.detail,
        nextStep: "retry_or_model",
      };
    case "ai_network":
      return {
        headline: "Can't reach the AI provider or it took too long.",
        detail: err.detail,
        nextStep: "retry",
      };
    case "ai_cut_off":
    case "ai_mid_stream":
      return {
        headline: "The result was cut off.",
        detail: err.detail,
        nextStep: "retry",
      };
    case "ai_empty":
      return {
        headline: "The model returned nothing.",
        detail: null,
        nextStep: "retry",
      };
    case "selection_too_long":
      return {
        headline: MESSAGES.captureErrors.selection_too_long,
        detail: err.detail,
        nextStep: "none",
      };
    case "clipboard_busy":
      return {
        headline: MESSAGES.captureErrors.clipboard_busy,
        detail: err.detail,
        nextStep: "retry",
      };
    case "clipboard_changed":
      return {
        headline: "Your clipboard changed while capturing or pasting. Try again.",
        detail: err.detail,
        nextStep: "retry",
      };
    case "paste_failed":
      return {
        headline: "Couldn't paste into the target app.",
        detail: err.detail,
        nextStep: "none",
      };
    case "accept_stale":
      return {
        headline: "That result is no longer active. Capture the text again to paste it.",
        detail: err.detail,
        nextStep: "none",
      };
    case "accept_in_progress":
      return {
        headline: "A paste is already in progress.",
        detail: err.detail,
        nextStep: "none",
      };
    case "empty_accept":
      return {
        headline: "There's nothing to paste.",
        detail: null,
        nextStep: "none",
      };
    case "invalid_model":
      return {
        headline: "Choose a valid model ID.",
        detail: err.detail,
        nextStep: "settings",
      };
    case "invalid_provider":
      return {
        headline: "Choose a supported AI provider.",
        detail: err.detail,
        nextStep: "settings",
      };
    case "invalid_dictionary_word":
      return {
        headline: "Enter a single word containing letters.",
        detail: err.detail,
        nextStep: "none",
      };
    case "invalid_lint_rule":
      return {
        headline: "Couldn't update that grammar rule.",
        detail: err.detail,
        nextStep: "none",
      };
    case "invalid_action":
      return {
        headline: "Couldn't run that action.",
        detail: err.detail,
        nextStep: "none",
      };
    case "hotkey_invalid":
      return {
        headline: MESSAGES.settings.hotkeyInvalid,
        detail: err.detail,
        nextStep: "none",
      };
    case "hotkey_conflict":
      return {
        headline: MESSAGES.settings.hotkeyConflict(err.detail ?? "That shortcut"),
        detail: null,
        nextStep: "none",
      };
    case "secret_store_error":
      return {
        headline: "Windows Credential Manager returned an error.",
        detail: err.detail,
        nextStep: "settings",
      };
    case "settings_save_failed":
      return {
        headline: "Couldn't save settings.",
        detail: err.detail,
        nextStep: "none",
      };
    case "autostart_error":
      return {
        headline: "Couldn't update the Windows startup setting.",
        detail: err.detail,
        nextStep: "none",
      };
    case "history_error":
      return {
        headline: "Couldn't update local history.",
        detail: err.detail,
        nextStep: "none",
      };
    case "usage_error":
      return {
        headline: "Couldn't update local usage statistics.",
        detail: err.detail,
        nextStep: "none",
      };
    case "updater_error":
      return {
        headline: "Couldn't complete the update check or install.",
        detail: err.detail,
        nextStep: "retry",
      };
    case "opener_error":
      return {
        headline: "Couldn't open that link or folder.",
        detail: err.detail,
        nextStep: "none",
      };
    case "lint_failed":
      return {
        headline: "Grammar check couldn't complete.",
        detail: err.detail,
        nextStep: "retry",
      };
    default:
      return {
        headline: "Something went wrong.",
        detail: err.detail,
        nextStep: "retry",
      };
  }
}
