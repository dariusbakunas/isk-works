import type {
  BlueprintKind,
  ContractSearchQuery,
  SearchContractType,
  SearchSort,
  TypeFilterKind,
  TypeMatch,
} from "../../../api/contract-search";

// The Search tab keeps every control in the URL, so a search can be
// bookmarked or shared. Names travel with ids only so the pickers can show
// them after a reload; they never reach the API.

export const THE_FORGE = 10_000_002;
export const MAX_JUMPS = 20;

export interface PickedFilter {
  kind: TypeFilterKind;
  id: number;
  name: string;
  /** A blueprint type, a group of blueprints, or the Blueprint category:
   * shows the blueprint row. */
  blueprint: boolean;
}

export interface Named {
  id: number;
  name: string;
}

export interface SearchState {
  regionIds: number[];
  contractType: SearchContractType;
  item: PickedFilter | null;
  match: TypeMatch;
  blueprint: BlueprintKind;
  /** Number inputs as typed; blank means no minimum. */
  minMe: string;
  minTe: string;
  minRuns: string;
  /** ISK as typed ("250m", "1.2b"). */
  minPrice: string;
  maxPrice: string;
  showSwaps: boolean;
  location: Named | null;
  near: Named | null;
  maxJumps: number;
  /** `null` is the API's default for the query. */
  sort: SearchSort | null;
}

export const DEFAULT_SEARCH: SearchState = {
  regionIds: [THE_FORGE],
  contractType: "item_exchange",
  item: null,
  match: "contains",
  blueprint: "any",
  minMe: "",
  minTe: "",
  minRuns: "",
  minPrice: "",
  maxPrice: "",
  showSwaps: false,
  location: null,
  near: null,
  maxJumps: 5,
  sort: null,
};

/** The URL keys this tab owns; anything else (the open contract) is left alone. */
export const SEARCH_KEYS = [
  "region",
  "kind",
  "item",
  "itemName",
  "itemBp",
  "match",
  "bp",
  "minMe",
  "minTe",
  "minRuns",
  "min",
  "max",
  "swaps",
  "location",
  "locationName",
  "near",
  "nearName",
  "jumps",
  "sort",
] as const;

const CONTRACT_TYPES: SearchContractType[] = ["item_exchange", "auction", "courier"];
const FILTER_KINDS: TypeFilterKind[] = ["type", "group", "category", "marketGroup"];
const BLUEPRINT_KINDS: BlueprintKind[] = ["bpc", "bpo", "any"];
const SORTS: SearchSort[] = ["price", "pricePerUnit", "vsMarket", "issued", "expires"];

function id(value: string | null): number | null {
  if (value === null || !/^\d+$/.test(value)) return null;
  const number = Number(value);
  return Number.isSafeInteger(number) && number > 0 ? number : null;
}

function digits(value: string | null): string {
  return value !== null && /^\d{1,4}$/.test(value) ? value : "";
}

function oneOf<T extends string>(value: string | null, choices: readonly T[], fallback: T): T {
  return choices.includes(value as T) ? (value as T) : fallback;
}

function named(params: URLSearchParams, key: string, nameKey: string): Named | null {
  const value = id(params.get(key));
  return value === null ? null : { id: value, name: params.get(nameKey)?.trim() || `#${value}` };
}

export function readSearchState(params: URLSearchParams): SearchState {
  const regionIds = [...new Set((params.get("region") ?? "").split(",").map(id).filter((value): value is number => value !== null))];
  const [kind, rawId] = (params.get("item") ?? "").split(":");
  const itemId = id(rawId ?? null);
  const item =
    FILTER_KINDS.includes(kind as TypeFilterKind) && itemId !== null
      ? {
          kind: kind as TypeFilterKind,
          id: itemId,
          name: params.get("itemName")?.trim() || `#${itemId}`,
          blueprint: params.get("itemBp") === "1",
        }
      : null;
  const jumps = params.has("jumps") && /^\d+$/.test(params.get("jumps")!) ? Math.min(MAX_JUMPS, Number(params.get("jumps"))) : DEFAULT_SEARCH.maxJumps;
  return {
    regionIds: regionIds.length ? regionIds : DEFAULT_SEARCH.regionIds,
    contractType: oneOf(params.get("kind"), CONTRACT_TYPES, DEFAULT_SEARCH.contractType),
    item,
    match: oneOf(params.get("match"), ["exact", "contains"], DEFAULT_SEARCH.match),
    blueprint: oneOf(params.get("bp"), BLUEPRINT_KINDS, DEFAULT_SEARCH.blueprint),
    minMe: digits(params.get("minMe")),
    minTe: digits(params.get("minTe")),
    minRuns: digits(params.get("minRuns")),
    minPrice: params.get("min") ?? "",
    maxPrice: params.get("max") ?? "",
    showSwaps: params.get("swaps") === "1",
    location: named(params, "location", "locationName"),
    near: named(params, "near", "nearName"),
    maxJumps: jumps,
    sort: params.has("sort") ? oneOf<SearchSort | "">(params.get("sort"), SORTS, "") || null : null,
  };
}

