import { useCallback, useEffect, useRef, useState } from "react";
import { DiffView } from "../components/DiffView";
import {
  clearHistory,
  copyToClipboard,
  getHistory,
  getUsageSummary,
  listenHistoryUpdated,
  resetUsage,
  type HistoryEntryDto,
  type UsageSummaryDto,
} from "../lib/ipc";
import { MESSAGES } from "../lib/messages";
import { formatCostUsd, formatSourceAppLabel } from "../lib/popupLogic";

const COPIED_RESET_MS = 2000;

interface HistoryTabProps {
  historyEnabled: boolean;
  historyRecovered?: boolean;
  onHistoryCleared?: () => void;
  onOpenInWrite?: (text: string) => void;
}

export function HistoryTab({
  historyEnabled,
  historyRecovered = false,
  onHistoryCleared,
  onOpenInWrite,
}: HistoryTabProps) {
  const [entries, setEntries] = useState<HistoryEntryDto[]>([]);
  const [usage, setUsage] = useState<UsageSummaryDto | null>(null);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const copiedTimerRef = useRef<number | null>(null);

  const loadData = useCallback(() => {
    getHistory()
      .then(setEntries)
      .catch(() => {});
    getUsageSummary()
      .then(setUsage)
      .catch(() => {});
  }, []);

  useEffect(() => {
    loadData();
    let unlisten: (() => void) | null = null;
    listenHistoryUpdated(() => {
      loadData();
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      if (unlisten) unlisten();
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
    };
  }, [loadData]);

  async function handleClear() {
    try {
      await clearHistory();
      setEntries([]);
      setExpandedId(null);
      onHistoryCleared?.();
    } catch {
      // Ignore clear error
    }
  }

  async function handleResetUsage() {
    try {
      const next = await resetUsage();
      setUsage(next);
    } catch {
      // Ignore reset error
    }
  }

  async function handleCopy(key: string, value: string) {
    try {
      await copyToClipboard(value);
      setCopiedKey(key);
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
      }
      copiedTimerRef.current = window.setTimeout(() => {
        setCopiedKey(null);
        copiedTimerRef.current = null;
      }, COPIED_RESET_MS);
    } catch {
      // Ignore
    }
  }

  const hasUsageData =
    usage !== null &&
    (usage.today.requests > 0 ||
      usage.last7Days.requests > 0 ||
      usage.last30Days.requests > 0 ||
      usage.recoveredFromCorrupt);

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {usage && (
        <section className="space-y-2 rounded-lg border border-line bg-elevated p-3 shadow-card">
          <div className="flex items-center justify-between gap-2">
            <h2 className="text-xs font-semibold text-ink">{MESSAGES.usage.title}</h2>
            {hasUsageData && (
              <button
                type="button"
                onClick={handleResetUsage}
                className="rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-medium text-ink-secondary transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
              >
                {MESSAGES.usage.resetButton}
              </button>
            )}
          </div>
          <div className="grid grid-cols-3 gap-2">
            {(
              [
                { label: MESSAGES.usage.today, period: usage.today },
                { label: MESSAGES.usage.last7Days, period: usage.last7Days },
                { label: MESSAGES.usage.last30Days, period: usage.last30Days },
              ] as const
            ).map(({ label, period }) => (
              <div key={label} className="rounded-md border border-line bg-canvas px-2.5 py-2">
                <p className="text-2xs text-ink-muted">{label}</p>
                <p className="mt-0.5 text-sm font-semibold text-ink tabular-nums">
                  {MESSAGES.usage.formatSpend(period.costUsd)}
                </p>
                <p className="text-2xs text-ink-secondary tabular-nums">
                  {MESSAGES.usage.formatRequests(period.requests)}
                </p>
              </div>
            ))}
          </div>
          {usage.recoveredFromCorrupt && (
            <p role="status" className="text-2xs text-ink-muted">
              {MESSAGES.usage.recoveredNotice}
            </p>
          )}
        </section>
      )}

      {!historyEnabled && (
        <div
          role="status"
          className="rounded-md border border-line-strong bg-elevated px-3 py-2 text-xs text-ink-secondary"
        >
          {MESSAGES.history.disabledNotice}
        </div>
      )}

      <div className="flex items-center justify-between gap-2">
        <span className="text-xs text-ink-muted">
          {entries.length > 0 ? `${entries.length} / 20` : ""}
        </span>
        {(entries.length > 0 || historyRecovered) && (
          <button
            type="button"
            onClick={handleClear}
            className="rounded-md border border-line-strong bg-canvas px-2.5 py-1 text-xs font-medium text-ink-secondary transition hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
          >
            {MESSAGES.history.clearButton}
          </button>
        )}
      </div>

      {entries.length === 0 ? (
        <div className="flex flex-1 items-center justify-center text-sm text-ink-muted">
          {MESSAGES.history.empty}
        </div>
      ) : (
        <div className="min-h-0 flex-1 space-y-2 overflow-y-auto pr-0.5">
          {entries.map((entry) => {
            const isOpen = expandedId === entry.id;
            const appLabel = entry.sourceApp ? formatSourceAppLabel(entry.sourceApp) : null;
            const cost = formatCostUsd(entry.costUsd);
            const meta = [
              formatTimestamp(entry.timestampMs),
              entry.action,
              appLabel,
              shortModel(entry.model),
              cost,
            ]
              .filter(Boolean)
              .join(" · ");

            return (
              <article
                key={entry.id}
                className="rounded-md border border-line bg-elevated p-3 text-xs"
              >
                <button
                  type="button"
                  aria-expanded={isOpen}
                  aria-controls={`history-diff-${entry.id}`}
                  onClick={() => setExpandedId(isOpen ? null : entry.id)}
                  className="flex w-full items-center justify-between gap-2 rounded-sm text-left font-medium text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent"
                >
                  <span className="min-w-0 flex-1">
                    <span className="block truncate">{meta}</span>
                    <span className="mt-0.5 block truncate font-normal text-ink-secondary">
                      {entry.result}
                    </span>
                  </span>
                  <span className="shrink-0 rounded-sm border border-line-strong bg-canvas px-2 py-0.5 text-2xs font-normal text-ink-secondary">
                    {isOpen ? MESSAGES.history.hideDiff : MESSAGES.history.showDiff}
                  </span>
                </button>

                {isOpen && (
                  <div
                    id={`history-diff-${entry.id}`}
                    className="mt-3 space-y-2 border-t border-line pt-2.5"
                  >
                    <div className="rounded-sm border border-line bg-canvas p-2.5">
                      <DiffView original={entry.original} modified={entry.result} />
                    </div>
                    <div className="flex flex-wrap gap-2">
                      <button
                        type="button"
                        onClick={() => void handleCopy(`${entry.id}-orig`, entry.original)}
                        className="rounded-sm border border-line-strong bg-canvas px-2.5 py-1 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
                      >
                        {copiedKey === `${entry.id}-orig`
                          ? MESSAGES.history.copied
                          : MESSAGES.history.copyOriginal}
                      </button>
                      <button
                        type="button"
                        onClick={() => void handleCopy(`${entry.id}-res`, entry.result)}
                        className="rounded-sm bg-accent px-2.5 py-1 text-xs font-medium text-accent-contrast hover:bg-accent-hover focus-visible:ring-2 focus-visible:ring-accent"
                      >
                        {copiedKey === `${entry.id}-res`
                          ? MESSAGES.history.copied
                          : MESSAGES.history.copyResult}
                      </button>
                      {onOpenInWrite && (
                        <button
                          type="button"
                          onClick={() => onOpenInWrite(entry.result)}
                          className="rounded-sm border border-line-strong bg-canvas px-2.5 py-1 text-xs font-medium text-ink hover:bg-hover focus-visible:ring-2 focus-visible:ring-accent"
                        >
                          {MESSAGES.history.openInWrite}
                        </button>
                      )}
                    </div>
                  </div>
                )}
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
}

function formatTimestamp(ms: number): string {
  try {
    const dt = new Date(ms);
    const now = new Date();
    const isSameDay =
      dt.getFullYear() === now.getFullYear() &&
      dt.getMonth() === now.getMonth() &&
      dt.getDate() === now.getDate();
    if (isSameDay) {
      return dt.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    }
    return dt.toLocaleString([], {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

function shortModel(modelId: string): string {
  const parts = modelId.split("/");
  return parts[parts.length - 1] ?? modelId;
}
