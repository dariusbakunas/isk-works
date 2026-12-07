/** One character's result from a manual sync (Assets, Transactions). */
export interface ManualSyncOutcome {
  connectionId: string;
  succeeded: boolean;
  /** Seconds until this character may be synced by hand again. */
  retryAfterSeconds: number;
  /** The sync didn't run: one for this character started moments ago. */
  tooSoon: boolean;
}

/** When each character may be synced by hand again, by connection id. */
export type SyncCooldowns = Record<string, number>;

/** What to tell the user about a manual sync; a too-soon character is not a failure. */
export function syncOutcomeMessage(outcomes: ManualSyncOutcome[]): string {
  const ran = outcomes.filter((outcome) => !outcome.tooSoon);
  const failed = ran.filter((outcome) => !outcome.succeeded).length;
  const skipped = outcomes.length - ran.length;
  const characters = (count: number) => `${count} character${count === 1 ? "" : "s"}`;
  if (ran.length === 0 && skipped > 0) return "Synced moments ago; nothing new to fetch yet.";
  const parts = [failed === 0 ? `Synchronized ${characters(ran.length)}.` : `${ran.length - failed} synchronized; ${failed} failed.`];
  if (skipped > 0) parts.push(`${characters(skipped)} synced moments ago.`);
  return parts.join(" ");
}

export function recordSyncCooldowns(current: SyncCooldowns, outcomes: ManualSyncOutcome[], nowMs: number): SyncCooldowns {
  const next = { ...current };
  for (const outcome of outcomes) next[outcome.connectionId] = nowMs + outcome.retryAfterSeconds * 1000;
  return next;
}

/** When a sync of `connectionIds` (empty: every character) can run for all of them. */
export function syncAvailableAt(cooldowns: SyncCooldowns, connectionIds: string[]): number | null {
  const times = (connectionIds.length ? connectionIds : Object.keys(cooldowns))
    .map((id) => cooldowns[id])
    .filter((value): value is number => value !== undefined);
  return times.length ? Math.max(...times) : null;
}
