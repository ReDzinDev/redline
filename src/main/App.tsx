import { type KeyboardEvent, useCallback, useEffect, useRef, useState } from "react";
import {
  cancelRewrite,
  getAppStatus,
  getCuratedModels,
  getSettings,
  listenEditorLoadDraft,
  listenMainNavigate,
  listenThemeChanged,
  listenTrayStatusChanged,
  takeEditorDraft,
  takePendingMainTab,
  type AppStatusDto,
  type MainTab,
  type ModelOptionDto,
  type PendingEditorDraft,
  type ProviderKind,
  type SettingsDto,
} from "../lib/ipc";
import { MESSAGES } from "../lib/messages";
import { applyTheme } from "../lib/theme";
import { HistoryTab } from "./HistoryTab";
import { SettingsTab } from "./SettingsTab";
import { WelcomeView } from "./WelcomeView";
import { WriteTab } from "./WriteTab";

export const WRITE_DRAFT_STORAGE_KEY = "redline.write.draft.v1";

function loadSavedDraft(): string {
  try {
    return window.localStorage.getItem(WRITE_DRAFT_STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

function persistDraft(value: string): void {
  try {
    if (value.length === 0) {
      window.localStorage.removeItem(WRITE_DRAFT_STORAGE_KEY);
    } else {
      window.localStorage.setItem(WRITE_DRAFT_STORAGE_KEY, value);
    }
  } catch {
    // Ignore storage quota or private-mode errors.
  }
}

export function MainApp() {
  const [status, setStatus] = useState<AppStatusDto | null>(null);
  const [settings, setSettings] = useState<SettingsDto | null>(null);
  const [models, setModels] = useState<ModelOptionDto[]>([]);
  const [activeTab, setActiveTab] = useState<MainTab>("write");
  const [editorText, setEditorText] = useState<string>(loadSavedDraft);
  const [editorSourceApp, setEditorSourceApp] = useState<string | null>(null);
  const [draftRevision, setDraftRevision] = useState(0);

  const activeTabRef = useRef<MainTab>("write");
  // Monotonic version so an older focus refresh cannot overwrite a newer settings save.
  const settingsRequestRef = useRef(0);
  useEffect(() => {
    activeTabRef.current = activeTab;
  }, [activeTab]);
  const navigateTab = useCallback((next: MainTab) => {
    if (activeTabRef.current === "write" && next !== "write") {
      // Leaving Write unmounts WriteTab; cancel any active stream for the main window.
      cancelRewrite().catch(() => {});
    }
    activeTabRef.current = next;
    setActiveTab(next);
  }, []);

  // The popup can change settings (+ Dict / Hide rule) and recent custom instructions; refresh
  // when this window regains focus so open tabs show the persisted values.
  useEffect(() => {
    const refreshSettings = () => {
      const requestId = ++settingsRequestRef.current;
      getSettings()
        .then((loaded) => {
          if (settingsRequestRef.current === requestId) setSettings(loaded);
        })
        .catch(() => {});
    };
    window.addEventListener("focus", refreshSettings);
    return () => window.removeEventListener("focus", refreshSettings);
  }, []);

  const handleEditorTextChange = useCallback((next: string) => {
    setEditorText(next);
    persistDraft(next);
  }, []);

  const refreshModelsForProvider = useCallback((provider: ProviderKind) => {
    getCuratedModels(provider)
      .then(setModels)
      .catch(() => {});
  }, []);

  useEffect(() => {
    let active = true;
    let hasAppliedDraft = false;
    const applyDraft = (draft: PendingEditorDraft | null) => {
      if (!active || !draft) return;
      hasAppliedDraft = true;
      setEditorText(draft.text);
      persistDraft(draft.text);
      setEditorSourceApp(draft.sourceApp);
      setDraftRevision((r) => r + 1);
      navigateTab("write");
    };

    // Status/settings load first; startup routing happens before awaiting the model catalog so a
    // live draft arriving during that await cannot be overwritten by older startup state.
    Promise.all([getAppStatus(), getSettings(), takePendingMainTab()])
      .then(async ([loadedStatus, loadedSettings, pendingTab]) => {
        if (!active) return;
        applyTheme(loadedSettings.theme);
        setStatus(loadedStatus);
        setSettings(loadedSettings);
        if (!hasAppliedDraft) {
          if (loadedStatus.hotkeyConflict) {
            setActiveTab("settings");
          } else if (pendingTab) {
            setActiveTab(pendingTab);
          }
        }
        const loadedModels = await getCuratedModels(loadedSettings.provider).catch(() => []);
        if (!active) return;
        setModels(loadedModels);
      })
      .catch(() => {});

    let unlistenNav: (() => void) | null = null;
    let unlistenDraft: (() => void) | null = null;
    let unlistenTheme: (() => void) | null = null;
    let unlistenTray: (() => void) | null = null;

    listenMainNavigate((tab) => {
      navigateTab(tab);
    })
      .then((fn) => {
        unlistenNav = fn;
      })
      .catch(() => {});

    // The Rust side always stashes the draft before emitting `editor:load-draft`; always read the
    // latest stash (instead of also applying the event payload) so startup/live paths cannot
    // double-apply or let an older draft win. The initial take after listener registration closes
    // the cold-start race where the event fired before this listener existed.
    listenEditorLoadDraft(() => {
      takeEditorDraft()
        .then(applyDraft)
        .catch(() => {});
    })
      .then((fn) => {
        if (!active) {
          fn();
          return;
        }
        unlistenDraft = fn;
        takeEditorDraft()
          .then(applyDraft)
          .catch(() => {});
      })
      .catch(() => {
        if (active) {
          takeEditorDraft()
            .then(applyDraft)
            .catch(() => {});
        }
      });

    listenThemeChanged((theme) => {
      applyTheme(theme);
    })
      .then((fn) => {
        unlistenTheme = fn;
      })
      .catch(() => {});

    listenTrayStatusChanged(() => {
      getAppStatus()
        .then(setStatus)
        .catch(() => {});
    })
      .then((fn) => {
        unlistenTray = fn;
      })
      .catch(() => {});

    return () => {
      active = false;
      if (unlistenNav) unlistenNav();
      if (unlistenDraft) unlistenDraft();
      if (unlistenTheme) unlistenTheme();
      if (unlistenTray) unlistenTray();
    };
  }, [navigateTab]);

  if (!status || !settings) {
    return <main className="h-full bg-canvas p-6 text-sm text-ink-muted" />;
  }

  if (!status.welcomeCompleted && !status.hotkeyConflict && activeTab === "write") {
    return (
      <WelcomeView
        status={status}
        onComplete={({ hasOpenRouterKey, autostartEnabled }) => {
          setStatus({
            ...status,
            hasApiKey: status.activeProvider === "openrouter" ? hasOpenRouterKey : status.hasApiKey,
            providerKeyStatus: {
              ...status.providerKeyStatus,
              openrouter: hasOpenRouterKey,
            },
            autostartEnabled,
            welcomeCompleted: true,
          });
          settingsRequestRef.current += 1;
          setSettings({ ...settings, welcomeCompleted: true });
        }}
      />
    );
  }

  const tabs: { id: MainTab; label: string }[] = [
    { id: "write", label: MESSAGES.tabs.write },
    { id: "history", label: MESSAGES.tabs.history },
    { id: "settings", label: MESSAGES.tabs.settings },
  ];

  function handleTabKeyDown(e: KeyboardEvent<HTMLButtonElement>, index: number) {
    let nextIndex: number | null = null;
    if (e.key === "ArrowRight") nextIndex = (index + 1) % tabs.length;
    else if (e.key === "ArrowLeft") nextIndex = (index - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") nextIndex = 0;
    else if (e.key === "End") nextIndex = tabs.length - 1;
    if (nextIndex === null) return;
    e.preventDefault();
    const targetTab = tabs[nextIndex];
    if (!targetTab) return;
    navigateTab(targetTab.id);
    document.getElementById(`tab-${targetTab.id}`)?.focus();
  }

  return (
    <main className="flex h-full flex-col gap-4 bg-canvas p-5 text-ink">
      <header className="flex items-center justify-between gap-4 border-b border-line pb-3">
        <div className="flex items-center gap-4">
          <div className="flex items-center gap-2">
            <span aria-hidden="true" className="h-4 w-1 rounded-full bg-accent" />
            <h1 className="text-base font-semibold tracking-tight text-ink">{MESSAGES.app.name}</h1>
          </div>
          <nav
            aria-label={MESSAGES.a11y.mainSections}
            role="tablist"
            className="flex items-center gap-1"
          >
            {tabs.map((tab, idx) => {
              const selected = activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  id={`tab-${tab.id}`}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  aria-controls={`panel-${tab.id}`}
                  tabIndex={selected ? 0 : -1}
                  onClick={() => navigateTab(tab.id)}
                  onKeyDown={(e) => handleTabKeyDown(e, idx)}
                  className={`rounded-md px-3 py-1 text-xs font-medium transition outline-none focus-visible:ring-2 focus-visible:ring-accent ${
                    selected
                      ? "bg-accent text-accent-contrast"
                      : "text-ink-secondary hover:bg-hover hover:text-ink"
                  }`}
                >
                  {tab.label}
                </button>
              );
            })}
          </nav>
        </div>

        <kbd className="rounded-sm border border-line-strong bg-elevated px-2 py-0.5 font-mono text-xs text-ink-secondary">
          {settings.hotkey}
        </kbd>
      </header>

      <div
        id={`panel-${activeTab}`}
        role="tabpanel"
        aria-labelledby={`tab-${activeTab}`}
        className="flex min-h-0 flex-1 flex-col"
      >
        {activeTab === "write" && (
          <WriteTab
            text={editorText}
            provider={settings.provider}
            sourceApp={editorSourceApp}
            draftRevision={draftRevision}
            recentCustom={settings.recentCustomInstructions}
            personalDictionary={settings.personalDictionary}
            disabledLintRules={settings.disabledLintRules}
            onTextChange={handleEditorTextChange}
            onRecentCustomChange={(next) => {
              settingsRequestRef.current += 1;
              setSettings((prev) => (prev ? { ...prev, recentCustomInstructions: next } : prev));
            }}
            onSettingsChange={(next) => {
              settingsRequestRef.current += 1;
              setSettings(next);
            }}
            onOpenSettings={() => navigateTab("settings")}
          />
        )}

        {activeTab === "history" && (
          <HistoryTab
            historyEnabled={settings.historyEnabled}
            historyRecovered={status.historyRecovered}
            onHistoryCleared={() =>
              setStatus((prev) => (prev ? { ...prev, historyRecovered: false } : prev))
            }
            onOpenInWrite={(value) => {
              handleEditorTextChange(value);
              setEditorSourceApp(null);
              setDraftRevision((r) => r + 1);
              navigateTab("write");
            }}
          />
        )}

        {activeTab === "settings" && (
          <SettingsTab
            status={status}
            settings={settings}
            models={models}
            onStatusChange={(update) =>
              setStatus((prev) =>
                prev === null ? prev : typeof update === "function" ? update(prev) : update,
              )
            }
            onSettingsChange={(next) => {
              settingsRequestRef.current += 1;
              if (next.provider !== settings.provider) {
                refreshModelsForProvider(next.provider);
              }
              setSettings(next);
            }}
          />
        )}
      </div>
    </main>
  );
}
