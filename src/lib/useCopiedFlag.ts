import { useCallback, useEffect, useRef, useState } from "react";

export const COPIED_RESET_MS = 2000;

/**
 * Tracks a temporary "Copied" indicator (a boolean, or a key identifying which item was copied)
 * for `resetMs`, replacing any previous timer and cleaning up on unmount.
 */
export function useCopiedFlag<K = true>(resetMs = COPIED_RESET_MS) {
  const [copiedKey, setCopiedKey] = useState<K | null>(null);
  const timerRef = useRef<number | null>(null);
  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);
  useEffect(() => clearTimer, [clearTimer]);
  const resetCopied = useCallback(() => {
    clearTimer();
    setCopiedKey(null);
  }, [clearTimer]);
  const markCopied = useCallback(
    (key: K) => {
      setCopiedKey(key);
      clearTimer();
      timerRef.current = window.setTimeout(() => {
        setCopiedKey(null);
        timerRef.current = null;
      }, resetMs);
    },
    [clearTimer, resetMs],
  );
  return [copiedKey, markCopied, resetCopied] as const;
}
