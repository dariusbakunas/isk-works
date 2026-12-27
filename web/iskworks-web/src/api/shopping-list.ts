import { json, request } from "./industry/request";
import type { MarketScope } from "./industry/market";
import type { MaterialCategory } from "./inventory-analytics";

export type ShoppingEntryKind = "build" | "invention" | "fit" | "epic" | "items";

/** One thing on the list. Loose items share a single `items` entry. */
export interface ShoppingEntry {
  id: string;
  kind: ShoppingEntryKind;
  label: string;
  /** Times the Build was added, attempts or ships; 1 for Epics and items. */
  quantity: number;
  buildId: string | null;
  fitId: string | null;
  orderId: string | null;
  addedAt: string;
  /** Items it added; 0 when stock covered everything. */
  items: number;
  itemsToBuy: number;
}

/** How many of an item one entry added. */
export interface ShoppingItemSource {
  entryId: string;
  label: string;
  quantity: number;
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

export interface ShoppingItem {
  typeId: number;
  name: string;
  category: MaterialCategory;
  /** `bought + toBuy`. */
  quantity: number;
  /** What was ticked off as bought. */
  bought: number;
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
  /** For information: neither these nor `purchases` change `toBuy`. */
  orders: ShoppingOrder[];
  /** Since it was put on the list, newest first. */
  purchases: ShoppingPurchase[];
  sources: ShoppingItemSource[];
}

export interface ShoppingList {
  market: { regionId: number; locationId?: number | null; name: string | null };
  entries: ShoppingEntry[];
  /** Items still to buy first. */
  items: ShoppingItem[];
  totals: {
    itemsToBuy: number;
    estimatedCost: string;
    volumeM3: string;
    unpricedCount: number;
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

/** The Builds on the list and how many times each was added. */
export async function listedBuilds(signal?: AbortSignal): Promise<{ buildId: string; quantity: number }[]> {
  return (await request<{ builds: { buildId: string; quantity: number }[] }>(`${PATH}/builds`, { signal })).builds;
}

/** How many items it was missing; 0 when stock covers everything. */
export interface Added {
  missing: number;
}

function addEntry(body: object): Promise<Added> {
  return request(`${PATH}/entries`, json("POST", body));
}

export function addShoppingBuild(buildId: string) {
  return addEntry({ kind: "build", buildId });
}

/** Adds only what the Epic is missing and isn't listed for it yet. */
export function addShoppingEpic(orderId: string) {
  return addEntry({ kind: "epic", orderId });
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

/** Sets how many of an item to buy for an entry; 0 takes it off. */
export function setShoppingLine(entryId: string, typeId: number, quantity: number): Promise<void> {
  return request(`${PATH}/entries/${entryId}/items/${typeId}`, json("PUT", { quantity }));
}

/** Ticks off everything listed of the items, or puts it back. */
export function setShoppingBought(typeIds: number[], bought: boolean): Promise<void> {
  return request(`${PATH}/bought`, json("PUT", { typeIds, bought }));
}

export function removeShoppingEntry(id: string): Promise<void> {
  return request(`${PATH}/entries/${id}`, { method: "DELETE" });
}

export function clearShoppingList(): Promise<void> {
  return request(PATH, { method: "DELETE" });
}

/** A `null` market is the workspace's default. */
export function saveShoppingMarket(market: MarketScope | null): Promise<void> {
  return request(`${PATH}/settings`, json("PUT", { market }));
}
