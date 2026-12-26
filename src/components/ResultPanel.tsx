import type { ActionRequestDto, ApiErrorDto } from "../lib/ipc";
import { formatApiError, MESSAGES } from "../lib/messages";
import { formatCostUsd, formatElapsedSeconds, type AiRunStatus } from "../lib/popupLogic";
import { shortModelName } from "../lib/rewrite";
import { DiffView } from "./DiffView";

export interface ResultState {
  status: AiRunStatus;
  actionLabel: string;
  text: string;
  partialText: string;
  modelUsed: string | null;
  costUsd: number | null;
  elapsedMs: number | null;
  unchanged: boolean;
  error: ApiErrorDto | null;
  cutOffDetail: string | null;
  /** While a run streams: the improved text to return to if it fails, is cut off or is stopped. */
  earlier: ResultState | null;
  /** With a returned improved text: the run that failed or was cut off after it. */
  failedRun: ResultState | null;
}

interface ResultPanelProps {
  result: ResultState;
  originalText: string;
  showDiff: boolean;
  copiedText: string | null;
  editing?: boolean;
  onToggleDiff: () => void;
  onToggleEdit?: () => void;
  onEditResultText?: (next: string) => void;
  onStop?: () => void;
  onRefine?: (req: ActionRequestDto) => void;
  onRetry: () => void;
  onCopy: (text: string) => void;
  onOpenSettings: () => void;
  onOpenCredits?: () => void;
  onUseResult?: (text: string) => void;
  onPasteResult?: () => void;
}

export function ResultPanel(props: ResultPanelProps) {
  return (
    <>
      {props.result.failedRun && <RunPanel {...props} result={props.result.failedRun} />}
      <RunPanel {...props} />
    </>
  );
}

