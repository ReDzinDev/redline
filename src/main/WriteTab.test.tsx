// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ActionRequestDto, RewriteStreamEvent } from "../lib/ipc";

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
  draftRevision = 0,
}: {
  initialText?: string;
  draftRevision?: number;
}) {
  const [text, setText] = useState(initialText);
  return (
    <WriteTab
      text={text}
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
