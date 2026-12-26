import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { ActionBar } from "../components/ActionBar";
import { LintCardList } from "../components/LintCardList";
import { ResultPanel, type ResultState } from "../components/ResultPanel";
import { UnderlinedText } from "../components/UnderlinedText";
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
  acceptPopupResult,
  addDictionaryWord,
  cancelRewrite,
  copyToClipboard,
  dismissPopup,
  getSettings,
  isApiError,
  lintText,
  listenPopupSession,
  listenThemeChanged,
  minimizePopup,
  openInEditor,
  openSettings,
  resizePopup,
  rewriteText,
  setPopupHasProgress,
  startPopupDrag,
  toApiError,
  toggleLintRule,
  type AcceptHistoryMetaDto,
  type ActionKind,
  type ActionRequestDto,
  type ToneOption,
} from "../lib/ipc";
import { formatApiError, formatCaptureError, MESSAGES } from "../lib/messages";
import {
  formatSourceAppLabel,
  isEditableTarget,
  resolveEnterAction,
  shouldIgnoreGlobalEnter,
} from "../lib/popupLogic";
import {
  INITIAL_RESULT,
  applyRewriteEvent,
  isSameText,
  labelForAction,
  startRun,
} from "../lib/rewrite";
import { applyTheme } from "../lib/theme";
import { useCopiedFlag } from "../lib/useCopiedFlag";

