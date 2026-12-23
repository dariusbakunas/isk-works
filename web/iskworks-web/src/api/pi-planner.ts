import type { MarketScope } from "./industry/market";
import { requestJson } from "./workspace";

/**
 * Mirrors `apps/iskworks-api/src/routes/pi_planner.rs`. Densities, rates and
 * money are decimal strings. A static data import without PI Planner data
 * fails with `409 sde_missing_planner_data`.
 */
export type SecurityBand = "high" | "low" | "null" | "wormhole";
export type YieldSource = "headValue" | "scanned" | "default";

export const SDE_MISSING_PLANNER_DATA = "sde_missing_planner_data";
/** The reset and haul intervals the planner offers, in days. */
export const INTERVAL_DAYS = [1, 2, 3, 4, 7, 14] as const;
export const MAX_RADIUS = 5;

export interface PlannerSystem {
  solarSystemId: number;
  name: string;
  securityStatus: string | null;
  regionName: string | null;
  band: SecurityBand;
  jumps: number;
}

export interface PlannerResource {
  typeId: number;
  name: string;
  densityPct: string | null;
  headValue: string | null;
  updatedAt: string | null;
  /** The density assumed while nothing is entered. */
  defaultDensityPct: string;
}

export interface PlannerPlanet {
  planetId: number;
  name: string;
  solarSystemId: number;
  jumps: number;
  typeId: number;
  /** The SDE name, e.g. `Planet (Barren)`. */
  typeName: string;
  customsRate: string | null;
  contested: boolean;
  settingsUpdatedAt: string | null;
  /** Alphabetical, as in the in-game scan list. */
  resources: PlannerResource[];
}

export interface PlannerPlanets {
  systems: PlannerSystem[];
  planets: PlannerPlanet[];
}

export interface DensityWrite {
  planetId: number;
  resourceTypeId: number;
  /** Both empty clears the reading. */
  densityPct: string | null;
  headValue: string | null;
}

export interface PlanetSettingsWrite {
  planetId: number;
  /** 0.1 = 10 %. Empty uses the scenario's default. */
  customsRate: string | null;
  contested: boolean;
}

export interface PlannerCharacterSkills {
  eveCharacterId: number;
  name: string;
  /** `null` until the character's skills have synced. */
  interplanetaryConsolidation: number | null;
  commandCenterUpgrades: number | null;
}

export interface PlannerCharacter {
  interplanetaryConsolidation: number;
  commandCenterUpgrades: number;
}

/** A P1 to P4 product. */
export interface PlannerProduct {
  typeId: number;
  name: string;
  tier: number;
}

export interface PlannerTarget {
  typeId: number;
  /** The least to make; `null` is at least one factory's output. */
  unitsPerWeek: string | null;
}

/** The most products one scenario can name. */
export const MAX_TARGETS = 10;

export interface PlannerScenario {
  homeSystemId: number;
  radius: number;
  characters: PlannerCharacter[];
  /** 0.1 = 10 %. */
  defaultCustomsRate: string;
  resetDays: number;
  haulDays: number;
  upliftAtLogin: boolean;
  buyIntermediates: boolean;
  maxColonies: number | null;
  /** Each character's colonies fall within this many solar systems. */
  maxSystemsPerCharacter: number | null;
  /** At most one character extracts a given resource on a planet; off,
   * characters may share a hotspot, each planned at its undepleted yield. */
  exclusiveHotspots: boolean;
  /** Plan unscanned resources at the security band's default density;
   * off, only entered readings are planned. */
  estimateUnscanned: boolean;
  /** What to make: only these are sold. Empty plans the best mix. */
  targets?: PlannerTarget[];
  /** Where the plan sells and buys; `null` is the workspace's default market. */
  market?: MarketScope | null;
}

/** The market a ranking or plan was priced at; no location is region-wide. */
export interface PricedMarket {
  regionId: number;
  locationId: number | null;
}

export function pricedMarketScope(market: PricedMarket): MarketScope {
  return market.locationId === null
    ? { regionId: market.regionId }
    : { regionId: market.regionId, locationId: market.locationId };
}

export interface RankedInput {
  resourceTypeId: number;
  resourceName: string;
  planetId: number;
  planetName: string;
  source: YieldSource;
  contested: boolean;
}

export interface PlannerEffort {
  loginsPerWeekByCharacter: string[];
  haulRunsPerWeek: string;
  stopsPerRun: number;
  m3PerRun: string;
}