/** Only what differs from the defaults, so a plain search has a plain URL. */
export function writeSearchState(state: SearchState): URLSearchParams {
  const params = new URLSearchParams();
  const set = (key: string, value: string, fallback: string) => {
    if (value !== fallback) params.set(key, value);
  };
  set("region", state.regionIds.join(","), DEFAULT_SEARCH.regionIds.join(","));
  set("kind", state.contractType, DEFAULT_SEARCH.contractType);
  if (state.item) {
    params.set("item", `${state.item.kind}:${state.item.id}`);
    params.set("itemName", state.item.name);
    if (state.item.blueprint) params.set("itemBp", "1");
  }
  set("match", state.match, DEFAULT_SEARCH.match);
  set("bp", state.blueprint, DEFAULT_SEARCH.blueprint);
  set("minMe", state.minMe, "");
  set("minTe", state.minTe, "");
  set("minRuns", state.minRuns, "");
  set("min", state.minPrice, "");
  set("max", state.maxPrice, "");
  if (state.showSwaps) params.set("swaps", "1");
  if (state.location) {
    params.set("location", String(state.location.id));
    params.set("locationName", state.location.name);
  }
  if (state.near) {
    params.set("near", String(state.near.id));
    params.set("nearName", state.near.name);
  }
  set("jumps", String(state.maxJumps), String(DEFAULT_SEARCH.maxJumps));
  if (state.sort) params.set("sort", state.sort);
  return params;
}

const UNIT_ZEROS: Record<string, number> = { "": 0, k: 3, m: 6, b: 9 };

/**
 * ISK as people type it ("250m", "1.2b", "1,500,000") as an exact decimal
 * string. `undefined` for a blank field, `null` when it isn't an amount.
 */
export function parseIskAmount(raw: string): string | null | undefined {
  const text = raw.trim().replace(/,/g, "").toLowerCase();
  if (!text) return undefined;
  const match = /^(\d+)(?:\.(\d+))?\s*([kmb])?$/.exec(text);
  if (!match) return null;
  const [, whole, fraction = "", unit = ""] = match;
  const allDigits = whole + fraction;
  const point = whole.length + UNIT_ZEROS[unit];
  const integer = (point >= allDigits.length ? allDigits.padEnd(point, "0") : allDigits.slice(0, point)).replace(/^0+(?=\d)/, "");
  const decimals = point >= allDigits.length ? "" : allDigits.slice(point).replace(/0+$/, "");
  return decimals ? `${integer || "0"}.${decimals}` : integer || "0";
}

function minimum(value: string): number | null {
  return value === "" ? null : Number(value);
}

/** What the API is asked for: only the controls that apply to the
 * contract type and the picked filter. */
export function searchQuery(state: SearchState): ContractSearchQuery {
  const courier = state.contractType === "courier";
  const item = courier ? null : state.item;
  // "Any" with no minimum filters nothing, so it isn't sent.
  const blueprintRow =
    (item?.blueprint ?? false) &&
    (state.blueprint !== "any" || [state.minMe, state.minTe, state.minRuns].some((value) => value !== ""));
  const ids = (kind: TypeFilterKind) => (item?.kind === kind ? [item.id] : []);
  return {
    regionIds: state.regionIds,
    contractType: state.contractType,
    typeIds: ids("type"),
    groupIds: ids("group"),
    categoryIds: ids("category"),
    marketGroupIds: ids("marketGroup"),
    match: state.match,
    blueprint: blueprintRow ? state.blueprint : null,
    minMe: blueprintRow ? minimum(state.minMe) : null,
    minTe: blueprintRow ? minimum(state.minTe) : null,
    minRuns: blueprintRow && state.blueprint !== "bpo" ? minimum(state.minRuns) : null,
    minPrice: parseIskAmount(state.minPrice) ?? null,
    maxPrice: parseIskAmount(state.maxPrice) ?? null,
    excludeWanted: !state.showSwaps,
    locationId: state.location?.id ?? null,
    nearSystemId: state.near?.id ?? null,
    maxJumps: state.near ? state.maxJumps : null,
    sort: state.sort,
  };
}

/** The sort the API will use when none is picked (spec §6). */
export function defaultSort(state: SearchState): SearchSort {
  if (state.contractType === "courier") return "price";
  return state.match === "exact" && state.item?.kind === "type" ? "pricePerUnit" : "vsMarket";
}
