// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActionRequestDto, ProviderKind, RewriteStreamEvent } from "../lib/ipc";

const mocks = vi.hoisted(() => ({
  streamHandler: null as ((evt: RewriteStreamEvent) => void) | null,
  lintText: vi.fn(),
  rewriteText: vi.fn(),
  cancelRewrite: vi.fn(),
  copyToClipboard: vi.fn(),
  openExternalUrl: vi.fn(),
  recordHistoryEntry: vi.fn(),
  addDictionaryWord: vi.fn(),
  toggleLintRule: vi.fn(),
}));

vi.mock("../lib/ipc", () => ({
  isApiError: (v: unknown) => typeof v === "object" && v !== null && "code" in v,
  toApiError: (err: unknown) =>
    typeof err === "object" && err !== null && "code" in err
      ? err
      : { code: "ai_unexpected", detail: String(err), retryAfterSecs: null },
  lintText: (...args: unknown[]) => mocks.lintText(...args),
  rewriteText: (
    reqId: number,
    text: string,
    action: ActionRequestDto,
    onEvent: (evt: RewriteStreamEvent) => void,
  ) => {
    mocks.streamHandler = onEvent;
    return mocks.rewriteText(reqId, text, action, onEvent);
  },
  cancelRewrite: (...args: unknown[]) => mocks.cancelRewrite(...args),
  copyToClipboard: (...args: unknown[]) => mocks.copyToClipboard(...args),
  openExternalUrl: (...args: unknown[]) => mocks.openExternalUrl(...args),
  recordHistoryEntry: (...args: unknown[]) => mocks.recordHistoryEntry(...args),
  addDictionaryWord: (...args: unknown[]) => mocks.addDictionaryWord(...args),
  toggleLintRule: (...args: unknown[]) => mocks.toggleLintRule(...args),
}));

import { WriteTab } from "./WriteTab";

function StatefulWriteTab({
  initialText = "",
  provider = "openrouter",
  draftRevision = 0,
}: {
  initialText?: string;
  provider?: ProviderKind;
  draftRevision?: number;
}) {
  const [text, setText] = useState(initialText);
  return (
    <WriteTab
      text={text}
      provider={provider}
      sourceApp="notepad.exe"
      draftRevision={draftRevision}
      recentCustom={[]}
      onTextChange={setText}
      onRecentCustomChange={() => {}}
      onOpenSettings={() => {}}
    />
  );
}

