import type {
  ContractCharacter,
  ContractLocation,
  ContractParty,
  ContractRow,
  ContractSection,
  ContractStatus,
  ContractType,
} from "../../api/contracts";
import type { Tone } from "../../components/primitives";

/** The summary tiles, each also a filter. */
export type ContractTile = "sale" | "collect" | "assigned" | "hauling";
export type StatusFilter = "active" | "history" | "all";
export type TypeFilter = "all" | "item_exchange" | "auction" | "courier";

export const SECTION_ORDER: ContractSection[] = ["issued", "assignedToMe", "hauling", "betweenMyCharacters"];

export function sectionLabel(section: ContractSection): string {
  return {
    issued: "Issued by me",
    assignedToMe: "Assigned to me",
    hauling: "Hauling",
    betweenMyCharacters: "Between my characters",
    history: "History",
  }[section];
}

export function typeLabel(type: ContractType): string {
  return { item_exchange: "Item exchange", auction: "Auction", courier: "Courier", loan: "Loan", unknown: "Contract" }[type];
}

export function tileLabel(tile: ContractTile): string {
  return { sale: "For sale", collect: "Expired, to collect", assigned: "Assigned to me", hauling: "Hauling" }[tile];
}

/** What the row's status chip says: the derived state wins. */
export function statusLabel(row: ContractRow): string {
  if (row.derived === "expired") return "Expired";
  if (row.derived === "overdue") return "Overdue";
  return statusName(row.status);
}

export function statusName(status: ContractStatus): string {
  return {
    outstanding: "Outstanding",
    in_progress: "In progress",
    finished_issuer: "Finished",
    finished_contractor: "Finished",
    finished: "Finished",
    cancelled: "Cancelled",
    rejected: "Rejected",
    failed: "Failed",
    deleted: "Deleted",
    reversed: "Reversed",
    unknown: "Unknown",
  }[status];
}

export function statusTone(row: ContractRow): Tone {
  if (row.derived === "expired") return "warning";
  if (row.derived === "overdue") return "danger";
  if (row.status === "in_progress") return "primary";
  if (isFinished(row.status)) return "positive";
  return "muted";
}

export function isFinished(status: ContractStatus): boolean {
  return status === "finished" || status === "finished_issuer" || status === "finished_contractor";
}

export function isIssuedByMe(row: ContractRow): boolean {
  return row.roles.some((role) => role.role === "issuer");
}

const LISTING_TYPES: ContractType[] = ["item_exchange", "auction"];

/** The same rows `contracts_summary` counts, per tile. */
export function matchesTile(row: ContractRow, tile: ContractTile | null): boolean {
  const listing = LISTING_TYPES.includes(row.contractType) && isIssuedByMe(row) && row.status === "outstanding";
  switch (tile) {
    case "sale":
      return listing && row.section === "issued" && row.derived === null;
    case "collect":
      return listing && (row.section === "issued" || row.section === "betweenMyCharacters") && row.derived === "expired";
    case "assigned":
      return row.section === "assignedToMe" && row.derived === null;
    case "hauling":
      return row.section === "hauling";
    case null:
      return true;
  }
}

/** Expired, overdue, or waiting for me to accept. */
export function needsAttention(row: ContractRow): boolean {
  if (row.section === "history") return false;
  return row.derived !== null || (row.section === "assignedToMe" && row.status === "outstanding");
}

export function matchesStatus(row: ContractRow, status: StatusFilter): boolean {
  // Expired issued contracts still hold items to collect, so they stay Active.
  if (status === "all") return true;
  return status === "history" ? row.section === "history" : row.section !== "history";
}

/** A character is part of a contract as issuer or acceptor, or as its
 * assignee while it waits for them. A contract assigned to the alliance
 * doesn't belong to every character in it once one of mine issued it. */
export function involvesCharacter(row: ContractRow, connectionId: string): boolean {
  return row.roles.some(
    (role) => role.connectionId === connectionId && (role.role !== "assignee" || row.section === "assignedToMe" || !isIssuedByMe(row)),
  );
}

/** The workspace character the row is about, for the Character column. */
export function rowCharacter(row: ContractRow, characters: ContractCharacter[]): ContractCharacter | null {
  const order = row.section === "hauling" ? ["acceptor", "issuer"] : row.section === "assignedToMe" ? ["assignee", "acceptor", "issuer"] : ["issuer", "acceptor", "assignee"];
  for (const kind of order) {
    const role = row.roles.find((candidate) => candidate.role === kind);
    const character = role ? characters.find((candidate) => candidate.connectionId === role.connectionId) : undefined;
    if (character) return character;
  }
  return null;
}

