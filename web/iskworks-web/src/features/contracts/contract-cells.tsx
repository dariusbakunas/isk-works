import { ArrowLeftRight, ArrowRight, Gavel, Landmark, Truck, type LucideIcon } from "lucide-react";
import { Link } from "react-router";

import type { ContractCharacter, ContractLocation, ContractParty, ContractRow, ContractType } from "../../api/contracts";
import { EveCharacterPortrait } from "../../components/eve-character-portrait";
import { EveTypeImage } from "../../components/eve-type-image";
import { IskCompact } from "../../components/money";
import { Badge } from "../../components/primitives";
import { CharacterName } from "../../observability/private";
import {
  counterparty,
  duration,
  dueAt,
  eveTime,
  isIssuedByMe,
  isNegative,
  itemsSummaryText,
  locationName,
  partyName,
  securityLabel,
  securityTone,
  shortDate,
  signedPercent,
  statusLabel,
  statusTone,
  typeLabel,
} from "./contracts-format";

const dash = <span className="text-muted">—</span>;

const TYPE_ICONS: Record<ContractType, LucideIcon> = {
  item_exchange: ArrowLeftRight,
  auction: Gavel,
  courier: Truck,
  loan: Landmark,
  unknown: ArrowLeftRight,
};

export function Skeleton({ className = "w-12" }: { className?: string }) {
  return <span aria-hidden="true" className={`block h-2.5 animate-pulse rounded-[2px] bg-panel-strong ${className}`} />;
}

export function TypeIcon({ type }: { type: ContractType }) {
  const Icon = TYPE_ICONS[type];
  const tone = type === "courier" ? "border-primary/50 text-primary" : type === "auction" ? "border-batch/50 text-batch" : "border-border text-muted";
  return (
    <span className={`grid h-6 w-6 shrink-0 place-items-center rounded-[2px] border ${tone}`} title={typeLabel(type)}>
      <Icon aria-label={typeLabel(type)} className="h-3.5 w-3.5" role="img" />
    </span>
  );
}

export function PartyName({ party }: { party: ContractParty }) {
  // Our own characters are account-linked: mask them from session replay.
  return party.mine ? <CharacterName className="truncate" name={partyName(party)} /> : <span className="truncate">{partyName(party)}</span>;
}

/** A portrait only where the party is known to be a character. */
export function PartyWithPortrait({ party, character }: { party: ContractParty; character: boolean }) {
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      {character ? <EveCharacterPortrait characterId={party.id} characterName={partyName(party)} size={16} /> : null}
      <PartyName party={party} />
    </span>
  );
}

export function CharacterCell({ character }: { character: ContractCharacter | null }) {
  if (!character) return dash;
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-xs">
      <EveCharacterPortrait characterId={character.eveCharacterId} characterName={character.characterName} size={16} />
      <CharacterName className="truncate" name={character.characterName} />
    </span>
  );
}

export function ContractCell({ row }: { row: ContractRow }) {
  const summary = itemsSummaryText(row);
  const typeId = row.itemsSummary?.typeId;
  return (
    <span className="flex min-w-0 items-center gap-2">
      {typeId !== undefined && row.contractType !== "courier" ? (
        <EveTypeImage size={24} typeId={typeId} typeName={row.itemsSummary?.typeName ?? summary} />
      ) : (
        <TypeIcon type={row.contractType} />
      )}
      <span className="flex min-w-0 flex-col leading-tight">
        <span className="flex min-w-0 items-center gap-1">
          {typeId !== undefined && row.contractType !== "courier" ? <TypeIcon type={row.contractType} /> : null}
          <span className={`truncate text-xs font-semibold ${row.itemsPending ? "text-muted" : "text-foreground"}`} title={summary}>
            {summary}
          </span>
        </span>
        {row.title ? (
          <span className="truncate text-[0.625rem] text-muted" title={row.title}>
            {row.title}
          </span>
        ) : null}
      </span>
    </span>
  );
}

export function StatusCell({ row }: { row: ContractRow }) {
  return (
    <span className="flex flex-col items-start gap-0.5">
      <Badge square tone={statusTone(row)}>{statusLabel(row).toUpperCase()}</Badge>
      {row.derived === "expired" && isIssuedByMe(row) ? <span className="text-[0.625rem] text-warning">items to collect</span> : null}
    </span>
  );
}

