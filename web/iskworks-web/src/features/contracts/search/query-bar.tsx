import { Check, MapPin, Package } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { searchTypeFilters, type BlueprintKind, type SearchContractType, type TypeFilter, type TypeFilterKind, type TypeMatch } from "../../../api/contract-search";
import { searchSolarSystems } from "../../../api/industry/facilities";
import { searchMarketLocations, type MarketLocationSearchResult } from "../../../api/industry/market";
import { RegionPicker } from "./region-picker";
import type { RegionOption } from "./search-format";
import { SearchPicker } from "./search-picker";
import { MAX_JUMPS, parseIskAmount, type SearchState } from "./url-state";

const CONTRACT_TYPES: { value: SearchContractType; label: string }[] = [
  { value: "item_exchange", label: "Item exchange" },
  { value: "auction", label: "Auction" },
  { value: "courier", label: "Courier" },
];
const MATCHES: { value: TypeMatch; label: string }[] = [
  { value: "exact", label: "Exact" },
  { value: "contains", label: "Contains" },
];
const BLUEPRINTS: { value: BlueprintKind; label: string }[] = [
  { value: "bpc", label: "BPC" },
  { value: "bpo", label: "BPO" },
  { value: "any", label: "Any" },
];
const FILTER_KIND_LABELS: Record<TypeFilterKind, string> = {
  type: "Item",
  group: "Group",
  category: "Category",
  marketGroup: "Market group",
};
const TYPING_DELAY_MS = 300;
const ISK_HINT_ID = "contract-search-isk-hint";
const validIsk = (text: string) => parseIskAmount(text) !== null;

const segment = (active: boolean) =>
  `border px-2 py-1 text-xs first:rounded-l-[2px] last:rounded-r-[2px] disabled:cursor-not-allowed disabled:opacity-60 ${
    active ? "border-primary/60 bg-primary/10 text-foreground" : "border-border text-muted enabled:hover:text-foreground"
  }`;