export function PopupApp() {
  const [phase, setPhase] = useState<"capturing" | "ready" | "error">("capturing");
  const [sourceApp, setSourceApp] = useState("");
  const [initialText, setInitialText] = useState("");
  const [text, setText] = useState("");
  const [captureErrorCode, setCaptureErrorCode] = useState<string | null>(null);
  const [recentCustom, setRecentCustom] = useState<string[]>([]);
  const [subMode, setSubMode] = useState<"none" | "tone" | "custom">("none");
  const [customInput, setCustomInput] = useState("");
  const [activeAction, setActiveAction] = useState<ActionRequestDto | null>(null);
  const [lastRewriteInput, setLastRewriteInput] = useState("");
  const [result, setResult] = useState<ResultState>(INITIAL_RESULT);
  const [showDiff, setShowDiff] = useState(false);
  const [editingResult, setEditingResult] = useState(false);
  const [copiedText, markCopied, resetCopied] = useCopiedFlag<string>();
  const [liveAnnouncement, setLiveAnnouncement] = useState("");
  const [fallbackNotice, setFallbackNotice] = useState<{
    kind: "info" | "error";
    text: string;
  } | null>(null);

  // Harper state
  const [lintLoading, setLintLoading] = useState(false);
  const [lintEnglish, setLintEnglish] = useState(true);
  const [lintFailed, setLintFailed] = useState(false);
  const [lints, setLints] = useState<LintDto[]>([]);
  const [ignoredIds, setIgnoredIds] = useState<Set<string>>(() => new Set());
  const [undoStack, setUndoStack] = useState<string[]>([]);
  const [highlightedLintId, setHighlightedLintId] = useState<string | null>(null);
  const [lintsExpandedDuringResult, setLintsExpandedDuringResult] = useState(false);

  const sessionIdRef = useRef(0);
  const aiRequestIdRef = useRef(0);
  const lintRequestIdRef = useRef(0);
  const expandedRef = useRef(false);
  const acceptInFlightRef = useRef(false);
  // Synchronous mirror of fallbackNotice.kind so the global keydown handler and accept guard see
  // the result of a just-finished accept without waiting for a passive effect to re-subscribe.
  const fallbackNoticeKindRef = useRef<"none" | "info" | "error">("none");
  const latestTextRef = useRef(text);
  useEffect(() => {
    latestTextRef.current = text;
  }, [text]);

  // Sync theme on mount and whenever Settings changes it.
  useEffect(() => {
    getSettings()
      .then((s) => applyTheme(s.theme))
      .catch(() => {});

    let unlistenTheme: (() => void) | null = null;
    listenThemeChanged((theme) => applyTheme(theme))
      .then((fn) => {
        unlistenTheme = fn;
      })
      .catch(() => {});

    return () => {
      if (unlistenTheme) unlistenTheme();
    };
  }, []);

  const runLint = useCallback((targetText: string) => {
    const reqId = ++lintRequestIdRef.current;
    setLintLoading(true);
    setLintFailed(false);
    lintText(targetText, reqId)
      .then((res) => {
        if (!isLatestLintResponse(res.requestId, lintRequestIdRef.current)) return;
        setLintEnglish(res.english);
        setLints(res.lints);
        setLintLoading(false);
        setLintFailed(false);
      })
      .catch(() => {
        if (reqId !== lintRequestIdRef.current) return;
        // Drop suggestions from the previous text and surface the failure instead of leaving
        // stale cards active on the new text.
        setLints([]);
        setLintEnglish(true);
        setLintLoading(false);
        setLintFailed(true);
      });
  }, []);

  const endRun = useCallback(
    (nextResult: (prev: ResultState) => ResultState) => {
      aiRequestIdRef.current += 1;
      cancelRewrite().catch(() => {});
      setActiveAction(null);
      setLastRewriteInput("");
      setResult(nextResult);
      setShowDiff(false);
      setEditingResult(false);
      resetCopied();
      setLiveAnnouncement("");
    },
    [resetCopied],
  );
  const clearAiResult = useCallback(() => endRun(() => INITIAL_RESULT), [endRun]);
  const handleStop = useCallback(() => endRun((prev) => prev.earlier ?? INITIAL_RESULT), [endRun]);

  const runAction = useCallback(
    (currentText: string, req: ActionRequestDto) => {
      if (currentText.trim().length === 0) return;
      const nextRequestId = ++aiRequestIdRef.current;
      const actionLabel = labelForAction(req);
      setActiveAction(req);
      setLastRewriteInput(currentText);
      setSubMode("none");
      setShowDiff(false);
      setEditingResult(false);
      resetCopied();
      setLiveAnnouncement("");
      setLintsExpandedDuringResult(false);
      setResult((prev) => startRun(prev, actionLabel));

      rewriteText(nextRequestId, currentText, req, (evt) => {
        if (evt.requestId !== aiRequestIdRef.current) return;
        const inputIsCurrentText = isSameText(currentText, latestTextRef.current);
        setResult((prev) => applyRewriteEvent(prev, evt, inputIsCurrentText));
        if (evt.event === "complete") {
          setLiveAnnouncement(MESSAGES.popup.resultReadyAnnouncement);
        }
      }).catch((err: unknown) => {
        if (nextRequestId !== aiRequestIdRef.current) return;
        const evt = { event: "error", requestId: nextRequestId, error: toApiError(err) } as const;
        setResult((prev) => applyRewriteEvent(prev, evt, false));
      });
    },
    [resetCopied],
  );

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    listenPopupSession((evt) => {
      // Session ids only grow; ignore a stale Ready/Error event from an older session that
      // raced a newer Capturing event.
      if (evt.sessionId < sessionIdRef.current) return;
      if (evt.sessionId !== sessionIdRef.current) {
        // A new session's accepts must not be blocked by an older session's in-flight accept.
        acceptInFlightRef.current = false;
      }
      sessionIdRef.current = evt.sessionId;
      aiRequestIdRef.current += 1;
      lintRequestIdRef.current += 1;
      resetCopied();
      setShowDiff(false);
      setEditingResult(false);
      fallbackNoticeKindRef.current = "none";
      setFallbackNotice(null);
      setLiveAnnouncement("");
      setSubMode("none");
      setCustomInput("");
      setActiveAction(null);
      setLastRewriteInput("");
      setResult(INITIAL_RESULT);
      setLints([]);
      setLintEnglish(true);
      setLintFailed(false);
      setLintLoading(false);
      setIgnoredIds(new Set());
      setUndoStack([]);
      setHighlightedLintId(null);
      setLintsExpandedDuringResult(false);

      if (evt.phase === "capturing") {
        expandedRef.current = false;
        setPhase("capturing");
        setSourceApp(evt.sourceApp);
        setInitialText("");
        setText("");
        setCaptureErrorCode(null);
      } else if (evt.phase === "ready") {
        setPhase("ready");
        setSourceApp(evt.sourceApp);
        setInitialText(evt.text);
        setText(evt.text);
        setCaptureErrorCode(null);
        setRecentCustom(evt.recentCustomInstructions);

        runLint(evt.text);

        if (
          evt.autoRunAction &&
          (evt.autoRunAction === "improve" ||
            evt.autoRunAction === "fix_grammar" ||
            evt.autoRunAction === "shorten" ||
            evt.autoRunAction === "make_clearer")
        ) {
          runAction(evt.text, { kind: evt.autoRunAction });
        }
      } else {
        setPhase("error");
        setSourceApp(evt.sourceApp);
        setInitialText("");
        setText("");
        setCaptureErrorCode(evt.errorCode);
      }
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      if (unlisten) unlisten();
    };
  }, [resetCopied, runAction, runLint]);

  const { visible: visibleLints, fixableCount } = sliceVisibleCards(lints, ignoredIds);
  const shouldExpand = result.status !== "idle" || subMode !== "none" || visibleLints.length >= 2;

  useEffect(() => {
    if (expandedRef.current === shouldExpand) return;
    expandedRef.current = shouldExpand;
    resizePopup(shouldExpand).catch(() => {});
  }, [shouldExpand]);

  const harperFixesApplied = text !== initialText;
  const hasProgress =
    phase === "ready" &&
    !fallbackNotice &&
    (harperFixesApplied || result.status !== "idle" || subMode !== "none" || editingResult);

  useEffect(() => {
    setPopupHasProgress(hasProgress).catch(() => {});
  }, [hasProgress]);

  const handleApplyLint = useCallback(
    (lint: LintDto, suggestion: SuggestionDto) => {
      const nextText = applySingleFix(text, lint, suggestion);
      if (nextText === null || nextText === text) return;
      setUndoStack((prev) => pushUndo(prev, text));
      setText(nextText);
      if (result.status !== "idle") {
        clearAiResult();
      }
      runLint(nextText);
    },
    [clearAiResult, result.status, runLint, text],
  );

  const handleFixAll = useCallback(() => {
    const { text: nextText, appliedCount } = applyAllFixes(text, lints, ignoredIds);
    if (appliedCount === 0 || nextText === text) return;
    setUndoStack((prev) => pushUndo(prev, text));
    setText(nextText);
    if (result.status !== "idle") {
      clearAiResult();
    }
    runLint(nextText);
  }, [clearAiResult, ignoredIds, lints, result.status, runLint, text]);

  const handleUndo = useCallback(() => {
    const { previousText, nextStack } = popUndo(undoStack);
    if (previousText === null) return;
    setUndoStack(nextStack);
    setText(previousText);
    if (result.status !== "idle") {
      clearAiResult();
    }
    runLint(previousText);
  }, [clearAiResult, result.status, runLint, undoStack]);

  const handleIgnoreLint = useCallback((lintId: string) => {
    setIgnoredIds((prev) => {
      const next = new Set(prev);
      next.add(lintId);
      return next;
    });
  }, []);

  const handleAddToDictionary = useCallback(
    (word: string) => {
      addDictionaryWord(word)
        .then(() => {
          // Use the latest text, not the text captured when the button was clicked.
          runLint(latestTextRef.current);
        })
        .catch(() => {});
    },
    [runLint],
  );

  const handleDisableRule = useCallback(
    (ruleName: string) => {
      toggleLintRule(ruleName, false)
        .then(() => {
          runLint(latestTextRef.current);
        })
        .catch(() => {});
    },
    [runLint],
  );

  const handleSelectAction = useCallback(
    (kind: ActionKind) => {
      if (phase !== "ready") return;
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
    [phase, runAction, text],
  );

  const handleSelectTone = useCallback(
    (tone: ToneOption) => {
      if (phase !== "ready") return;
      runAction(text, { kind: "change_tone", tone });
    },
    [phase, runAction, text],
  );

  const handleRunCustom = useCallback(
    (instruction: string) => {
      if (phase !== "ready") return;
      setRecentCustom((prev) =>
        [
          instruction,
          ...prev.filter((item) => item.toLowerCase() !== instruction.toLowerCase()),
        ].slice(0, 5),
      );
      runAction(text, { kind: "custom", customInstruction: instruction });
    },
    [phase, runAction, text],
  );

  const handleRefine = useCallback(
    (req: ActionRequestDto) => {
      if (phase !== "ready" || result.status !== "complete" || result.text.trim().length === 0) {
        return;
      }
      runAction(result.text, req);
    },
    [phase, result.status, result.text, runAction],
  );

  const handleEditResultText = useCallback(
    (next: string) => {
      // Retry of a failed Refine must work on the edited text, not bring back the one before it.
      if (lastRewriteInput === result.text) setLastRewriteInput(next);
      setResult((prev) => ({
        ...prev,
        text: next,
        unchanged: next === initialText,
      }));
    },
    [initialText, lastRewriteInput, result.text],
  );

  const handleAcceptText = useCallback(
    async (textToPaste: string, historyMeta: AcceptHistoryMetaDto) => {
      // Double-Enter / double-click guard: only one accept may be in flight. Once a
      // copied_fallback notice is shown the capture is already consumed, so ignore later accepts
      // (pressing Enter again must not copy again or overwrite the notice with a false error).
      if (acceptInFlightRef.current) return;
      if (fallbackNoticeKindRef.current === "info") return;
      if (fallbackNoticeKindRef.current === "error") {
        fallbackNoticeKindRef.current = "none";
        setFallbackNotice(null);
      }
      acceptInFlightRef.current = true;
      const sessionAtStart = sessionIdRef.current;
      try {
        const res = await acceptPopupResult(sessionAtStart, textToPaste, historyMeta);
        // A new capture session started while the accept was in flight: its UI state must not
        // receive this session's fallback notice or error.
        if (sessionIdRef.current !== sessionAtStart) return;
        if (res.outcome === "copied_fallback") {
          fallbackNoticeKindRef.current = "info";
          setFallbackNotice({ kind: "info", text: MESSAGES.popup.copiedFallbackNotice });
        }
      } catch (err: unknown) {
        if (sessionIdRef.current !== sessionAtStart) return;
        const headline = isApiError(err) ? formatApiError(err).headline : "Couldn't paste text.";
        fallbackNoticeKindRef.current = "error";
        setFallbackNotice({ kind: "error", text: headline });
      } finally {
        // Only release the lock if no newer session has taken it over meanwhile.
        if (sessionIdRef.current === sessionAtStart) acceptInFlightRef.current = false;
      }
    },
    [],
  );

  const handleCopy = useCallback(
    async (value: string) => {
      try {
        await copyToClipboard(value);
        markCopied(value);
      } catch {
        // Ignore copy failure.
      }
    },
    [markCopied],
  );

  useEffect(() => {
    function onKeyDown(e: KeyboardEvent) {
      const target = e.target as HTMLElement | null;
      const tagName = target?.tagName;
      const isContentEditable = target?.isContentEditable ?? false;

      if (e.key === "Escape") {
        e.preventDefault();
        if (editingResult) {
          setEditingResult(false);
          return;
        }
        if (subMode !== "none") {
          setSubMode("none");
          return;
        }
        if (result.status === "streaming") {
          handleStop();
          return;
        }
        cancelRewrite().catch(() => {});
        dismissPopup(true).catch(() => {});
        return;
      }

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "e") {
        e.preventDefault();
        const editorText =
          phase === "ready"
            ? result.status === "complete" && !result.unchanged && result.text.length > 0
              ? result.text
              : (result.earlier?.text ?? text)
            : undefined;
        openInEditor(editorText).catch(() => {});
        return;
      }

      if (
        (e.ctrlKey || e.metaKey) &&
        e.key.toLowerCase() === "z" &&
        !isEditableTarget(tagName, isContentEditable)
      ) {
        if (undoStack.length > 0) {
          e.preventDefault();
          handleUndo();
        }
        return;
      }

      if (e.key === "Enter") {
        if (shouldIgnoreGlobalEnter(tagName, isContentEditable, e.isComposing)) {
          return;
        }
        // Enter held on a Refine or Retry button that a quick failure removed must not paste.
        if (e.repeat) return;
        const action =
          fallbackNoticeKindRef.current === "info"
            ? "close"
            : resolveEnterAction({
                phase,
                aiStatus: result.status,
                aiTextEmpty: result.text.trim().length === 0,
                aiUnchanged: result.unchanged,
                harperFixesApplied,
              });
        if (action === "noop") return;
        e.preventDefault();
        if (action === "paste_ai") {
          void handleAcceptText(result.text, {
            action: result.actionLabel || "AI rewrite",
            model: result.modelUsed ?? "OpenRouter",
            costUsd: result.costUsd,
            original: initialText,
          });
        } else if (action === "paste_fixed") {
          void handleAcceptText(text, {
            action: MESSAGES.grammar.harperHistoryAction,
            model: MESSAGES.grammar.harperHistoryModel,
            costUsd: 0,
            original: initialText,
          });
        } else if (action === "close") {
          dismissPopup(true).catch(() => {});
        }
        return;
      }

      if (e.ctrlKey || e.altKey || e.metaKey) return;
      if (isEditableTarget(tagName, isContentEditable)) return;
      if (phase !== "ready") return;
      // Holding a key repeats keydown: each repeat would start another paid rewrite.
      if (e.repeat) return;

      if (subMode === "tone") {
        const matchedTone = MESSAGES.tones.find((t) => t.key === e.key);
        if (matchedTone) {
          e.preventDefault();
          handleSelectTone(matchedTone.tone);
        }
        return;
      }

      if (e.key.toLowerCase() === "d" && result.status === "complete" && !result.unchanged) {
        e.preventDefault();
        setShowDiff((prev) => !prev);
        return;
      }

      if (e.key.toLowerCase() === "f" && fixableCount >= 2) {
        e.preventDefault();
        handleFixAll();
        return;
      }

      const matchedAction = MESSAGES.actions.find((a) => a.key === e.key);
      if (matchedAction) {
        e.preventDefault();
        handleSelectAction(matchedAction.kind);
      }
    }

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    clearAiResult,
    editingResult,
    fixableCount,
    handleAcceptText,
    handleFixAll,
    handleSelectAction,
    handleSelectTone,
    handleStop,
    handleUndo,
    harperFixesApplied,
    initialText,
    phase,
    result.actionLabel,
    result.costUsd,
    result.earlier,
    result.modelUsed,
    result.status,
    result.text,
    result.unchanged,
    subMode,
    text,
    undoStack.length,
  ]);

  const enterOutcome =
    fallbackNotice?.kind === "info"
      ? "close"
      : resolveEnterAction({
          phase,
          aiStatus: result.status,
          aiTextEmpty: result.text.trim().length === 0,
          aiUnchanged: result.unchanged,
          harperFixesApplied,
        });

  const hintText =
    result.status === "streaming"
      ? MESSAGES.popup.hints.streaming
      : result.status === "cut_off" || result.status === "error"
        ? MESSAGES.popup.hints.cutOffOrError
        : enterOutcome === "paste_ai" || enterOutcome === "paste_fixed"
          ? MESSAGES.popup.hints.paste
          : MESSAGES.popup.hints.close;

  const appLabel = formatSourceAppLabel(sourceApp);
  const canDragPopup = phase !== "capturing";
  const canMinimizePopup = phase === "ready" && !fallbackNotice;

  const handleHeaderMouseDown = useCallback(
    (e: ReactMouseEvent<HTMLElement>) => {
      if (!canDragPopup || e.button !== 0 || e.detail > 1) return;
      if ((e.target as HTMLElement | null)?.closest("button")) return;
      // Preserve focus on active inputs (e.g. Custom instruction field) while dragging.
      e.preventDefault();

      const startX = e.screenX;
      const startY = e.screenY;

      const cleanup = () => {
        window.removeEventListener("mousemove", onMouseMove);
        window.removeEventListener("mouseup", cleanup);
        window.removeEventListener("blur", cleanup);
      };

      // Require a 3px pointer move before starting OS drag so quick clicks/taps never leave
      // tao's internal `dragging` flag wedged if mouseup happens before WM_NCLBUTTONDOWN.
      const onMouseMove = (moveEvent: MouseEvent) => {
        if ((moveEvent.buttons & 1) === 0) {
          cleanup();
          return;
        }
        if (
          Math.abs(moveEvent.screenX - startX) >= 3 ||
          Math.abs(moveEvent.screenY - startY) >= 3
        ) {
          cleanup();
          startPopupDrag().catch(() => {});
        }
      };

      window.addEventListener("mousemove", onMouseMove);
      window.addEventListener("mouseup", cleanup);
      window.addEventListener("blur", cleanup);
    },
    [canDragPopup],
  );

  return (
    <main className="flex h-full flex-col gap-2.5 border border-line bg-canvas p-3 text-ink select-none">
      <header
        title={canDragPopup ? MESSAGES.popup.dragTitle : undefined}
        onMouseDown={handleHeaderMouseDown}
        className={`flex items-center justify-between gap-2 border-b border-line pb-2 ${
          canDragPopup ? "cursor-grab active:cursor-grabbing" : ""
        }`}
      >
        <div className="flex min-w-0 items-center gap-2">
          <span aria-hidden="true" className="h-3 w-1 shrink-0 rounded-full bg-accent" />
          <span className="truncate text-xs font-semibold tracking-tight text-ink">
            {MESSAGES.popup.headerFrom(appLabel)}
          </span>
        </div>
        <div className="flex shrink-0 items-center gap-0.5">
          {canMinimizePopup && (
            <button
              type="button"
              aria-label={MESSAGES.popup.minimizeLabel}
              title={MESSAGES.popup.minimizeTitle}
              onMouseDown={(e) => e.stopPropagation()}
              onClick={() => {
                minimizePopup().catch(() => {});
              }}
              className="rounded-sm px-1.5 py-0.5 text-xs text-ink-muted transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
            >
              −
            </button>
          )}
          <button
            type="button"
            aria-label={MESSAGES.popup.closeLabel}
            title={MESSAGES.popup.closeTitle}
            onMouseDown={(e) => e.stopPropagation()}
            onClick={() => {
              cancelRewrite().catch(() => {});
              dismissPopup(true).catch(() => {});
            }}
            className="rounded-sm px-1.5 py-0.5 text-xs text-ink-muted transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
          >
            ×
          </button>
        </div>
      </header>

      {phase === "capturing" && (
        <div className="flex flex-1 items-center justify-center text-sm text-ink-secondary">
          {MESSAGES.popup.capturing}
        </div>
      )}

      {phase === "error" && (
        <div className="flex flex-1 flex-col items-start justify-center gap-3 p-2">
          <p className="text-sm text-ink">{formatCaptureError(captureErrorCode ?? "")}</p>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => openInEditor().catch(() => {})}
              className="rounded-md bg-accent px-3 py-1.5 text-xs font-medium text-accent-contrast transition hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.openInEditor}
            </button>
            <button
              type="button"
              onClick={() => dismissPopup(true).catch(() => {})}
              className="rounded-md border border-line-strong bg-canvas px-3 py-1.5 text-xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.closeLabel}
            </button>
          </div>
        </div>
      )}

      {phase === "ready" && (
        <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto pr-0.5">
          <UnderlinedText
            text={text}
            lints={lints}
            ignoredIds={ignoredIds}
            compact={result.status !== "idle"}
            onSelectLint={(lint) => {
              setHighlightedLintId(lint.id);
              if (result.status !== "idle") {
                setLintsExpandedDuringResult(true);
              }
            }}
          />

          <LintCardList
            loading={lintLoading}
            english={lintEnglish}
            checkFailed={lintFailed && !lintLoading}
            lints={lints}
            ignoredIds={ignoredIds}
            canUndo={undoStack.length > 0}
            highlightedLintId={highlightedLintId}
            collapsed={result.status !== "idle" && !lintsExpandedDuringResult}
            onToggleCollapse={
              result.status !== "idle"
                ? () => setLintsExpandedDuringResult((prev) => !prev)
                : undefined
            }
            onApply={handleApplyLint}
            onIgnore={handleIgnoreLint}
            onAddToDictionary={handleAddToDictionary}
            onDisableRule={handleDisableRule}
            onFixAll={handleFixAll}
            onUndo={handleUndo}
          />

          <ActionBar
            activeKind={activeAction?.kind ?? null}
            subMode={subMode}
            customInput={customInput}
            recentCustom={recentCustom}
            onSelectAction={handleSelectAction}
            onSelectTone={handleSelectTone}
            onCustomInputChange={setCustomInput}
            onRunCustom={handleRunCustom}
          />

          <ResultPanel
            result={result}
            originalText={initialText}
            showDiff={showDiff}
            copiedText={copiedText}
            editing={editingResult}
            onToggleDiff={() => setShowDiff((prev) => !prev)}
            onToggleEdit={() => {
              setShowDiff(false);
              setEditingResult((prev) => !prev);
            }}
            onEditResultText={handleEditResultText}
            onStop={handleStop}
            onRefine={handleRefine}
            onRetry={() => {
              if (activeAction) runAction(lastRewriteInput, activeAction);
            }}
            onCopy={(val) => {
              void handleCopy(val);
            }}
            onOpenSettings={() => {
              openSettings().catch(() => {});
            }}
            onPasteResult={
              fallbackNotice?.kind === "info"
                ? undefined
                : () => {
                    void handleAcceptText(result.text, {
                      action: result.actionLabel || "AI rewrite",
                      model: result.modelUsed ?? "OpenRouter",
                      costUsd: result.costUsd,
                      original: initialText,
                    });
                  }
            }
          />

          {fallbackNotice && (
            <div
              role={fallbackNotice.kind === "error" ? "alert" : "status"}
              className="flex shrink-0 items-center justify-between gap-2 rounded-md border border-line bg-elevated px-2.5 py-1.5 text-xs"
            >
              <p
                className={`font-medium ${
                  fallbackNotice.kind === "error" ? "text-status-error" : "text-status-info"
                }`}
              >
                {fallbackNotice.text}
              </p>
              <button
                type="button"
                onClick={() => dismissPopup(false).catch(() => {})}
                className="shrink-0 rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
              >
                {MESSAGES.popup.closeLabel}
              </button>
            </div>
          )}
        </div>
      )}

      <footer className="flex items-center justify-between gap-2 border-t border-line pt-2 text-2xs text-ink-muted">
        <div className="flex items-center gap-2">
          <span>{hintText}</span>
          {enterOutcome === "paste_fixed" && (
            <button
              type="button"
              onClick={() => {
                void handleAcceptText(text, {
                  action: MESSAGES.grammar.harperHistoryAction,
                  model: MESSAGES.grammar.harperHistoryModel,
                  costUsd: 0,
                  original: initialText,
                });
              }}
              className="rounded-sm bg-accent px-2 py-0.5 text-2xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.paste}
            </button>
          )}
        </div>
        <div className="flex items-center gap-2">
          {result.status === "complete" && !result.unchanged && (
            <span>{MESSAGES.popup.hints.diff}</span>
          )}
          <span>{MESSAGES.popup.hints.editor}</span>
          <span>{MESSAGES.popup.hints.esc}</span>
        </div>
      </footer>

      <span className="sr-only" aria-live="polite">
        {liveAnnouncement}
      </span>
    </main>
  );
}
