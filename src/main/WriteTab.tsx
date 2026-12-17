import { useCallback, useEffect, useRef, useState } from "react";
import { ActionBar } from "../components/ActionBar";
import { LintCardList } from "../components/LintCardList";
import { ResultPanel, type ResultState } from "../components/ResultPanel";
import {
  applyAllFixes,
  applySingleFix,
  isLatestLintResponse,
  popUndo,
  pushUndo,
  sliceVisibleCards,
  type LintDto,
  type SuggestionDto,
} from "../lib/grammarLogic";
import {
  addDictionaryWord,
  cancelRewrite,
  copyToClipboard,
  isApiError,
  lintText,
  openExternalUrl,
  recordHistoryEntry,
  rewriteText,
  toggleLintRule,
  type ActionKind,
  type ActionRequestDto,
  type SettingsDto,
  type ToneOption,
} from "../lib/ipc";
import { MESSAGES } from "../lib/messages";
import { formatSourceAppLabel, isEditableTarget } from "../lib/popupLogic";

const EDITOR_MAX_CHARS = 40_000;
const LINT_DEBOUNCE_MS = 300;
const COPIED_RESET_MS = 2000;
const NO_LINTS: LintDto[] = [];

const INITIAL_RESULT: ResultState = {
  status: "idle",
  actionLabel: "",
  text: "",
  partialText: "",
  modelUsed: null,
  costUsd: null,
  elapsedMs: null,
  unchanged: false,
  error: null,
  cutOffDetail: null,
};

function labelForAction(req: ActionRequestDto): string {
  if (req.kind === "change_tone" && req.tone) {
    const toneObj = MESSAGES.tones.find((t) => t.tone === req.tone);
    return toneObj ? `Tone: ${toneObj.label}` : "Tone";
  }
  if (req.kind === "custom") return "Custom";
  return MESSAGES.actions.find((a) => a.kind === req.kind)?.label ?? req.kind;
}

function countWords(text: string): number {
  const trimmed = text.trim();
  if (trimmed.length === 0) return 0;
  return trimmed.split(/\s+/).length;
}

interface WriteTabProps {
  text: string;
  sourceApp: string | null;
  draftRevision?: number;
  recentCustom: string[];
  onTextChange: (next: string) => void;
  onRecentCustomChange: (next: string[]) => void;
  onSettingsChange?: (next: SettingsDto) => void;
  onOpenSettings: () => void;
}

