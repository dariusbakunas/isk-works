import { MapPin } from "lucide-react";

import type { PublicContractBid, PublicContractDetail, PublicContractItemLine, PublicContractRow } from "../../../api/contract-search";
import { CopyValueButton } from "../../../components/copy-value-button";
import { EveTypeImage } from "../../../components/eve-type-image";
import { formatIskSummary, IskCompact } from "../../../components/money";
import { PlannerInspectorShell } from "../../../components/planner-inspector-shell";
import { Badge, InlineAlert, SectionHead, textToneClasses } from "../../../components/primitives";
import { TypeInfoButton } from "../../../components/type-info/type-info-button";
import { Skeleton, SystemLabel } from "../contract-cells";
import { Line } from "../contract-inspector";
import { eveTime, formatVolume, locationName, partyName, signedPercent, typeLabel } from "../contracts-format";
import { blueprintText, count, marketTone, offeredText } from "./search-format";
import { dash, IssuerCell } from "./search-cells";

function Money({ value }: { value: string | null }) {
  return value === null ? dash : <span className="font-mono">{formatIskSummary(value)}</span>;
}

/** Each line at ESI's average price and at the workspace's lowest sell. */
function ItemTable({ items, label }: { items: PublicContractItemLine[]; label: string }) {
  return (
    <table aria-label={label} className="w-full table-fixed text-left text-xs">
      <colgroup>
        <col />
        <col className="w-14" />
        <col className="w-16" />
        <col className="w-20" />
      </colgroup>
      <thead className="text-[0.625rem] uppercase tracking-wider text-muted">
        <tr className="border-b border-border">
          <th className="py-1 font-medium" scope="col">Item</th>
          <th className="py-1 text-right font-medium" scope="col">Qty</th>
          <th className="py-1 text-right font-medium" scope="col">Average</th>
          <th className="py-1 text-right font-medium" scope="col">Lowest sell</th>
        </tr>
      </thead>
      <tbody>
        {items.map((item) => {
          const name = item.typeName ?? `Type ${item.typeId}`;
          const copy = item.blueprint?.copy ?? false;
          return (
            <tr className="group border-b border-border/50 last:border-0" key={item.recordId}>
              <th className="py-1 pr-1 font-normal" scope="row">
                <span className="flex min-w-0 items-center gap-1.5">
                  <EveTypeImage size={20} typeId={item.typeId} typeName={name} variation={copy ? "bpc" : item.blueprint ? "bp" : "icon"} />
                  <span className="flex min-w-0 flex-col">
                    <span className="flex min-w-0 items-center gap-1">
                      <span className="truncate" title={name}>{name}</span>
                      <TypeInfoButton name={name} typeId={item.typeId} />
                    </span>
                    {item.blueprint ? (
                      <span className="font-mono text-[0.625rem] text-muted">{blueprintText(item.blueprint)}</span>
                    ) : item.averagePrice === null && item.lowestSell === null ? (
                      <span><Badge square tone="muted">NO PRICE</Badge></span>
                    ) : null}
                  </span>
                </span>
              </th>
              <td className="py-1 text-right font-mono">{count(item.quantity)}</td>
              <td className="py-1 text-right">
                {copy ? <span className="text-[0.625rem] text-muted">not valued</span> : item.lineAverage ? <IskCompact value={item.lineAverage} /> : dash}
              </td>
              <td className="py-1 text-right">{item.lineLowestSell ? <IskCompact value={item.lineLowestSell} /> : dash}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

/** The lines' lowest-sell total; `partial` when a line (other than a
 * blueprint copy, which has no market) has no sell order. */
function lowestSellTotal(items: PublicContractItemLine[]): { total: number | null; partial: boolean } {
  const values = items.map((item) => item.lineLowestSell).filter((value): value is string => value !== null);
  const partial = items.some((item) => item.lineLowestSell === null && !item.blueprint?.copy);
  return { total: values.length ? values.reduce((total, value) => total + Number(value), 0) : null, partial };
}

/** Bids come highest first; ESI doesn't say who bid on someone else's auction. */
function Bids({ bids }: { bids: PublicContractBid[] | null }) {
  return (
    <section>
      <SectionHead>Bids{bids ? ` · ${bids.length}` : ""}</SectionHead>
      {bids === null ? (
        <p className="text-xs text-muted">Bids couldn't be read from ESI.</p>
      ) : bids.length === 0 ? (
        <p className="text-xs text-muted">No bids yet.</p>
      ) : (
        <table aria-label="Bids" className="w-full text-xs">
          <tbody>
            {bids.map((bid, index) => (
              <tr className={`border-b border-border/50 last:border-0 ${index === 0 ? "bg-positive/10" : ""}`} key={bid.bidId}>
                <td className={`py-1 pl-1 ${index === 0 ? "text-positive" : ""}`}>
                  <IskCompact value={bid.amount} />
                  {index === 0 ? <span className="sr-only"> (top bid)</span> : null}
                </td>
                <td className="py-1 pr-1 text-right text-muted">
                  <time dateTime={bid.dateBid} title={eveTime(bid.dateBid)}>
                    {new Date(bid.dateBid).toISOString().slice(5, 16).replace("T", " ")}
                  </time>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

function PriceSection({ row, detail, scopeName }: { row: PublicContractRow; detail: PublicContractDetail | null; scopeName: string }) {
  const auction = row.contractType === "auction";
  const offered = lowestSellTotal(detail?.offeredItems ?? []);
  const wanted = lowestSellTotal(detail?.wantedItems ?? []);
  const lowestNet = offered.total === null ? null : offered.total - (wanted.total ?? 0);
  const tone = marketTone(row.vsMarket);
  return (
    <section>
      <SectionHead>Price</SectionHead>
      <Line label={auction ? "Starting price" : "Price"}>
        <Money value={row.price} />
      </Line>
      {auction ? (
        <Line label="Buyout">
          <Money value={row.buyout} />
        </Line>
      ) : null}
      {row.offered?.quantity != null && row.offered.quantity > 1 ? (
        <Line label="Per unit">
          <Money value={row.pricePerUnit} />
        </Line>
      ) : null}
      <Line label="Estimated value" note={row.asksForItems ? "average prices, less what it asks for" : "at average prices"}>
        {row.estimatedValue === null && row.offersBlueprintCopy ? (
          <span className="text-muted">BPC · not valued</span>
        ) : (
          <span className="inline-flex items-center gap-1">
            {row.unpricedTypeIds.length > 0 ? <Badge square tone="muted">PARTIAL</Badge> : null}
            <Money value={row.estimatedValue} />
          </span>
        )}
      </Line>
      <Line label="vs market" tone={tone === "neutral" ? "" : textToneClasses[tone]}>
        <span className="font-mono">{signedPercent(row.vsMarket)}</span>
      </Line>
      {detail ? (
        <Line label="At lowest sell" note={scopeName}>
          {lowestNet === null ? (
            dash
          ) : (
            <span className="inline-flex items-center gap-1">
              {offered.partial || wanted.partial ? (
                <span title="Some items have no sell order">
                  <Badge square tone="muted">PARTIAL</Badge>
                </span>
              ) : null}
              <Money value={lowestNet.toFixed(2)} />
            </span>
          )}
        </Line>
      ) : null}
    </section>
  );
}

function CourierSection({ row }: { row: PublicContractRow }) {
  const courier = row.courier;
  return (
    <>
      <section>
        <SectionHead>Route</SectionHead>
        <ol className="space-y-2 text-xs">
          {(
            [
              ["Pickup", row.startLocation],
              ["Drop-off", courier?.endLocation ?? null],
            ] as const
          ).map(([label, location]) =>
            location ? (
              <li className="flex gap-2" key={label}>
                <MapPin aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-muted" />
                <span className="flex min-w-0 flex-col">
                  <span className="text-[0.625rem] uppercase tracking-wider text-muted">{label}</span>
                  <span className="font-medium">{locationName(location)}</span>
                  <SystemLabel location={location} />
                </span>
              </li>
            ) : null,
          )}
        </ol>
        <p className="mt-2 text-xs text-muted">
          {courier?.routeJumps != null ? (
            <>
              <span className="font-mono">{courier.routeJumps}</span> jumps (shortest)
            </>
          ) : (
            "Route unknown"
          )}
        </p>
      </section>
      <section>
        <SectionHead>Terms</SectionHead>
        <Line label="Reward"><Money value={courier?.reward ?? null} /></Line>
        <Line label="Collateral"><Money value={courier?.collateral ?? null} /></Line>
        <Line label="Volume">{courier?.volume ? <span className="font-mono">{formatVolume(courier.volume)} m³</span> : dash}</Line>
        <Line label="Reward per jump"><Money value={courier?.rewardPerJump ?? null} /></Line>
        <Line label="Reward per m³"><Money value={courier?.rewardPerM3 ?? null} /></Line>
        <Line label="Days to complete">{courier?.daysToComplete != null ? <span className="font-mono">{courier.daysToComplete}</span> : dash}</Line>
      </section>
    </>
  );
}

function ItemsLoading() {
  return (
    <div aria-label="Loading items" className="space-y-1.5" role="status">
      <p className="text-xs text-muted">Loading items…</p>
      <Skeleton className="w-3/4" />
      <Skeleton className="w-1/2" />
    </div>
  );
}

/** Someone else's public contract: what it offers and wants, valued two
 * ways, its bids, issuer and where it is. */
export function PublicContractInspector({
  row,
  detail,
  detailError,
  gone,
  scopeName,
  onClose,
}: {
  row: PublicContractRow;
  detail: PublicContractDetail | null;
  detailError: string | null;
  /** ESI no longer lists it (404, or `goneAt` set). */
  gone: boolean;
  /** Where the workspace's lowest sell comes from, e.g. "lowest sell in The Forge". */
  scopeName: string;
  onClose: () => void;
}) {
  const courier = row.contractType === "courier";
  const loading = detail === null && !detailError && !gone;
  return (
    <PlannerInspectorShell
      closeLabel="Close contract inspector"
      dismissLabel="Dismiss contract inspector"
      eyebrow={typeLabel(row.contractType)}
      onClose={onClose}
      open
      returnFocusRowKey={String(row.contractId)}
      title={courier ? "Courier contract" : offeredText(row)}
      width="wide"
    >
      <div className="space-y-4 px-3 pb-4">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          {gone ? <Badge square tone="muted">GONE</Badge> : null}
          {row.forCorporation ? <Badge square tone="muted">CORP</Badge> : null}
          {row.title ? <span className="truncate text-muted">{row.title}</span> : null}
          <span className="ml-auto inline-flex items-center gap-1 font-mono text-muted">
            #{row.contractId}
            <CopyValueButton label="Copy contract ID" value={String(row.contractId)} />
          </span>
        </div>
        {gone ? (
          <InlineAlert title="This contract is gone" tone="warning">
            It was taken, cancelled or expired since the last refresh.
          </InlineAlert>
        ) : null}
        {detailError ? <InlineAlert title="Contract details unavailable">{detailError}</InlineAlert> : null}
        {courier ? (
          <CourierSection row={row} />
        ) : (
          <>
            <PriceSection detail={detail} row={row} scopeName={scopeName} />
            <section>
              <SectionHead>Items offered{detail ? ` · ${detail.offeredItems.length}` : ""}</SectionHead>
              {loading ? (
                <ItemsLoading />
              ) : !detail ? null : detail.offeredItems.length === 0 ? (
                <p className="text-xs text-muted">Items not read yet; they'll show up within minutes.</p>
              ) : (
                <ItemTable items={detail.offeredItems} label="Items offered" />
              )}
            </section>
            {detail && detail.wantedItems.length > 0 ? (
              <section>
                <SectionHead>Items asked for · {detail.wantedItems.length}</SectionHead>
                <p className="pb-1 text-xs text-muted">In return, the issuer receives</p>
                <ItemTable items={detail.wantedItems} label="Items asked for" />
              </section>
            ) : null}
            {row.contractType === "auction" && detail ? <Bids bids={detail.bids} /> : null}
          </>
        )}
        <section>
          <SectionHead>Details</SectionHead>
          <Line label="Issuer">
            <span className="inline-flex justify-end">
              <IssuerCell row={row} />
            </span>
          </Line>
          {row.forCorporation ? <Line label="Corporation">{partyName(row.issuerCorporation)}</Line> : null}
          <Line label="Issued"><time dateTime={row.dateIssued}>{eveTime(row.dateIssued)}</time></Line>
          <Line label="Expires"><time dateTime={row.dateExpired}>{eveTime(row.dateExpired)}</time></Line>
          {!courier && row.startLocation ? (
            <Line label="Location">
              <span className="flex flex-col items-end">
                <span>{locationName(row.startLocation)}</span>
                <SystemLabel location={row.startLocation} />
                {row.jumps !== null ? <span className="text-muted">{row.jumps} jumps away</span> : null}
              </span>
            </Line>
          ) : null}
        </section>
      </div>
    </PlannerInspectorShell>
  );
}
