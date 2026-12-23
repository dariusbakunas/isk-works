// Pure rules for the PI Planner page: planet and resource labels, reading
// age, and the scenario's URL / localStorage round trip.

import {
  INTERVAL_DAYS,
  MAX_RADIUS,
  MAX_TARGETS,
  type PlannerCharacter,
  type PlannerResource,
  type PlannerScenario,
  type PlannerTarget,
} from "../../../../api/pi-planner";
import type { MarketScope } from "../../../../api/industry";
import type { SavedPlanScenario } from "../../../../api/pi-plans";

const DAY_MS = 86_400_000;
/** Hotspots move and deplete: older readings are flagged. */
export const STALE_AFTER_DAYS = 30;
export const MAX_SKILL_LEVEL = 5;

/** `Planet (Barren)` -> `barren`, the key of `PLANET_TYPES`. */
export function planetTypeKey(typeName: string): string {
  const match = /\(([^)]+)\)/.exec(typeName);
  return (match ? match[1] : typeName).trim().toLowerCase();
}

/** Two-letter resource code for narrow cells: `Base Metals` -> `BM`. */
export function resourceCode(name: string): string {
  const words = name.split(/[\s-]+/).filter(Boolean);
  const code = words.length > 1 ? words.map((word) => word[0]).join("") : name.slice(0, 2);
  return code.slice(0, 2).toUpperCase();
}

export function isStaleReading(updatedAt: string | null, nowMs: number): boolean {
  if (updatedAt === null) return false;
  return nowMs - new Date(updatedAt).getTime() > STALE_AFTER_DAYS * DAY_MS;
}

export function readingAgeDays(updatedAt: string, nowMs: number): number {
  return Math.max(0, Math.floor((nowMs - new Date(updatedAt).getTime()) / DAY_MS));
}

/** Filled segments of the 10-segment density bar. */
export function densitySegments(pct: number | null): number {
  if (pct === null || !Number.isFinite(pct)) return 0;
  return Math.max(0, Math.min(10, Math.round(pct / 10)));
}

/** A reading counts as scanned with either a density or a head value. */
export function isScanned(resource: PlannerResource): boolean {
  return resource.densityPct !== null || resource.headValue !== null;
}

/** Digits and at most one decimal point, three integer digits. */
export function cleanDensityInput(text: string): string {
  const [whole = "", ...rest] = text.replace(/[^\d.]/g, "").split(".");
  const fraction = rest.join("").slice(0, 2);
  return rest.length > 0 ? `${whole.slice(0, 3)}.${fraction}` : whole.slice(0, 3);
}

export function isValidDensity(text: string): boolean {
  if (text === "") return true;
  const value = Number(text);
  return Number.isFinite(value) && value >= 0 && value <= 100;
}

/** `"0.1"` -> `"10"`. */
export function ratePercent(rate: string): string {
  return String(Math.round(Number(rate) * 10_000) / 100);
}

/** `"10"` -> `"0.1"`, `null` when not a 0–100 number. */
export function percentRate(text: string): string | null {
  if (text.trim() === "") return null;
  const value = Number(text);
  if (!Number.isFinite(value) || value < 0 || value > 100) return null;
  return String(Math.round(value * 100) / 10_000);
}

/** A scenario character: skill levels plus a label for the page. */
/** `eveCharacterId` is set when the character was prefilled from a connected one. */
export type ScenarioCharacter = PlannerCharacter & { name: string; eveCharacterId?: number };

export function colonies(character: PlannerCharacter): number {
  return 1 + Math.min(MAX_SKILL_LEVEL, character.interplanetaryConsolidation);
}

export function clampLevel(level: number): number {
  if (!Number.isFinite(level)) return 0;
  return Math.max(0, Math.min(MAX_SKILL_LEVEL, Math.round(level)));
}

// ---- Scenario persistence ---------------------------------------------------

/** The scenario minus its characters, which live in localStorage, and its picks. */
export type ScenarioSettings = Omit<PlannerScenario, "homeSystemId" | "characters" | "market" | "targets"> & {
  homeSystemId: number | null;
  /** `null`: the workspace's default market. */
  market: MarketScope | null;
};

export const DEFAULT_SETTINGS: ScenarioSettings = {
  homeSystemId: null,
  radius: 1,
  defaultCustomsRate: "0.1",
  resetDays: 3,
  haulDays: 3,
  upliftAtLogin: true,
  buyIntermediates: false,
  maxColonies: null,
  maxSystemsPerCharacter: null,
  exclusiveHotspots: false,
  estimateUnscanned: false,
  market: null,
};

export const DEFAULT_CHARACTERS: ScenarioCharacter[] = [
  { name: "Character 1", interplanetaryConsolidation: 4, commandCenterUpgrades: 4 },
];

function interval(value: string | null, fallback: number): number {
  const days = Number(value);
  return (INTERVAL_DAYS as readonly number[]).includes(days) ? days : fallback;
}

