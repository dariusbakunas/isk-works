import { jsonRequest } from "./json-request";

// Mirrors `apps/iskworks-api/src/routes/contracts.rs`. Money values are
// decimal strings; never do arithmetic on them in floats.

export type ContractType = "item_exchange" | "auction" | "courier" | "loan" | "unknown";
export type ContractStatus =
  | "outstanding"
  | "in_progress"
  | "finished_issuer"
  | "finished_contractor"
  | "finished"
  | "cancelled"
  | "rejected"
  | "failed"
  | "deleted"
  | "reversed"
  | "unknown";
export type ContractAvailability = "public" | "personal" | "corporation" | "alliance" | "unknown";
export type ContractSection = "issued" | "assignedToMe" | "hauling" | "betweenMyCharacters" | "history";
/** Computed on read: an outstanding contract past its expiry, or a courier
 * past its deadline. */
export type DerivedState = "expired" | "overdue";
export type ContractRole = "issuer" | "assignee" | "acceptor";

export interface ContractCharacter {
  connectionId: string;
  eveCharacterId: number;
  characterName: string;
  corporationId: number | null;
  allianceId: number | null;
  contractsScopeMissing: boolean;
  contractsSyncedAt: string | null;
  contractsSyncError: string | null;
}

export interface WorkspaceRole {
  connectionId: string;
  eveCharacterId: number;
  role: ContractRole;
}

/** A character, corporation or alliance. Only the issuer is always a
 * character. */
export interface ContractParty {
  id: number;
  name: string | null;
  /** One of the workspace's characters. */
  mine: boolean;
}

export interface ContractLocation {
  locationId: number;
  /** `null` for a structure no character could resolve. */
  name: string | null;
  solarSystemId: number | null;
  solarSystemName: string | null;
  security: string | null;
}

export interface ItemsSummary {
  typeId: number;
  typeName: string | null;
  /** Item lines beyond the first. */
  more: number;
}

/** Offered minus asked for, at today's prices. */
export interface ContractValue {
  offered: string;
  asked: string;
  value: string;
  unpricedTypes: number;
  unvaluedBlueprints: number;
  asksForItems: boolean;
}

export interface SaleFigures {
  costBasis: string | null;
  margin: string | null;
  marginAtBuyout: string | null;
  /** Price over value, minus one. */
  vsValue: string | null;
  /** Asks for items in return: value but no margin. */
  swap: boolean;
}

export interface CourierFigures {
  jumps: number | null;
  rewardPerJump: string | null;
  rewardPerM3: string | null;
  viaLowSec: boolean | null;
  minSecurity: string | null;
  collateral: string | null;
  deadline: string | null;
}

export interface ContractRow {
  contractId: number;
  contractType: ContractType;
  status: ContractStatus;
  availability: ContractAvailability;
  forCorporation: boolean;
  title: string | null;
  section: ContractSection;
  derived: DerivedState | null;
  roles: WorkspaceRole[];
  issuer: ContractParty;
  issuerCorporation: ContractParty;
  assignee: ContractParty | null;
  acceptor: ContractParty | null;
  dateIssued: string;
  dateExpired: string;
  dateAccepted: string | null;
  dateCompleted: string | null;
  /** History's "Ended": the completion date, else when a sync saw the
   * status change. */
  endedAt: string | null;
  startLocation: ContractLocation | null;
  endLocation: ContractLocation | null;
  price: string | null;
  buyout: string | null;
  reward: string | null;
  collateral: string | null;
  volume: string | null;
  topBid: string | null;
  bidCount: number;
  /** The items aren't stored yet. */
  itemsPending: boolean;
  itemsSummary: ItemsSummary | null;
  value: ContractValue | null;
  sale: SaleFigures | null;
  courier: CourierFigures | null;
}

export interface SectionTotal {
  section: ContractSection;
  count: number;
  total: string;
  /** The part of `total` from expired contracts. */
  expired: string;
}

export interface MonthTotal {
  year: number;
  month: number;
  count: number;
  finishedTotal: string;
}

export interface ContractsSummary {
  listedCount: number;
  listedValue: string;
  expiredCount: number;
  expiredItemValue: string;
  assignedToMe: number;
  haulingCount: number;
  collateralAtRisk: string;
  nextDeadline: string | null;
  overdueCount: number;
}

export interface ContractsOverview {
  generatedAt: string;
  characters: ContractCharacter[];
  priceScope: { regionId: number; locationId: number | null };
  stargatesMissing: boolean;
  summary: ContractsSummary;
  sections: SectionTotal[];
  historyMonths: MonthTotal[];
  rows: ContractRow[];
}

export interface ContractItemLine {
  recordId: number;
  typeId: number;
  typeName: string | null;
  quantity: number;
  /** `false`: the issuer asks for this item in return. */
  isIncluded: boolean;
  blueprintCopy: boolean;
  /** Blueprints aren't valued. */
  blueprint: boolean;
  unitPrice: string | null;
  lineValue: string | null;
  unitCost: string | null;
  lineCost: string | null;
}

export interface ContractBidLine {
  bidId: number;
  bidder: ContractParty;
  amount: string;
  dateBid: string;
}

export interface RouteSystem {
  solarSystemId: number;
  name: string | null;
  security: string | null;
}

export interface ContractDetail extends ContractRow {
  items: ContractItemLine[];
  bids: ContractBidLine[];
  /** A courier's shortest route, both ends included. */
  route: RouteSystem[] | null;
}

export type CharacterSyncOutcome = "succeeded" | "failed" | "skipped";

export interface ContractsRefreshOutcome {
  connectionId: string;
  characterName: string;
  outcome: CharacterSyncOutcome;
}

const request = jsonRequest({
  unavailable: "ISK Works API is unavailable.",
  failed: "Contracts request failed.",
});

export function getContracts(signal?: AbortSignal): Promise<ContractsOverview> {
  return request("/api/contracts", { signal });
}

export function getContract(contractId: number, signal?: AbortSignal): Promise<ContractDetail> {
  return request(`/api/contracts/${contractId}`, { signal });
}

/** Syncs every character's due sources; contracts synced within their
 * 15-minute cache window are skipped. */
export function refreshContracts(): Promise<ContractsRefreshOutcome[]> {
  return request("/api/contracts/refresh", { method: "POST" });
}
