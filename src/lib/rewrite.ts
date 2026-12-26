import type { ResultState } from "../components/ResultPanel";
import type { ActionRequestDto, RewriteStreamEvent } from "./ipc";
import { MESSAGES } from "./messages";

export const INITIAL_RESULT: ResultState = {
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
  earlier: null,
  failedRun: null,
};

export function labelForAction(req: ActionRequestDto): string {
  if (req.kind === "change_tone" && req.tone) {
    const toneObj = MESSAGES.tones.find((t) => t.tone === req.tone);
    return toneObj ? `Tone: ${toneObj.label}` : "Tone";
  }
  if (req.kind === "custom") return "Custom";
  return MESSAGES.actions.find((a) => a.kind === req.kind)?.label ?? req.kind;
}

/**
 * The state a new run starts from. It holds on to an improved text that is not in the user's text
 * yet, so a run that fails, is cut off or is stopped does not take that text away.
 */
export function startRun(prev: ResultState, actionLabel: string): ResultState {
  const placeable =
    prev.status === "complete" && !prev.unchanged && prev.text.trim().length > 0
      ? { ...prev, failedRun: null }
      : prev.earlier;
  return { ...INITIAL_RESULT, status: "streaming", actionLabel, earlier: placeable };
}

/** The state after Stop. The run may have ended just before, so a text already there stays. */
export function stopRun(prev: ResultState): ResultState {
  if (prev.status === "complete") return { ...prev, failedRun: null };
  return prev.earlier ?? INITIAL_RESULT;
}

function failRun(failed: ResultState): ResultState {
  if (failed.earlier === null) return failed;
  return { ...failed.earlier, failedRun: { ...failed, earlier: null } };
}

/** Compares like the backend's `unchanged` check: AI results use LF, captured text may use CRLF. */
export function isSameText(a: string, b: string): boolean {
  const toLf = (text: string) => text.replace(/\r\n/g, "\n");
  return toLf(a) === toLf(b);
}

/**
 * Reduces one rewrite-stream event into the next result state (stream events are pre-filtered by requestId).
 * `inputIsCurrentText` is false for a Refine of an earlier result: that result is not in the user's
 * text yet, so it can still be placed even when the Refine changed nothing.
 */
export function applyRewriteEvent(
  prev: ResultState,
  evt: RewriteStreamEvent,
  inputIsCurrentText: boolean,
): ResultState {
  // A run ends once: an error reported twice must not drop the text the first one brought back.
  if (prev.status !== "streaming") return prev;
  switch (evt.event) {
    case "delta":
      return { ...prev, text: prev.text + evt.text };
    case "complete":
      return {
        ...prev,
        status: "complete",
        text: evt.text,
        modelUsed: evt.modelUsed,
        costUsd: evt.costUsd,
        elapsedMs: evt.elapsedMs,
        unchanged: evt.unchanged && inputIsCurrentText,
        earlier: null,
      };
    case "cutOff":
      return failRun({
        ...prev,
        status: "cut_off",
        partialText: evt.partialText,
        cutOffDetail: evt.detail,
      });
    case "error":
      return failRun({ ...prev, status: "error", error: evt.error });
  }
}

export function shortModelName(modelId: string): string {
  const parts = modelId.split("/");
  return parts[parts.length - 1] ?? modelId;
}