export interface RankedProduct {
  typeId: number;
  name: string;
  tier: number;
  iskPerMonth: string;
  unitsPerHour: string;
  colonies: number;
  chains: number;
  inputs: RankedInput[];
  bought: { typeId: number; name: string }[];
  /** 0–1. */
  confidence: string;
  effort: PlannerEffort;
  /** Hauls must come this often for the skyhooks to hold the inputs,
   * sooner than the scenario's haul interval. */
  haulConstrainedDays: number | null;
}

export type OutOfReachReason =
  | { kind: "missingResource"; typeId: number; name: string }
  | { kind: "notScanned"; typeId: number; name: string }
  | { kind: "noFactoryPlanet" }
  | { kind: "needsColonies"; needed: number; available: number }
  | { kind: "overflowsSkyhook" }
  | { kind: "noRoom" }
  | { kind: "noPrice" };

export interface OutOfReachProduct {
  typeId: number;
  name: string;
  tier: number;
  reason: OutOfReachReason;
}

export interface PlannerRanking {
  market: PricedMarket;
  priceObservedAt: string | null;
  availableColonies: number;
  ranked: RankedProduct[];
  outOfReach: OutOfReachProduct[];
}

/** A planet, as every recommendation names it. */
export interface PlanetRef {
  planetId: number;
  planetName: string;
  typeId: number;
  /** The SDE name, e.g. `Planet (Barren)`. */
  typeName: string;
  systemId: number;
  systemName: string;
  jumps: number;
  contested: boolean;
}

export interface NamedType {
  typeId: number;
  name: string;
}

export interface RecommendedPlanet extends PlanetRef {
  source: YieldSource;
  /** The player's reading; both `null` when the planet isn't scanned. */
  densityPct: string | null;
  headValue: string | null;
  /** Scanned, and worse than an unscanned planet is assumed to be. */
  belowDefault: boolean;
  /** An assumption when `source` is `default`. */
  unitsPerHourPerHead: string;
  /** The other needed resources it has. */
  alsoHas: NamedType[];
}

export interface FactoryPlanet extends PlanetRef {
  /** 0.1 = 10 %. */
  customsRate: string;
}

export interface PlannerRecommendations {
  /** Every raw resource the targets need, its best planets first. */
  resources: (NamedType & { neededBy: number[]; planets: RecommendedPlanet[] })[];
  factories: { any: FactoryPlanet[]; highTech: FactoryPlanet[] };
  /** The few scans that settle the most, and what each settles. */
  scanFirst: (PlanetRef & { resources: NamedType[] })[];
  /** Targets nothing in range can make. */
  unreachable: { typeId: number; name: string; reason: OutOfReachReason }[];
}

const JSON_HEADERS = { "Content-Type": "application/json" };

export function getPlannerPlanets(systemId: number, radius: number): Promise<PlannerPlanets> {
  return requestJson<PlannerPlanets>(`/api/planetary/planner/planets?systemId=${systemId}&radius=${radius}`);
}

export function getPlannerCharacters(): Promise<PlannerCharacterSkills[]> {
  return requestJson<PlannerCharacterSkills[]>("/api/planetary/planner/characters");
}

/** Every P1 to P4 product, by tier, then name. */
export function getPlannerProducts(): Promise<PlannerProduct[]> {
  return requestJson<PlannerProduct[]>("/api/planetary/planner/products");
}

export function saveDensities(writes: DensityWrite[]): Promise<void> {
  return requestJson<void>("/api/planetary/planner/densities", {
    method: "PUT",
    headers: JSON_HEADERS,
    body: JSON.stringify(writes),
  });
}

export function savePlanetSettings(writes: PlanetSettingsWrite[]): Promise<void> {
  return requestJson<void>("/api/planetary/planner/planet-settings", {
    method: "PUT",
    headers: JSON_HEADERS,
    body: JSON.stringify(writes),
  });
}

export function rankProducts(scenario: PlannerScenario): Promise<PlannerRanking> {
  return requestJson<PlannerRanking>("/api/planetary/planner/rank", {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(scenario),
  });
}

/** The planets to use for the scenario's targets; it needs at least one. */
export function recommendPlanets(scenario: PlannerScenario): Promise<PlannerRecommendations> {
  return requestJson<PlannerRecommendations>("/api/planetary/planner/recommend", {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(scenario),
  });
}

// ---- Solve ------------------------------------------------------------------

export const SOLVE_TIMEOUT = "solve_timeout";

export interface PlanRate {
  typeId: number;
  name: string;
  tier: number;
  unitsPerHour: string;
}

