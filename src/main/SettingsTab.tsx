import { useEffect, useRef, useState } from "react";
import {
  addDictionaryWord,
  checkForUpdate,
  copyToClipboard,
  deleteApiKey,
  getDiagnosticsSummary,
  installUpdate,
  isApiError,
  listLocalModels,
  openExternalUrl,
  openLogFolder,
  removeDictionaryWord,
  saveApiKey,
  saveAutoRunAction,
  saveCustomModel,
  saveDialect,
  saveHistoryEnabled,
  saveHotkey,
  saveModel,
  savePrivacy,
  saveProvider,
  saveTheme,
  setAutostartEnabled,
  testApiKey,
  toggleLintRule,
  type AppStatusDto,
  type ModelOptionDto,
  type ProviderKind,
  type SettingsDto,
  type UpdateCheckDto,
} from "../lib/ipc";
import { formatApiError, getProviderMeta, MESSAGES, PROVIDERS } from "../lib/messages";
import { formatRecordedShortcut } from "../lib/shortcut";
import { applyTheme, type ThemePreference } from "../lib/theme";

const COPIED_RESET_MS = 2000;

type Feedback =
  | { kind: "info"; headline: string; detail?: string | null; showCreditsLink?: boolean }
  | { kind: "error"; headline: string; detail?: string | null; showCreditsLink?: boolean };

function errorToFeedback(err: unknown): Feedback {
  if (isApiError(err)) {
    const formatted = formatApiError(err);
    return {
      kind: "error",
      headline: formatted.headline,
      detail: formatted.detail,
      showCreditsLink: formatted.nextStep === "credits",
    };
  }
  return {
    kind: "error",
    headline: "Something went wrong.",
    detail: err instanceof Error ? err.message : String(err),
  };
}

interface SettingsTabProps {
  status: AppStatusDto;
  settings: SettingsDto;
  models: ModelOptionDto[];
  onStatusChange: (next: AppStatusDto) => void;
  onSettingsChange: (next: SettingsDto) => void;
}

