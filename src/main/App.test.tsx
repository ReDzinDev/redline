// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppStatusDto, SettingsDto } from "../lib/ipc";

const mocks = vi.hoisted(() => ({
  getAppStatus: vi.fn(),
  getSettings: vi.fn(),
  getCuratedModels: vi.fn(),
  takeEditorDraft: vi.fn(),
  takePendingMainTab: vi.fn(),
  cancelRewrite: vi.fn(),
  listenEditorLoadDraft: vi.fn(),
  listenMainNavigate: vi.fn(),
  listenThemeChanged: vi.fn(),
  listenTrayStatusChanged: vi.fn(),
  listenHistoryUpdated: vi.fn(),
  // Child tabs/components import these from the same module.
  addDictionaryWord: vi.fn(),
  copyToClipboard: vi.fn(),
  lintText: vi.fn(),
  openExternalUrl: vi.fn(),
  recordHistoryEntry: vi.fn(),
  rewriteText: vi.fn(),
  toggleLintRule: vi.fn(),
  clearHistory: vi.fn(),
  getHistory: vi.fn(),
  getUsageSummary: vi.fn(),
  resetUsage: vi.fn(),
  checkForUpdate: vi.fn(),
  deleteApiKey: vi.fn(),
  getDiagnosticsSummary: vi.fn(),
  installUpdate: vi.fn(),
  listLocalModels: vi.fn(),
  openLogFolder: vi.fn(),
  removeDictionaryWord: vi.fn(),
  saveApiKey: vi.fn(),
  saveAutoRunAction: vi.fn(),
  saveCustomModel: vi.fn(),
  saveDialect: vi.fn(),
  saveHistoryEnabled: vi.fn(),
  saveHotkey: vi.fn(),
  saveModel: vi.fn(),
  savePrivacy: vi.fn(),
  saveProvider: vi.fn(),
  saveTheme: vi.fn(),
  setAutostartEnabled: vi.fn(),
  testApiKey: vi.fn(),
  completeWelcome: vi.fn(),
}));

vi.mock("../lib/ipc", () => ({
  isApiError: (v: unknown) => typeof v === "object" && v !== null && "code" in v,
  toApiError: (err: unknown) =>
    typeof err === "object" && err !== null && "code" in err
      ? err
      : { code: "ai_unexpected", detail: String(err), retryAfterSecs: null },
  ...mocks,
}));

import { MainApp, WRITE_DRAFT_STORAGE_KEY } from "./App";

const BASE_STATUS: AppStatusDto = {
  hasApiKey: false,
  activeProvider: "openrouter",
  providerKeyStatus: { openrouter: false },
  hotkey: "Ctrl+Alt+G",
  hotkeyConflict: null,
  hotkeyPaused: false,
  settingsRecovered: false,
  settingsUnreadable: false,
  historyRecovered: false,
  welcomeCompleted: false,
  autostartEnabled: false,
  appVersion: "0.3.0",
};

const BASE_SETTINGS: SettingsDto = {
  hotkey: "Ctrl+Alt+G",
  provider: "openrouter",
  model: "anthropic/claude-haiku-5.5",
  customModelId: null,
  providerModels: {},
  ollamaBaseUrl: "http://127.0.0.1:11434/v1",
  lmstudioBaseUrl: "http://127.0.0.1:1234/v1",
  denyDataCollection: true,
  requireZdr: false,
  historyEnabled: true,
  autoRunAction: null,
  dialect: "american",
  theme: "system",
  personalDictionary: [],
  disabledLintRules: [],
  recentCustomInstructions: [],
  welcomeCompleted: false,
};

