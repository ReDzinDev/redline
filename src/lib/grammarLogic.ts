import { diffWordsWithSpace } from "diff";

/**
 * Pure grammar-fix logic (Apply guard, safe Fix all reverse order, Undo stack,
 * stale response filtering, underline segmentation). Tested with Vitest.
 */
export type LintCategory = "spelling" | "grammar" | "style";

export interface SuggestionDto {
  label: string;
  replacement: string;
}

export interface LintDto {
  id: string;
  start: number;
  end: number;
  flagged: string;
  category: LintCategory;
  kind: string;
  ruleName?: string | null;
  message: string;
  suggestions: SuggestionDto[];
}

export interface LintResponseDto {
  requestId: number;
  english: boolean;
  lints: LintDto[];
}

export const MAX_VISIBLE_LINT_CARDS = 20;

export function isLatestLintResponse(responseRequestId: number, latestRequestId: number): boolean {
  return responseRequestId === latestRequestId;
}

/**
 * Safe Fix-all predicate: only mechanical spelling and grammar fixes are auto-applied.
 * Style suggestions remain individually clickable so Fix all never rewrites voice unexpectedly.
 */
export function isAutoFixableLint(lint: LintDto): boolean {
  return (
    (lint.category === "spelling" || lint.category === "grammar") && lint.suggestions.length > 0
  );
}

/**
 * Applies a single suggestion ONLY if `text.slice(start, end) === lint.flagged`.
 * Prevents stale or double-clicked Apply actions from corrupting text.
 */
export function applySingleFix(
  text: string,
  lint: LintDto,
  suggestion: SuggestionDto,
): string | null {
  if (lint.start < 0 || lint.end < lint.start || lint.end > text.length) {
    return null;
  }
  if (text.slice(lint.start, lint.end) !== lint.flagged) {
    return null;
  }
  return text.slice(0, lint.start) + suggestion.replacement + text.slice(lint.end);
}

/**
 * Applies the first suggestion of every visible, non-ignored spelling/grammar lint that has one,
 * ordered from the last span to the first so earlier UTF-16 offsets stay valid.
 * Never auto-applies `"style"` suggestions.
 */
export function applyAllFixes(
  text: string,
  lints: LintDto[],
  ignoredIds: ReadonlySet<string>,
): { text: string; appliedCount: number } {
  const candidates = lints
    .filter((lint) => !ignoredIds.has(lint.id) && isAutoFixableLint(lint))
    .sort((a, b) => b.start - a.start);

  let current = text;
  let appliedCount = 0;

  for (const lint of candidates) {
    const first = lint.suggestions[0];
    if (!first) continue;
    const next = applySingleFix(current, lint, first);
    if (next !== null) {
      current = next;
      appliedCount += 1;
    }
  }

  return { text: current, appliedCount };
}

export function pushUndo(stack: readonly string[], previousText: string): string[] {
  return [...stack, previousText];
}

export function popUndo(stack: readonly string[]): {
  previousText: string | null;
  nextStack: string[];
} {
  if (stack.length === 0) {
    return { previousText: null, nextStack: [] };
  }
  const previousText = stack[stack.length - 1] ?? null;
  return { previousText, nextStack: stack.slice(0, -1) };
}

/** One change Undo can take back in the Write tab: a grammar fix or an accepted rewrite. */
export interface TextChange {
  before: string;
  after: string;
}

/** Replaces `start..end` of the text it was made for with `text`. */
interface TextEdit {
  start: number;
  end: number;
  text: string;
}

function editsBetween(from: string, to: string): TextEdit[] {
  const parts = diffWordsWithSpace(from, to, { timeout: 250, maxEditLength: 4000 });
  if (!parts) {
    // Too different to compare word by word: one edit between the shared start and end.
    const shorter = Math.min(from.length, to.length);
    let start = 0;
    while (start < shorter && from[start] === to[start]) start += 1;
    let tail = 0;
    while (tail < shorter - start && from.at(-1 - tail) === to.at(-1 - tail)) tail += 1;
    return [{ start, end: from.length - tail, text: to.slice(start, to.length - tail) }];
  }

  const edits: TextEdit[] = [];
  let position = 0;
  let open: TextEdit | null = null;
  for (const part of parts) {
    if (!part.added && !part.removed) {
      position += part.value.length;
      open = null;
      continue;
    }
    if (!open) {
      open = { start: position, end: position, text: "" };
      edits.push(open);
    }
    if (part.added) {
      open.text += part.value;
    } else {
      position += part.value.length;
      open.end = position;
    }
  }
  return edits;
}

/**
 * Takes `change` back out of `current` and keeps every edit made since. Where a later edit touched
 * the changed words themselves, those words stay as the user left them.
 */
function revertChange(change: TextChange, current: string): string {
  if (current === change.after || current.trim().length === 0) return change.before;

  const later = editsBetween(change.after, current);
  const reverts = editsBetween(change.after, change.before).filter(
    (revert) => !later.some((edit) => edit.start < revert.end && revert.start < edit.end),
  );
  const edits = [...reverts, ...later].sort((a, b) => a.start - b.start || a.end - b.end);

  let result = "";
  let cursor = 0;
  for (const edit of edits) {
    result += change.after.slice(cursor, edit.start) + edit.text;
    cursor = edit.end;
  }
  return result + change.after.slice(cursor);
}

/**
 * Undoes the newest change that can still be taken back. Changes that can't be, because the user
 * has since edited those words, stay in `changes`. Returns `null` when there is nothing to undo.
 */
export function undoLatestChange(
  changes: readonly TextChange[],
  current: string,
): { text: string; changes: TextChange[] } | null {
  for (let i = changes.length - 1; i >= 0; i -= 1) {
    const text = revertChange(changes[i]!, current);
    if (text !== current) return { text, changes: changes.filter((_, index) => index !== i) };
  }
  return null;
}

export function sliceVisibleCards(
  lints: LintDto[],
  ignoredIds: ReadonlySet<string>,
  limit = MAX_VISIBLE_LINT_CARDS,
): { visible: LintDto[]; overflowCount: number; fixableCount: number } {
  const active = lints.filter((l) => !ignoredIds.has(l.id));
  const fixableCount = active.filter(isAutoFixableLint).length;
  const visible = active.slice(0, limit);
  const overflowCount = Math.max(0, active.length - limit);
  return { visible, overflowCount, fixableCount };
}

export interface TextSegment {
  text: string;
  lint: LintDto | null;
}

/** Splits `text` into plain and underlined segments based on non-overlapping sorted lints. */
export function buildUnderlinedSegments(
  text: string,
  lints: LintDto[],
  ignoredIds: ReadonlySet<string>,
): TextSegment[] {
  const active = lints
    .filter(
      (l) =>
        !ignoredIds.has(l.id) &&
        l.start >= 0 &&
        l.end > l.start &&
        l.end <= text.length &&
        text.slice(l.start, l.end) === l.flagged,
    )
    .sort((a, b) => a.start - b.start);

  const segments: TextSegment[] = [];
  let cursor = 0;

  for (const lint of active) {
    if (lint.start < cursor) continue;
    if (lint.start > cursor) {
      segments.push({ text: text.slice(cursor, lint.start), lint: null });
    }
    segments.push({ text: text.slice(lint.start, lint.end), lint });
    cursor = lint.end;
  }

  if (cursor < text.length) {
    segments.push({ text: text.slice(cursor), lint: null });
  }

  return segments;
}
