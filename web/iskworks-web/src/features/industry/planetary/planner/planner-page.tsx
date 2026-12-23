import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useLocation, useSearchParams } from "react-router";
import { AlertTriangle, Construction, Globe2, RefreshCw, X } from "lucide-react";

import {
  getPlannerPlanets,
  getPlannerProducts,
  pricedMarketScope,
  rankProducts,
  recommendPlanets,
  SDE_MISSING_PLANNER_DATA,
  SOLVE_TIMEOUT,
  solvePlan,
  type PlannerScenario,
} from "../../../../api/pi-planner";
import { ApiError } from "../../../../api/workspace";
import { InlineAlert } from "../../../../components/primitives";
import { useLoad } from "../../../../hooks/use-load";
import { PlanetsPanel, type PlanetFilter } from "./planets-panel";
import {
  joinNames,
  loadCharacters,
  loadPicks,
  loadSettings,
  picksToQuery,
  settingsToQuery,
  storeCharacters,
  storePicks,
  storeSettings,
  targetsFromPicks,
  type ProductPick,
  type ScenarioCharacter,
  type ScenarioSettings,
} from "./planner-format";
import { PlanetarySectionTabs } from "../planetary-section-tabs";
import { PlanPanel } from "./plan-panel";
import { PlanTargets } from "./plan-targets";
import { ProductPicker } from "./product-picker";
import { RankingPanel } from "./ranking-panel";
import { RecommendedPanel } from "./recommended-panel";
import { SavePlanButton } from "./save-plan-button";
import { ScenarioBar } from "./scenario-bar";

/** Re-rank once the scenario has been still for this long. */
const RANK_DEBOUNCE_MS = 300;

function isSolveTimeout(error: Error | null): boolean {
  return error instanceof ApiError && error.body.code === SOLVE_TIMEOUT;
}

function isMissingSde(error: Error | null): boolean {
  return error instanceof ApiError && error.body.code === SDE_MISSING_PLANNER_DATA;
}

function useDebounced<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(timer);
  }, [value, ms]);
  return settled;
}

function EmptyPlanner() {
  const steps = [
    "Pick your home system.",
    "Open each planet's Scan tab in game and type the Resource Density % for each resource.",
    "Compare products by ISK/month and effort.",
  ];
  return (
    <div className="iw-panel mx-auto max-w-2xl p-6">
      <h2 className="text-base font-semibold">Plan planetary production</h2>
      <p className="mt-1 text-sm text-muted">
        Start with a conservative estimate for the security band, then sharpen it with real scans.
      </p>
      <ol className="mt-5 grid gap-3 sm:grid-cols-3">
        {steps.map((step, index) => (
          <li className="border-t border-border pt-3 text-sm" key={step}>
            <b className="mr-2 font-mono text-primary">0{index + 1}</b>
            {step}
          </li>
        ))}
      </ol>
    </div>
  );
}

/** Products are picked, but there is nowhere to make them yet. */
function NeedsHome({ names, onChoose }: { names: string; onChoose: () => void }) {
  return (
    <div className="iw-panel mx-auto max-w-2xl p-6 text-sm">
      <p>Pick a home system to see planets for {names}.</p>
      <button className="iw-button-primary mt-3" onClick={onChoose} type="button">
        Choose a home system
      </button>
    </div>
  );
}

function MissingSde() {
  return (
    <div className="iw-panel mx-auto max-w-xl p-6 text-center">
      <AlertTriangle aria-hidden="true" className="mx-auto mb-3 h-5 w-5 text-warning" />
      <h2 className="text-base font-semibold">Planet data needs an SDE re-import</h2>
      <p className="mt-1 text-sm text-muted">The static data import predates the PI Planner.</p>
      <code className="mt-3 block rounded-md bg-background p-2 font-mono text-xs text-muted">
        make sde-import SDE_PATH=…
      </code>
    </div>
  );
}

