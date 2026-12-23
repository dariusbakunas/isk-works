import { useEffect, useState, type Ref } from "react";
import { Minus, Plus, Search, X } from "lucide-react";

import { searchSolarSystems, type MarketScope, type SolarSystemSearchResult } from "../../../../api/industry";
import {
  getPlannerCharacters,
  INTERVAL_DAYS,
  MAX_RADIUS,
  type PlannerCharacterSkills,
  type PlannerSystem,
} from "../../../../api/pi-planner";
import { MarketScopeSelector } from "../../../../components/market-scope-selector";
import { DropdownMenu, type DropdownMenuItem } from "../../../../components/dropdown-menu";
import { useDebouncedLookup } from "../../../../hooks/use-debounced-lookup";
import { apiMessage } from "../../../../api/api-error";
import { SecurityValue } from "./planets-panel";
import {
  clampLevel,
  colonies,
  MAX_SKILL_LEVEL,
  percentRate,
  ratePercent,
  DEFAULT_CHARACTERS,
  type ScenarioCharacter,
  type ScenarioSettings,
} from "./planner-format";

function fromConnected(character: PlannerCharacterSkills): ScenarioCharacter {
  return {
    name: character.name,
    interplanetaryConsolidation: clampLevel(character.interplanetaryConsolidation ?? 0),
    commandCenterUpgrades: clampLevel(character.commandCenterUpgrades ?? 0),
    eveCharacterId: character.eveCharacterId,
  };
}

/** Still the untouched placeholder a fresh scenario starts with. */
function isPlaceholder(characters: ScenarioCharacter[]): boolean {
  return JSON.stringify(characters) === JSON.stringify(DEFAULT_CHARACTERS);
}

function Segmented<T extends number>({
  label,
  onChange,
  options,
  title,
  value,
  format = String,
}: {
  label: string;
  onChange: (value: T) => void;
  options: readonly T[];
  title?: string;
  value: T;
  format?: (value: T) => string;
}) {
  return (
    <div className="min-w-0" title={title}>
      <span className="iw-eyebrow mb-1 block text-muted">{label}</span>
      <div aria-label={label} className="flex max-w-full overflow-x-auto" role="radiogroup">
        {options.map((option) => (
          <button
            aria-checked={option === value}
            className={`h-8 min-w-8 shrink-0 border px-2 text-xs ${
              option === value
                ? "border-primary/60 bg-primary/15 text-primary"
                : "border-border bg-background text-muted hover:text-foreground"
            }`}
            key={option}
            onClick={() => onChange(option)}
            role="radio"
            type="button"
          >
            {format(option)}
          </button>
        ))}
      </div>
    </div>
  );
}

function Stepper({ label, onChange, value }: { label: string; onChange: (value: number) => void; value: number }) {
  return (
    <span className="inline-flex items-center gap-0.5" title={label}>
      <span className="text-[0.65rem] text-muted">{label.split(" ").map((word) => word[0]).join("")}</span>
      <button
        aria-label={`Lower ${label}`}
        className="grid h-6 w-5 place-items-center rounded-sm border border-border text-muted hover:text-foreground disabled:opacity-40"
        disabled={value <= 0}
        onClick={() => onChange(clampLevel(value - 1))}
        type="button"
      >
        <Minus aria-hidden="true" className="h-3 w-3" />
      </button>
      <span aria-label={label} className="w-4 text-center font-mono text-xs" role="status">
        {value}
      </span>
      <button
        aria-label={`Raise ${label}`}
        className="grid h-6 w-5 place-items-center rounded-sm border border-border text-muted hover:text-foreground disabled:opacity-40"
        disabled={value >= MAX_SKILL_LEVEL}
        onClick={() => onChange(clampLevel(value + 1))}
        type="button"
      >
        <Plus aria-hidden="true" className="h-3 w-3" />
      </button>
    </span>
  );
}