/** `region` or `region:location`. */
function marketFromQuery(value: string | null): MarketScope | null {
  if (value === null) return null;
  const [region, location, ...rest] = value.split(":");
  const regionId = Number(region);
  if (rest.length > 0 || !Number.isInteger(regionId) || regionId <= 0) return null;
  if (location === undefined) return { regionId };
  const locationId = Number(location);
  return Number.isInteger(locationId) && locationId > 0 ? { regionId, locationId } : null;
}

function marketToQuery(market: MarketScope | null): string | null {
  if (market === null) return null;
  return market.locationId === undefined ? String(market.regionId) : `${market.regionId}:${market.locationId}`;
}

export function settingsFromQuery(params: URLSearchParams): ScenarioSettings {
  const system = Number(params.get("system"));
  const radius = Number(params.get("radius") ?? DEFAULT_SETTINGS.radius);
  const tax = params.get("tax");
  const max = Number(params.get("max"));
  const systems = Number(params.get("sys"));
  return {
    homeSystemId: Number.isInteger(system) && system > 0 ? system : null,
    radius: Number.isInteger(radius) && radius >= 0 && radius <= MAX_RADIUS ? radius : DEFAULT_SETTINGS.radius,
    defaultCustomsRate: tax !== null && percentRate(tax) !== null ? (percentRate(tax) as string) : DEFAULT_SETTINGS.defaultCustomsRate,
    resetDays: interval(params.get("reset"), DEFAULT_SETTINGS.resetDays),
    haulDays: interval(params.get("haul"), DEFAULT_SETTINGS.haulDays),
    upliftAtLogin: params.get("uplift") !== "0",
    buyIntermediates: params.get("buy") === "1",
    maxColonies: Number.isInteger(max) && max > 0 ? max : null,
    maxSystemsPerCharacter: Number.isInteger(systems) && systems > 0 ? systems : null,
    exclusiveHotspots: params.get("solo") === "1",
    estimateUnscanned: params.get("estimate") === "1",
    market: marketFromQuery(params.get("market")),
  };
}

/** Writes only what differs from the defaults, so a fresh page has a bare URL. */
export function settingsToQuery(settings: ScenarioSettings, params: URLSearchParams): URLSearchParams {
  const next = new URLSearchParams(params);
  const put = (key: string, value: string | null) => (value === null ? next.delete(key) : next.set(key, value));
  put("system", settings.homeSystemId === null ? null : String(settings.homeSystemId));
  put("radius", settings.radius === DEFAULT_SETTINGS.radius ? null : String(settings.radius));
  put(
    "tax",
    settings.defaultCustomsRate === DEFAULT_SETTINGS.defaultCustomsRate ? null : ratePercent(settings.defaultCustomsRate),
  );
  put("reset", settings.resetDays === DEFAULT_SETTINGS.resetDays ? null : String(settings.resetDays));
  put("haul", settings.haulDays === DEFAULT_SETTINGS.haulDays ? null : String(settings.haulDays));
  put("uplift", settings.upliftAtLogin ? null : "0");
  put("buy", settings.buyIntermediates ? "1" : null);
  put("max", settings.maxColonies === null ? null : String(settings.maxColonies));
  put("sys", settings.maxSystemsPerCharacter === null ? null : String(settings.maxSystemsPerCharacter));
  put("solo", settings.exclusiveHotspots ? "1" : null);
  put("estimate", settings.estimateUnscanned ? "1" : null);
  put("market", marketToQuery(settings.market));
  return next;
}

const SETTINGS_KEY = "iskworks.piPlanner.settings";
/** The query keys `settingsToQuery` writes. */
const SETTING_PARAMS = ["system", "radius", "tax", "reset", "haul", "uplift", "buy", "max", "sys", "solo", "estimate", "market"];

/**
 * The scenario to show: the URL's when it carries any setting (a shared link
 * or a loaded saved plan), else the one last used in this browser.
 */
export function loadSettings(params: URLSearchParams): ScenarioSettings {
  if (SETTING_PARAMS.some((key) => params.has(key))) return settingsFromQuery(params);
  try {
    return settingsFromQuery(new URLSearchParams(window.localStorage.getItem(SETTINGS_KEY) ?? ""));
  } catch {
    return DEFAULT_SETTINGS;
  }
}

/** Remembers the scenario, in the URL's own form so both read the same way. */
export function storeSettings(settings: ScenarioSettings): void {
  try {
    window.localStorage.setItem(SETTINGS_KEY, settingsToQuery(settings, new URLSearchParams()).toString());
  } catch {
    // Private windows and blocked storage: the scenario just isn't remembered.
  }
}

// ---- Picked products --------------------------------------------------------

/** A product to make. */
export interface ProductPick {
  typeId: number;
  /** The least to make a week; `null` is any amount. */
  perWeek: string | null;
}

/** A whole number above 0, without leading zeros, or `null`. */
export function cleanAmount(text: string): string | null {
  return /^\d{1,8}$/.test(text) && Number(text) > 0 ? String(Number(text)) : null;
}

/** `<typeId>[:<perWeek>],…`; junk is dropped. */
function parsePicks(text: string): ProductPick[] {
  const picks = new Map<number, ProductPick>();
  for (const entry of text.split(",")) {
    const [id, amount = ""] = entry.split(":");
    const typeId = Number(id);
    if (!Number.isInteger(typeId) || typeId <= 0 || picks.has(typeId)) continue;
    picks.set(typeId, { typeId, perWeek: cleanAmount(amount) });
  }
  return [...picks.values()].slice(0, MAX_TARGETS);
}