export function SettingsTab({
  status,
  settings,
  models,
  onStatusChange,
  onSettingsChange,
}: SettingsTabProps) {
  const activeProvider = settings.provider;
  const providerMeta = getProviderMeta(activeProvider);
  const currentLocalUrl =
    activeProvider === "ollama"
      ? settings.ollamaBaseUrl
      : activeProvider === "lmstudio"
        ? settings.lmstudioBaseUrl
        : "";
  const activeProviderModel =
    activeProvider === "openrouter"
      ? settings.model
      : (settings.providerModels[activeProvider] ?? providerMeta.defaultModel);

  const [keyInput, setKeyInput] = useState("");
  const [customModelInput, setCustomModelInput] = useState(settings.customModelId ?? "");
  const [providerModelInput, setProviderModelInput] = useState(activeProviderModel);
  const [localUrlInput, setLocalUrlInput] = useState(currentLocalUrl);
  const [localModels, setLocalModels] = useState<string[]>([]);
  const [loadingLocalModels, setLoadingLocalModels] = useState(false);

  const [dictWordInput, setDictWordInput] = useState("");
  const [recordingHotkey, setRecordingHotkey] = useState(false);
  const [busy, setBusy] = useState(false);
  const [testing, setTesting] = useState(false);
  const [checkingModel, setCheckingModel] = useState(false);

  const [feedback, setFeedback] = useState<Feedback | null>(null);
  const [generalFeedback, setGeneralFeedback] = useState<Feedback | null>(null);
  const [grammarFeedback, setGrammarFeedback] = useState<Feedback | null>(null);

  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [downloadPct, setDownloadPct] = useState<number | null>(null);
  const [downloadFinished, setDownloadFinished] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckDto | null>(null);
  const [updateError, setUpdateError] = useState<Feedback | null>(null);
  const [diagnosticsCopied, setDiagnosticsCopied] = useState(false);
  const diagTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (diagTimerRef.current !== null) {
        window.clearTimeout(diagTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (!recordingHotkey) return;
    function onKeyDown(e: KeyboardEvent) {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingHotkey(false);
        return;
      }
      const combo = formatRecordedShortcut(e);
      if (!combo) return;
      setRecordingHotkey(false);
      setGeneralFeedback(null);
      saveHotkey(combo)
        .then((updated) => {
          onSettingsChange(updated);
          onStatusChange({ ...status, hotkey: updated.hotkey, hotkeyConflict: null });
        })
        .catch((err: unknown) => {
          setGeneralFeedback(errorToFeedback(err));
        });
    }
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [onSettingsChange, onStatusChange, recordingHotkey, status]);

  const activeProviderHasKey = providerMeta.isLocal
    ? true
    : (status.providerKeyStatus[activeProvider] ??
      (activeProvider === status.activeProvider ? status.hasApiKey : false));

  async function handleProviderChange(nextProvider: ProviderKind) {
    setFeedback(null);
    setKeyInput("");
    try {
      const updated = await saveProvider(nextProvider);
      onSettingsChange(updated);
      const nextMeta = getProviderMeta(nextProvider);
      setLocalUrlInput(
        nextProvider === "ollama"
          ? updated.ollamaBaseUrl
          : nextProvider === "lmstudio"
            ? updated.lmstudioBaseUrl
            : "",
      );
      setProviderModelInput(
        nextProvider === "openrouter"
          ? updated.model
          : (updated.providerModels[nextProvider] ?? nextMeta.defaultModel),
      );
      setLocalModels([]);
      const nextReady = nextMeta.isLocal ? true : (status.providerKeyStatus[nextProvider] ?? false);
      onStatusChange({
        ...status,
        activeProvider: nextProvider,
        hasApiKey: nextReady,
      });
      setFeedback({
        kind: "info",
        headline: MESSAGES.settings.providerSavedNotice(nextMeta.label),
      });
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    }
  }

  async function handleSaveLocalUrl() {
    setBusy(true);
    setFeedback(null);
    try {
      const updated = await saveProvider(activeProvider, localUrlInput);
      onSettingsChange(updated);
      setFeedback({
        kind: "info",
        headline: MESSAGES.settings.providerSavedNotice(providerMeta.label),
      });
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRefreshLocalModels() {
    setLoadingLocalModels(true);
    setFeedback(null);
    try {
      const discovered = await listLocalModels(activeProvider, localUrlInput);
      setLocalModels(discovered);
      if (discovered.length === 0) {
        setFeedback({ kind: "info", headline: MESSAGES.settings.localNoModels });
      }
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setLoadingLocalModels(false);
    }
  }

  async function handleSaveProviderModel(modelId: string) {
    const trimmed = modelId.trim();
    if (!trimmed) return;
    setBusy(true);
    setFeedback(null);
    try {
      const updated = await saveModel(trimmed, activeProvider);
      onSettingsChange(updated);
      setFeedback({
        kind: "info",
        headline: MESSAGES.settings.modelSavedNotice(trimmed),
      });
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleSaveKey() {
    setBusy(true);
    setFeedback(null);
    try {
      const saved = await saveApiKey(keyInput, activeProvider);
      setKeyInput("");
      onStatusChange({
        ...status,
        hasApiKey: saved,
        providerKeyStatus: { ...status.providerKeyStatus, [activeProvider]: saved },
      });
      setFeedback({ kind: "info", headline: MESSAGES.settings.keySavedNotice });
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleRemoveKey() {
    setBusy(true);
    setFeedback(null);
    try {
      const saved = await deleteApiKey(activeProvider);
      setKeyInput("");
      onStatusChange({
        ...status,
        hasApiKey: saved,
        providerKeyStatus: { ...status.providerKeyStatus, [activeProvider]: saved },
      });
      setFeedback({ kind: "info", headline: MESSAGES.settings.keyRemovedNotice });
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setBusy(false);
    }
  }

  async function handleTestConnection() {
    setTesting(true);
    setFeedback(null);
    try {
      const res = await testApiKey(
        providerMeta.isLocal ? undefined : keyInput,
        activeProvider,
        providerMeta.isLocal ? localUrlInput : undefined,
      );
      setFeedback({
        kind: "info",
        headline: MESSAGES.settings.formatConnectionTestSuccess(activeProvider, res),
      });
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setTesting(false);
    }
  }

  async function handleCheckCustomModel() {
    const trimmed = customModelInput.trim();
    setCheckingModel(true);
    setFeedback(null);
    try {
      const updated = await saveCustomModel(trimmed.length > 0 ? trimmed : null);
      onSettingsChange(updated);
      if (updated.customModelId) {
        setFeedback({
          kind: "info",
          headline: MESSAGES.settings.customModelSavedNotice(updated.customModelId),
        });
      }
    } catch (err: unknown) {
      setFeedback(errorToFeedback(err));
    } finally {
      setCheckingModel(false);
    }
  }

  async function handleAddDictionaryWord() {
    const trimmed = dictWordInput.trim();
    if (!trimmed) return;
    setGrammarFeedback(null);
    try {
      const updated = await addDictionaryWord(trimmed);
      onSettingsChange(updated);
      setDictWordInput("");
    } catch (err: unknown) {
      setGrammarFeedback(errorToFeedback(err));
    }
  }

  async function handleRemoveDictionaryWord(word: string) {
    setGrammarFeedback(null);
    try {
      const updated = await removeDictionaryWord(word);
      onSettingsChange(updated);
    } catch (err: unknown) {
      setGrammarFeedback(errorToFeedback(err));
    }
  }

  async function handleReEnableRule(ruleName: string) {
    setGrammarFeedback(null);
    try {
      const updated = await toggleLintRule(ruleName, true);
      onSettingsChange(updated);
    } catch (err: unknown) {
      setGrammarFeedback(errorToFeedback(err));
    }
  }

  async function handleCopyDiagnostics() {
    try {
      const summary = await getDiagnosticsSummary();
      const lines = [
        `Redline v${summary.appVersion} (${summary.os}/${summary.arch})`,
        `Provider: ${summary.activeProvider} (${summary.activeModel}) · Ready: ${summary.hasApiKey ? "yes" : "no"}`,
        `Grammar: dialect=${summary.dialect}, dictionary=${summary.dictionaryWordCount} words, disabledRules=${summary.disabledRuleCount}`,
        `UI: theme=${summary.theme}, hotkey=${summary.hotkey} (paused=${summary.hotkeyPaused}, conflict=${summary.hotkeyConflict ?? "none"})`,
        `Autostart: ${summary.autostartEnabled}, History: ${summary.historyEnabled}, Recovered: settings=${summary.settingsRecovered}, history=${summary.historyRecovered}`,
      ];
      await copyToClipboard(lines.join("\n"));
      setDiagnosticsCopied(true);
      if (diagTimerRef.current !== null) {
        window.clearTimeout(diagTimerRef.current);
      }
      diagTimerRef.current = window.setTimeout(() => {
        setDiagnosticsCopied(false);
        diagTimerRef.current = null;
      }, COPIED_RESET_MS);
    } catch {
      // Ignore diagnostics copy failure.
    }
  }

  async function handleCheckForUpdate() {
    setCheckingUpdate(true);
    setUpdateError(null);
    setDownloadPct(null);
    setDownloadFinished(false);
    try {
      const res = await checkForUpdate();
      setUpdateResult(res);
    } catch (err: unknown) {
      setUpdateResult(null);
      setUpdateError(errorToFeedback(err));
    } finally {
      setCheckingUpdate(false);
    }
  }

  async function handleInstallUpdate() {
    setInstallingUpdate(true);
    setUpdateError(null);
    setDownloadPct(null);
    setDownloadFinished(false);
    try {
      await installUpdate((evt) => {
        if (evt.event === "started") {
          setDownloadPct(evt.totalBytes ? 0 : null);
        } else if (evt.event === "progress") {
          if (evt.totalBytes && evt.totalBytes > 0) {
            setDownloadPct(Math.min(100, Math.round((evt.downloadedBytes / evt.totalBytes) * 100)));
          }
        } else if (evt.event === "finished") {
          setDownloadPct(100);
          setDownloadFinished(true);
        }
      });
    } catch (err: unknown) {
      setUpdateError(errorToFeedback(err));
      setInstallingUpdate(false);
    }
  }

  return (
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto pr-1">
      {status.hotkeyConflict && (
        <div
          role="alert"
          className="rounded-md border border-status-warning bg-elevated px-4 py-3 text-xs text-ink"
        >
          {MESSAGES.settings.hotkeyConflict(status.hotkeyConflict)}
        </div>
      )}

      {status.settingsRecovered && (
        <div
          role="status"
          className="rounded-md border border-line-strong bg-elevated px-4 py-3 text-xs text-ink-secondary"
        >
          {MESSAGES.settings.settingsRecovered}
        </div>
      )}

      {status.historyRecovered && (
        <div
          role="status"
          className="rounded-md border border-line-strong bg-elevated px-4 py-3 text-xs text-ink-secondary"
        >
          {MESSAGES.settings.historyRecovered}
        </div>
      )}

      {/* 1. General */}
      <section className="space-y-3 rounded-lg border border-line bg-elevated p-4">
        <h2 className="text-sm font-semibold text-ink">{MESSAGES.settings.generalSectionTitle}</h2>

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <p className="text-xs font-medium text-ink">{MESSAGES.settings.hotkeyLabel}</p>
            {status.hotkeyPaused && (
              <p className="text-2xs text-status-warning">{MESSAGES.settings.hotkeyPausedNote}</p>
            )}
          </div>
          <div className="flex items-center gap-2">
            <kbd className="rounded-sm border border-line-strong bg-canvas px-2 py-1 font-mono text-xs text-ink">
              {recordingHotkey ? MESSAGES.settings.hotkeyRecordingPrompt : settings.hotkey}
            </kbd>
            <button
              type="button"
              onClick={() => setRecordingHotkey((prev) => !prev)}
              className="rounded-md border border-line-strong bg-canvas px-2.5 py-1 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.settings.hotkeyRecordButton}
            </button>
          </div>
        </div>

        {generalFeedback && (
          <p
            role={generalFeedback.kind === "error" ? "alert" : "status"}
            className={`text-xs ${
              generalFeedback.kind === "error" ? "text-status-error" : "text-ink-secondary"
            }`}
          >
            {generalFeedback.headline}
          </p>
        )}

        <div className="space-y-1">
          <label htmlFor="theme-select" className="block text-xs font-medium text-ink-secondary">
            {MESSAGES.settings.themeLabel}
          </label>
          <select
            id="theme-select"
            value={settings.theme}
            onChange={(e) => {
              const nextTheme = e.target.value as ThemePreference;
              setGeneralFeedback(null);
              saveTheme(nextTheme)
                .then((updated) => {
                  applyTheme(updated.theme);
                  onSettingsChange(updated);
                })
                .catch((err: unknown) => setGeneralFeedback(errorToFeedback(err)));
            }}
            className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.themes.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>

        <label className="flex items-center gap-2.5 text-xs text-ink">
          <input
            type="checkbox"
            checked={status.autostartEnabled}
            onChange={(e) => {
              const next = e.target.checked;
              setAutostartEnabled(next)
                .then((actual) => onStatusChange({ ...status, autostartEnabled: actual }))
                .catch((err: unknown) => setGeneralFeedback(errorToFeedback(err)));
            }}
            className="rounded-sm accent-accent focus-visible:ring-2 focus-visible:ring-accent"
          />
          <span>{MESSAGES.settings.autostartLabel}</span>
        </label>

        <label className="flex items-center gap-2.5 text-xs text-ink">
          <input
            type="checkbox"
            checked={settings.historyEnabled}
            onChange={(e) => {
              saveHistoryEnabled(e.target.checked)
                .then(onSettingsChange)
                .catch((err: unknown) => setGeneralFeedback(errorToFeedback(err)));
            }}
            className="rounded-sm accent-accent focus-visible:ring-2 focus-visible:ring-accent"
          />
          <span>{MESSAGES.settings.historyEnabledLabel}</span>
        </label>

        <div className="space-y-1">
          <label htmlFor="auto-run-select" className="block text-xs font-medium text-ink-secondary">
            {MESSAGES.settings.autoRunLabel}
          </label>
          <select
            id="auto-run-select"
            value={settings.autoRunAction ?? ""}
            onChange={(e) => {
              const val = e.target.value;
              saveAutoRunAction(val.length > 0 ? val : null)
                .then(onSettingsChange)
                .catch((err: unknown) => setGeneralFeedback(errorToFeedback(err)));
            }}
            className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.autoRunOptions.map((opt) => (
              <option key={opt.value} value={opt.value}>
                {opt.label}
              </option>
            ))}
          </select>
        </div>
      </section>

      {/* 2. AI */}
      <section className="space-y-3 rounded-lg border border-line bg-elevated p-4">
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-sm font-semibold text-ink">{MESSAGES.settings.aiSectionTitle}</h2>
          <div className="flex items-center gap-3">
            <span className="text-xs text-ink-secondary">
              {providerMeta.isLocal
                ? MESSAGES.settings.localReadyBadge
                : activeProviderHasKey
                  ? MESSAGES.settings.apiKeySavedBadge
                  : MESSAGES.settings.apiKeyMissingBadge}
            </span>
            {providerMeta.keysUrlTarget && (
              <button
                type="button"
                onClick={() => openExternalUrl(providerMeta.keysUrlTarget!).catch(() => {})}
                className="text-xs font-medium text-accent underline underline-offset-2 focus-visible:ring-2 focus-visible:ring-accent"
              >
                {MESSAGES.settings.getKeyButton}
              </button>
            )}
          </div>
        </div>

        <div className="space-y-1">
          <label htmlFor="provider-select" className="block text-xs font-medium text-ink-secondary">
            {MESSAGES.settings.providerLabel}
          </label>
          <select
            id="provider-select"
            value={activeProvider}
            onChange={(e) => void handleProviderChange(e.target.value as ProviderKind)}
            className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
          >
            {PROVIDERS.map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
          </select>
          <p className="text-2xs text-ink-muted">{providerMeta.description}</p>
        </div>

        {!providerMeta.isLocal ? (
          <div className="space-y-2">
            <label
              htmlFor="provider-api-key"
              className="block text-xs font-medium text-ink-secondary"
            >
              {providerMeta.keyLabel ?? MESSAGES.settings.apiKeyLabel}
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <input
                id="provider-api-key"
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={keyInput}
                onChange={(e) => setKeyInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !busy && !testing && keyInput.trim().length > 0) {
                    e.preventDefault();
                    void handleSaveKey();
                  }
                }}
                placeholder={providerMeta.keyPlaceholder ?? MESSAGES.settings.apiKeyPlaceholder}
                className="min-w-0 flex-1 rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
              />
              <button
                type="button"
                disabled={busy || testing || keyInput.trim().length === 0}
                onClick={handleSaveKey}
                className="rounded-md bg-accent px-3 py-1.5 text-xs font-medium text-accent-contrast transition hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
              >
                {MESSAGES.settings.saveKeyButton}
              </button>
              <button
                type="button"
                disabled={
                  busy || testing || (!activeProviderHasKey && keyInput.trim().length === 0)
                }
                onClick={handleTestConnection}
                className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
              >
                {testing ? MESSAGES.settings.testingKeyButton : MESSAGES.settings.testKeyButton}
              </button>
              {activeProviderHasKey && (
                <button
                  type="button"
                  disabled={busy || testing}
                  onClick={handleRemoveKey}
                  className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink-secondary transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
                >
                  {MESSAGES.settings.removeKeyButton}
                </button>
              )}
            </div>
          </div>
        ) : (
          <div className="space-y-2">
            <label
              htmlFor="local-base-url"
              className="block text-xs font-medium text-ink-secondary"
            >
              {MESSAGES.settings.localBaseUrlLabel}
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <input
                id="local-base-url"
                type="text"
                spellCheck={false}
                value={localUrlInput}
                onChange={(e) => setLocalUrlInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !busy && localUrlInput.trim().length > 0) {
                    e.preventDefault();
                    void handleSaveLocalUrl();
                  }
                }}
                className="min-w-0 flex-1 rounded-md border border-line-strong bg-canvas px-3 py-1.5 font-mono text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
              />
              <button
                type="button"
                disabled={busy || localUrlInput.trim().length === 0}
                onClick={handleSaveLocalUrl}
                className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
              >
                {MESSAGES.settings.saveUrlButton}
              </button>
              <button
                type="button"
                disabled={busy || testing}
                onClick={handleTestConnection}
                className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
              >
                {testing ? MESSAGES.settings.testingKeyButton : MESSAGES.settings.testKeyButton}
              </button>
              <button
                type="button"
                disabled={loadingLocalModels}
                onClick={handleRefreshLocalModels}
                className="rounded-md bg-accent px-3 py-1.5 text-xs font-medium text-accent-contrast transition hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
              >
                {loadingLocalModels
                  ? MESSAGES.settings.refreshingModelsButton
                  : MESSAGES.settings.refreshModelsButton}
              </button>
            </div>
            <p className="text-2xs text-ink-muted">{MESSAGES.settings.localBaseUrlHelp}</p>
          </div>
        )}

        {activeProvider === "openrouter" && (
          <>
            <div className="space-y-1">
              <label
                htmlFor="model-select"
                className="block text-xs font-medium text-ink-secondary"
              >
                {MESSAGES.settings.modelLabel}
              </label>
              <select
                id="model-select"
                value={settings.model}
                onChange={(e) => {
                  setFeedback(null);
                  saveModel(e.target.value, "openrouter")
                    .then((updated) => {
                      onSettingsChange(updated);
                      setCustomModelInput("");
                    })
                    .catch((err: unknown) => setFeedback(errorToFeedback(err)));
                }}
                className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
              >
                {models.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label} (${m.inputCostPerMillion.toFixed(2)} / $
                    {m.outputCostPerMillion.toFixed(2)} per 1M) — {m.note}
                  </option>
                ))}
              </select>
              {settings.customModelId && (
                <p className="text-2xs text-status-warning">
                  {MESSAGES.settings.modelOverriddenByCustom(settings.customModelId)}
                </p>
              )}
            </div>

            <div className="space-y-1">
              <label
                htmlFor="custom-model-input"
                className="block text-xs font-medium text-ink-secondary"
              >
                {MESSAGES.settings.customModelLabel}
              </label>
              <div className="flex flex-wrap items-center gap-2">
                <input
                  id="custom-model-input"
                  type="text"
                  value={customModelInput}
                  onChange={(e) => setCustomModelInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !checkingModel && customModelInput.trim().length > 0) {
                      e.preventDefault();
                      void handleCheckCustomModel();
                    }
                  }}
                  placeholder={MESSAGES.settings.customModelPlaceholder}
                  className="min-w-0 flex-1 rounded-md border border-line-strong bg-canvas px-3 py-1.5 font-mono text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
                />
                <button
                  type="button"
                  disabled={checkingModel || customModelInput.trim().length === 0}
                  onClick={handleCheckCustomModel}
                  className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
                >
                  {checkingModel
                    ? MESSAGES.settings.customModelCheckingButton
                    : MESSAGES.settings.customModelCheckButton}
                </button>
                {settings.customModelId && (
                  <button
                    type="button"
                    disabled={checkingModel}
                    onClick={() => {
                      setCustomModelInput("");
                      saveCustomModel(null)
                        .then(onSettingsChange)
                        .catch((err: unknown) => setFeedback(errorToFeedback(err)));
                    }}
                    className="rounded-md border border-line-strong bg-canvas px-2.5 py-1.5 text-xs text-ink-secondary hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
                  >
                    {MESSAGES.settings.customModelClearButton}
                  </button>
                )}
              </div>
            </div>

            <label className="flex items-start gap-2.5 text-xs text-ink">
              <input
                type="checkbox"
                checked={settings.denyDataCollection}
                onChange={(e) => {
                  savePrivacy(e.target.checked, settings.requireZdr)
                    .then(onSettingsChange)
                    .catch((err: unknown) => setFeedback(errorToFeedback(err)));
                }}
                className="mt-0.5 rounded-sm accent-accent focus-visible:ring-2 focus-visible:ring-accent"
              />
              <span className="space-y-0.5">
                <span className="block font-medium text-ink">{MESSAGES.settings.privacyLabel}</span>
                <span className="block text-2xs text-ink-muted">
                  {MESSAGES.settings.privacyHelp}
                </span>
              </span>
            </label>

            <label className="flex items-start gap-2.5 text-xs text-ink">
              <input
                type="checkbox"
                checked={settings.requireZdr}
                onChange={(e) => {
                  savePrivacy(settings.denyDataCollection, e.target.checked)
                    .then(onSettingsChange)
                    .catch((err: unknown) => setFeedback(errorToFeedback(err)));
                }}
                className="mt-0.5 rounded-sm accent-accent focus-visible:ring-2 focus-visible:ring-accent"
              />
              <span className="space-y-0.5">
                <span className="block font-medium text-ink">{MESSAGES.settings.zdrLabel}</span>
                <span className="block text-2xs text-ink-muted">{MESSAGES.settings.zdrHelp}</span>
              </span>
            </label>
          </>
        )}

        {activeProvider !== "openrouter" && (
          <div className="space-y-2">
            {models.length > 0 && (
              <div className="space-y-1">
                <label
                  htmlFor="model-select"
                  className="block text-xs font-medium text-ink-secondary"
                >
                  {MESSAGES.settings.modelLabel}
                </label>
                <select
                  id="model-select"
                  value={
                    models.some((m) => m.id === activeProviderModel) ? activeProviderModel : ""
                  }
                  onChange={(e) => {
                    if (e.target.value) {
                      setProviderModelInput(e.target.value);
                      void handleSaveProviderModel(e.target.value);
                    }
                  }}
                  className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
                >
                  {!models.some((m) => m.id === activeProviderModel) && (
                    <option value="">Custom ({activeProviderModel})</option>
                  )}
                  {models.map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.label} (${m.inputCostPerMillion.toFixed(2)} / $
                      {m.outputCostPerMillion.toFixed(2)} per 1M) — {m.note}
                    </option>
                  ))}
                </select>
              </div>
            )}

            {providerMeta.isLocal && localModels.length > 0 && (
              <div className="space-y-1">
                <label
                  htmlFor="local-discovered-select"
                  className="block text-xs font-medium text-ink-secondary"
                >
                  {MESSAGES.settings.modelLabel}
                </label>
                <select
                  id="local-discovered-select"
                  value={localModels.includes(activeProviderModel) ? activeProviderModel : ""}
                  onChange={(e) => {
                    if (e.target.value) {
                      setProviderModelInput(e.target.value);
                      void handleSaveProviderModel(e.target.value);
                    }
                  }}
                  className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 font-mono text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
                >
                  {!localModels.includes(activeProviderModel) && (
                    <option value="">{activeProviderModel}</option>
                  )}
                  {localModels.map((id) => (
                    <option key={id} value={id}>
                      {id}
                    </option>
                  ))}
                </select>
              </div>
            )}

            <div className="space-y-1">
              <label
                htmlFor="provider-model-input"
                className="block text-xs font-medium text-ink-secondary"
              >
                {MESSAGES.settings.localModelLabel}
              </label>
              <div className="flex flex-wrap items-center gap-2">
                <input
                  id="provider-model-input"
                  type="text"
                  spellCheck={false}
                  value={providerModelInput}
                  onChange={(e) => setProviderModelInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !busy && providerModelInput.trim().length > 0) {
                      e.preventDefault();
                      void handleSaveProviderModel(providerModelInput);
                    }
                  }}
                  placeholder={MESSAGES.settings.localModelPlaceholder}
                  className="min-w-0 flex-1 rounded-md border border-line-strong bg-canvas px-3 py-1.5 font-mono text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
                />
                <button
                  type="button"
                  disabled={busy || providerModelInput.trim().length === 0}
                  onClick={() => void handleSaveProviderModel(providerModelInput)}
                  className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
                >
                  {MESSAGES.settings.saveModelButton}
                </button>
              </div>
            </div>
          </div>
        )}

        {feedback && (
          <div
            role={feedback.kind === "error" ? "alert" : "status"}
            className={`space-y-1.5 rounded-md border bg-canvas px-3 py-2 text-xs ${
              feedback.kind === "error"
                ? "border-status-error text-status-error"
                : "border-line-strong text-ink"
            }`}
          >
            <p className="font-medium">{feedback.headline}</p>
            {feedback.detail && <p className="text-ink-secondary">{feedback.detail}</p>}
            {feedback.showCreditsLink && activeProvider === "openrouter" && (
              <button
                type="button"
                onClick={() => openExternalUrl("openrouter_credits").catch(() => {})}
                className="text-xs font-medium text-accent underline underline-offset-2 focus-visible:ring-2 focus-visible:ring-accent"
              >
                {MESSAGES.popup.openCredits}
              </button>
            )}
          </div>
        )}
      </section>

      {/* 3. Grammar */}
      <section className="space-y-3 rounded-lg border border-line bg-elevated p-4">
        <h2 className="text-sm font-semibold text-ink">{MESSAGES.grammar.sectionTitle}</h2>
        <div className="space-y-1">
          <label htmlFor="dialect-select" className="block text-xs font-medium text-ink-secondary">
            {MESSAGES.grammar.dialectLabel}
          </label>
          <select
            id="dialect-select"
            value={settings.dialect}
            onChange={(e) => {
              setGrammarFeedback(null);
              saveDialect(e.target.value)
                .then(onSettingsChange)
                .catch((err: unknown) => setGrammarFeedback(errorToFeedback(err)));
            }}
            className="w-full rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.dialects.map((d) => (
              <option key={d.value} value={d.value}>
                {d.label}
              </option>
            ))}
          </select>
        </div>

        {/* Personal dictionary */}
        <div className="space-y-2 border-t border-line pt-3">
          <label
            htmlFor="dictionary-word-input"
            className="block text-xs font-medium text-ink-secondary"
          >
            {MESSAGES.grammar.personalDictionaryLabel}
          </label>
          <form
            className="flex items-center gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void handleAddDictionaryWord();
            }}
          >
            <input
              id="dictionary-word-input"
              type="text"
              value={dictWordInput}
              onChange={(e) => setDictWordInput(e.target.value)}
              placeholder={MESSAGES.grammar.personalDictionaryPlaceholder}
              className="min-w-0 flex-1 rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
            />
            <button
              type="submit"
              disabled={dictWordInput.trim().length === 0}
              className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
            >
              {MESSAGES.grammar.addWordButton}
            </button>
          </form>
          {settings.personalDictionary.length === 0 ? (
            <p className="text-2xs text-ink-muted">{MESSAGES.grammar.personalDictionaryEmpty}</p>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {settings.personalDictionary.map((word) => (
                <span
                  key={word}
                  className="inline-flex items-center gap-1 rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-xs text-ink"
                >
                  <span>{word}</span>
                  <button
                    type="button"
                    aria-label={MESSAGES.grammar.removeWordLabel(word)}
                    onClick={() => void handleRemoveDictionaryWord(word)}
                    className="rounded-sm px-0.5 text-ink-muted hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
                  >
                    ×
                  </button>
                </span>
              ))}
            </div>
          )}
        </div>

        {/* Disabled grammar rules */}
        <div className="space-y-2 border-t border-line pt-3">
          <p className="text-xs font-medium text-ink-secondary">
            {MESSAGES.grammar.disabledRulesLabel}
          </p>
          {settings.disabledLintRules.length === 0 ? (
            <p className="text-2xs text-ink-muted">{MESSAGES.grammar.disabledRulesEmpty}</p>
          ) : (
            <div className="flex flex-wrap gap-1.5">
              {settings.disabledLintRules.map((rule) => (
                <span
                  key={rule}
                  className="inline-flex items-center gap-1.5 rounded-sm border border-line-strong bg-canvas px-2 py-0.5 font-mono text-2xs text-ink"
                >
                  <span>{rule}</span>
                  <button
                    type="button"
                    onClick={() => void handleReEnableRule(rule)}
                    className="font-sans text-2xs font-medium text-accent hover:underline focus-visible:ring-2 focus-visible:ring-accent"
                  >
                    {MESSAGES.grammar.reEnableRuleButton}
                  </button>
                </span>
              ))}
            </div>
          )}
        </div>

        {grammarFeedback && (
          <p
            role={grammarFeedback.kind === "error" ? "alert" : "status"}
            className={`text-xs ${
              grammarFeedback.kind === "error" ? "text-status-error" : "text-ink-secondary"
            }`}
          >
            {grammarFeedback.headline}
          </p>
        )}
      </section>

      {/* 4. About */}
      <section className="space-y-2 rounded-lg border border-line bg-elevated p-4">
        <h2 className="text-sm font-semibold text-ink">{MESSAGES.settings.aboutSectionTitle}</h2>
        <p className="text-xs font-medium text-ink">
          {MESSAGES.settings.versionLabel(status.appVersion)}
        </p>
        <p className="text-xs text-ink-secondary">{MESSAGES.settings.licensesText}</p>
        <div className="flex flex-wrap gap-2 pt-1">
          <button
            type="button"
            disabled={checkingUpdate || installingUpdate}
            onClick={handleCheckForUpdate}
            className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent disabled:opacity-50"
          >
            {checkingUpdate
              ? MESSAGES.settings.updater.checkingButton
              : MESSAGES.settings.updater.checkButton}
          </button>
          <button
            type="button"
            onClick={() => openLogFolder().catch(() => {})}
            className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.settings.openLogFolderButton}
          </button>
          <button
            type="button"
            onClick={() => void handleCopyDiagnostics()}
            className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
          >
            {diagnosticsCopied
              ? MESSAGES.settings.diagnosticsCopied
              : MESSAGES.settings.copyDiagnosticsButton}
          </button>
          <button
            type="button"
            onClick={() => openExternalUrl("repo").catch(() => {})}
            className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.settings.repoLinkButton}
          </button>
        </div>

        {updateResult && (
          <div
            role="status"
            className="space-y-2 rounded-md border border-line-strong bg-canvas px-3 py-2 text-xs text-ink"
          >
            {updateResult.available && updateResult.version ? (
              <>
                <p className="font-medium">
                  {MESSAGES.settings.updater.available(updateResult.version)}
                </p>
                {updateResult.notes && (
                  <p className="whitespace-pre-line text-ink-secondary">{updateResult.notes}</p>
                )}
                {installingUpdate ? (
                  <p className="text-ink-secondary">
                    {downloadFinished
                      ? MESSAGES.settings.updater.installing
                      : MESSAGES.settings.updater.downloading(downloadPct)}
                  </p>
                ) : (
                  <button
                    type="button"
                    onClick={handleInstallUpdate}
                    className="rounded-md bg-accent px-3 py-1.5 text-xs font-medium text-accent-contrast transition hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
                  >
                    {MESSAGES.settings.updater.installButton}
                  </button>
                )}
              </>
            ) : (
              <p className="text-ink-secondary">
                {MESSAGES.settings.updater.upToDate(updateResult.currentVersion)}
              </p>
            )}
          </div>
        )}

        {updateError && (
          <div
            role="alert"
            className="space-y-1 rounded-md border border-status-error bg-canvas px-3 py-2 text-xs text-status-error"
          >
            <p className="font-medium">{updateError.headline}</p>
            {updateError.detail && <p className="text-ink-secondary">{updateError.detail}</p>}
          </div>
        )}
      </section>
    </div>
  );
}