export function PriceCell({ row }: { row: ContractRow }) {
  if (row.contractType === "courier") return row.reward ? <IskCompact className="text-xs" value={row.reward} /> : dash;
  if (row.contractType === "auction") {
    const current = row.topBid ?? row.price;
    return (
      <span className="flex flex-col items-end gap-0.5 text-xs">
        {current ? <IskCompact className="font-semibold text-foreground" title={row.topBid ? "Top bid" : "Starting price"} value={current} /> : dash}
        <span className="flex items-center gap-1 text-[0.625rem] text-muted">
          {row.buyout ? (
            <span>
              buyout <IskCompact value={row.buyout} />
            </span>
          ) : (
            <span>no buyout</span>
          )}
          <span>· {row.bidCount} {row.bidCount === 1 ? "bid" : "bids"}</span>
        </span>
      </span>
    );
  }
  return (
    <span className="flex flex-col items-end gap-0.5 text-xs">
      {row.price ? <IskCompact value={row.price} /> : dash}
      {row.value?.asksForItems ? <Badge square tone="muted">+ ITEMS</Badge> : null}
    </span>
  );
}

/** Market value at today's prices, with price vs value under it. */
export function ValueCell({ row }: { row: ContractRow }) {
  if (row.contractType === "courier") return dash;
  if (row.itemsPending) {
    return (
      <span className="flex justify-end">
        <Skeleton />
        <span className="sr-only">Value loading</span>
      </span>
    );
  }
  const value = row.value;
  if (!value) return dash;
  const history = row.section === "history";
  const notValued = Number(value.value) === 0 && Number(value.offered) === 0 && value.unvaluedBlueprints > 0;
  if (notValued) return <span className="text-xs text-muted" title="Blueprints aren't valued">not valued</span>;
  const partial = value.unpricedTypes > 0 || value.unvaluedBlueprints > 0;
  const vs = row.sale?.vsValue ?? null;
  return (
    <span className={`flex flex-col items-end gap-0.5 text-xs ${history ? "text-muted" : ""}`}>
      <span className="flex items-center gap-1">
        {partial ? (
          <span title={partialTitle(value.unpricedTypes, value.unvaluedBlueprints)}>
            <Badge square tone="muted">PARTIAL</Badge>
          </span>
        ) : null}
        <IskCompact title={history ? "At today's prices" : undefined} value={value.value} />
      </span>
      {vs !== null && !history ? (
        <span className={`font-mono text-[0.625rem] ${isNegative(vs) ? "text-positive" : Number(vs) > 0 ? "text-warning" : "text-muted"}`} title="Price versus market value">
          {signedPercent(vs)} vs value
        </span>
      ) : null}
    </span>
  );
}

function partialTitle(unpriced: number, blueprints: number): string {
  const parts = [];
  if (unpriced) parts.push(`${unpriced} ${unpriced === 1 ? "type has" : "types have"} no market price`);
  if (blueprints) parts.push(`${blueprints} ${blueprints === 1 ? "blueprint isn't" : "blueprints aren't"} valued`);
  return parts.join("; ");
}

/** Margin over cost basis for what I sell; collateral for couriers. */
export function MarginCell({ row }: { row: ContractRow }) {
  if (row.contractType === "courier") {
    return (
      <span className="flex flex-col items-end gap-0.5 text-xs">
        {row.collateral && Number(row.collateral) > 0 ? <IskCompact value={row.collateral} /> : dash}
        {row.section === "hauling" ? <span className="text-[0.625rem] text-muted">at risk</span> : null}
      </span>
    );
  }
  if (row.itemsPending) return <span className="flex justify-end"><Skeleton /></span>;
  const sale = row.sale;
  if (!sale) return dash;
  if (sale.swap) return <span className="text-muted" title="A swap: the issuer gets items back, so there's no margin">—</span>;
  if (sale.margin === null) {
    const noBasis = sale.costBasis === null && isIssuedByMe(row) && row.section === "issued";
    return noBasis ? (
      <Link aria-label="No cost basis. Open Inventory." className="text-primary hover:underline" onClick={(event) => event.stopPropagation()} title="No cost basis · Open Inventory" to="/inventory">
        —
      </Link>
    ) : (
      dash
    );
  }
  const basis = sale.costBasis ? Number(sale.costBasis) : 0;
  const tone = isNegative(sale.margin) ? "text-danger" : "text-positive";
  return (
    <span className={`flex flex-col items-end gap-0.5 text-xs ${tone}`}>
      <Signed value={sale.margin} />
      {row.contractType === "auction" && sale.marginAtBuyout !== null ? (
        <span className={`text-[0.625rem] ${isNegative(sale.marginAtBuyout) ? "text-danger" : "text-positive"}`} title="Margin at buyout">
          <Signed value={sale.marginAtBuyout} /> <span className="text-muted">buyout</span>
        </span>
      ) : basis > 0 ? (
        <span className="font-mono text-[0.625rem]">{signedPercent(String(Number(sale.margin) / basis))}</span>
      ) : null}
    </span>
  );
}