export function PlannerPage() {
  const [params, setParams] = useSearchParams();
  // The URL's scenario, or the one last used here when it carries none.
  const settings = useMemo(() => loadSettings(params), [params]);
  // A scenario that arrived by URL is the one to come back to.
  useEffect(() => storeSettings(settings), [settings]);
  // The products to make; none is the best mix. Held in state as well as the
  // URL: the URL catches up a render after a click, and a solve started in
  // between would be for the old picks.
  const urlPicks = useMemo(() => loadPicks(params), [params]);
  const [picks, setPicksState] = useState(urlPicks);
  const [seenUrlPicks, setSeenUrlPicks] = useState(urlPicks);
  if (urlPicks !== seenUrlPicks) {
    setSeenUrlPicks(urlPicks);
    setPicksState(urlPicks);
  }
  useEffect(() => storePicks(picks), [picks]);
  const [rightView, setRightView] = useState<"recommended" | "all">("recommended");
  const setPicks = useCallback(
    (next: ProductPick[]) => {
      setPicksState(next);
      // Stored first, as the settings are: a URL left bare reads them back.
      storePicks(next);
      setParams((current) => picksToQuery(next, current), { replace: true });
    },
    [setParams],
  );
  const setSettings = useCallback(
    (next: ScenarioSettings) => {
      // Stored first: a change back to the defaults empties the URL, which
      // then reads the stored scenario.
      storeSettings(next);
      // With the picks: a URL that carries a scenario is all of it.
      setParams((current) => picksToQuery(picks, settingsToQuery(next, current)), { replace: true });
    },
    [picks, setParams],
  );
  const [characters, setCharactersState] = useState<ScenarioCharacter[]>(loadCharacters);
  const setCharacters = useCallback((next: ScenarioCharacter[]) => {
    setCharactersState(next);
    storeCharacters(next);
  }, []);
  const [filter, setFilter] = useState<PlanetFilter>("all");
  // Below md each of the three is its own tab; wider, Planets and Ranking
  // share the screen and the Plan takes all of it.
  const arrival = useLocation().state as { view?: string } | null;
  // "Load scenario" on a saved plan lands on the Plan tab.
  const [view, setView] = useState<"planets" | "ranking" | "plan">(() => (arrival?.view === "plan" ? "plan" : "planets"));
  const [highlight, setHighlight] = useState<{ planetId: number; resourceTypeId: number } | null>(null);
  const [revision, setRevision] = useState(0);
  const [nowMs] = useState(() => Date.now());

  const home = settings.homeSystemId;
  const planets = useLoad(
    home === null ? null : () => getPlannerPlanets(home, settings.radius),
    `${home}:${settings.radius}`,
  );

  const scenario: PlannerScenario | null =
    home === null
      ? null
      : {
          ...settings,
          homeSystemId: home,
          characters: characters.map(({ interplanetaryConsolidation, commandCenterUpgrades }) => ({
            interplanetaryConsolidation,
            commandCenterUpgrades,
          })),
        };
  const rankKey = useDebounced(scenario === null ? "" : `${JSON.stringify(scenario)}#${revision}`, RANK_DEBOUNCE_MS);
  const ranking = useLoad(
    rankKey === "" ? null : () => rankProducts(JSON.parse(rankKey.split("#")[0]) as PlannerScenario),
    rankKey,
  );

  const onSaved = useCallback(() => setRevision((current) => current + 1), []);
  const products = useLoad(getPlannerProducts, "products");
  const targets = JSON.stringify(targetsFromPicks(picks));
  const withTargets = () => ({
    ...(JSON.parse(rankKey.split("#")[0]) as PlannerScenario),
    targets: targetsFromPicks(picks),
  });
  const recommendKey = picks.length > 0 && rankKey !== "" ? `${rankKey}@${targets}` : "";
  const recommendations = useLoad(recommendKey === "" ? null : () => recommendPlanets(withTargets()), recommendKey);
  const solveKey = view === "plan" && rankKey !== "" ? `${rankKey}@${targets}` : "";
  const solution = useLoad(
    solveKey === "" ? null : () => solvePlan(withTargets()).then((solved) => ({ key: solveKey, targets, solved })),
    solveKey,
  );
  // A plan for other products (or the best mix) answers a different
  // question: it is never shown while this one is being solved.
  const plan = solution.data?.targets === targets ? solution.data.solved : null;
  // The one solved for the scenario and readings as they are now.
  const currentPlan = plan !== null && solution.data?.key === `${rankKey}@${targets}` ? plan.plan : null;
  const planTargets = plan?.plan.targets ?? [];
  // The strip then says all there is to say.
  const nothingToMake = planTargets.length > 0 && plan?.plan.colonies.length === 0;
  const productName = (typeId: number) =>
    products.data?.find((product) => product.typeId === typeId)?.name ?? "this product";
  const pickedNames = picks.length === 0 ? null : joinNames(picks.map((pick) => productName(pick.typeId)));
  const missingSde = [planets, ranking, recommendations, solution].some((load) => isMissingSde(load.error));
  const homeSystem = planets.data?.systems.find((system) => system.jumps === 0) ?? null;
  const [scannedPlanets, setScannedPlanets] = useState(0);
  const homeInput = useRef<HTMLInputElement>(null);

  const showReading = (planetId: number, resourceTypeId: number) => {
    setFilter("all");
    setHighlight({ planetId, resourceTypeId });
    setView("planets");
  };
  /** The first of these resources in the planet's own order. */
  const showPlanet = (planetId: number, resourceTypeIds: number[]) => {
    const planet = planets.data?.planets.find((entry) => entry.planetId === planetId);
    const first = planet?.resources.find((resource) => resourceTypeIds.includes(resource.typeId));
    if (first) showReading(planetId, first.typeId);
  };

  const addCharacter = () =>
    setCharacters([
      ...characters,
      { name: `Character ${characters.length + 1}`, interplanetaryConsolidation: 4, commandCenterUpgrades: 4 },
    ]);

  return (
    <>
      <header className="mb-3 flex flex-wrap items-center gap-3">
        <h1 className="iw-title flex items-center gap-2">
          <Globe2 aria-hidden="true" className="h-4 w-4 text-primary" />
          Planetary Interaction
        </h1>
        <span
          className="rounded-sm border border-border px-1.5 py-0.5 text-[0.65rem] uppercase text-muted"
          title="Yields are estimated from scan densities. Blank resources use a low default for the security band."
        >
          Estimates
        </span>
      </header>
      <WorkInProgressNote />
      <PlanetarySectionTabs />
      <ProductPicker
        error={products.errorMessage}
        onChange={(next) => {
          // A new product's planets are what it was added for.
          if (next.length > picks.length) setRightView("recommended");
          setPicks(next);
        }}
        onRetry={products.retry}
        picks={picks}
        products={products.data}
      />
      <ScenarioBar
        characters={characters}
        counts={planets.data ? { systems: planets.data.systems.length, planets: planets.data.planets.length } : null}
        home={homeSystem}
        homeInputRef={homeInput}
        market={settings.market ?? (ranking.data ? pricedMarketScope(ranking.data.market) : null)}
        onCharactersChange={setCharacters}
        onSettingsChange={setSettings}
        settings={settings}
      />
      {home === null ? (
        pickedNames === null ? (
          <EmptyPlanner />
        ) : (
          <NeedsHome names={pickedNames} onChoose={() => homeInput.current?.focus()} />
        )
      ) : missingSde ? (
        <MissingSde />
      ) : planets.error ? (
        <InlineAlert title="Planets could not be loaded">{planets.errorMessage}</InlineAlert>
      ) : planets.data === null ? (
        <p className="text-sm text-muted">Loading planets…</p>
      ) : (
        <>
          <div aria-label="Planner view" className="mb-2 grid grid-cols-3 md:hidden" role="tablist">
            {(
              [
                ["planets", "Planets"],
                ["ranking", picks.length > 0 ? "Planets to use" : "Ranking"],
                ["plan", "Plan"],
              ] as const
            ).map(([tab, label]) => (
              <button
                aria-selected={view === tab}
                className={`h-8 border-b-2 text-xs ${view === tab ? "border-primary text-foreground" : "border-transparent text-muted"}`}
                key={tab}
                onClick={() => setView(tab)}
                role="tab"
                type="button"
              >
                {label}
              </button>
            ))}
          </div>
          <div aria-label="Planner sections" className="mb-2 hidden items-end border-b border-border md:flex" role="tablist">
            {(
              [
                ["ranking", "Scan & rank", view !== "plan"],
                ["plan", "Plan", view === "plan"],
              ] as const
            ).map(([tab, label, selected]) => (
              <button
                aria-selected={selected}
                className={`h-9 border-b-2 px-3 text-xs font-semibold ${
                  selected ? "border-primary text-foreground" : "border-transparent text-muted hover:text-foreground"
                }`}
                key={tab}
                onClick={() => {
                  if (!selected) setView(tab);
                }}
                role="tab"
                type="button"
              >
                {label}
              </button>
            ))}
          </div>
          <div className={view === "plan" ? "hidden" : "grid items-start gap-3 xl:grid-cols-[minmax(0,46fr)_minmax(0,54fr)]"}>
            <div className={view === "planets" ? "min-w-0" : "hidden min-w-0 md:block"}>
              <PlanetsPanel
                data={planets.data}
                defaultCustomsRate={settings.defaultCustomsRate}
                filter={filter}
                highlight={highlight}
                nowMs={nowMs}
                onFilterChange={setFilter}
                onSaved={onSaved}
                onScannedCountChange={setScannedPlanets}
              />
            </div>
            <div className={view === "ranking" ? "min-w-0" : "hidden min-w-0 md:block"}>
              {picks.length > 0 ? <RankingTabs onChange={setRightView} view={rightView} /> : null}
              {picks.length > 0 && rightView === "recommended" ? (
                recommendations.error ? (
                  <InlineAlert title="Planets could not be recommended">{recommendations.errorMessage}</InlineAlert>
                ) : recommendations.data === null ? (
                  <p className="text-sm text-muted">Finding planets…</p>
                ) : (
                  <RecommendedPanel
                    onShow={showPlanet}
                    onTryRadius={(radius) => setSettings({ ...settings, radius })}
                    plan={currentPlan}
                    productName={productName}
                    radius={settings.radius}
                    recommendations={recommendations.data}
                    refreshing={recommendations.loading}
                  />
                )
              ) : ranking.error ? (
                <InlineAlert title="Ranking failed">{ranking.errorMessage}</InlineAlert>
              ) : ranking.data === null ? (
                <p className="text-sm text-muted">Ranking products…</p>
              ) : (
                <RankingPanel
                  actions={{
                    tryRadius: (radius) => setSettings({ ...settings, radius }),
                    addCharacter,
                    allowBuying: () => setSettings({ ...settings, buyIntermediates: true }),
                    showNotScanned: () => {
                      setFilter("unscanned");
                      setView("planets");
                    },
                    estimateUnscanned: () => setSettings({ ...settings, estimateUnscanned: true }),
                    planThis: (typeId) => {
                      setRightView("recommended");
                      setPicks([{ typeId, perWeek: null }]);
                      setView("plan");
                    },
                  }}
                  estimating={settings.estimateUnscanned}
                  haulDays={settings.haulDays}
                  radius={settings.radius}
                  ranking={ranking.data}
                  refreshing={ranking.loading}
                  scannedPlanets={scannedPlanets}
                />
              )}
            </div>
          </div>
          {view === "plan" ? (
            <div className="min-w-0">
              {pickedNames !== null ? (
                <PlanTargets
                  actions={{
                    addCharacter,
                    allowBuying: () => setSettings({ ...settings, buyIntermediates: true }),
                    estimateUnscanned: () => setSettings({ ...settings, estimateUnscanned: true }),
                    showScans: () => {
                      setRightView("recommended");
                      setView("ranking");
                    },
                    tryRadius: (radius) => setSettings({ ...settings, radius }),
                  }}
                  buying={settings.buyIntermediates}
                  onClear={() => setPicks([])}
                  radius={settings.radius}
                  solving={plan !== null && solution.loading}
                  // A failed solve leaves nothing that answers this scenario.
                  targets={solution.error ? [] : planTargets}
                />
              ) : null}
              {solution.error ? (
                <InlineAlert title={isSolveTimeout(solution.error) ? "Solve timed out" : "Solve failed"}>
                  {solution.errorMessage}
                </InlineAlert>
              ) : plan === null ? (
                <p className="flex items-center gap-2 text-sm text-muted" role="status">
                  <RefreshCw aria-hidden="true" className="h-3.5 w-3.5 animate-spin text-primary" />
                  Optimising colonies…
                </p>
              ) : nothingToMake ? null : (
                <section aria-label="Plan" className="iw-panel min-w-0">
                  {scenario ? (
                    <div className="flex justify-end border-b border-border px-3 py-2">
                      <SavePlanButton
                        // A new solve is a different plan: forget the last save.
                        key={solveKey}
                        characters={characters}
                        disabled={solution.loading}
                        homeName={homeSystem?.name ?? null}
                        scenario={{ ...scenario, targets: targetsFromPicks(picks) }}
                        solution={plan}
                      />
                    </div>
                  ) : null}
                  <PlanPanel
                    characterNames={characters.map((character) => character.name)}
                    haulDays={settings.haulDays}
                    onCadence={(resetDays, haulDays) => setSettings({ ...settings, resetDays, haulDays })}
                    onScanFirst={showReading}
                    resetDays={settings.resetDays}
                    solution={plan}
                    solving={solution.loading}
                  />
                </section>
              )}
            </div>
          ) : null}
        </>
      )}
    </>
  );
}

