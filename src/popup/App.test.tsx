// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  ActionRequestDto,
  PopupSessionEvent,
  RewriteStreamEvent,
  SettingsDto,
} from "../lib/ipc";
import type { ThemePreference } from "../lib/theme";

const mocks = vi.hoisted(() => ({
  sessionHandler: null as ((evt: PopupSessionEvent) => void) | null,
  themeHandler: null as ((theme: ThemePreference) => void) | null,
  streamHandler: null as ((evt: RewriteStreamEvent) => void) | null,
  lastRequestId: 0,
  getSettings: vi.fn(),
  lintText: vi.fn(),
  rewriteText: vi.fn(),
  cancelRewrite: vi.fn(),
  resizePopup: vi.fn(),
  setPopupHasProgress: vi.fn(),
  minimizePopup: vi.fn(),
  startPopupDrag: vi.fn(),
  acceptPopupResult: vi.fn(),
  dismissPopup: vi.fn(),
  copyToClipboard: vi.fn(),
  openInEditor: vi.fn(),
  openSettings: vi.fn(),
  addDictionaryWord: vi.fn(),
  toggleLintRule: vi.fn(),
}));

vi.mock("../lib/ipc", () => ({
  isApiError: (v: unknown) => typeof v === "object" && v !== null && "code" in v,
  toApiError: (err: unknown) =>
    typeof err === "object" && err !== null && "code" in err
      ? err
      : { code: "ai_unexpected", detail: String(err), retryAfterSecs: null },
  getSettings: (...args: unknown[]) => mocks.getSettings(...args),
  lintText: (...args: unknown[]) => mocks.lintText(...args),
  rewriteText: (
    reqId: number,
    text: string,
    action: ActionRequestDto,
    onEvent: (evt: RewriteStreamEvent) => void,
  ) => {
    mocks.lastRequestId = reqId;
    mocks.streamHandler = onEvent;
    return mocks.rewriteText(reqId, text, action, onEvent);
  },
  cancelRewrite: (...args: unknown[]) => mocks.cancelRewrite(...args),
  resizePopup: (...args: unknown[]) => mocks.resizePopup(...args),
  setPopupHasProgress: (...args: unknown[]) => mocks.setPopupHasProgress(...args),
  minimizePopup: (...args: unknown[]) => mocks.minimizePopup(...args),
  startPopupDrag: (...args: unknown[]) => mocks.startPopupDrag(...args),
  acceptPopupResult: (...args: unknown[]) => mocks.acceptPopupResult(...args),
  dismissPopup: (...args: unknown[]) => mocks.dismissPopup(...args),
  copyToClipboard: (...args: unknown[]) => mocks.copyToClipboard(...args),
  openInEditor: (...args: unknown[]) => mocks.openInEditor(...args),
  openSettings: (...args: unknown[]) => mocks.openSettings(...args),
  addDictionaryWord: (...args: unknown[]) => mocks.addDictionaryWord(...args),
  toggleLintRule: (...args: unknown[]) => mocks.toggleLintRule(...args),
  listenPopupSession: (handler: (evt: PopupSessionEvent) => void) => {
    mocks.sessionHandler = handler;
    return Promise.resolve(() => {});
  },
  listenThemeChanged: (handler: (theme: ThemePreference) => void) => {
    mocks.themeHandler = handler;
    return Promise.resolve(() => {});
  },
}));

import { PopupApp } from "./App";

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
  welcomeCompleted: true,
};

function emitReady(text = "Teh quick brown fox.") {
  act(() => {
    mocks.sessionHandler?.({
      phase: "ready",
      sessionId: 7,
      sourceApp: "notepad.exe",
      text,
      recentCustomInstructions: [],
      autoRunAction: null,
    });
  });
}