/** Who's on the other side: the acceptor or assignee of what I issued,
 * else the issuer. */
export function counterparty(row: ContractRow): ContractParty | null {
  if (isIssuedByMe(row) && row.section !== "hauling" && row.section !== "assignedToMe") return row.acceptor ?? row.assignee;
  return row.issuer;
}

export function partyName(party: ContractParty): string {
  return party.name ?? `#${party.id}`;
}

export function itemsSummaryText(row: ContractRow): string {
  if (row.contractType === "courier") return row.volume ? `${formatVolume(row.volume)} m³ cargo` : "Courier";
  if (row.itemsPending) return "Loading items…";
  const summary = row.itemsSummary;
  if (!summary) return "No items";
  const name = summary.typeName ?? `Type ${summary.typeId}`;
  return summary.more > 0 ? `${name} + ${summary.more} more` : name;
}

export function formatVolume(volume: string): string {
  const amount = Number(volume);
  return amount.toLocaleString("en-US", { maximumFractionDigits: amount < 10 ? 2 : 0 });
}

export function locationName(location: ContractLocation): string {
  return location.name ?? `Structure #${location.locationId}`;
}

/** EVE rounds security status to one decimal, and 0.0-0.05 reads 0.1 in
 * game only above zero; show the rounded value. */
export function securityLabel(security: string | null): string | null {
  if (security === null) return null;
  const value = Number(security);
  return (value > 0 && value < 0.05 ? 0.1 : Math.round(value * 10) / 10).toFixed(1);
}

export function securityTone(security: string | null): "high" | "low" | "null" | null {
  if (security === null) return null;
  const value = Number(security);
  return value >= 0.45 ? "high" : value > 0 ? "low" : "null";
}

/** "3d 4h", "5h 12m" or "40m" between now and `iso`, ignoring the sign;
 * `short` drops the second unit. */
export function duration(iso: string, nowMs: number, short = false): string {
  const minutes = Math.max(0, Math.round(Math.abs(Date.parse(iso) - nowMs) / 60_000));
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days) return short || hours % 24 === 0 ? `${days}d` : `${days}d ${hours % 24}h`;
  if (hours) return short || minutes % 60 === 0 ? `${hours}h` : `${hours}h ${minutes % 60}m`;
  return `${minutes}m`;
}

/** The deadline that matters now: a courier's completion deadline once
 * accepted, else when the contract expires. */
export function dueAt(row: ContractRow): string {
  return row.courier?.deadline ?? row.dateExpired;
}

const UTC_MONTH = new Intl.DateTimeFormat("en-GB", { timeZone: "UTC", month: "long", year: "numeric" });
const UTC_SHORT = new Intl.DateTimeFormat("en-GB", { timeZone: "UTC", day: "numeric", month: "short" });
const UTC_FULL = new Intl.DateTimeFormat("en-GB", {
  timeZone: "UTC",
  day: "numeric",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

export function monthLabel(year: number, month: number): string {
  return UTC_MONTH.format(Date.UTC(year, month - 1, 1));
}

export function monthKey(iso: string): { year: number; month: number } {
  const date = new Date(iso);
  return { year: date.getUTCFullYear(), month: date.getUTCMonth() + 1 };
}

export function shortDate(iso: string): string {
  return UTC_SHORT.format(Date.parse(iso));
}

export function eveTime(iso: string): string {
  return `${UTC_FULL.format(Date.parse(iso))} EVE time`;
}

/** A signed percentage from a fraction: "+4.2%", "−5.3%". */
export function signedPercent(fraction: string | null): string {
  if (fraction === null) return "—";
  const percent = Number(fraction) * 100;
  const sign = percent > 0 ? "+" : percent < 0 ? "−" : "";
  return `${sign}${Math.abs(percent).toFixed(1)}%`;
}

export function isNegative(value: string | null): boolean {
  return value !== null && value.trim().startsWith("-");
}

export function isPositive(value: string | null): boolean {
  return value !== null && Number(value) > 0;
}

export function searchMatches(row: ContractRow, needle: string): boolean {
  const query = needle.trim().toLowerCase();
  if (!query) return true;
  return [itemsSummaryText(row), row.title ?? "", row.itemsSummary?.typeName ?? ""].some((text) => text.toLowerCase().includes(query));
}
