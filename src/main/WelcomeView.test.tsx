// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppStatusDto } from "../lib/ipc";

const mocks = vi.hoisted(() => ({
  saveApiKey: vi.fn(),
  testApiKey: vi.fn(),
  setAutostartEnabled: vi.fn(),
  completeWelcome: vi.fn(),
  openExternalUrl: vi.fn(),
}));

vi.mock("../lib/ipc", () => ({
  isApiError: (v: unknown) => typeof v === "object" && v !== null && "code" in v,
  saveApiKey: (...args: unknown[]) => mocks.saveApiKey(...args),
  testApiKey: (...args: unknown[]) => mocks.testApiKey(...args),
  setAutostartEnabled: (...args: unknown[]) => mocks.setAutostartEnabled(...args),
  completeWelcome: (...args: unknown[]) => mocks.completeWelcome(...args),
  openExternalUrl: (...args: unknown[]) => mocks.openExternalUrl(...args),
}));

import { WelcomeView } from "./WelcomeView";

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

describe("WelcomeView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.saveApiKey.mockResolvedValue(true);
    mocks.completeWelcome.mockResolvedValue({});
  });

  afterEach(() => {
    cleanup();
  });

  it("saves a replacement key typed before Done even when a key is already stored", async () => {
    const onComplete = vi.fn();
    render(
      <WelcomeView
        status={{ ...BASE_STATUS, hasApiKey: true, providerKeyStatus: { openrouter: true } }}
        onComplete={onComplete}
      />,
    );

    fireEvent.change(screen.getByLabelText("OpenRouter API key"), {
      target: { value: "sk-or-v1-replacement" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    await waitFor(() => expect(mocks.saveApiKey).toHaveBeenCalledWith("sk-or-v1-replacement"));
    expect(mocks.completeWelcome).toHaveBeenCalledTimes(1);
    expect(onComplete).toHaveBeenCalledWith({ hasOpenRouterKey: true, autostartEnabled: false });
  });

  it("shows the OpenRouter key's status, not the active provider's", async () => {
    const onComplete = vi.fn();
    render(
      <WelcomeView
        status={{
          ...BASE_STATUS,
          hasApiKey: true,
          activeProvider: "anthropic",
          providerKeyStatus: { openrouter: false, anthropic: true },
        }}
        onComplete={onComplete}
      />,
    );

    expect(screen.getByRole("button", { name: "Test" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    await waitFor(() =>
      expect(onComplete).toHaveBeenCalledWith({ hasOpenRouterKey: false, autostartEnabled: false }),
    );
  });

  it("tests the typed key with the provider shown, whatever provider is active", async () => {
    mocks.testApiKey.mockResolvedValue({ label: null, limitRemaining: null });
    render(
      <WelcomeView
        status={{ ...BASE_STATUS, activeProvider: "anthropic" }}
        onComplete={() => {}}
      />,
    );

    fireEvent.change(screen.getByLabelText("OpenRouter API key"), {
      target: { value: "sk-or-v1-typed" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Test" }));

    await waitFor(() =>
      expect(mocks.testApiKey).toHaveBeenCalledWith("sk-or-v1-typed", "openrouter"),
    );
  });
});