export function Signed({ value }: { value: string }) {
  return (
    <span className="whitespace-nowrap">
      {isNegative(value) ? "" : "+"}
      <IskCompact value={value} />
    </span>
  );
}

export function SecurityDot({ security }: { security: string | null }) {
  const tone = securityTone(security);
  if (!tone) return null;
  const color = tone === "high" ? "bg-positive" : tone === "low" ? "bg-warning" : "bg-danger";
  return <span aria-hidden="true" className={`inline-block h-1.5 w-1.5 shrink-0 rounded-full ${color}`} />;
}

export function SystemLabel({ location }: { location: ContractLocation }) {
  if (!location.solarSystemName) return <span className="text-muted">Unknown system</span>;
  return (
    <span className="inline-flex items-center gap-1 text-muted">
      <SecurityDot security={location.security} />
      {location.solarSystemName}
      {location.security !== null ? <span className="font-mono">{securityLabel(location.security)}</span> : null}
    </span>
  );
}

export function RouteCell({ row }: { row: ContractRow }) {
  if (row.contractType === "courier") {
    const from = row.startLocation?.solarSystemName ?? "?";
    const to = row.endLocation?.solarSystemName ?? "?";
    const figures = row.courier;
    return (
      <span className="flex min-w-0 flex-col gap-0.5 text-xs">
        <span className="flex min-w-0 items-center gap-1">
          <span className="truncate">{from}</span>
          <ArrowRight aria-label="to" className="h-3 w-3 shrink-0 text-muted" />
          <span className="truncate">{to}</span>
        </span>
        <span className="flex flex-wrap items-center gap-1 text-[0.625rem] text-muted">
          {figures?.jumps != null ? <span>{figures.jumps} jumps</span> : <span>route unknown</span>}
          {figures?.rewardPerJump ? (
            <span>
              · <IskCompact value={figures.rewardPerJump} />/jump
            </span>
          ) : null}
          {figures?.viaLowSec ? <Badge square tone="warning">VIA LOW-SEC</Badge> : null}
        </span>
      </span>
    );
  }
  const location = row.startLocation;
  if (!location) return dash;
  return (
    <span className="flex min-w-0 flex-col gap-0.5 text-xs">
      <span className="truncate" title={locationName(location)}>
        {locationName(location)}
      </span>
      <span className="text-[0.625rem]">
        <SystemLabel location={location} />
      </span>
    </span>
  );
}

export function CounterpartyCell({ row }: { row: ContractRow }) {
  if (row.section === "betweenMyCharacters") {
    const other = row.acceptor ?? row.assignee;
    return (
      <span className="flex min-w-0 items-center gap-1 text-xs">
        <PartyName party={row.issuer} />
        <ArrowRight aria-label="to" className="h-3 w-3 shrink-0 text-muted" />
        {other ? <PartyName party={other} /> : dash}
      </span>
    );
  }
  const party = counterparty(row);
  if (!party) return <span className="text-xs capitalize text-muted">{row.availability}</span>;
  return (
    <span className="text-xs">
      <PartyWithPortrait character={party === row.issuer || party.mine} party={party} />
    </span>
  );
}

export function TimeCell({ row, nowMs }: { row: ContractRow; nowMs: number }) {
  if (row.section === "history") {
    return row.endedAt ? (
      <time className="text-xs text-muted" dateTime={row.endedAt} title={eveTime(row.endedAt)}>
        {shortDate(row.endedAt)}
      </time>
    ) : (
      dash
    );
  }
  const due = dueAt(row);
  const tone = row.derived === "overdue" ? "text-danger" : row.derived === "expired" ? "text-warning" : "";
  const text = row.derived === "overdue" ? `overdue ${duration(due, nowMs, true)}` : row.derived === "expired" ? `${duration(due, nowMs, true)} ago` : duration(due, nowMs);
  return (
    <time className={`font-mono text-xs ${tone}`} dateTime={due} title={eveTime(due)}>
      {text}
    </time>
  );
}
