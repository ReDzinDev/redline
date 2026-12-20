import { useRef } from "react";
import { sliceVisibleCards, type LintDto, type SuggestionDto } from "../lib/grammarLogic";
import { MESSAGES } from "../lib/messages";

interface LintCardListProps {
  loading: boolean;
  english: boolean;
  checkFailed?: boolean;
  lints: LintDto[];
  ignoredIds: ReadonlySet<string>;
  canUndo: boolean;
  /** Render the header even when there are no lints and no undo history (Write tab). */
  showHeaderWhenEmpty?: boolean;
  /** False when there is no checkable text (empty or over-limit Write tab), hiding "No grammar issues". */
  hasCheckableText?: boolean;
  highlightedLintId?: string | null;
  collapsed?: boolean;
  onToggleCollapse?: () => void;
  onApply: (lint: LintDto, suggestion: SuggestionDto) => void;
  onIgnore: (lintId: string) => void;
  onAddToDictionary?: (word: string) => void;
  onDisableRule?: (ruleName: string) => void;
  onFixAll: () => void;
  onUndo: () => void;
  onSelectCard?: (lint: LintDto) => void;
}

export function LintCardList({
  loading,
  english,
  checkFailed = false,
  lints,
  ignoredIds,
  canUndo,
  showHeaderWhenEmpty = false,
  hasCheckableText = true,
  highlightedLintId,
  collapsed = false,
  onToggleCollapse,
  onApply,
  onIgnore,
  onAddToDictionary,
  onDisableRule,
  onFixAll,
  onUndo,
  onSelectCard,
}: LintCardListProps) {
  const listRef = useRef<HTMLDivElement | null>(null);
  const { visible, overflowCount, fixableCount } = sliceVisibleCards(lints, ignoredIds);

  function focusNextCard(currentIdx: number) {
    requestAnimationFrame(() => {
      const container = listRef.current;
      if (!container) return;
      const cards = container.querySelectorAll<HTMLElement>("[data-lint-card]");
      if (cards.length === 0) return;
      const target = cards[Math.min(currentIdx, cards.length - 1)];
      const focusable = target?.querySelector<HTMLElement>("button") ?? target;
      focusable?.focus();
    });
  }

  const checking = loading;

  if (!english && !checking) {
    return <p className="text-xs text-ink-muted">{MESSAGES.grammar.englishOnly}</p>;
  }

  if (
    !checking &&
    visible.length === 0 &&
    !canUndo &&
    !checkFailed &&
    !(showHeaderWhenEmpty && hasCheckableText)
  ) {
    return null;
  }

  return (
    <section aria-label={MESSAGES.grammar.sectionLabel} className="shrink-0 space-y-1.5">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span
            role={checkFailed && visible.length === 0 ? "status" : undefined}
            className="text-2xs font-medium text-ink-secondary"
          >
            {checking
              ? MESSAGES.grammar.checking
              : visible.length > 0
                ? MESSAGES.grammar.issuesCount(visible.length + overflowCount)
                : checkFailed
                  ? MESSAGES.grammar.checkFailed
                  : hasCheckableText
                    ? MESSAGES.grammar.noIssues
                    : ""}
          </span>
          {onToggleCollapse && !checking && visible.length > 0 && (
            <button
              type="button"
              aria-expanded={!collapsed}
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                onToggleCollapse();
              }}
              className="rounded-sm border border-line bg-canvas px-1.5 py-0.5 text-2xs font-medium text-ink-secondary transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
            >
              {collapsed ? MESSAGES.grammar.showSuggestions : MESSAGES.grammar.hideSuggestions}
            </button>
          )}
        </div>
        <div className="flex items-center gap-1.5">
          {canUndo && (
            <button
              type="button"
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                onUndo();
              }}
              className="rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.grammar.undo}
            </button>
          )}
          {!checking && fixableCount >= 2 && (
            <button
              type="button"
              title={MESSAGES.grammar.fixAllTitle}
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                onFixAll();
              }}
              className="inline-flex items-center gap-1 rounded-sm bg-accent px-2 py-0.5 text-2xs font-medium text-accent-contrast transition hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              <kbd className="font-mono text-3xs opacity-80">F</kbd>
              <span>{MESSAGES.grammar.fixAll}</span>
            </button>
          )}
        </div>
      </div>

      {!checking && visible.length > 0 && !collapsed && (
        <div ref={listRef} className="max-h-36 space-y-1.5 overflow-y-auto pr-0.5">
          {visible.map((lint, idx) => {
            const isHighlighted = highlightedLintId === lint.id;
            const canAddWord =
              Boolean(onAddToDictionary) &&
              lint.category === "spelling" &&
              !/\s/.test(lint.flagged.trim()) &&
              lint.flagged.trim().length > 0;
            const canDisableRule =
              Boolean(onDisableRule) && Boolean(lint.ruleName) && lint.ruleName !== "SpellCheck";
            const headerContent = (
              <>
                <div className="flex items-center gap-1.5">
                  <span className="rounded-sm border border-line bg-canvas px-1 py-0.5 text-3xs font-medium text-ink-secondary">
                    {lint.category}
                  </span>
                  <span className="truncate font-medium text-ink">{lint.flagged}</span>
                </div>
                <p className="text-2xs text-ink-secondary">{lint.message}</p>
              </>
            );
            return (
              <article
                key={lint.id}
                data-lint-card
                className={`space-y-1 rounded-md border bg-elevated p-2 text-xs ${
                  isHighlighted ? "border-accent" : "border-line"
                }`}
              >
                <div className="flex items-start justify-between gap-2">
                  {onSelectCard ? (
                    <button
                      type="button"
                      onClick={() => onSelectCard(lint)}
                      className="min-w-0 flex-1 space-y-0.5 rounded-sm text-left outline-none focus-visible:ring-2 focus-visible:ring-accent"
                    >
                      {headerContent}
                    </button>
                  ) : (
                    <div className="min-w-0 space-y-0.5">{headerContent}</div>
                  )}
                  <div className="flex shrink-0 items-center gap-1">
                    {canAddWord && (
                      <button
                        type="button"
                        title={MESSAGES.grammar.addToDictionaryTitle(lint.flagged.trim())}
                        onClick={(e) => {
                          e.stopPropagation();
                          if (e.detail > 0) e.currentTarget.blur();
                          onAddToDictionary?.(lint.flagged.trim());
                          if (e.detail === 0) focusNextCard(idx);
                        }}
                        className="rounded-sm px-1.5 py-0.5 text-2xs text-ink-muted transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
                      >
                        {MESSAGES.grammar.addToDictionary}
                      </button>
                    )}
                    {canDisableRule && lint.ruleName && (
                      <button
                        type="button"
                        title={MESSAGES.grammar.hideRuleTitle(lint.ruleName)}
                        onClick={(e) => {
                          e.stopPropagation();
                          if (e.detail > 0) e.currentTarget.blur();
                          onDisableRule?.(lint.ruleName!);
                          if (e.detail === 0) focusNextCard(idx);
                        }}
                        className="rounded-sm px-1.5 py-0.5 text-2xs text-ink-muted transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
                      >
                        {MESSAGES.grammar.hideRule}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        if (e.detail > 0) e.currentTarget.blur();
                        onIgnore(lint.id);
                        if (e.detail === 0) focusNextCard(idx);
                      }}
                      className="rounded-sm px-1.5 py-0.5 text-2xs text-ink-muted transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
                    >
                      {MESSAGES.grammar.ignore}
                    </button>
                  </div>
                </div>

                {lint.suggestions.length > 0 && (
                  <div className="flex flex-wrap gap-1">
                    {lint.suggestions.slice(0, 3).map((sug, sIdx) => (
                      <button
                        key={`${lint.id}-${sIdx}`}
                        type="button"
                        onClick={(e) => {
                          e.stopPropagation();
                          if (e.detail > 0) e.currentTarget.blur();
                          onApply(lint, sug);
                          if (e.detail === 0) focusNextCard(idx);
                        }}
                        className="rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
                      >
                        {sug.label}
                      </button>
                    ))}
                  </div>
                )}
              </article>
            );
          })}

          {overflowCount > 0 && (
            <p className="px-1 text-2xs text-ink-muted">
              {MESSAGES.grammar.moreCount(overflowCount)}
            </p>
          )}
        </div>
      )}
    </section>
  );
}
