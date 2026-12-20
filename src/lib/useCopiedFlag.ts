import { useCallback, useEffect, useRef, useState } from "react";

export const COPIED_RESET_MS = 2000;

/**
 * Tracks a temporary "Copied" indicator (a boolean, or a key identifying which item was copied)
 * for `resetMs`, replacing any previous timer and cleaning up on unmount.
 */
export function useCopiedFlag<K = true>(resetMs = COPIED_RESET_MS) {
  const [copiedKey, setCopiedKey] = useState<K | null>(null);
  const timerRef = useRef<number | null>(null);
  const mountedRef = useRef(true);
  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      clearTimer();
    };
  }, [clearTimer]);
  const resetCopied = useCallback(() => {
    if (!mountedRef.current) return;
    clearTimer();
    setCopiedKey(null);
  }, [clearTimer]);
  const markCopied = useCallback(
    (key: K) => {
      // A copy promise can resolve after unmount (e.g. clicking Copy then switching tabs).
      if (!mountedRef.current) return;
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
