import { ArrowRight } from "lucide-react";

import type { ContractLocation } from "../../../api/contracts";
import type { PublicContractRow } from "../../../api/contract-search";
import { EveCharacterPortrait } from "../../../components/eve-character-portrait";
import { EveTypeImage } from "../../../components/eve-type-image";
import { IskCompact } from "../../../components/money";
import { Badge, textToneClasses } from "../../../components/primitives";
import { PartyName, SecurityDot, SystemLabel, TypeIcon } from "../contract-cells";
import { duration, eveTime, formatVolume, locationName, partyName, signedPercent } from "../contracts-format";
import { blueprintText, count, marketTone, offeredText } from "./search-format";

export const dash = <span className="text-muted">—</span>;

export function Money({ value }: { value: string | null }) {
  return value === null ? dash : <IskCompact value={value} />;
}

/** Item icon and summary, with the title and auction / corp / swap chips. */
export function ItemCell({ row }: { row: PublicContractRow }) {
  const summary = offeredText(row);
  const chips = row.contractType === "auction" || row.forCorporation || row.asksForItems;
  return (
    <span className="flex min-w-0 items-center gap-2">
      {row.offered ? <EveTypeImage size={24} typeId={row.offered.typeId} typeName={row.offered.typeName ?? summary} /> : <TypeIcon type={row.contractType} />}
      <span className="flex min-w-0 flex-col leading-tight">
        <span className={`truncate text-xs font-semibold ${row.offered ? "text-foreground" : "text-muted"}`} title={summary}>
          {summary}
        </span>
        {row.title ? (
          <span className="truncate text-[0.625rem] text-muted" title={row.title}>
            {row.title}
          </span>
        ) : null}
        {chips ? (
          <span className="mt-0.5 flex flex-wrap gap-1">
            {row.contractType === "auction" ? <Badge square tone="batch">auction</Badge> : null}
            {row.forCorporation ? <Badge square tone="muted">corp</Badge> : null}
            {row.asksForItems ? <Badge square tone="warning">+ wants items</Badge> : null}
          </span>
        ) : null}
      </span>
    </span>
  );
}

export function QuantityCell({ row }: { row: PublicContractRow }) {
  return row.offered?.quantity != null ? <span className="font-mono">×{count(row.offered.quantity)}</span> : dash;
}

/** The price; an auction's is its starting bid, with the buyout under it. */
export function PriceCell({ row }: { row: PublicContractRow }) {
  return (
    <span className="flex flex-col items-end leading-tight">
      <span className="whitespace-nowrap">
        {row.contractType === "auction" ? <span className="text-muted">from </span> : null}
        <Money value={row.price} />
      </span>
      {row.buyout !== null ? (
        <span className="whitespace-nowrap text-[0.625rem] text-muted">
          buyout <IskCompact value={row.buyout} />
        </span>
      ) : null}
    </span>
  );
}

/** At ESI's average prices; a blueprint copy isn't valued, and unpriced
 * items make the estimate partial. */
export function EstimateCell({ row }: { row: PublicContractRow }) {
  if (row.estimatedValue === null && row.offersBlueprintCopy) {
    return (
      <span className="flex flex-col items-end leading-tight" title="Blueprint copies have no market value">
        <Badge square tone="reaction">BPC</Badge>
        <span className="text-[0.625rem] text-muted">not valued</span>
      </span>
    );
  }
  return (
    <span className="flex flex-col items-end leading-tight">
      <Money value={row.estimatedValue} />
      {row.estimatedValue !== null && row.unpricedTypeIds.length > 0 ? (
        <span title={`${row.unpricedTypeIds.length} item ${row.unpricedTypeIds.length === 1 ? "type has" : "types have"} no average price`}>
          <Badge square tone="muted">partial</Badge>
        </span>
      ) : null}
    </span>
  );
}

export function MarketCell({ vsMarket }: { vsMarket: string | null }) {
  const tone = marketTone(vsMarket);
  const className = tone === "neutral" ? "text-foreground" : textToneClasses[tone];
  return (
    <span className={`font-mono ${className}`} title={vsMarket === null ? "No estimate" : "Price against the estimate"}>
      {signedPercent(vsMarket)}
    </span>
  );
}

export function BlueprintCell({ row }: { row: PublicContractRow }) {
  return row.blueprint ? <span className="truncate font-mono text-xs" title={blueprintText(row.blueprint)}>{blueprintText(row.blueprint)}</span> : dash;
}

/** A station or structure with its system and, near a system, the jumps. */
export function LocationCell({ location, jumps }: { location: ContractLocation | null; jumps: number | null }) {
  if (!location) return dash;
  const name = locationName(location);
  return (
    <span className="flex min-w-0 flex-col leading-tight">
      <span className={`truncate text-xs ${location.name ? "" : "text-muted"}`} title={name}>
        {name}
      </span>
      {location.solarSystemName ? (
        <span className="flex items-center gap-1.5 text-[0.625rem]">
          <SystemLabel location={location} />
          {jumps !== null ? <Badge square tone="primary">{jumps} j</Badge> : null}
        </span>
      ) : null}
    </span>
  );
}

/** The issuer; for a corporation contract the corporation, issued by the
 * character. */
export function IssuerCell({ row }: { row: PublicContractRow }) {
  if (row.forCorporation) {
    return (
      <span className="flex min-w-0 flex-col leading-tight text-xs">
        <PartyName party={row.issuerCorporation} />
        <span className="truncate text-[0.625rem] text-muted">by {partyName(row.issuer)}</span>
      </span>
    );
  }
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-xs">
      <EveCharacterPortrait characterId={row.issuer.id} characterName={partyName(row.issuer)} size={16} />
      <PartyName party={row.issuer} />
    </span>
  );
}

/** Time left, amber under a day. */
export function ExpiresCell({ iso, nowMs }: { iso: string; nowMs: number }) {
  const left = Date.parse(iso) - nowMs;
  return (
    <span className={`whitespace-nowrap font-mono ${left < 86_400_000 ? "text-warning" : ""}`} title={eveTime(iso)}>
      {left <= 0 ? "expired" : duration(iso, nowMs)}
    </span>
  );
}

function Stop({ location }: { location: ContractLocation | null }) {
  if (!location) return <span className="text-muted">?</span>;
  if (!location.solarSystemName) return <span className="truncate text-muted" title={locationName(location)}>{locationName(location)}</span>;
  return (
    <span className="inline-flex min-w-0 items-center gap-1" title={locationName(location)}>
      <SecurityDot security={location.security} />
      <span className="truncate">{location.solarSystemName}</span>
    </span>
  );
}

/** "Jita → Amarr" with the route's jumps. */
export function RouteCell({ row }: { row: PublicContractRow }) {
  const jumps = row.courier?.routeJumps ?? null;
  return (
    <span className="flex min-w-0 items-center gap-2">
      <TypeIcon type="courier" />
      <span className="flex min-w-0 flex-col leading-tight text-xs">
        <span className="flex min-w-0 items-center gap-1 font-semibold text-foreground">
          <Stop location={row.startLocation} />
          <ArrowRight aria-label="to" className="h-3 w-3 shrink-0 text-muted" role="img" />
          <Stop location={row.courier?.endLocation ?? null} />
        </span>
        <span className="text-[0.625rem] text-muted">
          <span className="font-mono">{jumps ?? "—"}</span> jumps
        </span>
      </span>
    </span>
  );
}

export function VolumeCell({ volume }: { volume: string | null }) {
  return volume === null ? dash : <span className="whitespace-nowrap font-mono">{formatVolume(volume)} m³</span>;
}