describe("PopupApp integration", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.sessionHandler = null;
    mocks.themeHandler = null;
    mocks.streamHandler = null;
    document.documentElement.removeAttribute("data-theme");

    mocks.getSettings.mockResolvedValue(BASE_SETTINGS);
    mocks.lintText.mockImplementation((_text: string, reqId: number) =>
      Promise.resolve({ requestId: reqId, english: true, lints: [] }),
    );
    mocks.rewriteText.mockResolvedValue(undefined);
    mocks.cancelRewrite.mockResolvedValue(undefined);
    mocks.resizePopup.mockResolvedValue(undefined);
    mocks.setPopupHasProgress.mockResolvedValue(undefined);
    mocks.minimizePopup.mockResolvedValue(undefined);
    mocks.startPopupDrag.mockResolvedValue(undefined);
    mocks.acceptPopupResult.mockResolvedValue({ outcome: "pasted" });
    mocks.dismissPopup.mockResolvedValue(undefined);
    mocks.copyToClipboard.mockResolvedValue(undefined);
    mocks.openInEditor.mockResolvedValue(undefined);
    mocks.openSettings.mockResolvedValue(undefined);
    mocks.addDictionaryWord.mockResolvedValue(BASE_SETTINGS);
    mocks.toggleLintRule.mockResolvedValue(BASE_SETTINGS);
  });

  afterEach(() => {
    cleanup();
  });

  it("blurs mouse-clicked action buttons so Enter replaces immediately after completion", async () => {
    render(<PopupApp />);
    emitReady("Hello wrld.");

    await waitFor(() => expect(mocks.setPopupHasProgress).toHaveBeenCalledWith(false));

    const improveBtn = screen.getByRole("button", { name: /Improve/i });
    improveBtn.focus();
    fireEvent.click(improveBtn, { detail: 1 });

    expect(document.activeElement).not.toBe(improveBtn);
    await waitFor(() => expect(mocks.setPopupHasProgress).toHaveBeenCalledWith(true));

    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Hello world.",
        modelUsed: "anthropic/claude-haiku-5.5",
        costUsd: 0.0001,
        elapsedMs: 400,
        unchanged: false,
      });
    });

    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() =>
      expect(mocks.acceptPopupResult).toHaveBeenCalledWith(
        7,
        "Hello world.",
        expect.objectContaining({ original: "Hello wrld." }),
      ),
    );
  });

  it("starts one rewrite when an action key is held down", async () => {
    render(<PopupApp />);
    emitReady("Draft sentence.");

    fireEvent.keyDown(window, { key: "1" });
    for (let i = 0; i < 15; i++) fireEvent.keyDown(window, { key: "1", repeat: true });
    expect(mocks.rewriteText).toHaveBeenCalledTimes(1);

    fireEvent.keyUp(window, { key: "1" });
    fireEvent.keyDown(window, { key: "1" });
    expect(mocks.rewriteText).toHaveBeenCalledTimes(2);
  });

  it("cancels the repeated clicks of Enter held on a focused action button", () => {
    render(<PopupApp />);
    emitReady("Draft sentence.");

    // jsdom does not turn Enter into a click; the browser does, unless keydown is cancelled.
    const improveBtn = screen.getByRole("button", { name: /Improve/i });
    expect(fireEvent.keyDown(improveBtn, { key: "Enter" })).toBe(true);
    expect(fireEvent.keyDown(improveBtn, { key: "Enter", repeat: true })).toBe(false);
  });

  it("uses disclosure semantics for picker actions and labels the custom instruction input", async () => {
    render(<PopupApp />);
    emitReady("Draft sentence.");

    const improveBtn = screen.getByRole("button", { name: /Improve/i });
    expect(improveBtn).not.toHaveAttribute("aria-pressed");

    const toneBtn = screen.getByRole("button", { name: /Tone/i });
    expect(toneBtn).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toneBtn, { detail: 1 });
    expect(toneBtn).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(toneBtn, { detail: 1 });
    expect(toneBtn).toHaveAttribute("aria-expanded", "false");

    fireEvent.keyDown(window, { key: "6" });
    expect(screen.getByLabelText("Custom instruction")).toBeInTheDocument();
  });

  it("hides paste/refine actions for a whitespace-only edited result and closes on Enter", async () => {
    render(<PopupApp />);
    emitReady("Original sentence.");
    fireEvent.keyDown(window, { key: "1" });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Improved sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 300,
        unchanged: false,
      });
    });

    fireEvent.click(screen.getByRole("button", { name: "Edit" }), { detail: 1 });
    fireEvent.change(screen.getByLabelText("Edit AI result"), { target: { value: "   " } });
    fireEvent.click(screen.getByRole("button", { name: "Done" }), { detail: 1 });
    expect(screen.queryByRole("button", { name: /Replace/i })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Shorter" })).not.toBeInTheDocument();
    // Edit remains available as a recovery path even when the result is blank.
    expect(screen.getByRole("button", { name: "Edit" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Enter" });
    expect(mocks.acceptPopupResult).not.toHaveBeenCalled();
    expect(mocks.dismissPopup).toHaveBeenCalledWith(true);
  });

  it("after copied_fallback hides Replace, shows the notice, and closes on Enter without a second accept", async () => {
    mocks.acceptPopupResult.mockResolvedValue({ outcome: "copied_fallback" });
    render(<PopupApp />);
    emitReady("Original sentence.");
    fireEvent.keyDown(window, { key: "1" });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Improved sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 300,
        unchanged: false,
      });
    });

    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() =>
      expect(screen.getByText(/copied to your clipboard instead/i)).toBeInTheDocument(),
    );
    expect(mocks.acceptPopupResult).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: /Replace/i })).not.toBeInTheDocument();

    // A second Enter closes the popup (as the hint says) and never calls accept again.
    fireEvent.keyDown(window, { key: "Enter" });
    expect(mocks.acceptPopupResult).toHaveBeenCalledTimes(1);
    expect(mocks.dismissPopup).toHaveBeenCalledWith(true);
  });

  it("clears stale lint cards and shows a failure message when linting fails in the popup", async () => {
    let calls = 0;
    mocks.lintText.mockImplementation((_text: string, reqId: number) => {
      calls += 1;
      if (calls === 1) {
        return Promise.resolve({
          requestId: reqId,
          english: true,
          lints: [
            {
              id: "l1",
              start: 0,
              end: 3,
              flagged: "Teh",
              category: "spelling",
              kind: "Spelling",
              ruleName: "SpellCheck",
              message: "Typo",
              suggestions: [{ label: "The", replacement: "The" }],
            },
          ],
        });
      }
      return Promise.reject(new Error("lint failed"));
    });

    render(<PopupApp />);
    emitReady("Teh cat.");
    const fixBtn = await screen.findByRole("button", { name: "The" });
    fireEvent.click(fixBtn, { detail: 1 });

    await waitFor(() =>
      expect(screen.getByText("Couldn't check grammar right now.")).toBeInTheDocument(),
    );
    expect(screen.queryByRole("button", { name: "The" })).not.toBeInTheDocument();
  });

  it("stops an active stream on first Escape and only dismisses on second Escape", async () => {
    render(<PopupApp />);
    emitReady("Draft sentence.");

    fireEvent.keyDown(window, { key: "1" });
    await waitFor(() => expect(screen.getByText(/Streaming/i)).toBeInTheDocument());

    fireEvent.keyDown(window, { key: "Escape" });
    expect(mocks.cancelRewrite).toHaveBeenCalled();
    expect(mocks.dismissPopup).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByText(/Streaming/i)).not.toBeInTheDocument());

    fireEvent.keyDown(window, { key: "Escape" });
    expect(mocks.dismissPopup).toHaveBeenCalledWith(true);
  });

  it("passes completed AI text on Ctrl+E and supports Refine chaining and inline Edit", async () => {
    render(<PopupApp />);
    emitReady("Original rough sentence.");

    fireEvent.keyDown(window, { key: "1" });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Improved polished sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 320,
        unchanged: false,
      });
    });

    // Ctrl+E sends the completed AI result rather than discarding it.
    fireEvent.keyDown(window, { key: "e", ctrlKey: true });
    expect(mocks.openInEditor).toHaveBeenCalledWith("Improved polished sentence.");

    // Clicking a Refine chip feeds the AI output as input to the next rewrite.
    const shorterChip = screen.getByRole("button", { name: "Shorter" });
    fireEvent.click(shorterChip, { detail: 1 });
    expect(mocks.rewriteText).toHaveBeenLastCalledWith(
      mocks.lastRequestId,
      "Improved polished sentence.",
      { kind: "shorten" },
      expect.any(Function),
    );

    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Polished sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 250,
        unchanged: false,
      });
    });

    // Inline Edit lets the user tweak the AI result before replacing.
    fireEvent.click(screen.getByRole("button", { name: "Edit" }), { detail: 1 });
    const editBox = screen.getByLabelText("Edit AI result");
    fireEvent.change(editBox, { target: { value: "Polished custom sentence." } });
    fireEvent.click(screen.getByRole("button", { name: "Done" }), { detail: 1 });
    fireEvent.click(screen.getByRole("button", { name: /Replace/i }), { detail: 1 });

    await waitFor(() =>
      expect(mocks.acceptPopupResult).toHaveBeenCalledWith(
        7,
        "Polished custom sentence.",
        expect.objectContaining({ original: "Original rough sentence." }),
      ),
    );
  });

  it("keeps Done visible when the edited result is cleared and Esc then Enter closes instead of pasting empty text", async () => {
    render(<PopupApp />);
    emitReady("Original sentence.");

    fireEvent.keyDown(window, { key: "1" });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Improved sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 300,
        unchanged: false,
      });
    });

    fireEvent.click(screen.getByRole("button", { name: "Edit" }), { detail: 1 });
    fireEvent.change(screen.getByLabelText("Edit AI result"), { target: { value: "" } });
    // Done must stay reachable while editing even when the textarea is empty.
    expect(screen.getByRole("button", { name: "Done" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Replace/i })).not.toBeInTheDocument();

    // Esc leaves edit mode; Enter then closes cleanly instead of accepting empty text.
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.keyDown(window, { key: "Enter" });
    expect(mocks.acceptPopupResult).not.toHaveBeenCalled();
    expect(mocks.dismissPopup).toHaveBeenCalledWith(true);
  });

  it("ignores a second Enter while an accept is already in flight", async () => {
    let resolveAccept: ((value: { outcome: "pasted" }) => void) | undefined;
    mocks.acceptPopupResult.mockImplementation(
      () =>
        new Promise<{ outcome: "pasted" }>((resolve) => {
          resolveAccept = resolve;
        }),
    );

    render(<PopupApp />);
    emitReady("Original sentence.");
    fireEvent.keyDown(window, { key: "1" });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "Improved sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 300,
        unchanged: false,
      });
    });

    fireEvent.keyDown(window, { key: "Enter" });
    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() => expect(mocks.acceptPopupResult).toHaveBeenCalledTimes(1));

    await act(async () => {
      resolveAccept?.({ outcome: "pasted" });
      await Promise.resolve();
    });
    expect(mocks.acceptPopupResult).toHaveBeenCalledTimes(1);
  });

  it("can still place an improved text after a Refine that changes nothing", async () => {
    render(<PopupApp />);
    emitReady("Original rough sentence.");
    const complete = (unchanged: boolean) =>
      act(() => {
        mocks.streamHandler?.({
          event: "complete",
          requestId: mocks.lastRequestId,
          text: "Improved polished sentence.",
          modelUsed: "gpt-6-luna",
          costUsd: null,
          elapsedMs: 250,
          unchanged,
        });
      });

    fireEvent.keyDown(window, { key: "1" });
    complete(false);
    fireEvent.click(screen.getByRole("button", { name: "Shorter" }), { detail: 1 });
    complete(true);

    expect(screen.getByRole("button", { name: /Replace/i })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() =>
      expect(mocks.acceptPopupResult).toHaveBeenCalledWith(
        7,
        "Improved polished sentence.",
        expect.objectContaining({ original: "Original rough sentence." }),
      ),
    );
    expect(mocks.dismissPopup).not.toHaveBeenCalled();
  });

  it.each([
    ["fails", { event: "error", error: { code: "ai_network" } }, /Can't reach the AI provider/],
    ["is cut off", { event: "cutOff", partialText: "Impr", detail: null }, /was cut off/],
    ["is stopped", null, null],
    ["fails just as it is stopped", { event: "error", error: { code: "ai_network" } }, null],
  ])("can still place the improved text after a Refine that %s", async (_name, end, message) => {
    render(<PopupApp />);
    emitReady("Original rough sentence.");
    const emit = (evt: object) =>
      act(() => {
        mocks.streamHandler?.({ requestId: mocks.lastRequestId, ...evt } as RewriteStreamEvent);
      });

    fireEvent.keyDown(window, { key: "1" });
    emit({
      event: "complete",
      text: "Improved polished sentence.",
      modelUsed: "gpt-6-luna",
      costUsd: null,
      elapsedMs: 250,
      unchanged: false,
    });
    fireEvent.click(screen.getByRole("button", { name: "Shorter" }), { detail: 1 });
    emit({ event: "delta", text: "Impr" });
    fireEvent.keyDown(window, { key: "e", ctrlKey: true });
    expect(mocks.openInEditor).toHaveBeenLastCalledWith("Improved polished sentence.");
    act(() => {
      if (end) emit(end);
      if (!message) fireEvent.keyDown(window, { key: "Escape" });
    });

    if (message) expect(screen.getByRole("alert")).toHaveTextContent(message);
    else expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Replace/i })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Enter", repeat: true });
    expect(mocks.acceptPopupResult).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() =>
      expect(mocks.acceptPopupResult).toHaveBeenCalledWith(
        7,
        "Improved polished sentence.",
        expect.objectContaining({ action: "Improve", original: "Original rough sentence." }),
      ),
    );
    expect(mocks.dismissPopup).not.toHaveBeenCalled();
  });

  it("offers nothing to place when neither run changed a text with Windows line endings", () => {
    render(<PopupApp />);
    emitReady("First line.\r\nSecond line.");
    const completeUnchanged = () =>
      act(() => {
        mocks.streamHandler?.({
          event: "complete",
          requestId: mocks.lastRequestId,
          text: "First line.\nSecond line.",
          modelUsed: "gpt-6-luna",
          costUsd: null,
          elapsedMs: 250,
          unchanged: true,
        });
      });

    fireEvent.keyDown(window, { key: "1" });
    completeUnchanged();
    fireEvent.click(screen.getByRole("button", { name: "Shorter" }), { detail: 1 });
    completeUnchanged();

    expect(screen.getByText("No changes")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Replace/i })).not.toBeInTheDocument();
  });

  it("preserves Harper fixes on Enter even if a follow-up AI rewrite returns unchanged", async () => {
    mocks.lintText.mockImplementation((text: string, reqId: number) =>
      Promise.resolve({
        requestId: reqId,
        english: true,
        lints:
          text === "Teh cat sat."
            ? [
                {
                  id: "l1",
                  start: 0,
                  end: 3,
                  flagged: "Teh",
                  category: "spelling",
                  kind: "Spelling",
                  ruleName: "SpellCheck",
                  message: "Did you mean The?",
                  suggestions: [{ label: "The", replacement: "The" }],
                },
              ]
            : [],
      }),
    );

    render(<PopupApp />);
    emitReady("Teh cat sat.");

    const fixBtn = await screen.findByRole("button", { name: "The" });
    fireEvent.click(fixBtn, { detail: 1 });

    fireEvent.keyDown(window, { key: "2" });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: mocks.lastRequestId,
        text: "The cat sat.",
        modelUsed: "gpt-4.1-mini",
        costUsd: 0,
        elapsedMs: 200,
        unchanged: true,
      });
    });

    fireEvent.keyDown(window, { key: "Enter" });
    await waitFor(() =>
      expect(mocks.acceptPopupResult).toHaveBeenCalledWith(
        7,
        "The cat sat.",
        expect.objectContaining({ original: "Teh cat sat." }),
      ),
    );
  });

  it("supports + Dict, Hide rule, and live theme updates", async () => {
    mocks.lintText.mockImplementation((_text: string, reqId: number) =>
      Promise.resolve({
        requestId: reqId,
        english: true,
        lints: [
          {
            id: "spell-1",
            start: 0,
            end: 7,
            flagged: "Redline",
            category: "spelling",
            kind: "Spelling",
            ruleName: "SpellCheck",
            message: "Unknown word",
            suggestions: [{ label: "Headline", replacement: "Headline" }],
          },
          {
            id: "rule-1",
            start: 8,
            end: 15,
            flagged: "fox fox",
            category: "grammar",
            kind: "Repetition",
            ruleName: "RepeatedWords",
            message: "Repeated word",
            suggestions: [{ label: "fox", replacement: "fox" }],
          },
        ],
      }),
    );

    render(<PopupApp />);
    emitReady("Redline fox fox.");

    const dictBtn = await screen.findByRole("button", { name: "+ Dict" });
    fireEvent.click(dictBtn, { detail: 1 });
    await waitFor(() => expect(mocks.addDictionaryWord).toHaveBeenCalledWith("Redline"));

    const hideRuleBtn = screen.getByRole("button", { name: "Hide rule" });
    fireEvent.click(hideRuleBtn, { detail: 1 });
    await waitFor(() => expect(mocks.toggleLintRule).toHaveBeenCalledWith("RepeatedWords", false));

    act(() => {
      mocks.themeHandler?.("dark");
    });
    expect(document.documentElement.getAttribute("data-theme")).toBe("dark");
  });
});