export interface PlanColony {
  /** Position in `colonies`; flows refer to it. */
  index: number;
  /** Position in the scenario's characters. */
  character: number;
  planetId: number;
  planetName: string;
  systemId: number;
  systemName: string;
  jumps: number;
  role: "extraction" | "factory";
  /** What the character brings to found the colony. Missing when it could
   * not be looked up for a plan saved before it was listed. */
  commandCenter?: { typeId: number; name: string } | null;
  setup: {
    ecus: number;
    heads: number;
    launchpads: number;
    extraStorage: number;
    processors: { typeId: number; name: string; count: number }[];
  };
  extracts: PlanRate[];
  imports: PlanRate[];
  exports: PlanRate[];
  recipes: { typeId: number; name: string; tier: number; factories: string }[];
  taxPerMonth: string;
  /** 0–1. */
  cpuUsed: string;
  powerUsed: string;
  onPlanetM3: string;
  skyhookM3: string;
  /** EVE's colony template; `null` when the planet type has no launchpad. */
  template: ColonyTemplate | null;
}

export interface TemplatePin {
  kind: "launchpad" | "storage" | "factory" | "extractor";
  typeId: number;
  name: string;
  /** A factory's output or an extractor's resource. */
  product: { typeId: number; name: string } | null;
  heads: number;
  /** Offset from the hub launchpad, km; north is positive y. */
  xKm: string;
  yKm: string;
}

export interface ColonyTemplate {
  /** What the player pastes into Save from Clipboard. */
  json: string;
  pins: TemplatePin[];
  /** Pin positions, 0-based. */
  links: [number, number][];
  /** 0–1 of the command center, measured with the template's links. */
  cpuUsed: string;
  powerUsed: string;
  fits: boolean;
}

export interface PlanFlow {
  /** Colony index; `null` is the market. */
  from: number | null;
  to: number | null;
  typeId: number;
  name: string;
  tier: number;
  unitsPerHour: string;
  m3PerHour: string;
  taxPerMonth: string;
  crossCharacter: boolean;
}

/** How a picked product came out. */
export interface PlanTarget {
  typeId: number;
  name: string;
  tier: number;
  wantedPerWeek: string;
  /** The scenario named the amount; else it is one factory's output. */
  explicit: boolean;
  /** Sold to the market; what other targets use isn't counted. */
  madePerWeek: string;
  /** Its sales less its share of purchases and customs tax. */
  iskPerMonth: string;
  /** No market price: its sales count as nothing. */
  unpriced: boolean;
  outcome: "met" | "short" | "unreachable";
  /** Why it can't be made, when it is unreachable. */
  reason: OutOfReachReason | null;
}

export interface PiPlan {
  iskPerMonth: string;
  salesPerMonth: string;
  purchasesPerMonth: string;
  customsTaxPerMonth: string;
  effort: PlannerEffort;
  colonies: PlanColony[];
  flows: PlanFlow[];
  inputs: RankedInput[];
  sharedHotspots: {
    planetId: number;
    planetName: string;
    resourceTypeId: number;
    resourceName: string;
    characters: number;
  }[];
  /** Distinct solar systems per scenario character. */
  systemsByCharacter: number[];
  /** Some character visits more systems than the scenario's limit. */
  systemsOverLimit: boolean;
  /** In the scenario's order. Absent on plans saved before they were reported. */
  targets?: PlanTarget[];
}

export interface EffortCell {
  resetDays: number;
  haulDays: number;
  iskPerMonth: string;
  loginsPerWeek: string;
  /** Some target isn't met. */
  short?: boolean;
}

export interface ScanFirst {
  planetId: number;
  planetName: string;
  resourceTypeId: number;
  resourceName: string;
  source: YieldSource;
  iskPerMonth: string;
  /** Whether a target is met hangs on it. */
  decidesTarget?: boolean;
}

export interface PlannerSolution {
  /** Absent on plans saved before the planner could choose a market. */
  market?: PricedMarket;
  priceObservedAt: string | null;
  availableColonies: number;
  plan: PiPlan;
  whatIfs: {
    /** ISK/month with the first 1..=N characters. */
    perCharacter: string[];
    /** Whether each of those plans misses a target. */
    perCharacterShort?: boolean[];
    perRadius: { jumps: number; iskPerMonth: string; short?: boolean }[];
    grid: EffortCell[];
    scanFirst: ScanFirst[];
    /** ISK/month without the systems-per-character limit; null without one. */
    withoutSystemLimit: string | null;
    withoutSystemLimitShort?: boolean;
  };
}

/** Can take seconds; fails with `408 solve_timeout` past its deadline. */
export function solvePlan(scenario: PlannerScenario): Promise<PlannerSolution> {
  return requestJson<PlannerSolution>("/api/planetary/planner/solve", {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(scenario),
  });
}
