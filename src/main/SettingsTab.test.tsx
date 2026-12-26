// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppStatusDto, ModelOptionDto, SettingsDto } from "../lib/ipc";

const mocks = vi.hoisted(() => ({
  saveHotkey: vi.fn(),
  saveTheme: vi.fn(),
  saveProvider: vi.fn(),
  saveModel: vi.fn(),
  saveDialect: vi.fn(),
  listLocalModels: vi.fn(),
  addDictionaryWord: vi.fn(),
  removeDictionaryWord: vi.fn(),
  toggleLintRule: vi.fn(),
  getDiagnosticsSummary: vi.fn(),
  copyToClipboard: vi.fn(),
}));

vi.mock("../lib/ipc", () => ({
  isApiError: (v: unknown) => typeof v === "object" && v !== null && "code" in v,
  saveHotkey: (...args: unknown[]) => mocks.saveHotkey(...args),
  saveTheme: (...args: unknown[]) => mocks.saveTheme(...args),
  saveProvider: (...args: unknown[]) => mocks.saveProvider(...args),
  saveModel: (...args: unknown[]) => mocks.saveModel(...args),
  saveDialect: (...args: unknown[]) => mocks.saveDialect(...args),
  listLocalModels: (...args: unknown[]) => mocks.listLocalModels(...args),
  addDictionaryWord: (...args: unknown[]) => mocks.addDictionaryWord(...args),
  removeDictionaryWord: (...args: unknown[]) => mocks.removeDictionaryWord(...args),
  toggleLintRule: (...args: unknown[]) => mocks.toggleLintRule(...args),
  getDiagnosticsSummary: (...args: unknown[]) => mocks.getDiagnosticsSummary(...args),
  copyToClipboard: (...args: unknown[]) => mocks.copyToClipboard(...args),
  saveApiKey: vi.fn(),
  deleteApiKey: vi.fn(),
  testApiKey: vi.fn(),
  saveCustomModel: vi.fn(),
  savePrivacy: vi.fn(),
  saveHistoryEnabled: vi.fn(),
  saveAutoRunAction: vi.fn(),
  setAutostartEnabled: vi.fn(),
  checkForUpdate: vi.fn(),
  installUpdate: vi.fn(),
  openExternalUrl: vi.fn(),
  openLogFolder: vi.fn(),
}));

import { SettingsTab } from "./SettingsTab";

const INITIAL_STATUS: AppStatusDto = {
  hasApiKey: true,
  activeProvider: "openrouter",
  providerKeyStatus: {
    openrouter: true,
    openai: false,
    anthropic: false,
    gemini: false,
    ollama: true,
    lmstudio: true,
  },
  hotkey: "Ctrl+Alt+G",
  hotkeyConflict: null,
  hotkeyPaused: false,
  settingsRecovered: false,
  settingsUnreadable: false,
  historyRecovered: false,
  welcomeCompleted: true,
  autostartEnabled: false,
  appVersion: "0.2.2",
};

const INITIAL_SETTINGS: SettingsDto = {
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
  personalDictionary: ["Tauri"],
  disabledLintRules: ["OxfordComma"],
  recentCustomInstructions: [],
  welcomeCompleted: true,
};

const CURATED: ModelOptionDto[] = [
  {
    id: "anthropic/claude-haiku-5.5",
    label: "Claude Haiku 5.5",
    inputCostPerMillion: 0.1,
    outputCostPerMillion: 0.5,
    note: "Default",
  },
];

function SettingsHarness() {
  const [status, setStatus] = useState(INITIAL_STATUS);
  const [settings, setSettings] = useState(INITIAL_SETTINGS);
  return (
    <SettingsTab
      status={status}
      settings={settings}
      models={CURATED}
      onStatusChange={setStatus}
      onSettingsChange={setSettings}
    />
  );
}

