import { expect, test } from "vitest";

import { recordSyncCooldowns, syncAvailableAt, syncOutcomeMessage, type ManualSyncOutcome } from "../sync-outcomes";

const outcome = (connectionId: string, overrides: Partial<ManualSyncOutcome> = {}): ManualSyncOutcome => ({
  connectionId,
  succeeded: true,
  retryAfterSeconds: 60,
  tooSoon: false,
  ...overrides,
});

test("a character synced moments ago is not reported as a failure", () => {
  expect(syncOutcomeMessage([outcome("a"), outcome("b")])).toBe("Synchronized 2 characters.");
  expect(syncOutcomeMessage([outcome("a"), outcome("b", { succeeded: false })])).toBe("1 synchronized; 1 failed.");
  expect(syncOutcomeMessage([outcome("a"), outcome("b", { succeeded: false, tooSoon: true })])).toBe(
    "Synchronized 1 character. 1 character synced moments ago.",
  );
  expect(syncOutcomeMessage([outcome("a", { succeeded: false, tooSoon: true })])).toBe(
    "Synced moments ago; nothing new to fetch yet.",
  );
});

test("the next sync waits for the slowest selected character", () => {
  const cooldowns = recordSyncCooldowns({}, [outcome("a"), outcome("b", { retryAfterSeconds: 17 })], 1_000);
  expect(cooldowns).toEqual({ a: 61_000, b: 18_000 });
  expect(syncAvailableAt(cooldowns, [])).toBe(61_000);
  expect(syncAvailableAt(cooldowns, ["b"])).toBe(18_000);
  expect(syncAvailableAt(cooldowns, ["c"])).toBeNull();
});
