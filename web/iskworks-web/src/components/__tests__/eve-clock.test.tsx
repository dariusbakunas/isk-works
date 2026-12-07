import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { EveClock, formatEveDate, formatEveTime } from "../eve-clock";

describe("EveClock", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  test("formats UTC regardless of the local time zone", () => {
    // 03:05 UTC written with a +09:00 offset: local-time getters would say 12:05.
    const instant = new Date("2026-12-07T12:05:09+09:00");

    expect(formatEveTime(instant)).toBe("03:05");
    expect(formatEveDate(instant)).toBe("2026.12.07");
  });

  test("shows the EVE time with the date in its title", () => {
    vi.setSystemTime(new Date("2026-12-07T22:14:30Z"));

    render(<EveClock />);

    const clock = screen.getByLabelText("EVE time 22:14");
    expect(clock).toHaveTextContent("22:14");
    expect(clock).toHaveAttribute("title", "EVE time (UTC) · 2026.12.07 22:14");
  });

  test("ticks over at the minute boundary and keeps ticking", () => {
    vi.setSystemTime(new Date("2026-12-07T23:58:30Z"));
    render(<EveClock />);

    act(() => void vi.advanceTimersByTime(29_000));
    expect(screen.getByLabelText("EVE time 23:58")).toBeInTheDocument();

    act(() => void vi.advanceTimersByTime(1_000));
    expect(screen.getByLabelText("EVE time 23:59")).toBeInTheDocument();

    act(() => void vi.advanceTimersByTime(60_000));
    expect(screen.getByLabelText("EVE time 00:00")).toHaveAttribute("title", "EVE time (UTC) · 2026.12.08 00:00");
  });
});
