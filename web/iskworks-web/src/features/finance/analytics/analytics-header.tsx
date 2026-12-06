import type { AnalyticsGranularity } from "../../../api/finance-analytics";
import type { FinanceCharacter } from "../../../api/finance";
import { CharacterFilter } from "../../../components/character-filter";
import { Segment } from "../../calendar/calendar-filters";
import { FinanceDateField } from "../../../components/finance-filter-controls";
import type { AnalyticsUrlState, RangePreset } from "./analytics-url-state";

const PRESET_OPTIONS = [
  ["7d", "7d", "Last 7 days"],
  ["30d", "30d", "Last 30 days"],
  ["90d", "90d", "Last 90 days"],
  ["ytd", "YTD", "Year to date"],
  ["custom", "Custom", "Custom date range"],
] as const;

const GRANULARITY_OPTIONS = [
  ["day", "Day", "Group by day"],
  ["week", "Week", "Group by week"],
  ["month", "Month", "Group by month"],
] as const;

export function AnalyticsHeader({
  state,
  range,
  granularity,
  characters,
  onChange,
}: {
  state: AnalyticsUrlState;
  /** The resolved window, used to seed a custom range. */
  range: { dateFrom: string; dateTo: string };
  /** The effective granularity (the chosen one, or the automatic one). */
  granularity: AnalyticsGranularity;
  characters: FinanceCharacter[];
  onChange: (patch: Partial<AnalyticsUrlState>) => void;
}) {
  function choosePreset(preset: RangePreset) {
    if (preset === "custom") {
      onChange({ preset, dateFrom: state.dateFrom ?? range.dateFrom, dateTo: state.dateTo ?? range.dateTo });
    } else {
      onChange({ preset, dateFrom: null, dateTo: null });
    }
  }

  return (
    <header className="flex flex-wrap items-end justify-between gap-3">
      <div>
        <h2 className="text-xl font-bold leading-6 text-foreground">Analytics</h2>
        <p className="text-xs text-muted">Where your ISK goes</p>
      </div>
      <div className="flex flex-wrap items-end gap-2">
        <Segment label="Date range" onChange={choosePreset} options={PRESET_OPTIONS} value={state.preset} />
        {state.preset === "custom" ? (
          <>
            <FinanceDateField
              id="analytics-date-from"
              label="From"
              onChange={(value) => value && value <= (state.dateTo ?? value) && onChange({ dateFrom: value })}
              value={state.dateFrom ?? range.dateFrom}
            />
            <FinanceDateField
              id="analytics-date-to"
              label="To"
              onChange={(value) => value && value >= (state.dateFrom ?? value) && onChange({ dateTo: value })}
              value={state.dateTo ?? range.dateTo}
            />
          </>
        ) : null}
        <button
          aria-pressed={state.compare}
          className="iw-compare-toggle"
          onClick={() => onChange({ compare: !state.compare })}
          type="button"
        >
          <span aria-hidden="true" className="iw-compare-toggle-track" data-on={state.compare} />
          Compare prev
        </button>
        <button
          aria-pressed={state.excludeInventory}
          className="iw-compare-toggle"
          onClick={() => onChange({ excludeInventory: !state.excludeInventory })}
          title="Leave out purchases already recorded into Inventory; they are build inputs, not spend"
          type="button"
        >
          <span aria-hidden="true" className="iw-compare-toggle-track" data-on={state.excludeInventory} />
          Exclude inventory buys
        </button>
        <CharacterFilter characters={characters} onChange={(selected) => onChange({ characters: selected })} selected={state.characters} />
        <Segment label="Granularity" onChange={(value) => onChange({ granularity: value })} options={GRANULARITY_OPTIONS} value={granularity} />
      </div>
    </header>
  );
}