function RunPanel({
  result,
  originalText,
  showDiff,
  copiedText,
  editing = false,
  onToggleDiff,
  onToggleEdit,
  onEditResultText,
  onStop,
  onRefine,
  onRetry,
  onCopy,
  onOpenSettings,
  onOpenCredits,
  onUseResult,
  onPasteResult,
}: ResultPanelProps) {
  if (result.status === "idle") {
    return null;
  }

  if (result.status === "error" && result.error) {
    const formatted = formatApiError(result.error);
    return (
      <section
        role="alert"
        className="space-y-2 rounded-md border border-status-error bg-elevated p-3 text-xs"
      >
        <p className="font-medium text-status-error">{formatted.headline}</p>
        {formatted.detail && <p className="text-ink-secondary">{formatted.detail}</p>}
        <div className="flex flex-wrap gap-2">
          {(formatted.nextStep === "retry" || formatted.nextStep === "retry_or_model") && (
            <button
              type="button"
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                onRetry();
              }}
              className="rounded-md bg-accent px-2.5 py-1 text-xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.retry}
            </button>
          )}
          {formatted.nextStep === "retry_or_model" && (
            <button
              type="button"
              onClick={onOpenSettings}
              className="rounded-md border border-line-strong bg-canvas px-2.5 py-1 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.tryAnotherModel}
            </button>
          )}
          {formatted.nextStep === "try_another_model" && (
            <button
              type="button"
              onClick={onOpenSettings}
              className="rounded-md bg-accent px-2.5 py-1 text-xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.tryAnotherModel}
            </button>
          )}
          {formatted.nextStep === "settings" && (
            <button
              type="button"
              onClick={onOpenSettings}
              className="rounded-md bg-accent px-2.5 py-1 text-xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.openSettings}
            </button>
          )}
          {formatted.nextStep === "credits" && (
            <button
              type="button"
              onClick={onOpenCredits ?? onOpenSettings}
              className="rounded-md bg-accent px-2.5 py-1 text-xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {onOpenCredits ? MESSAGES.popup.openCredits : MESSAGES.popup.openSettings}
            </button>
          )}
        </div>
      </section>
    );
  }

  if (result.status === "cut_off") {
    return (
      <section
        role="alert"
        className="flex min-h-40 flex-1 shrink-0 flex-col gap-2 rounded-md border border-status-warning bg-elevated p-3 text-xs"
      >
        <div className="flex items-center justify-between gap-2">
          <p className="font-medium text-ink">{MESSAGES.popup.cutOffHeadline}</p>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                onRetry();
              }}
              className="rounded-md bg-accent px-2 py-0.5 text-xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
            >
              {MESSAGES.popup.retry}
            </button>
            {result.partialText.length > 0 && (
              <button
                type="button"
                onClick={(e) => {
                  if (e.detail > 0) e.currentTarget.blur();
                  onCopy(result.partialText);
                }}
                className="rounded-md border border-line-strong bg-canvas px-2 py-0.5 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
              >
                {copiedText === result.partialText ? MESSAGES.popup.copied : MESSAGES.popup.copy}
              </button>
            )}
          </div>
        </div>
        {result.cutOffDetail && <p className="text-ink-secondary">{result.cutOffDetail}</p>}
        {result.partialText.length > 0 && (
          <div className="min-h-0 flex-1 overflow-y-auto rounded-sm border border-line bg-canvas p-2 text-sm whitespace-pre-wrap text-ink-secondary">
            {result.partialText}
          </div>
        )}
      </section>
    );
  }

  const footerParts = [
    result.actionLabel,
    result.modelUsed ? shortModelName(result.modelUsed) : null,
    formatCostUsd(result.costUsd),
    formatElapsedSeconds(result.elapsedMs),
  ].filter(Boolean);
  // Whitespace-only edited results behave like empty results everywhere (Enter closes, accept
  // rejects them), so hide Copy/Replace/Use/Refine and never offer a dead action.
  const hasUsableText = result.text.trim().length > 0;

  return (
    <section
      aria-busy={result.status === "streaming"}
      className="flex min-h-44 flex-1 shrink-0 flex-col gap-2 rounded-md border border-line bg-elevated p-3 shadow-card"
    >
      <div className="flex items-center justify-between gap-2 text-xs text-ink-secondary">
        <span className="inline-flex items-center gap-1.5 font-medium text-ink">
          {result.status === "streaming" && (
            <span aria-hidden="true" className="h-1.5 w-1.5 animate-pulse rounded-full bg-accent" />
          )}
          {result.status === "streaming"
            ? `${result.actionLabel} · ${MESSAGES.popup.streamingLabel}`
            : result.unchanged
              ? MESSAGES.popup.noChanges
              : result.actionLabel}
        </span>

        {result.status === "streaming" && onStop && (
          <button
            type="button"
            onClick={(e) => {
              if (e.detail > 0) e.currentTarget.blur();
              onStop();
            }}
            className="rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-medium text-ink transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.popup.stop}
          </button>
        )}

        {result.status === "complete" &&
          (hasUsableText || editing || onToggleEdit !== undefined) && (
            <div className="flex items-center gap-1.5">
              {hasUsableText && !result.unchanged && !editing && (
                <button
                  type="button"
                  onClick={(e) => {
                    if (e.detail > 0) e.currentTarget.blur();
                    onToggleDiff();
                  }}
                  className={`rounded-sm border px-2 py-0.5 text-2xs font-medium transition focus-visible:ring-2 focus-visible:ring-accent ${
                    showDiff
                      ? "border-accent bg-accent text-accent-contrast"
                      : "border-line-strong bg-canvas text-ink hover:bg-hover"
                  }`}
                >
                  {showDiff ? MESSAGES.popup.resultTab : MESSAGES.popup.diffTab}
                </button>
              )}
              {onToggleEdit && (
                <button
                  type="button"
                  onClick={(e) => {
                    if (e.detail > 0) e.currentTarget.blur();
                    onToggleEdit();
                  }}
                  className={`rounded-sm border px-2 py-0.5 text-2xs font-medium transition focus-visible:ring-2 focus-visible:ring-accent ${
                    editing
                      ? "border-accent bg-accent text-accent-contrast"
                      : "border-line-strong bg-canvas text-ink hover:bg-hover"
                  }`}
                >
                  {editing ? MESSAGES.popup.doneEditing : MESSAGES.popup.edit}
                </button>
              )}
              {hasUsableText && (
                <>
                  <button
                    type="button"
                    title={MESSAGES.popup.copyTitle}
                    onClick={(e) => {
                      if (e.detail > 0) e.currentTarget.blur();
                      onCopy(result.text);
                    }}
                    className="rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
                  >
                    {copiedText === result.text ? MESSAGES.popup.copied : MESSAGES.popup.copy}
                  </button>
                  {onPasteResult && !result.unchanged && (
                    <button
                      type="button"
                      title={MESSAGES.popup.replaceTitle}
                      onClick={(e) => {
                        if (e.detail > 0) e.currentTarget.blur();
                        onPasteResult();
                      }}
                      className="rounded-sm bg-accent px-2 py-0.5 text-2xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
                    >
                      {MESSAGES.popup.paste}
                    </button>
                  )}
                  {onUseResult && !result.unchanged && (
                    <button
                      type="button"
                      onClick={(e) => {
                        if (e.detail > 0) e.currentTarget.blur();
                        onUseResult(result.text);
                      }}
                      className="rounded-sm bg-accent px-2 py-0.5 text-2xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
                    >
                      {MESSAGES.write.useThis}
                    </button>
                  )}
                </>
              )}
            </div>
          )}
      </div>

      <div className="min-h-32 flex-1 overflow-y-auto rounded-sm border border-line bg-canvas p-2.5 select-text">
        {result.status === "complete" && editing && onEditResultText ? (
          <textarea
            aria-label={MESSAGES.a11y.editResult}
            autoFocus
            value={result.text}
            onChange={(e) => onEditResultText(e.target.value)}
            className="h-full min-h-28 w-full resize-none bg-transparent text-sm leading-relaxed text-ink outline-none"
          />
        ) : result.status === "complete" && hasUsableText && showDiff && !result.unchanged ? (
          <DiffView original={originalText} modified={result.text} />
        ) : (
          <div className="text-sm leading-relaxed whitespace-pre-wrap text-ink">{result.text}</div>
        )}
      </div>

      {result.status === "complete" && hasUsableText && onRefine && !editing && (
        <div
          role="group"
          aria-label={MESSAGES.a11y.refineResult}
          className="flex flex-wrap items-center gap-1"
        >
          <span className="text-2xs text-ink-muted">{MESSAGES.popup.refineLabel}:</span>
          {MESSAGES.popup.refineChips.map((chip) => (
            <button
              key={chip.label}
              type="button"
              onClick={(e) => {
                if (e.detail > 0) e.currentTarget.blur();
                onRefine(chip.request);
              }}
              className="rounded-sm border border-line-strong bg-canvas px-1.5 py-0.5 text-2xs text-ink-secondary transition hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-accent"
            >
              {chip.label}
            </button>
          ))}
        </div>
      )}

      {result.status === "complete" && footerParts.length > 0 && (
        <p className="truncate text-2xs text-ink-muted">{footerParts.join(" · ")}</p>
      )}
    </section>
  );
}