/** Recommended planets or the full ranking, while products are picked. */
function RankingTabs({
  onChange,
  view,
}: {
  onChange: (view: "recommended" | "all") => void;
  view: "recommended" | "all";
}) {
  return (
    <div aria-label="Ranking view" className="mb-2 flex border-b border-border" role="tablist">
      {(
        [
          ["recommended", "Recommended planets"],
          ["all", "All products"],
        ] as const
      ).map(([value, label]) => (
        <button
          aria-selected={view === value}
          className={`h-8 border-b-2 px-3 text-xs font-semibold ${
            view === value ? "border-primary text-foreground" : "border-transparent text-muted hover:text-foreground"
          }`}
          key={value}
          onClick={() => onChange(value)}
          role="tab"
          type="button"
        >
          {label}
        </button>
      ))}
    </div>
  );
}

const WIP_DISMISSED_KEY = "iskworks.piPlanner.wipNoteDismissed";

function wipDismissed(): boolean {
  try {
    return window.localStorage.getItem(WIP_DISMISSED_KEY) === "1";
  } catch {
    return false;
  }
}

/** A quiet note that the planner is still being tuned; dismissed per browser. */
function WorkInProgressNote() {
  const [dismissed, setDismissed] = useState(wipDismissed);
  if (dismissed) {
    return null;
  }
  const dismiss = () => {
    setDismissed(true);
    try {
      window.localStorage.setItem(WIP_DISMISSED_KEY, "1");
    } catch {
      // Storage unavailable: hidden for this visit only.
    }
  };
  return (
    <div
      aria-label="Work in progress"
      className="mb-3 flex items-center gap-2 rounded-md border border-border bg-background/35 px-3 py-1.5 text-xs text-muted"
      role="note"
    >
      <Construction aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-warning" />
      <span className="min-w-0 flex-1">
        The PI Planner is a work in progress: yields, rankings and colony templates are still being tuned, so check
        them in game before you commit to a setup.
      </span>
      <button
        aria-label="Dismiss"
        className="rounded-sm p-0.5 text-muted hover:text-foreground"
        onClick={dismiss}
        type="button"
      >
        <X aria-hidden="true" className="h-3.5 w-3.5" />
      </button>
    </div>
  );
}