export function WriteTab({
  text,
  sourceApp,
  draftRevision = 0,
  recentCustom,
  onTextChange,
  onRecentCustomChange,
  onSettingsChange,
  onOpenSettings,
}: WriteTabProps) {
  const [lintLoading, setLintLoading] = useState(false);
  const [lintState, setLintState] = useState<{
    text: string;
    english: boolean;
    lints: LintDto[];
  } | null>(null);
  const [lintFailedText, setLintFailedText] = useState<string | null>(null);
  const [ignoredIds, setIgnoredIds] = useState<Set<string>>(() => new Set());
  const [undoStack, setUndoStack] = useState<string[]>([]);
  const [subMode, setSubMode] = useState<"none" | "tone" | "custom">("none");
  const [customInput, setCustomInput] = useState("");
  const [activeAction, setActiveAction] = useState<ActionRequestDto | null>(null);
  const [lastRewriteInput, setLastRewriteInput] = useState("");
  const [result, setResult] = useState<ResultState>(INITIAL_RESULT);
  const [showDiff, setShowDiff] = useState(false);
  const [editingResult, setEditingResult] = useState(false);
  const [copied, setCopied] = useState(false);
  const [liveAnnouncement, setLiveAnnouncement] = useState("");

  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const lintReqIdRef = useRef(0);
  const aiReqIdRef = useRef(0);
  const copiedTimerRef = useRef<number | null>(null);
  const latestTextRef = useRef(text);
  useEffect(() => {
    latestTextRef.current = text;
  }, [text]);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      // Switching tabs unmounts WriteTab; stop any in-flight stream so it does not keep
      // streaming/billing into a discarded component.
      cancelRewrite().catch(() => {});
    };
  }, []);

  const triggerLintNow = useCallback((targetText: string) => {
    if (targetText.trim().length === 0 || targetText.length > EDITOR_MAX_CHARS) {
      lintReqIdRef.current += 1;
      setLintState(null);
      setLintFailedText(null);
      setLintLoading(false);
      return;
    }
    const reqId = ++lintReqIdRef.current;
    setLintLoading(true);
    setLintFailedText(null);
    lintText(targetText, reqId)
      .then((res) => {
        if (!isLatestLintResponse(res.requestId, lintReqIdRef.current)) return;
        // Tag the result with the exact text it belongs to so any later edit prevents stale
        // lints from being shown or applied.
        setLintState({ text: targetText, english: res.english, lints: res.lints });
        setLintLoading(false);
      })
      .catch(() => {
        if (reqId !== lintReqIdRef.current) return;
        // Never leave suggestions from an earlier text on screen after a failed request.
        setLintState(null);
        setLintFailedText(targetText);
        setLintLoading(false);
      });
  }, []);

  // Debounced 300ms Harper linting with stale-response drop. Empty or over-limit text cancels
  // pending linting; the derived values below hide any previous lints for other text immediately.
  useEffect(() => {
    const trimmed = text.trim();
    if (!trimmed || text.length > EDITOR_MAX_CHARS) {
      lintReqIdRef.current += 1;
      return;
    }

    const timer = window.setTimeout(() => {
      triggerLintNow(text);
    }, LINT_DEBOUNCE_MS);

    return () => window.clearTimeout(timer);
  }, [text, triggerLintNow]);

  const clearAiResult = useCallback(() => {
    aiReqIdRef.current += 1;
    cancelRewrite().catch(() => {});
    setActiveAction(null);
    setLastRewriteInput("");
    setResult(INITIAL_RESULT);
    setShowDiff(false);
    setEditingResult(false);
    setCopied(false);
    setLiveAnnouncement("");
  }, []);

  // Reset stale AI / undo / ignore state whenever a new external draft is loaded into WriteTab.
  const prevDraftRevisionRef = useRef(draftRevision);
  useEffect(() => {
    if (draftRevision !== prevDraftRevisionRef.current) {
      prevDraftRevisionRef.current = draftRevision;
      clearAiResult();
      setSubMode("none");
      setIgnoredIds(new Set());
      setUndoStack([]);
    }
  }, [clearAiResult, draftRevision]);

  const hasText = text.trim().length > 0;
  const overLimit = text.length > EDITOR_MAX_CHARS;
  const lintMatchesText = lintState !== null && lintState.text === text && !overLimit;
  const effectiveLints = hasText && lintMatchesText ? lintState.lints : NO_LINTS;
  const effectiveEnglish = hasText && lintMatchesText ? lintState.english : true;
  const lintFailedForCurrentText = hasText && !overLimit && lintFailedText === text;
  // Text changed since the last result (or has no result yet): the debounce is pending, so show
  // "Checking…" instead of briefly claiming there are no grammar issues.
  const lintPending = hasText && !overLimit && !lintMatchesText && !lintFailedForCurrentText;
  const effectiveLoading = hasText && !overLimit && (lintLoading || lintPending);
  const { visible: visibleLints, fixableCount } = sliceVisibleCards(effectiveLints, ignoredIds);

  const runAction = useCallback((currentText: string, req: ActionRequestDto) => {
    if (currentText.trim().length === 0 || currentText.length > EDITOR_MAX_CHARS) return;
    const nextRequestId = ++aiReqIdRef.current;
    const actionLabel = labelForAction(req);
    setActiveAction(req);
    setLastRewriteInput(currentText);
    setSubMode("none");
    setShowDiff(false);
    setEditingResult(false);
    setCopied(false);
    setLiveAnnouncement("");
    setResult({
      ...INITIAL_RESULT,
      status: "streaming",
      actionLabel,
    });

    rewriteText(nextRequestId, currentText, req, (evt) => {
      if (evt.requestId !== aiReqIdRef.current) return;

      switch (evt.event) {
        case "delta":
          setResult((prev) => ({ ...prev, text: prev.text + evt.text }));
          break;
        case "complete":
          setResult((prev) => ({
            ...prev,
            status: "complete",
            text: evt.text,
            modelUsed: evt.modelUsed,
            costUsd: evt.costUsd,
            elapsedMs: evt.elapsedMs,
            unchanged: evt.unchanged,
          }));
          setLiveAnnouncement(MESSAGES.popup.resultReadyAnnouncement);
          break;
        case "cutOff":
          setResult((prev) => ({
            ...prev,
            status: "cut_off",
            partialText: evt.partialText,
            cutOffDetail: evt.detail,
          }));
          break;
        case "error":
          setResult((prev) => ({ ...prev, status: "error", error: evt.error }));
          break;
      }
    }).catch((err: unknown) => {
      if (nextRequestId !== aiReqIdRef.current) return;
      const apiErr = isApiError(err)
        ? err
        : { code: "ai_unexpected", detail: String(err), retryAfterSecs: null };
      setResult((prev) => ({ ...prev, status: "error", error: apiErr }));
    });
  }, []);

  const handleSelectAction = useCallback(
    (kind: ActionKind) => {
      if (kind === "change_tone") {
        setSubMode((prev) => (prev === "tone" ? "none" : "tone"));
        return;
      }
      if (kind === "custom") {
        setSubMode((prev) => (prev === "custom" ? "none" : "custom"));
        return;
      }
      runAction(text, { kind });
    },
    [runAction, text],
  );

  const handleSelectTone = useCallback(
    (tone: ToneOption) => {
      runAction(text, { kind: "change_tone", tone });
    },
    [runAction, text],
  );

  const handleRunCustom = useCallback(
    (instruction: string) => {
      onRecentCustomChange(
        [
          instruction,
          ...recentCustom.filter((item) => item.toLowerCase() !== instruction.toLowerCase()),
        ].slice(0, 5),
      );
      runAction(text, { kind: "custom", customInstruction: instruction });
    },
    [onRecentCustomChange, recentCustom, runAction, text],
  );

  const handleRefine = useCallback(
    (req: ActionRequestDto) => {
      if (result.status !== "complete" || result.text.trim().length === 0) return;
      runAction(result.text, req);
    },
    [result.status, result.text, runAction],
  );

  const handleApplyLint = useCallback(
    (lint: LintDto, suggestion: SuggestionDto) => {
      const nextText = applySingleFix(text, lint, suggestion);
      if (nextText === null || nextText === text) return;
      setUndoStack((prev) => pushUndo(prev, text));
      onTextChange(nextText);
      if (result.status !== "idle") clearAiResult();
    },
    [clearAiResult, onTextChange, result.status, text],
  );

  const handleFixAll = useCallback(() => {
    const { text: nextText, appliedCount } = applyAllFixes(text, effectiveLints, ignoredIds);
    if (appliedCount === 0 || nextText === text) return;
    setUndoStack((prev) => pushUndo(prev, text));
    onTextChange(nextText);
    if (result.status !== "idle") clearAiResult();
  }, [clearAiResult, effectiveLints, ignoredIds, onTextChange, result.status, text]);

  const handleUndo = useCallback(() => {
    const { previousText, nextStack } = popUndo(undoStack);
    if (previousText === null) return;
    setUndoStack(nextStack);
    onTextChange(previousText);
    if (result.status !== "idle") clearAiResult();
  }, [clearAiResult, onTextChange, result.status, undoStack]);

  const handleAddToDictionary = useCallback(
    (word: string) => {
      addDictionaryWord(word)
        .then((updated) => {
          onSettingsChange?.(updated);
          // Re-lint whatever text is current now, not the text captured when the button was clicked.
          triggerLintNow(latestTextRef.current);
        })
        .catch(() => {});
    },
    [onSettingsChange, triggerLintNow],
  );

  const handleDisableRule = useCallback(
    (ruleName: string) => {
      toggleLintRule(ruleName, false)
        .then((updated) => {
          onSettingsChange?.(updated);
          triggerLintNow(latestTextRef.current);
        })
        .catch(() => {});
    },
    [onSettingsChange, triggerLintNow],
  );

  const handleSelectCard = useCallback((lint: LintDto) => {
    const el = textareaRef.current;
    if (!el) return;
    el.focus();
    el.setSelectionRange(lint.start, lint.end);
  }, []);

  const handleUseResult = useCallback(
    (nextText: string) => {
      setUndoStack((prev) => pushUndo(prev, text));
      recordHistoryEntry({
        action: result.actionLabel || "AI rewrite",
        sourceApp,
        model: result.modelUsed ?? "OpenRouter",
        costUsd: result.costUsd,
        original: text,
        result: nextText,
      }).catch(() => {});
      onTextChange(nextText);
      clearAiResult();
    },
    [
      clearAiResult,
      onTextChange,
      result.actionLabel,
      result.costUsd,
      result.modelUsed,
      sourceApp,
      text,
    ],
  );

  // Keyboard shortcuts for Write tab: Ctrl+1..6 actions, Esc cancel/close, tone digits, F Fix all.
  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      const tagName = target?.tagName;
      const isContentEditable = target?.isContentEditable ?? false;

      if (e.key === "Escape") {
        if (editingResult) {
          e.preventDefault();
          setEditingResult(false);
          return;
        }
        if (subMode !== "none") {
          e.preventDefault();
          setSubMode("none");
          return;
        }
        if (result.status === "streaming") {
          e.preventDefault();
          clearAiResult();
          return;
        }
        return;
      }

      if ((e.ctrlKey || e.metaKey) && !e.altKey) {
        const matched = MESSAGES.actions.find((a) => a.key === e.key);
        if (matched) {
          e.preventDefault();
          handleSelectAction(matched.kind);
        }
        return;
      }

      if (e.ctrlKey || e.altKey || e.metaKey) return;
      if (isEditableTarget(tagName, isContentEditable)) return;

      if (subMode === "tone") {
        const matchedTone = MESSAGES.tones.find((t) => t.key === e.key);
        if (matchedTone) {
          e.preventDefault();
          handleSelectTone(matchedTone.tone);
        }
        return;
      }

      if (e.key.toLowerCase() === "f" && fixableCount >= 2) {
        e.preventDefault();
        handleFixAll();
      }
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    clearAiResult,
    editingResult,
    fixableCount,
    handleFixAll,
    handleSelectAction,
    handleSelectTone,
    result.status,
    subMode,
  ]);

  const appLabel = sourceApp ? formatSourceAppLabel(sourceApp) : "";
  const wordCount = countWords(text);
  // LintCardList already displays `No grammar issues` whenever `canUndo` is true and there are no visible lints.
  const showEmptyGrammarBanner =
    hasText &&
    !effectiveLoading &&
    !lintFailedForCurrentText &&
    effectiveEnglish &&
    visibleLints.length === 0 &&
    undoStack.length === 0;

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 md:grid-cols-[1fr_var(--spacing-sidebar)]">
        <div className="flex min-h-0 flex-col gap-2">
          <div className="flex items-center justify-between gap-2 text-xs text-ink-muted">
            <span>{appLabel ? MESSAGES.write.fromApp(appLabel) : ""}</span>
            <div className="flex items-center gap-2">
              {wordCount > 0 && <span>{MESSAGES.write.wordCount(wordCount)} ·</span>}
              <span className={overLimit ? "text-status-error" : ""}>
                {text.length.toLocaleString()} / {EDITOR_MAX_CHARS.toLocaleString()}
              </span>
              {text.length > 0 && (
                <button
                  type="button"
                  onClick={() => {
                    onTextChange("");
                    clearAiResult();
                    setIgnoredIds(new Set());
                    setUndoStack([]);
                  }}
                  className="rounded-sm px-1.5 py-0.5 text-ink-secondary hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
                >
                  {MESSAGES.write.clear}
                </button>
              )}
            </div>
          </div>

          <textarea
            ref={textareaRef}
            aria-label={MESSAGES.a11y.writeEditor}
            value={text}
            onChange={(e) => onTextChange(e.target.value)}
            placeholder={MESSAGES.write.placeholder}
            className="min-h-40 flex-1 resize-none rounded-md border border-line-strong bg-canvas p-3 text-sm leading-relaxed text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
          />

          {overLimit && (
            <p role="alert" className="text-xs text-status-error">
              {MESSAGES.write.charLimitExceeded}
            </p>
          )}
        </div>

        <aside className="min-h-0 overflow-y-auto rounded-md border border-line bg-elevated p-3">
          <LintCardList
            loading={effectiveLoading}
            english={effectiveEnglish}
            checkFailed={lintFailedForCurrentText}
            lints={effectiveLints}
            ignoredIds={ignoredIds}
            canUndo={undoStack.length > 0}
            onApply={handleApplyLint}
            onIgnore={(id) =>
              setIgnoredIds((prev) => {
                const next = new Set(prev);
                next.add(id);
                return next;
              })
            }
            onAddToDictionary={handleAddToDictionary}
            onDisableRule={handleDisableRule}
            onFixAll={handleFixAll}
            onUndo={handleUndo}
            onSelectCard={handleSelectCard}
          />
          {showEmptyGrammarBanner && (
            <p className="text-xs text-ink-muted">{MESSAGES.grammar.noIssues}</p>
          )}
        </aside>
      </div>

      <ActionBar
        activeKind={activeAction?.kind ?? null}
        subMode={subMode}
        customInput={customInput}
        recentCustom={recentCustom}
        disabled={text.trim().length === 0 || overLimit}
        keyPrefix="Ctrl+"
        onSelectAction={handleSelectAction}
        onSelectTone={handleSelectTone}
        onCustomInputChange={setCustomInput}
        onRunCustom={handleRunCustom}
      />

      <ResultPanel
        result={result}
        originalText={text}
        showDiff={showDiff}
        copied={copied}
        editing={editingResult}
        onToggleDiff={() => setShowDiff((prev) => !prev)}
        onToggleEdit={() => {
          setShowDiff(false);
          setEditingResult((prev) => !prev);
        }}
        onEditResultText={(next) =>
          setResult((prev) => ({ ...prev, text: next, unchanged: next === text }))
        }
        onStop={clearAiResult}
        onRefine={handleRefine}
        onRetry={() => {
          if (activeAction) runAction(lastRewriteInput || text, activeAction);
        }}
        onCopy={(val) => {
          copyToClipboard(val)
            .then(() => {
              setCopied(true);
              if (copiedTimerRef.current !== null) {
                window.clearTimeout(copiedTimerRef.current);
              }
              copiedTimerRef.current = window.setTimeout(() => {
                setCopied(false);
                copiedTimerRef.current = null;
              }, COPIED_RESET_MS);
            })
            .catch(() => {});
        }}
        onOpenSettings={onOpenSettings}
        onOpenCredits={() => {
          openExternalUrl("openrouter_credits").catch(() => {});
        }}
        onUseResult={handleUseResult}
      />

      <span className="sr-only" aria-live="polite">
        {liveAnnouncement}
      </span>
    </div>
  );
}
