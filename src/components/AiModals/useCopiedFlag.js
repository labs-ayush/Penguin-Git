import { useCallback, useEffect, useRef, useState } from "react";

/**
 * A "Copied" flag that clears itself after `ms`. The timer is cleared when the
 * dialog closes, so it never updates a component that's already gone.
 */
export function useCopiedFlag(ms = 2000) {
  const [copied, setCopied] = useState(false);
  const timer = useRef(null);

  useEffect(() => () => clearTimeout(timer.current), []);

  const markCopied = useCallback(() => {
    clearTimeout(timer.current);
    setCopied(true);
    timer.current = setTimeout(() => setCopied(false), ms);
  }, [ms]);

  return [copied, markCopied];
}
