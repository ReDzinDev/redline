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
};

export function labelForAction(req: ActionRequestDto): string {
  if (req.kind === "change_tone" && req.tone) {
    const toneObj = MESSAGES.tones.find((t) => t.tone === req.tone);
    return toneObj ? `Tone: ${toneObj.label}` : "Tone";
  }
  if (req.kind === "custom") return "Custom";
  return MESSAGES.actions.find((a) => a.kind === req.kind)?.label ?? req.kind;
}

/** Reduces one rewrite-stream event into the next result state (stream events are pre-filtered by requestId). */
export function applyRewriteEvent(prev: ResultState, evt: RewriteStreamEvent): ResultState {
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
        unchanged: evt.unchanged,
      };
    case "cutOff":
      return {
        ...prev,
        status: "cut_off",
        partialText: evt.partialText,
        cutOffDetail: evt.detail,
      };
    case "error":
      return { ...prev, status: "error", error: evt.error };
  }
}

export function shortModelName(modelId: string): string {
  const parts = modelId.split("/");
  return parts[parts.length - 1] ?? modelId;
}
