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
    const applyDraft = (draft: PendingEditorDraft | null) => {
      if (!active || !draft) return;
      setEditorText(draft.text);
      persistDraft(draft.text);
      setEditorSourceApp(draft.sourceApp);
      setDraftRevision((r) => r + 1);
      navigateTab("write");
    };

    Promise.all([getAppStatus(), getSettings(), takeEditorDraft(), takePendingMainTab()])
      .then(async ([loadedStatus, loadedSettings, draft, pendingTab]) => {
        if (!active) return;
        applyTheme(loadedSettings.theme);
        setStatus(loadedStatus);
        setSettings(loadedSettings);
        const loadedModels = await getCuratedModels(loadedSettings.provider).catch(() => []);
        if (!active) return;
        setModels(loadedModels);

        if (draft) {
          applyDraft(draft);
        } else if (loadedStatus.hotkeyConflict) {
          setActiveTab("settings");
        } else if (pendingTab) {
          setActiveTab(pendingTab);
        }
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

    listenEditorLoadDraft((draft) => {
      applyDraft(draft);
      // The Rust side always stashes a copy too; consume it now that the live event was applied
      // so the same draft is not replayed on a later cold open.
      takeEditorDraft().catch(() => {});
    })
      .then((fn) => {
        unlistenDraft = fn;
        // Close the startup race: if a draft was stashed after the initial takeEditorDraft()
        // but before this listener registered, take it now.
        takeEditorDraft()
          .then(applyDraft)
          .catch(() => {});
      })
      .catch(() => {});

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
        onComplete={({ hasApiKey, autostartEnabled }) => {
          setStatus({
            ...status,
            hasApiKey,
            providerKeyStatus: {
              ...status.providerKeyStatus,
              openrouter: hasApiKey,
            },
            autostartEnabled,
            welcomeCompleted: true,
          });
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
            sourceApp={editorSourceApp}
            draftRevision={draftRevision}
            recentCustom={settings.recentCustomInstructions}
            onTextChange={handleEditorTextChange}
            onRecentCustomChange={(next) =>
              setSettings((prev) => (prev ? { ...prev, recentCustomInstructions: next } : prev))
            }
            onSettingsChange={setSettings}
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
            onStatusChange={setStatus}
            onSettingsChange={(next) => {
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
