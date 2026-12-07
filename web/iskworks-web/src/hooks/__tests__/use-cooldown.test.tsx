import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { earliestSyncAt, formatCooldown, useCooldown } from "../use-cooldown";

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-07T12:00:00Z"));
});
afterEach(() => vi.useRealTimers());

test("formats the time left, rounding up", () => {
  expect(formatCooldown(400)).toBe("1s");
  expect(formatCooldown(42_000)).toBe("42s");
  expect(formatCooldown(11 * 60_000 + 1_000)).toBe("12m");
  expect(formatCooldown(65 * 60_000)).toBe("1h 5m");
  expect(formatCooldown(120 * 60_000)).toBe("2h");
});

test("a sync is possible now when any source has no scheduled time", () => {
  expect(earliestSyncAt([])).toBeNull();
  expect(earliestSyncAt(["2026-12-07T12:10:00Z", null])).toBeNull();
  expect(earliestSyncAt(["2026-12-07T12:10:00Z", "2026-12-07T12:05:00Z"])).toBe(Date.parse("2026-12-07T12:05:00Z"));
});

test("counts down and stops waiting once the time passes", () => {
  const availableAt = Date.now() + 3_000;
  const { result } = renderHook(() => useCooldown(availableAt));
  expect(result.current).toEqual({ waiting: true, remaining: "3s" });
  act(() => vi.advanceTimersByTime(2_000));
  expect(result.current).toEqual({ waiting: true, remaining: "1s" });
  act(() => vi.advanceTimersByTime(1_000));
  expect(result.current).toEqual({ waiting: false, remaining: null });
});

test("does not wait without a time or for one already past", () => {
  expect(renderHook(() => useCooldown(null)).result.current.waiting).toBe(false);
  expect(renderHook(() => useCooldown(Date.now() - 1)).result.current.waiting).toBe(false);
});
