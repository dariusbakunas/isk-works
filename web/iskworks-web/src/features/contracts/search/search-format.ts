import type { ItemBlueprint, PublicContractRow, RegionCoverage, SearchSort } from "../../../api/contract-search";
import { duration } from "../contracts-format";

/** A region the picker offers, with its index state once someone searched it. */
export interface RegionOption {
  regionId: number;
  regionName: string;
  coverage: RegionCoverage | null;
}

/** Known space: wormhole (11…) and Abyssal (12…) regions have no public
 * contracts to search. */
export function isKnownSpace(regionId: number): boolean {
  return regionId < 11_000_000;
}

/** "listed just now", "listed 12 min ago", "listed 2h 5m ago". */
export function listedAgo(listedAt: string, nowMs: number): string {
  const minutes = Math.floor((nowMs - Date.parse(listedAt)) / 60_000);
  if (minutes < 1) return "listed just now";
  if (minutes < 60) return `listed ${minutes} min ago`;
  return `listed ${duration(listedAt, nowMs)} ago`;
}

const COUNT = new Intl.NumberFormat("en-US");

export function count(value: number): string {
  return COUNT.format(value);
}

/** A region's index state for the picker and the page header. */
export function indexStatus(coverage: RegionCoverage | null, nowMs: number): { text: string; tone: "muted" | "warning" } {
  if (!coverage) return { text: "not indexed yet", tone: "muted" };
  if (coverage.listedAt === null || coverage.itemsPending > 0) {
    return {
      text: coverage.itemsPending > 0 ? `indexing · ${count(coverage.itemsPending)} items pending` : "indexing",
      tone: "warning",
    };
  }
  return { text: `${listedAgo(coverage.listedAt, nowMs)} · ${count(coverage.contractCount)}`, tone: "muted" };
}

export const SORT_LABELS: Record<SearchSort, string> = {
  price: "Price",
  pricePerUnit: "Per unit",
  vsMarket: "vs market",
  issued: "Issued",
  expires: "Expires",
};

/** The sorts a contract type offers: couriers have no per unit or market
 * value, and their price sort is the reward. */
export function sortsFor(courier: boolean): SearchSort[] {
  return courier ? ["price", "issued", "expires"] : ["vsMarket", "price", "pricePerUnit", "issued", "expires"];
}

export function sortLabel(sort: SearchSort, courier: boolean): string {
  return courier && sort === "price" ? "Reward" : SORT_LABELS[sort];
}

/** Each sort runs one way (the cursor needs it). */
export function sortDirection(sort: SearchSort, courier: boolean): "asc" | "desc" {
  return sort === "issued" || (courier && sort === "price") ? "desc" : "asc";
}

/** "BPC · ME 10 · TE 20 · 5 runs", "BPO · ME 10 · TE 20". */
export function blueprintText(blueprint: ItemBlueprint): string {
  const runs = blueprint.runs === null ? "" : ` · ${count(blueprint.runs)} ${blueprint.runs === 1 ? "run" : "runs"}`;
  return `${blueprint.copy ? "BPC" : "BPO"} · ME ${blueprint.materialEfficiency} · TE ${blueprint.timeEfficiency}${runs}`;
}

/** "Abaddon", "Abaddon + 3 more", or the type ID when the SDE has no name. */
export function offeredText(row: PublicContractRow): string {
  if (!row.offered) return "Items not read yet";
  const name = row.offered.typeName ?? `Type ${row.offered.typeId}`;
  return row.offered.more ? `${name} + ${row.offered.more} more` : name;
}

/** vs market's tone: green when cheaper than 5% under, amber over +5%, red
 * over +20%. */
export function marketTone(vsMarket: string | null): "positive" | "warning" | "danger" | "neutral" | "muted" {
  if (vsMarket === null) return "muted";
  const value = Number(vsMarket);
  if (value > 0.2) return "danger";
  if (value > 0.05) return "warning";
  if (value < -0.05) return "positive";
  return "neutral";
}

/** "50 results", "50+ results": pages carry no total. */
export function resultCount(rows: number, more: boolean): string {
  return `${count(rows)}${more ? "+" : ""} ${rows === 1 && !more ? "result" : "results"}`;
}
