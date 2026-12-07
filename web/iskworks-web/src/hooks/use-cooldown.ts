import { useEffect, useState } from "react";

export interface Cooldown {
  /** True until the action is possible again. */
  waiting: boolean;
  /** Time left, e.g. "42s", "12m" or "1h 5m"; null when not waiting. */
  remaining: string | null;
}

/** Time left as a short label, rounded up so it never reads zero. */
export function formatCooldown(remainingMs: number): string {
  const seconds = Math.max(1, Math.ceil(remainingMs / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.ceil(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`;
}

/**
 * When a sync that only runs for due sources can next do anything: now
 * (null) if any source has no scheduled time, otherwise the earliest one.
 */
export function earliestSyncAt(nextRefreshAt: Array<string | null>): number | null {
  if (nextRefreshAt.length === 0 || nextRefreshAt.some((value) => value === null)) return null;
  return Math.min(...nextRefreshAt.map((value) => new Date(value as string).getTime()));
}

/**
 * Counts down to `availableAtMs`, for a button that can't act before then.
 * Ticks once a second, and only while waiting.
 */
export function useCooldown(availableAtMs: number | null): Cooldown {
  const [now, setNow] = useState(() => Date.now());
  const pending = availableAtMs !== null && Number.isFinite(availableAtMs);

  useEffect(() => {
    if (!pending) return;
    setNow(Date.now());
    const timer = window.setInterval(() => {
      const current = Date.now();
      setNow(current);
      if (current >= (availableAtMs as number)) window.clearInterval(timer);
    }, 1_000);
    return () => window.clearInterval(timer);
  }, [availableAtMs, pending]);

  if (!pending || now >= (availableAtMs as number)) return { waiting: false, remaining: null };
  return { waiting: true, remaining: formatCooldown((availableAtMs as number) - now) };
}