function formatPicks(picks: ProductPick[]): string {
  return picks.map((pick) => (pick.perWeek === null ? `${pick.typeId}` : `${pick.typeId}:${pick.perWeek}`)).join(",");
}

export function picksToQuery(picks: ProductPick[], params: URLSearchParams): URLSearchParams {
  const next = new URLSearchParams(params);
  // How links named their one product before there could be several.
  next.delete("plan");
  if (picks.length === 0) next.delete("make");
  else next.set("make", formatPicks(picks));
  return next;
}

const PICKS_KEY = "iskworks.piPlanner.picks";

/**
 * The products to plan for: the URL's when it names any or carries a
 * scenario (one without picks is the best mix), else the last ones used here.
 */
export function loadPicks(params: URLSearchParams): ProductPick[] {
  const named = params.get("make") ?? params.get("plan");
  if (named !== null) return parsePicks(named);
  if (SETTING_PARAMS.some((key) => params.has(key))) return [];
  try {
    return parsePicks(window.localStorage.getItem(PICKS_KEY) ?? "");
  } catch {
    return [];
  }
}

export function storePicks(picks: ProductPick[]): void {
  try {
    window.localStorage.setItem(PICKS_KEY, formatPicks(picks));
  } catch {
    // Private windows and blocked storage: the picks just aren't remembered.
  }
}

export function targetsFromPicks(picks: ProductPick[]): PlannerTarget[] {
  return picks.map(({ typeId, perWeek }) => ({ typeId, unitsPerWeek: perWeek }));
}

/** A saved plan's picks; plans saved before there could be several name one. */
export function picksFromSnapshot({
  targets,
  targetTypeId,
}: Pick<SavedPlanScenario, "targets" | "targetTypeId">): ProductPick[] {
  if (targets?.length) return targets.map(({ typeId, unitsPerWeek }) => ({ typeId, perWeek: unitsPerWeek }));
  return targetTypeId ? [{ typeId: targetTypeId, perWeek: null }] : [];
}

/** `Robotics, Coolant and Water`. */
export function joinNames(names: string[]): string {
  return names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** `1 jump`, `2 jumps`. */
export function jumpCount(jumps: number): string {
  return `${jumps} ${jumps === 1 ? "jump" : "jumps"}`;
}

const CHARACTERS_KEY = "iskworks.piPlanner.characters";

export function loadCharacters(): ScenarioCharacter[] {
  try {
    const raw = window.localStorage.getItem(CHARACTERS_KEY);
    if (!raw) return DEFAULT_CHARACTERS;
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed) || parsed.length === 0) return DEFAULT_CHARACTERS;
    return parsed.map((entry, index) => {
      const character: ScenarioCharacter = {
        name: typeof entry?.name === "string" && entry.name ? entry.name : `Character ${index + 1}`,
        interplanetaryConsolidation: clampLevel(Number(entry?.interplanetaryConsolidation)),
        commandCenterUpgrades: clampLevel(Number(entry?.commandCenterUpgrades)),
      };
      const eveCharacterId = Number(entry?.eveCharacterId);
      if (Number.isInteger(eveCharacterId) && eveCharacterId > 0) character.eveCharacterId = eveCharacterId;
      return character;
    });
  } catch {
    return DEFAULT_CHARACTERS;
  }
}

export function storeCharacters(characters: ScenarioCharacter[]): void {
  try {
    window.localStorage.setItem(CHARACTERS_KEY, JSON.stringify(characters));
  } catch {
    // Private windows and blocked storage: the list just isn't remembered.
  }
}

/** A saved plan's scenario, back as planner settings and characters. */
export function scenarioFromSnapshot(snapshot: SavedPlanScenario): {
  settings: ScenarioSettings;
  characters: ScenarioCharacter[];
} {
  const {
    characters,
    characterNames,
    eveCharacterIds,
    targets: _targets,
    targetTypeId: _target,
    ...settings
  } = snapshot;
  return {
    settings: { ...DEFAULT_SETTINGS, ...settings, market: settings.market ?? null },
    characters: characters.map((character, index) => {
      const restored: ScenarioCharacter = {
        name: characterNames[index] ?? `Character ${index + 1}`,
        interplanetaryConsolidation: clampLevel(character.interplanetaryConsolidation),
        commandCenterUpgrades: clampLevel(character.commandCenterUpgrades),
      };
      const eveCharacterId = eveCharacterIds?.[index];
      if (eveCharacterId) restored.eveCharacterId = eveCharacterId;
      return restored;
    }),
  };
}

/** Same names and skills, in the same order. */
export function sameCharacters(a: ScenarioCharacter[], b: ScenarioCharacter[]): boolean {
  const key = (list: ScenarioCharacter[]) =>
    JSON.stringify(list.map((c) => [c.name, c.interplanetaryConsolidation, c.commandCenterUpgrades]));
  return key(a) === key(b);
}