function SystemPicker({
  home,
  inputRef,
  onPick,
}: {
  home: PlannerSystem | null;
  inputRef?: Ref<HTMLInputElement>;
  onPick: (system: SolarSystemSearchResult) => void;
}) {
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const lookup = useDebouncedLookup(query, searchSolarSystems, (requestError) => setError(apiMessage(requestError)), {
    enabled: open,
  });
  return (
    <div className="relative">
      <span className="iw-eyebrow mb-1 block text-muted">Home system</span>
      <label className="relative block">
        <Search aria-hidden="true" className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
        <input
          aria-label="Home system"
          className="iw-input min-h-8 w-64 pl-7 text-sm"
          onBlur={() => window.setTimeout(() => setOpen(false), 150)}
          onChange={(event) => {
            setQuery(event.target.value);
            setOpen(true);
          }}
          onFocus={() => setOpen(true)}
          placeholder={home ? home.name : "Search a solar system"}
          ref={inputRef}
          value={query}
        />
        {home && !query ? (
          <span className="pointer-events-none absolute right-2 top-1/2 flex -translate-y-1/2 items-center gap-1.5 text-xs">
            <SecurityValue value={home.securityStatus} />
            <span className="text-muted">{home.regionName}</span>
          </span>
        ) : null}
      </label>
      {open && lookup.results.length > 0 ? (
        <ul className="absolute z-30 mt-1 max-h-64 w-64 overflow-auto rounded-md border border-border bg-panel-strong shadow-xl" role="listbox">
          {lookup.results.map((system) => (
            <li key={system.solarSystemId}>
              <button
                className="flex w-full items-center justify-between px-2 py-1.5 text-left text-sm hover:bg-primary/10"
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => {
                  onPick(system);
                  setQuery("");
                  setOpen(false);
                }}
                role="option"
                aria-selected={home?.solarSystemId === system.solarSystemId}
                type="button"
              >
                <span>{system.solarSystemName}</span>
                <span className="text-xs text-muted">{system.securityClass}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      {error ? <p className="mt-1 text-xs text-destructive">{error}</p> : null}
    </div>
  );
}

/** The scenario: where, who, and how often the player tends colonies. */
export function ScenarioBar({
  characters,
  counts,
  home,
  homeInputRef,
  market,
  onCharactersChange,
  onSettingsChange,
  settings,
}: {
  /** The market prices come from: the scenario's, else the one the last
   * ranking was priced at; `null` until either is known. */
  market: MarketScope | null;
  characters: ScenarioCharacter[];
  /** In range of the home system, once loaded. */
  counts: { systems: number; planets: number } | null;
  home: PlannerSystem | null;
  /** To send the player to the field from elsewhere on the page. */
  homeInputRef?: Ref<HTMLInputElement>;
  onCharactersChange: (characters: ScenarioCharacter[]) => void;
  onSettingsChange: (settings: ScenarioSettings) => void;
  settings: ScenarioSettings;
}) {
  const [taxText, setTaxText] = useState(ratePercent(settings.defaultCustomsRate));
  useEffect(() => setTaxText(ratePercent(settings.defaultCustomsRate)), [settings.defaultCustomsRate]);
  const [connected, setConnected] = useState<PlannerCharacterSkills[]>([]);
  const [connectedError, setConnectedError] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    getPlannerCharacters()
      .then((loaded) => {
        if (!cancelled) setConnected(loaded ?? []);
      })
      .catch((requestError: unknown) => {
        if (!cancelled) setConnectedError(apiMessage(requestError));
      });
    return () => {
      cancelled = true;
    };
  }, []);
  const set = (patch: Partial<ScenarioSettings>) => onSettingsChange({ ...settings, ...patch });
  const setCharacter = (index: number, patch: Partial<ScenarioCharacter>) =>
    onCharactersChange(characters.map((character, i) => (i === index ? { ...character, ...patch } : character)));
  // Picking a real character replaces the placeholder a fresh scenario starts with.
  const add = (added: ScenarioCharacter[]) =>
    onCharactersChange([...(isPlaceholder(characters) ? [] : characters), ...added]);

  const unused = connected.filter((character) => !characters.some((used) => used.name === character.name));
  const addItems: DropdownMenuItem[] = [
    ...unused.map((character) => ({
      key: `character-${character.eveCharacterId}`,
      label:
        character.interplanetaryConsolidation === null
          ? `${character.name} · skills not synced`
          : `${character.name} · IC ${character.interplanetaryConsolidation} · CCU ${character.commandCenterUpgrades ?? 0}`,
      onSelect: () => add([fromConnected(character)]),
    })),
    ...(unused.length > 1
      ? [{ key: "all", label: `All ${unused.length} not yet added`, onSelect: () => add(unused.map(fromConnected)) }]
      : []),
    {
      key: "custom",
      label: "Custom character",
      onSelect: () =>
        onCharactersChange([
          ...characters,
          { name: `Character ${characters.length + 1}`, interplanetaryConsolidation: 4, commandCenterUpgrades: 4 },
        ]),
    },
  ];

  return (
    <section aria-label="Scenario" className="iw-panel mb-3 p-3">
      <div className="flex flex-wrap items-end gap-3">
        <SystemPicker home={home} inputRef={homeInputRef} onPick={(system) => set({ homeSystemId: system.solarSystemId })} />
        <Segmented
          label="Radius"
          onChange={(radius) => set({ radius })}
          options={Array.from({ length: MAX_RADIUS + 1 }, (_, n) => n)}
          title="Gate jumps from the home system"
          value={settings.radius}
        />
        {counts ? (
          <span className="pb-2 text-xs text-muted">
            {counts.systems} {counts.systems === 1 ? "system" : "systems"} · {counts.planets}{" "}
            {counts.planets === 1 ? "planet" : "planets"}
          </span>
        ) : null}
        <label className="block">
          <span className="iw-eyebrow mb-1 block text-muted">Customs tax</span>
          <span className="relative block">
            <input
              aria-label="Default customs tax percent"
              className="iw-input min-h-8 w-16 pr-5 text-right font-mono text-sm"
              inputMode="decimal"
              onBlur={() => {
                const rate = percentRate(taxText);
                if (rate === null) setTaxText(ratePercent(settings.defaultCustomsRate));
                else set({ defaultCustomsRate: rate });
              }}
              onChange={(event) => setTaxText(event.target.value.replace(/[^\d.]/g, ""))}
              value={taxText}
            />
            <span className="pointer-events-none absolute right-1.5 top-1/2 -translate-y-1/2 text-xs text-faint">%</span>
          </span>
        </label>
        <Segmented
          format={(days) => `${days}d`}
          label="Reset every"
          onChange={(resetDays) => set({ resetDays })}
          options={INTERVAL_DAYS}
          title="How often you restart extractor programs. Longer programs yield less per hour."
          value={settings.resetDays as (typeof INTERVAL_DAYS)[number]}
        />
        <Segmented
          format={(days) => `${days}d`}
          label="Haul every"
          onChange={(haulDays) => set({ haulDays })}
          options={INTERVAL_DAYS}
          title="How often you move goods between planets and to market. Longer gaps need more storage."
          value={settings.haulDays as (typeof INTERVAL_DAYS)[number]}
        />
        <div title="Where the plan sells its output and buys what it can't make. Prices come from this market.">
          <span className="iw-eyebrow mb-1 block text-muted">Market</span>
          {market ? (
            <span className="flex items-center gap-2">
              <MarketScopeSelector onChange={(next) => set({ market: next })} scope={market} />
              {settings.market ? (
                <button
                  className="text-xs text-muted underline-offset-2 hover:text-foreground hover:underline"
                  onClick={() => set({ market: null })}
                  type="button"
                >
                  Use workspace default
                </button>
              ) : null}
            </span>
          ) : (
            <span className="flex h-8 items-center text-xs text-muted">Workspace default</span>
          )}
        </div>
      </div>
      <div className="mt-3 flex flex-wrap items-center gap-3 text-xs">
        <label
          className="flex items-center gap-1.5"
          title="Move output to the customs office or skyhook at every login and haul from there."
        >
          <input
            checked={settings.upliftAtLogin}
            className="h-3.5 w-3.5"
            onChange={(event) => set({ upliftAtLogin: event.target.checked })}
            type="checkbox"
          />
          Uplift to skyhook at each login
        </label>
        <label className="flex items-center gap-1.5" title="Buy P1 that no planet in range yields at best sell">
          <input
            checked={settings.buyIntermediates}
            className="h-3.5 w-3.5"
            onChange={(event) => set({ buyIntermediates: event.target.checked })}
            type="checkbox"
          />
          Buy intermediates
        </label>
        <label
          className="flex items-center gap-1.5"
          title="Plan resources nobody has scanned at a low default density for the security band. Off, only the densities you entered are used."
        >
          <input
            checked={settings.estimateUnscanned}
            className="h-3.5 w-3.5"
            onChange={(event) => set({ estimateUnscanned: event.target.checked })}
            type="checkbox"
          />
          Estimate unscanned planets
        </label>
        <label
          className="flex items-center gap-1.5"
          title="Never plan two of your characters on the same resource of one planet. Off, they may share a hotspot and each is planned at the full yield, which overstates what shared heads really extract."
        >
          <input
            checked={settings.exclusiveHotspots}
            className="h-3.5 w-3.5"
            onChange={(event) => set({ exclusiveHotspots: event.target.checked })}
            type="checkbox"
          />
          One character per hotspot
        </label>
        <label className="flex items-center gap-1.5">
          Max colonies
          <input
            aria-label="Max colonies"
            className="iw-input min-h-7 w-12 text-center font-mono text-xs"
            inputMode="numeric"
            onChange={(event) => {
              const value = Number(event.target.value.replace(/\D/g, ""));
              set({ maxColonies: value > 0 ? value : null });
            }}
            placeholder="∞"
            value={settings.maxColonies ?? ""}
          />
        </label>
        <label className="flex items-center gap-1.5" title="Each character's colonies stay within this many solar systems.">
          Max systems / char
          <input
            aria-label="Max systems per character"
            className="iw-input min-h-7 w-12 text-center font-mono text-xs"
            inputMode="numeric"
            onChange={(event) => {
              const value = Number(event.target.value.replace(/\D/g, ""));
              set({ maxSystemsPerCharacter: value > 0 ? value : null });
            }}
            placeholder="∞"
            value={settings.maxSystemsPerCharacter ?? ""}
          />
        </label>
      </div>
      <div className="mt-3 flex flex-wrap items-center gap-2">
        {characters.map((character, index) => (
          <div
            className="flex h-9 items-center gap-2 rounded-md border border-border bg-background px-2"
            data-testid="scenario-character"
            key={index}
          >
            <span className="min-w-20 truncate text-xs" data-private="">
              {character.name}
            </span>
            <Stepper
              label="Interplanetary Consolidation"
              onChange={(level) => setCharacter(index, { interplanetaryConsolidation: level })}
              value={character.interplanetaryConsolidation}
            />
            <Stepper
              label="Command Center Upgrades"
              onChange={(level) => setCharacter(index, { commandCenterUpgrades: level })}
              value={character.commandCenterUpgrades}
            />
            <span className="text-xs text-muted">
              → {colonies(character)} {colonies(character) === 1 ? "planet" : "planets"}
            </span>
            <button
              aria-label={`Remove ${character.name}`}
              className="text-muted hover:text-foreground disabled:opacity-40"
              disabled={characters.length === 1}
              onClick={() => onCharactersChange(characters.filter((_, i) => i !== index))}
              type="button"
            >
              <X aria-hidden="true" className="h-3.5 w-3.5" />
            </button>
          </div>
        ))}
        <span data-private="">
          <DropdownMenu
            icon={<Plus aria-hidden="true" className="h-3.5 w-3.5" />}
            items={addItems}
            label="Add character"
          />
        </span>
        {connectedError ? <span className="text-xs text-muted">{connectedError}</span> : null}
      </div>
    </section>
  );
}