describe("WriteTab component", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.streamHandler = null;
    mocks.lintText.mockImplementation((_text: string, reqId: number) =>
      Promise.resolve({ requestId: reqId, english: true, lints: [] }),
    );
    mocks.rewriteText.mockResolvedValue(undefined);
    mocks.cancelRewrite.mockResolvedValue(undefined);
    mocks.copyToClipboard.mockResolvedValue(undefined);
    mocks.openExternalUrl.mockResolvedValue(undefined);
    mocks.recordHistoryEntry.mockResolvedValue(undefined);
    mocks.addDictionaryWord.mockResolvedValue({ personalDictionary: ["Redline"] });
    mocks.toggleLintRule.mockResolvedValue({ disabledLintRules: [] });
  });

  afterEach(() => {
    cleanup();
  });

  it("displays word count and avoids duplicate No grammar issues banner after fixing last lint", async () => {
    mocks.lintText.mockImplementation((text: string, reqId: number) =>
      Promise.resolve({
        requestId: reqId,
        english: true,
        lints:
          text === "Teh cat."
            ? [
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
              ]
            : [],
      }),
    );

    render(<StatefulWriteTab initialText="Teh cat." />);
    expect(screen.getByText(/2 words/i)).toBeInTheDocument();

    const applyBtn = await screen.findByRole("button", { name: "The" });
    fireEvent.click(applyBtn, { detail: 1 });

    await waitFor(() => {
      const banners = screen.getAllByText("No grammar issues");
      expect(banners).toHaveLength(1);
    });
  });

  it("keeps text typed after a fix when Undo takes the fix back", async () => {
    mocks.lintText.mockImplementation((text: string, reqId: number) =>
      Promise.resolve({
        requestId: reqId,
        english: true,
        lints: text.startsWith("Teh")
          ? [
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
            ]
          : [],
      }),
    );

    render(<StatefulWriteTab initialText="Teh cat." />);
    fireEvent.click(await screen.findByRole("button", { name: "The" }), { detail: 1 });
    const editor = screen.getByLabelText("Write editor");
    expect(editor).toHaveValue("The cat.");

    fireEvent.change(editor, { target: { value: "The cat. It ran away." } });
    fireEvent.click(screen.getByRole("button", { name: "Undo" }), { detail: 1 });
    expect(editor).toHaveValue("Teh cat. It ran away.");
  });

  it("still offers an improved text after a Refine that changes nothing", () => {
    render(<StatefulWriteTab initialText="Draft sentence." />);
    const complete = (requestId: number, unchanged: boolean) =>
      act(() => {
        mocks.streamHandler?.({
          event: "complete",
          requestId,
          text: "Improved sentence.",
          modelUsed: "gpt-6-luna",
          costUsd: null,
          elapsedMs: 120,
          unchanged,
        });
      });

    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    complete(1, false);
    fireEvent.click(screen.getByRole("button", { name: "Shorter" }), { detail: 1 });
    complete(2, true);

    fireEvent.click(screen.getByRole("button", { name: "Use this" }), { detail: 1 });
    expect(screen.getByLabelText("Write editor")).toHaveValue("Improved sentence.");
  });

  it("keeps the improved text and its edits through failed Refines and Retry", async () => {
    render(<StatefulWriteTab initialText="Draft sentence." />);
    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: 1,
        text: "Improved sentence.",
        modelUsed: "gpt-6-luna",
        costUsd: null,
        elapsedMs: 120,
        unchanged: false,
      });
    });

    // The provider refuses the request before any text arrives, and the retry is cut off.
    mocks.rewriteText.mockRejectedValueOnce({ code: "ai_network" });
    fireEvent.click(screen.getByRole("button", { name: "Shorter" }), { detail: 1 });
    expect(await screen.findByRole("alert")).toHaveTextContent("Can't reach the AI provider");
    fireEvent.click(screen.getByRole("button", { name: "Edit" }), { detail: 1 });
    fireEvent.change(screen.getByLabelText("Edit AI result"), {
      target: { value: "Improved sentence, by me." },
    });
    fireEvent.click(screen.getByRole("button", { name: "Retry" }), { detail: 1 });
    expect(mocks.rewriteText).toHaveBeenLastCalledWith(
      3,
      "Improved sentence, by me.",
      { kind: "shorten" },
      expect.any(Function),
    );
    act(() => {
      mocks.streamHandler?.({ event: "cutOff", requestId: 3, partialText: "Impr", detail: null });
    });
    expect(screen.getByRole("alert")).toHaveTextContent("The result was cut off.");

    fireEvent.click(screen.getByRole("button", { name: "Use this" }), { detail: 1 });
    expect(screen.getByLabelText("Write editor")).toHaveValue("Improved sentence, by me.");
    fireEvent.click(screen.getByRole("button", { name: "Undo" }), { detail: 1 });
    expect(screen.getByLabelText("Write editor")).toHaveValue("Draft sentence.");
  });

  it("returns to the improved text when a second Refine is stopped", () => {
    render(<StatefulWriteTab initialText="Draft sentence." />);
    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: 1,
        text: "Improved sentence.",
        modelUsed: "gpt-6-luna",
        costUsd: null,
        elapsedMs: 120,
        unchanged: false,
      });
    });
    fireEvent.click(screen.getByRole("button", { name: "Shorter" }), { detail: 1 });
    fireEvent.keyDown(window, { key: "2", ctrlKey: true });
    fireEvent.click(screen.getByRole("button", { name: "Stop" }), { detail: 1 });

    fireEvent.click(screen.getByRole("button", { name: "Use this" }), { detail: 1 });
    expect(screen.getByLabelText("Write editor")).toHaveValue("Improved sentence.");
  });

  it.each([
    ["openrouter", "Open OpenRouter credits"],
    ["openai", "Open Settings"],
  ] as const)("offers the right next step when %s is out of credits", async (provider, next) => {
    mocks.rewriteText.mockRejectedValueOnce({ code: "ai_payment_required" });
    render(<StatefulWriteTab initialText="Draft sentence." provider={provider} />);
    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });

    const alert = await screen.findByRole("alert");
    expect(within(alert).getByRole("button")).toHaveTextContent(next);
  });

  it("starts one rewrite when Ctrl+1 is held down", () => {
    render(<StatefulWriteTab initialText="Draft sentence." />);

    fireEvent.keyDown(window, { key: "1", ctrlKey: true });
    for (let i = 0; i < 15; i++) {
      fireEvent.keyDown(window, { key: "1", ctrlKey: true, repeat: true });
    }
    expect(mocks.rewriteText).toHaveBeenCalledTimes(1);
  });

  it("labels the editor and clears stale lints when text is emptied or exceeds the editor limit", async () => {
    const tehLint = {
      id: "l1",
      start: 0,
      end: 3,
      flagged: "Teh",
      category: "spelling" as const,
      kind: "Spelling",
      ruleName: "SpellCheck",
      message: "Typo",
      suggestions: [{ label: "The", replacement: "The" }],
    };
    mocks.lintText.mockImplementation((_text: string, reqId: number) =>
      Promise.resolve({ requestId: reqId, english: true, lints: [tehLint] }),
    );

    const renderTab = (text: string) => (
      <WriteTab
        text={text}
        sourceApp={null}
        draftRevision={1}
        recentCustom={[]}
        onTextChange={() => {}}
        onRecentCustomChange={() => {}}
        onOpenSettings={() => {}}
      />
    );
    const { rerender } = render(renderTab("Teh cat."));
    expect(screen.getByLabelText("Write editor")).toBeInTheDocument();
    await screen.findByRole("button", { name: "The" });

    // Emptying the editor hides the stale suggestion immediately.
    rerender(renderTab(""));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "The" })).not.toBeInTheDocument(),
    );

    // Over-limit text clears stale suggestions and does not fire lint_text (which would reject).
    rerender(renderTab("Teh cat."));
    await screen.findByRole("button", { name: "The" });
    const callsBeforeOverLimit = mocks.lintText.mock.calls.length;
    rerender(renderTab("a".repeat(40_001)));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "The" })).not.toBeInTheDocument(),
    );
    expect(mocks.lintText.mock.calls.length).toBe(callsBeforeOverLimit);
    expect(screen.getByRole("alert")).toHaveTextContent(/40,000/);
  });

  it("clears stale lints and reports the failure when a lint request rejects", async () => {
    let failNext = false;
    mocks.lintText.mockImplementation((_text: string, reqId: number) => {
      if (failNext) return Promise.reject(new Error("lint failed"));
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
    });

    const props = {
      sourceApp: null,
      draftRevision: 1,
      recentCustom: [],
      onTextChange: () => {},
      onRecentCustomChange: () => {},
      onOpenSettings: () => {},
    };
    const { rerender } = render(<WriteTab text="Teh cat." {...props} />);
    const fixBtn = await screen.findByRole("button", { name: "The" });
    // Apply a fix first so Undo history exists; the failure must not claim "No grammar issues".
    fireEvent.click(fixBtn, { detail: 1 });
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();

    failNext = true;
    rerender(<WriteTab text="Teh cat!" {...props} />);
    await waitFor(
      () => expect(screen.getByText("Couldn't check grammar right now.")).toBeInTheDocument(),
      { timeout: 1500 },
    );
    expect(screen.queryByRole("button", { name: "The" })).not.toBeInTheDocument();
    expect(screen.queryByText("No grammar issues")).not.toBeInTheDocument();
    // Undo history stays available alongside the failure message.
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
  });

  it("shows Checking instead of No grammar issues while changed text waits for linting", async () => {
    const tehLint = {
      id: "l1",
      start: 0,
      end: 3,
      flagged: "Teh",
      category: "spelling" as const,
      kind: "Spelling",
      ruleName: "SpellCheck",
      message: "Typo",
      suggestions: [{ label: "The", replacement: "The" }],
    };
    mocks.lintText.mockImplementationOnce((_text: string, reqId: number) =>
      Promise.resolve({ requestId: reqId, english: true, lints: [tehLint] }),
    );
    const props = {
      sourceApp: null,
      draftRevision: 1,
      recentCustom: [],
      onTextChange: () => {},
      onRecentCustomChange: () => {},
      onOpenSettings: () => {},
    };
    const { rerender } = render(<WriteTab text="Teh cat." {...props} />);
    await screen.findByRole("button", { name: "The" });

    // Next lint stays pending; during the 300ms debounce the UI must not claim "No grammar issues".
    mocks.lintText.mockImplementation(() => new Promise(() => {}));
    rerender(<WriteTab text="Teh cat!" {...props} />);
    expect(screen.getByText("Checking…")).toBeInTheDocument();
    expect(screen.queryByText("No grammar issues")).not.toBeInTheDocument();
  });

  it("re-lints the current text after an async dictionary action finishes", async () => {
    let resolveDict: ((value: { personalDictionary: string[] }) => void) | undefined;
    mocks.addDictionaryWord.mockImplementation(
      () =>
        new Promise<{ personalDictionary: string[] }>((resolve) => {
          resolveDict = resolve;
        }),
    );
    const tehLint = {
      id: "l1",
      start: 0,
      end: 3,
      flagged: "Teh",
      category: "spelling" as const,
      kind: "Spelling",
      ruleName: "SpellCheck",
      message: "Typo",
      suggestions: [{ label: "The", replacement: "The" }],
    };
    mocks.lintText.mockImplementation((_text: string, reqId: number) =>
      Promise.resolve({ requestId: reqId, english: true, lints: [tehLint] }),
    );
    const props = {
      sourceApp: null,
      draftRevision: 1,
      recentCustom: [],
      onTextChange: () => {},
      onRecentCustomChange: () => {},
      onOpenSettings: () => {},
    };
    const { rerender } = render(<WriteTab text="Teh cat." {...props} />);
    await screen.findByRole("button", { name: "The" });

    fireEvent.click(screen.getByRole("button", { name: "+ Dict" }), { detail: 1 });
    rerender(<WriteTab text="Teh cat!" {...props} />);
    await waitFor(
      () => expect(mocks.lintText).toHaveBeenLastCalledWith("Teh cat!", expect.any(Number)),
      { timeout: 1500 },
    );

    await act(async () => {
      resolveDict?.({ personalDictionary: ["Teh"] });
      await Promise.resolve();
    });
    await waitFor(() => {
      const calls = mocks.lintText.mock.calls;
      expect(calls.length).toBeGreaterThanOrEqual(3);
      expect(calls[calls.length - 1]?.[0]).toBe("Teh cat!");
    });
  });

  it("cancels an in-flight rewrite when unmounted (for example when switching tabs away)", async () => {
    const { unmount } = render(
      <WriteTab
        text="Draft sentence."
        sourceApp={null}
        draftRevision={1}
        recentCustom={[]}
        onTextChange={() => {}}
        onRecentCustomChange={() => {}}
        onOpenSettings={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    await waitFor(() => expect(screen.getByText(/Streaming/i)).toBeInTheDocument());

    mocks.cancelRewrite.mockClear();
    unmount();
    expect(mocks.cancelRewrite).toHaveBeenCalledTimes(1);
  });

  it("keeps Done visible when the result is cleared in edit mode and hides Use this afterwards", async () => {
    const { unmount } = render(
      <WriteTab
        text="Original sentence."
        sourceApp={null}
        draftRevision={1}
        recentCustom={[]}
        onTextChange={() => {}}
        onRecentCustomChange={() => {}}
        onOpenSettings={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: 1,
        text: "Improved sentence.",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 120,
        unchanged: false,
      });
    });
    fireEvent.click(screen.getByRole("button", { name: "Edit" }), { detail: 1 });
    fireEvent.change(screen.getByLabelText("Edit AI result"), { target: { value: "" } });
    expect(screen.getByRole("button", { name: "Done" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("button", { name: "Use this" })).not.toBeInTheDocument();
    unmount();
  });

  it("resets stale AI result on incoming draftRevision and stops streaming on Escape", async () => {
    const { rerender } = render(
      <WriteTab
        text="Old draft"
        sourceApp={null}
        draftRevision={1}
        recentCustom={[]}
        onTextChange={() => {}}
        onRecentCustomChange={() => {}}
        onOpenSettings={() => {}}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    await waitFor(() => expect(screen.getByText(/Streaming/i)).toBeInTheDocument());

    // Escape cancels the in-flight stream.
    fireEvent.keyDown(window, { key: "Escape" });
    expect(mocks.cancelRewrite).toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByText(/Streaming/i)).not.toBeInTheDocument());

    // Run another rewrite, complete it, then load a new incoming draft.
    fireEvent.click(screen.getByRole("button", { name: /Improve/i }), { detail: 1 });
    act(() => {
      mocks.streamHandler?.({
        event: "complete",
        requestId: 3,
        text: "Old improved draft",
        modelUsed: "gpt-4.1-mini",
        costUsd: null,
        elapsedMs: 120,
        unchanged: false,
      });
    });
    expect(screen.getByText("Old improved draft")).toBeInTheDocument();

    rerender(
      <WriteTab
        text="New incoming draft"
        sourceApp="chrome.exe"
        draftRevision={2}
        recentCustom={[]}
        onTextChange={() => {}}
        onRecentCustomChange={() => {}}
        onOpenSettings={() => {}}
      />,
    );

    await waitFor(() => expect(screen.queryByText("Old improved draft")).not.toBeInTheDocument());
  });
});
