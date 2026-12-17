import type { ContractLocation, ContractParty, ContractType } from "./contracts";
import { jsonRequest } from "./json-request";

// Mirrors `apps/iskworks-api/src/routes/contracts/search.rs`: other players'
// public contracts, copied per searched region by the worker. Money values
// and ratios are decimal strings; never do arithmetic on them in floats.

export type SearchContractType = "item_exchange" | "auction" | "courier";
export type TypeMatch = "exact" | "contains";
export type BlueprintKind = "bpc" | "bpo" | "any";
/** One direction each, because the keyset cursor needs it: price, per unit
 * and vs market cheapest first, issued newest first, expires soonest first,
 * a courier's reward highest first. */
export type SearchSort = "price" | "pricePerUnit" | "vsMarket" | "issued" | "expires";

export interface ContractSearchQuery {
  regionIds: number[];
  contractType: SearchContractType;
  typeIds: number[];
  groupIds: number[];
  categoryIds: number[];
  marketGroupIds: number[];
  match: TypeMatch;
  blueprint: BlueprintKind | null;
  minMe: number | null;
  minTe: number | null;
  minRuns: number | null;
  /** ISK as a decimal string. */
  minPrice: string | null;
  maxPrice: string | null;
  excludeWanted: boolean;
  locationId: number | null;
  nearSystemId: number | null;
  maxJumps: number | null;
  /** `null` lets the API pick: per unit for an exact single-type search,
   * vs market otherwise, reward for couriers. */
  sort: SearchSort | null;
}

export interface ItemBlueprint {
  copy: boolean;
  materialEfficiency: number;
  timeEfficiency: number;
  /** `null` for an original. */
  runs: number | null;
}

export interface RegionCoverage {
  regionId: number;
  regionName: string | null;
  /** When the region's list was last read in full; `null` while it's first
   * indexed. */
  listedAt: string | null;
  contractCount: number;
  itemsPending: number;
}

export interface OfferedSummary {
  typeId: number;
  typeName: string | null;
  /** Only for a single-line contract. */
  quantity: number | null;
  /** Item lines beyond the first. */
  more: number;
}

export interface PublicCourier {
  endLocation: ContractLocation | null;
  /** `null` when either end can't be placed in a system. */
  routeJumps: number | null;
  reward: string | null;
  collateral: string | null;
  volume: string | null;
  rewardPerJump: string | null;
  rewardPerM3: string | null;
  daysToComplete: number | null;
}

export interface PublicContractRow {
  contractId: number;
  contractType: ContractType;
  regionId: number;
  title: string | null;
  forCorporation: boolean;
  issuer: ContractParty;
  issuerCorporation: ContractParty;
  dateIssued: string;
  dateExpired: string;
  startLocation: ContractLocation | null;
  /** Jumps from the near system; only with `nearSystemId`. */
  jumps: number | null;
  price: string | null;
  buyout: string | null;
  offered: OfferedSummary | null;
  asksForItems: boolean;
  pricePerUnit: string | null;
  /** Offered minus asked for at ESI's average prices; `null` when a
   * blueprint copy is offered or nothing is priced. */
  estimatedValue: string | null;
  /** `price / estimatedValue - 1`: negative is cheaper than the estimate. */
  vsMarket: string | null;
  offersBlueprintCopy: boolean;
  unpricedTypeIds: number[];
  /** The single offered line's blueprint attributes. */
  blueprint: ItemBlueprint | null;
  courier: PublicCourier | null;
}

export interface ContractSearchPage {
  generatedAt: string;
  sort: SearchSort;
  regions: RegionCoverage[];
  rows: PublicContractRow[];
  /** Set when the page is full; pass it back for the next one. */
  nextCursor: string | null;
}

export interface PublicContractItemLine {
  recordId: number;
  typeId: number;
  typeName: string | null;
  quantity: number;
  blueprint: ItemBlueprint | null;
  averagePrice: string | null;
  lineAverage: string | null;
  /** The workspace's lowest sell in `priceScope`. */
  lowestSell: string | null;
  lineLowestSell: string | null;
}

export interface PublicContractBid {
  bidId: number;
  amount: string;
  dateBid: string;
}

export interface PublicContractDetail extends PublicContractRow {
  /** Set once the contract is gone (taken, cancelled or expired). */
  goneAt: string | null;
  priceScope: { regionId: number; locationId: number | null };
  offeredItems: PublicContractItemLine[];
  wantedItems: PublicContractItemLine[];
  /** An auction's bids, highest first; `null` for other contracts or when
   * ESI couldn't be read. */
  bids: PublicContractBid[] | null;
}

export type TypeFilterKind = "type" | "group" | "category" | "marketGroup";

export interface TypeFilter {
  kind: TypeFilterKind;
  id: number;
  name: string;
  /** A type's group, a group's category, a market group's parent. */
  detail: string | null;
  blueprint: boolean;
}

const request = jsonRequest({
  unavailable: "ISK Works API is unavailable.",
  failed: "Contract search request failed.",
});

/** The query string `GET /api/contracts/search` takes (lists
 * comma-separated, defaults left out). */
export function contractSearchParams(query: ContractSearchQuery, cursor?: string | null): URLSearchParams {
  const params = new URLSearchParams();
  const list = (key: string, values: number[]) => {
    if (values.length) params.set(key, values.join(","));
  };
  const number = (key: string, value: number | null) => {
    if (value !== null) params.set(key, String(value));
  };
  list("region", query.regionIds);
  if (query.contractType !== "item_exchange") params.set("contractType", query.contractType);
  if (query.contractType !== "courier") {
    list("type", query.typeIds);
    list("group", query.groupIds);
    list("category", query.categoryIds);
    list("marketGroup", query.marketGroupIds);
    params.set("match", query.match);
    if (query.blueprint) {
      params.set("blueprint", query.blueprint);
      number("minMe", query.minMe);
      number("minTe", query.minTe);
      if (query.blueprint !== "bpo") number("minRuns", query.minRuns);
    }
    if (!query.excludeWanted) params.set("excludeWanted", "false");
  }
  if (query.minPrice) params.set("minPrice", query.minPrice);
  if (query.maxPrice) params.set("maxPrice", query.maxPrice);
  number("location", query.locationId);
  if (query.nearSystemId !== null) {
    params.set("nearSystem", String(query.nearSystemId));
    number("maxJumps", query.maxJumps);
  }
  if (query.sort) params.set("sort", query.sort);
  if (cursor) params.set("cursor", cursor);
  return params;
}

/** One page of results; also keeps every searched region indexed. */
export function searchContracts(
  query: ContractSearchQuery,
  cursor: string | null,
  signal?: AbortSignal,
): Promise<ContractSearchPage> {
  return request(`/api/contracts/search?${contractSearchParams(query, cursor)}`, { signal });
}

/** One contract with every item, its prices and an auction's bids; 404 once
 * it has been pruned. */
export function getPublicContract(contractId: number, signal?: AbortSignal): Promise<PublicContractDetail> {
  return request(`/api/contracts/public/${contractId}`, { signal });
}

/** Every region someone searched within the last week, with its index
 * state. */
export function getContractRegions(signal?: AbortSignal): Promise<RegionCoverage[]> {
  return request("/api/contracts/public/regions", { signal });
}

/** Types, groups, categories and market groups by name (2+ characters). */
export function searchTypeFilters(query: string, signal?: AbortSignal): Promise<TypeFilter[]> {
  return request(`/api/types/filters/search?q=${encodeURIComponent(query)}&limit=20`, { signal });
}