describe("SettingsTab component", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    document.documentElement.removeAttribute("data-theme");
  });

  afterEach(() => {
    cleanup();
  });

  it("records physical e.code shortcuts like Ctrl+Shift+1 and switches theme live", async () => {
    mocks.saveHotkey.mockResolvedValue({ ...INITIAL_SETTINGS, hotkey: "Ctrl+Shift+1" });
    mocks.saveTheme.mockResolvedValue({ ...INITIAL_SETTINGS, theme: "dark" });

    render(<SettingsHarness />);

    fireEvent.click(screen.getByRole("button", { name: "Record shortcut" }));
    fireEvent.keyDown(window, {
      ctrlKey: true,
      shiftKey: true,
      key: "!",
      code: "Digit1",
    });

    await waitFor(() => expect(mocks.saveHotkey).toHaveBeenCalledWith("Ctrl+Shift+1"));

    fireEvent.change(screen.getByLabelText("Appearance"), { target: { value: "dark" } });
    await waitFor(() => expect(mocks.saveTheme).toHaveBeenCalledWith("dark"));
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
  });

  it("switches to Ollama local provider and discovers loopback models", async () => {
    mocks.saveProvider.mockResolvedValue({ ...INITIAL_SETTINGS, provider: "ollama" });
    mocks.listLocalModels.mockResolvedValue(["llama3.2", "qwen2.5:7b"]);

    render(<SettingsHarness />);

    fireEvent.change(screen.getByLabelText("AI provider"), { target: { value: "ollama" } });
    await waitFor(() => expect(mocks.saveProvider).toHaveBeenCalledWith("ollama"));

    expect(screen.getByText("Local loopback (no key required)")).toBeInTheDocument();
    expect(screen.queryByText(/Require Zero Data Retention/i)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Refresh models" }));
    await waitFor(() =>
      expect(mocks.listLocalModels).toHaveBeenCalledWith("ollama", "http://127.0.0.1:11434/v1"),
    );
    expect(await screen.findByRole("option", { name: "qwen2.5:7b" })).toBeInTheDocument();
  });

  it("manages personal dictionary, re-enables rules, and copies diagnostics", async () => {
    mocks.addDictionaryWord.mockResolvedValue({
      ...INITIAL_SETTINGS,
      personalDictionary: ["Redline", "Tauri"],
    });
    mocks.removeDictionaryWord.mockResolvedValue({
      ...INITIAL_SETTINGS,
      personalDictionary: ["Redline"],
    });
    mocks.toggleLintRule.mockResolvedValue({
      ...INITIAL_SETTINGS,
      disabledLintRules: [],
    });
    mocks.getDiagnosticsSummary.mockResolvedValue({
      appVersion: "0.2.2",
      os: "windows",
      arch: "x86_64",
      activeProvider: "openrouter",
      activeModel: "anthropic/claude-haiku-5.5",
      dialect: "american",
      theme: "system",
      hotkey: "Ctrl+Alt+G",
      hotkeyPaused: false,
      hotkeyConflict: null,
      autostartEnabled: false,
      hasApiKey: true,
      dictionaryWordCount: 1,
      disabledRuleCount: 1,
      historyEnabled: true,
      settingsRecovered: false,
      historyRecovered: false,
    });
    mocks.copyToClipboard.mockResolvedValue(undefined);

    render(<SettingsHarness />);

    const dictInput = screen.getByLabelText("Personal dictionary");
    fireEvent.change(dictInput, { target: { value: "Redline" } });
    fireEvent.click(screen.getByRole("button", { name: "Add" }));
    await waitFor(() => expect(mocks.addDictionaryWord).toHaveBeenCalledWith("Redline"));
    expect(await screen.findByText("Redline")).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: 'Remove "Tauri" from personal dictionary' }),
    );
    await waitFor(() => expect(mocks.removeDictionaryWord).toHaveBeenCalledWith("Tauri"));

    fireEvent.click(screen.getByRole("button", { name: "Re-enable" }));
    await waitFor(() => expect(mocks.toggleLintRule).toHaveBeenCalledWith("OxfordComma", true));

    fireEvent.click(screen.getByRole("button", { name: "Copy diagnostics" }));
    await waitFor(() => expect(mocks.copyToClipboard).toHaveBeenCalled());
    const copiedText = mocks.copyToClipboard.mock.calls[0]?.[0] as string;
    expect(copiedText).toContain("Redline v0.2.2");
    expect(copiedText).toContain("Provider: openrouter");
  });
});
