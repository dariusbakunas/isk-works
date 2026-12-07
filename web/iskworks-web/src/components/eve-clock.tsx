import { useEffect, useState } from "react";

const pad = (value: number) => String(value).padStart(2, "0");

/** EVE time is UTC, shown as the game client shows it: 24-hour `HH:MM`. */
export function formatEveTime(now: Date): string {
  return `${pad(now.getUTCHours())}:${pad(now.getUTCMinutes())}`;
}

/** The EVE date as the game writes it: `YYYY.MM.DD`. */
export function formatEveDate(now: Date): string {
  return `${now.getUTCFullYear()}.${pad(now.getUTCMonth() + 1)}.${pad(now.getUTCDate())}`;
}

/**
 * The current time, re-read at each minute boundary. Each tick schedules the
 * next from the clock, so a throttled background tab catches up instead of
 * drifting.
 */
function useMinuteClock(): Date {
  const [now, setNow] = useState(() => new Date());

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    const schedule = () => {
      timer = setTimeout(() => {
        setNow(new Date());
        schedule();
      }, 60_000 - (Date.now() % 60_000));
    };
    schedule();
    // Timers are throttled or suspended while the tab is hidden.
    const refresh = () => {
      if (document.visibilityState === "visible") setNow(new Date());
    };
    document.addEventListener("visibilitychange", refresh);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, []);

  return now;
}

/** A live EVE (UTC) clock for the app's top bar. */
export function EveClock({ className = "" }: { className?: string }) {
  const now = useMinuteClock();
  const time = formatEveTime(now);
  const date = formatEveDate(now);

  return (
    <time
      aria-label={`EVE time ${time}`}
      className={`flex shrink-0 items-baseline gap-1 whitespace-nowrap text-xs tabular-nums text-foreground ${className}`}
      dateTime={now.toISOString()}
      title={`EVE time (UTC) · ${date} ${time}`}
    >
      {time}
      <span aria-hidden="true" className="text-[10px] uppercase tracking-wide text-muted">
        EVE
      </span>
    </time>
  );
}