describe("MainApp navigation and draft startup", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    window.localStorage.clear();
    mocks.getAppStatus.mockResolvedValue(BASE_STATUS);
    mocks.getSettings.mockResolvedValue(BASE_SETTINGS);
    mocks.getCuratedModels.mockResolvedValue([]);
    mocks.takeEditorDraft.mockResolvedValue(null);
    mocks.takePendingMainTab.mockResolvedValue(null);
    mocks.cancelRewrite.mockResolvedValue(undefined);
    mocks.lintText.mockImplementation((_text: string, reqId: number) =>
      Promise.resolve({ requestId: reqId, english: true, lints: [] }),
    );
    mocks.rewriteText.mockResolvedValue(undefined);
    mocks.listenEditorLoadDraft.mockResolvedValue(() => {});
    mocks.listenMainNavigate.mockResolvedValue(() => {});
    mocks.listenThemeChanged.mockResolvedValue(() => {});
    mocks.listenTrayStatusChanged.mockResolvedValue(() => {});
    mocks.listenHistoryUpdated.mockResolvedValue(() => {});
    mocks.getHistory.mockResolvedValue([]);
    mocks.getUsageSummary.mockResolvedValue({
      today: { requests: 0, costUsd: 0 },
      last7Days: { requests: 0, costUsd: 0 },
      last30Days: { requests: 0, costUsd: 0 },
      recoveredFromCorrupt: false,
    });
  });

  afterEach(() => {
    cleanup();
    window.localStorage.clear();
  });

  it("lets first-run tray navigation open Settings instead of trapping on Welcome", async () => {
    let navigate: ((tab: "write" | "history" | "settings") => void) | null = null;
    mocks.listenMainNavigate.mockImplementation((handler) => {
      navigate = handler;
      return Promise.resolve(() => {});
    });

    render(<MainApp />);
    await screen.findByRole("heading", { name: "Welcome to Redline" });

    act(() => {
      navigate?.("settings");
    });

    await waitFor(() => {
      expect(screen.queryByRole("heading", { name: "Welcome to Redline" })).not.toBeInTheDocument();
      expect(screen.getByRole("tab", { name: "Settings" })).toHaveAttribute(
        "aria-selected",
        "true",
      );
    });
  });

  it("applies a startup stashed draft and later live drafts to the Write editor", async () => {
    mocks.getAppStatus.mockResolvedValue({ ...BASE_STATUS, welcomeCompleted: true });
    mocks.getSettings.mockResolvedValue({ ...BASE_SETTINGS, welcomeCompleted: true });
    let draftHandler: (() => void) | null = null;
    mocks.listenEditorLoadDraft.mockImplementation((handler) => {
      draftHandler = handler as () => void;
      return Promise.resolve(() => {});
    });
    mocks.takeEditorDraft.mockResolvedValueOnce({
      text: "Draft one",
      sourceApp: "notepad.exe",
    });

    render(<MainApp />);
    const editor = await screen.findByLabelText("Write editor");
    await waitFor(() => expect(editor).toHaveValue("Draft one"));
    expect(screen.getByText("From Notepad")).toBeInTheDocument();

    mocks.takeEditorDraft.mockResolvedValueOnce({
      text: "Draft two",
      sourceApp: "chrome.exe",
    });
    act(() => {
      draftHandler?.();
    });
    await waitFor(() => expect(editor).toHaveValue("Draft two"));
    expect(screen.getByText("From Chrome")).toBeInTheDocument();
    expect(window.localStorage.getItem(WRITE_DRAFT_STORAGE_KEY)).toBe("Draft two");
  });

  it("cancels the main-window stream when navigating away from Write", async () => {
    mocks.getAppStatus.mockResolvedValue({ ...BASE_STATUS, welcomeCompleted: true });
    mocks.getSettings.mockResolvedValue({ ...BASE_SETTINGS, welcomeCompleted: true });

    render(<MainApp />);
    const settingsTab = await screen.findByRole("tab", { name: "Settings" });
    fireEvent.click(settingsTab);
    await waitFor(() =>
      expect(screen.getByRole("tab", { name: "Settings" })).toHaveAttribute(
        "aria-selected",
        "true",
      ),
    );
    expect(mocks.cancelRewrite).toHaveBeenCalled();
  });
});