function Segmented<T extends string>({
  label,
  options,
  value,
  disabled = false,
  onChange,
}: {
  label: string;
  options: { value: T; label: string }[];
  value: T;
  disabled?: boolean;
  onChange: (value: T) => void;
}) {
  return (
    <div aria-label={label} className="flex" role="group">
      {options.map((option) => (
        <button
          aria-pressed={!disabled && option.value === value}
          className={segment(!disabled && option.value === value)}
          disabled={disabled}
          key={option.value}
          onClick={() => onChange(option.value)}
          type="button"
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

/** A text field that commits once typing stops (or on blur), so the URL
 * and the search don't follow every keystroke. */
function TypedInput({
  label,
  value,
  onCommit,
  className,
  placeholder,
  validate,
  onText,
  disabled = false,
  inputMode,
}: {
  label: string;
  value: string;
  onCommit: (value: string) => void;
  className: string;
  placeholder: string;
  /** Marks the field while what's typed isn't acceptable. */
  validate?: (text: string) => boolean;
  onText?: (text: string) => void;
  disabled?: boolean;
  inputMode?: "numeric" | "decimal";
}) {
  const [text, setText] = useState(value);
  const invalid = validate ? !validate(text) : false;
  const committed = useRef(value);
  const commit = useRef(onCommit);
  commit.current = onCommit;

  // The URL changed under us (back, clear filters): show it.
  useEffect(() => {
    committed.current = value;
    setText(value);
  }, [value]);

  useEffect(() => {
    if (text === committed.current) return;
    const timer = window.setTimeout(() => {
      committed.current = text;
      commit.current(text);
    }, TYPING_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [text]);

  return (
    <input
      aria-describedby={invalid ? ISK_HINT_ID : undefined}
      aria-invalid={invalid || undefined}
      aria-label={label}
      className={`iw-input font-mono ${className} ${invalid ? "border-danger" : ""}`}
      disabled={disabled}
      inputMode={inputMode}
      onBlur={() => {
        if (text !== committed.current) {
          committed.current = text;
          onCommit(text);
        }
      }}
      onChange={(event) => {
        const next = inputMode === "numeric" ? event.target.value.replace(/\D/g, "").slice(0, 4) : event.target.value;
        setText(next);
        onText?.(next);
      }}
      placeholder={placeholder}
      value={text}
    />
  );
}

function locationLabel(location: MarketLocationSearchResult): { name: string; detail: string | null } {
  if (location.kind === "region") return { name: location.displayName, detail: null };
  return { name: location.displayName, detail: location.solarSystemName };
}

/** Every Search tab control. Each change is a whole new state; the page
 * puts it in the URL. */
export function QueryBar({
  state,
  regions,
  nowMs,
  onChange,
  onClear,
}: {
  state: SearchState;
  regions: RegionOption[];
  nowMs: number;
  onChange: (next: SearchState) => void;
  onClear: () => void;
}) {
  const courier = state.contractType === "courier";
  const change = (patch: Partial<SearchState>) => onChange({ ...state, ...patch });
  const [typedPrices, setTypedPrices] = useState({ min: state.minPrice, max: state.maxPrice });
  useEffect(() => setTypedPrices({ min: state.minPrice, max: state.maxPrice }), [state.minPrice, state.maxPrice]);
  const badPrice = !validIsk(typedPrices.min) || !validIsk(typedPrices.max);
  const priceLabel = courier ? "Reward" : "Price";

  return (
    <div aria-label="Search public contracts" className="mb-3 space-y-2" role="search">
      <div className="flex flex-wrap items-center gap-2">
        <RegionPicker nowMs={nowMs} onChange={(regionIds) => change({ regionIds })} options={regions} selected={state.regionIds} />
        <Segmented
          label="Contract type"
          onChange={(contractType) => change({ contractType, sort: null })}
          options={CONTRACT_TYPES}
          value={state.contractType}
        />
        {!courier ? (
          <>
            <SearchPicker<TypeFilter>
              className="w-64"
              icon={Package}
              label="Item"
              onPick={(picked) =>
                change({
                  item: picked ? { kind: picked.kind, id: picked.id, name: picked.name, blueprint: picked.blueprint } : null,
                  blueprint: "any",
                  minMe: "",
                  minTe: "",
                  minRuns: "",
                  sort: null,
                })
              }
              optionKey={(option) => `${option.kind}:${option.id}`}
              placeholder="Item, group or category"
              renderOption={(option) => (
                <>
                  <Package aria-hidden="true" className={`h-3.5 w-3.5 shrink-0 ${option.blueprint ? "text-reaction" : "text-muted"}`} />
                  <span className="min-w-0">
                    <span className="block text-foreground">{option.name}</span>
                    <span className="block text-[0.625rem] text-muted">
                      {[FILTER_KIND_LABELS[option.kind], option.detail].filter(Boolean).join(" · ")}
                    </span>
                  </span>
                </>
              )}
              search={(query, signal) => searchTypeFilters(query, signal)}
              selectedName={state.item?.name ?? null}
            />
            <Segmented
              disabled={!state.item}
              label="Item match"
              onChange={(match) => change({ match, sort: null })}
              options={MATCHES}
              value={state.match}
            />
          </>
        ) : null}
        <div className="flex items-center gap-1.5 text-xs">
          <span className="text-muted">{priceLabel}</span>
          <TypedInput
            className="w-24"
            validate={validIsk}
            label={`${priceLabel} min`}
            onCommit={(minPrice) => change({ minPrice })}
            onText={(min) => setTypedPrices((prices) => ({ ...prices, min }))}
            placeholder="Min"
            value={state.minPrice}
          />
          <span className="text-muted">–</span>
          <TypedInput
            className="w-24"
            validate={validIsk}
            label={`${priceLabel} max`}
            onCommit={(maxPrice) => change({ maxPrice })}
            onText={(max) => setTypedPrices((prices) => ({ ...prices, max }))}
            placeholder="Max"
            value={state.maxPrice}
          />
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <SearchPicker<{ solarSystemId: number; solarSystemName: string; securityClass: string }>
          className="w-44"
          icon={MapPin}
          label="Near system"
          onPick={(system) => change({ near: system ? { id: system.solarSystemId, name: system.solarSystemName } : null })}
          optionKey={(system) => String(system.solarSystemId)}
          placeholder="Near a system"
          renderOption={(system) => (
            <>
              <span className="text-foreground">{system.solarSystemName}</span>
              <span className="text-muted">{system.securityClass}</span>
            </>
          )}
          search={(query) => searchSolarSystems(query)}
          selectedName={state.near?.name ?? null}
        />
        <label className="flex items-center gap-1.5 text-xs text-muted">
          within
          <TypedInput
            className="w-14"
            disabled={!state.near}
            inputMode="numeric"
            label="Maximum jumps"
            onCommit={(text) => change({ maxJumps: Math.min(MAX_JUMPS, Number(text || 0)) })}
            placeholder="5"
            value={String(state.maxJumps)}
          />
          jumps
        </label>
        <SearchPicker<MarketLocationSearchResult>
          className="w-60"
          icon={MapPin}
          label="Location"
          onPick={(location) =>
            change({ location: location && location.kind !== "region" ? { id: location.locationId, name: location.displayName } : null })
          }
          optionKey={(location) => (location.kind === "region" ? `region:${location.regionId}` : `${location.kind}:${location.locationId}`)}
          placeholder="Any location"
          renderOption={(location) => {
            const { name, detail } = locationLabel(location);
            return (
              <span className="min-w-0">
                <span className="block text-foreground">{name}</span>
                {detail ? <span className="block text-[0.625rem] text-muted">{detail}</span> : null}
              </span>
            );
          }}
          search={async (query) => (await searchMarketLocations(query)).filter((location) => location.kind !== "region")}
          selectedName={state.location?.name ?? null}
        />
        {!courier ? (
          <button
            aria-pressed={!state.showSwaps}
            className={`inline-flex items-center gap-1 rounded-[2px] border px-2 py-1 text-xs ${
              !state.showSwaps ? "border-primary/60 bg-primary/10 text-foreground" : "border-border text-muted hover:text-foreground"
            }`}
            onClick={() => change({ showSwaps: !state.showSwaps })}
            title="Hide contracts that ask for items in return"
            type="button"
          >
            {!state.showSwaps ? <Check aria-hidden="true" className="h-3.5 w-3.5" /> : null}
            Hide swaps
          </button>
        ) : null}
        {!courier && state.item?.blueprint ? (
          <fieldset className="flex flex-wrap items-center gap-1.5">
            <legend className="sr-only">Blueprint filters</legend>
            <Segmented
              label="Blueprint kind"
              onChange={(blueprint) => change({ blueprint, ...(blueprint === "bpo" ? { minRuns: "" } : {}) })}
              options={BLUEPRINTS}
              value={state.blueprint}
            />
            <TypedInput className="w-20" inputMode="numeric" label="Min ME" onCommit={(minMe) => change({ minMe })} placeholder="Min ME" value={state.minMe} />
            <TypedInput className="w-20" inputMode="numeric" label="Min TE" onCommit={(minTe) => change({ minTe })} placeholder="Min TE" value={state.minTe} />
            <TypedInput
              className="w-24"
              disabled={state.blueprint === "bpo"}
              inputMode="numeric"
              label="Min runs"
              onCommit={(minRuns) => change({ minRuns })}
              placeholder="Min runs"
              value={state.minRuns}
            />
          </fieldset>
        ) : null}
        <button className="ml-auto text-xs text-primary hover:underline" onClick={onClear} type="button">
          Clear filters
        </button>
      </div>
      {badPrice ? (
        <p className="text-xs text-warning" id={ISK_HINT_ID} role="alert">
          Enter ISK such as 250m or 1.2b.
        </p>
      ) : null}
    </div>
  );
}
