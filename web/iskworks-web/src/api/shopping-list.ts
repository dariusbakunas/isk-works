import { json, request } from "./industry/request";
import type { MarketScope } from "./industry/market";
import type { MaterialCategory } from "./inventory-analytics";

export type ShoppingEntryKind = "build" | "invention" | "fit" | "items";

/** One thing on the list. Loose items share a single `items` entry. */
export interface ShoppingEntry {
  id: string;
  kind: ShoppingEntryKind;
  label: string;
  /** Attempts or ships; 1 for a Build and for loose items. */
  quantity: number;
  buildId: string | null;
  fitId: string | null;
  addedAt: string;
  shortItems: number;
  /** Why it isn't counted, ready to show. */
  problem: string | null;
}

export interface ShoppingEpic {
  orderId: string;
  displayName: string;
  shortItems: number;
}

/** Who needs an item: an entry or an Epic. */
export interface ShoppingItemSource {
  entryId: string | null;
  orderId: string | null;
  label: string;
  needed: number;
  fromStock: number;
  /** A component meant to be built that has no Build yet. */
  noBuildYet: boolean;
}

/** An open personal buy order. */
export interface ShoppingOrder {
  orderId: number;
  characterName: string;
  locationName: string | null;
  price: string;
  volumeRemain: number;
}

/** A market buy that isn't in Inventory yet. */
export interface ShoppingPurchase {
  observationId: string;
  characterName: string;
  quantity: number;
  unitPrice: string;
  transactedAt: string;
}

/** `needed = fromStock + bought + onOrder + toBuy`. */
export interface ShoppingItem {
  typeId: number;
  name: string;
  category: MaterialCategory;
  needed: number;
  fromStock: number;
  bought: number;
  onOrder: number;
  toBuy: number;
  unitVolumeM3: string | null;
  /** For `toBuy` units; `null` when nothing is for sale. */
  estimatedCost: string | null;
  /** Too few for sale: the cost covers only those. */
  partialEstimate: boolean;
  /** One step above the best competing buy order; `null` when there is none,
   * an own order leads, or the market is a whole region. */
  suggestedBuyPrice: string | null;
  ownOrderLeads: boolean;
  /** All of them, so their units can add up to more than `onOrder`. */
  orders: ShoppingOrder[];
  /** Newest first; their units can add up to more than `bought`. */
  purchases: ShoppingPurchase[];
  sources: ShoppingItemSource[];
}

export interface ShoppingList {
  market: { regionId: number; locationId?: number | null; name: string | null };
  includeEpics: boolean;
  entries: ShoppingEntry[];
  epics: ShoppingEpic[];
  /** Items still to buy first. */
  items: ShoppingItem[];
  totals: {
    itemsToBuy: number;
    estimatedCost: string;
    volumeM3: string;
    unpricedCount: number;
    /** An entry has a problem, so its needs are missing. */
    incomplete: boolean;
  };
  synced: {
    /** When the character that synced longest ago did so. */
    orders: string | null;
    transactions: string | null;
    /** Characters that never granted access to their orders. */
    ordersNotAllowed: string[];
  };
}

export interface ShoppingLine {
  typeId: number;
  quantity: number;
}

const PATH = "/api/shopping-list";

export function getShoppingList(signal?: AbortSignal): Promise<ShoppingList> {
  return request(PATH, { signal });
}

/** The Builds on the list, without working out what they need. */
export async function listedBuildIds(signal?: AbortSignal): Promise<string[]> {
  return (await request<{ buildIds: string[] }>(`${PATH}/builds`, { signal })).buildIds;
}

function addEntry(body: object): Promise<{ entryId: string }> {
  return request(`${PATH}/entries`, json("POST", body));
}

export function addShoppingBuild(buildId: string) {
  return addEntry({ kind: "build", buildId });
}

export function addShoppingFit(fitId: string, quantity: number) {
  return addEntry({ kind: "fit", fitId, quantity });
}

/** `lines` are what one attempt needs. */
export function addShoppingInvention(entry: { label: string; attempts: number; lines: ShoppingLine[] }) {
  return addEntry({ kind: "invention", ...entry });
}

/** Adds to the loose items' quantities. */
export function addShoppingItems(lines: ShoppingLine[]): Promise<void> {
  return request(`${PATH}/items`, json("POST", lines));
}

/** Sets a loose item's quantity; 0 removes it. */
export function setShoppingItem(typeId: number, quantity: number): Promise<void> {
  return request(`${PATH}/items/${typeId}`, json("PUT", { quantity }));
}

export function setShoppingEntryQuantity(id: string, quantity: number): Promise<void> {
  return request(`${PATH}/entries/${id}`, json("PATCH", { quantity }));
}

export function removeShoppingEntry(id: string): Promise<void> {
  return request(`${PATH}/entries/${id}`, { method: "DELETE" });
}

export function clearShoppingList(): Promise<void> {
  return request(PATH, { method: "DELETE" });
}

/** A `null` market is the workspace's default. */
export function saveShoppingSettings(settings: { market: MarketScope | null; includeEpics: boolean }): Promise<void> {
  return request(`${PATH}/settings`, json("PUT", settings));
}
