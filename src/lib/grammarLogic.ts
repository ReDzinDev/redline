import { diffArrays } from "diff";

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

function splitWords(text: string): string[] {
  const words = new Intl.Segmenter(undefined, { granularity: "word" });
  return Array.from(words.segment(text), (word) => word.segment);
}

/** True when `text` contains all of `part` as whole words: "upon" does not contain "on". */
function containsWords(text: string, part: string): boolean {
  const words = splitWords(text);
  const wanted = splitWords(part);
  return words.some((_, i) => wanted.every((word, j) => words[i + j] === word));
}

/**
 * About 1,000 replaced words. With more changed than that, Undo puts the whole text back instead of
 * mixing two unrelated versions, however fast the comparison is.
 */
const MAX_UNDO_EDITS = 2000;

function editsBetween(from: string, to: string): TextEdit[] {
  const parts = diffArrays(splitWords(from), splitWords(to), {
    timeout: 250,
    maxEditLength: MAX_UNDO_EDITS,
  });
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
    const value = part.value.join("");
    if (!part.added && !part.removed) {
      position += value.length;
      open = null;
      continue;
    }
    if (!open) {
      open = { start: position, end: position, text: "" };
      edits.push(open);
    }
    if (part.added) {
      open.text += value;
    } else {
      position += value.length;
      open.end = position;
    }
  }
  return edits;
}

function overlapsAny(edit: TextEdit, others: TextEdit[]): boolean {
  return others.some((other) => other.start < edit.end && edit.start < other.end);
}

function applyEdits(text: string, edits: TextEdit[]): string {
  let result = "";
  let cursor = 0;
  for (const edit of [...edits].sort((a, b) => a.start - b.start || a.end - b.end)) {
    result += text.slice(cursor, edit.start) + edit.text;
    cursor = edit.end;
  }
  return result + text.slice(cursor);
}

/**
 * Takes the newest change back out of `current` and keeps every edit made since. If the user has
 * edited the changed words themselves, the whole change still goes back, and the user's version is
 * put on the stack so the next Undo returns it. A change the user already took back by hand is
 * skipped.
 */
export function undoLatestChange(
  changes: readonly TextChange[],
  current: string,
): { text: string; changes: TextChange[] } | null {
  const change = changes.at(-1);
  if (!change) return null;
  const rest = changes.slice(0, -1);
  if (current === change.after || current.trim().length === 0) {
    return { text: change.before, changes: rest };
  }

  const later = editsBetween(change.after, current);
  const reverts = editsBetween(change.after, change.before).filter(
    (revert) =>
      !later.some(
        (edit) =>
          edit.start === revert.start &&
          edit.end === revert.end &&
          (revert.start === revert.end
            ? containsWords(edit.text, revert.text)
            : edit.text === revert.text),
      ),
  );
  if (reverts.length === 0) {
    return undoLatestChange(rest, current) ?? { text: current, changes: [] };
  }
  const elsewhere = later.filter((edit) => !overlapsAny(edit, reverts));
  const text = applyEdits(change.after, [...reverts, ...elsewhere]);
  if (elsewhere.length === later.length) return { text, changes: rest };
  return { text, changes: [...rest, { before: current, after: text }] };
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
