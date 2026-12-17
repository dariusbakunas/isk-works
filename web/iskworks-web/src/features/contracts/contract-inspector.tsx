import { MapPin } from "lucide-react";
import { Link } from "react-router";
import type { ReactNode } from "react";

import type { ContractDetail, ContractItemLine, ContractRow, RouteSystem } from "../../api/contracts";
import { CopyValueButton } from "../../components/copy-value-button";
import { EveTypeImage } from "../../components/eve-type-image";
import { formatIskSummary, IskCompact } from "../../components/money";
import { Badge, InlineAlert, ProgressBar, SectionHead } from "../../components/primitives";
import { PlannerInspectorShell } from "../../components/planner-inspector-shell";
import { TypeInfoButton } from "../../components/type-info/type-info-button";
import {
  eveTime,
  formatVolume,
  isFinished,
  isNegative,
  itemsSummaryText,
  locationName,
  partyName,
  securityLabel,
  signedPercent,
  statusLabel,
  statusTone,
  typeLabel,
} from "./contracts-format";
import { PartyName, SecurityDot, Signed, Skeleton, SystemLabel, TimeCell } from "./contract-cells";

export function Line({ label, children, note, strong = false, tone = "" }: { label: string; children: ReactNode; note?: string; strong?: boolean; tone?: string }) {
  return (
    <div className={`flex items-start justify-between gap-3 py-1 text-xs ${strong ? "font-semibold" : ""}`} data-testid="ledger-line">
      <span className="flex flex-col">
        <span className={strong ? "text-foreground" : "text-muted"}>{label}</span>
        {note ? <span className="text-[0.625rem] text-muted">{note}</span> : null}
      </span>
      <span className={`min-w-0 text-right ${tone}`}>{children}</span>
    </div>
  );
}

const dash = <span className="text-muted">—</span>;

function Money({ value }: { value: string | null }) {
  return value === null ? dash : <span className="font-mono">{formatIskSummary(value)}</span>;
}

function ItemTable({ items, label, withBasis }: { items: ContractItemLine[]; label: string; withBasis: boolean }) {
  return (
    <table aria-label={label} className="w-full table-fixed text-left text-xs">
      <colgroup>
        <col />
        <col className="w-12" />
        <col className="w-16" />
        {withBasis ? <col className="w-16" /> : null}
      </colgroup>
      <thead className="text-[0.625rem] uppercase tracking-wider text-muted">
        <tr className="border-b border-border">
          <th className="py-1 font-medium" scope="col">Item</th>
          <th className="py-1 text-right font-medium" scope="col">Qty</th>
          <th className="py-1 text-right font-medium" scope="col">Value</th>
          {withBasis ? <th className="py-1 text-right font-medium" scope="col">Basis</th> : null}
        </tr>
      </thead>
      <tbody>
        {items.map((item) => {
          const name = item.typeName ?? `Type ${item.typeId}`;
          return (
            <tr className="group border-b border-border/50 last:border-0" key={item.recordId}>
              <th className="py-1 pr-1 font-normal" scope="row">
                <span className="flex min-w-0 items-center gap-1.5">
                  <EveTypeImage size={20} typeId={item.typeId} typeName={name} variation={item.blueprintCopy ? "bpc" : item.blueprint ? "bp" : "icon"} />
                  <span className="flex min-w-0 flex-col">
                    <span className="flex min-w-0 items-center gap-1">
                      <span className="truncate" title={name}>{name}</span>
                      <TypeInfoButton name={name} typeId={item.typeId} />
                    </span>
                    {item.blueprintCopy ? (
                      <span><Badge square tone="batch">BPC</Badge></span>
                    ) : !item.blueprint && item.unitPrice === null ? (
                      <span><Badge square tone="muted">NO PRICE</Badge></span>
                    ) : null}
                  </span>
                </span>
              </th>
              <td className="py-1 text-right font-mono" title={item.quantity.toLocaleString("en-US")}>
                {item.quantity.toLocaleString("en-US")}
              </td>
              <td className="py-1 text-right">
                {item.blueprint ? <span className="text-[0.625rem] text-muted">not valued</span> : item.lineValue ? <IskCompact value={item.lineValue} /> : dash}
              </td>
              {withBasis ? <td className="py-1 text-right">{item.lineCost ? <IskCompact value={item.lineCost} /> : dash}</td> : null}
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function PriceLedger({ row }: { row: ContractRow }) {
  const sale = row.sale;
  const auction = row.contractType === "auction";
  const price = auction ? (row.topBid ?? row.price) : row.price;
  const value = row.value;
  const history = row.section === "history";
  const partial = value !== null && (value.unpricedTypes > 0 || value.unvaluedBlueprints > 0);
  const basis = sale?.costBasis ?? null;
  const margin = sale?.margin ?? null;
  return (
    <section>
      <SectionHead>{auction ? "Price at top bid" : "Price"}</SectionHead>
      <Line label={auction ? (row.topBid ? "Top bid" : "Starting price") : "Price"}>
        <Money value={price} />
      </Line>
      {auction ? (
        <Line label="Buyout">
          <Money value={row.buyout} />
        </Line>
      ) : null}
      <Line label="Market value" note={history ? "at today's prices" : undefined}>
        {value ? (
          <span className="inline-flex items-center gap-1">
            {partial ? <Badge square tone="muted">PARTIAL</Badge> : null}
            <Money value={value.value} />
          </span>
        ) : (
          dash
        )}
      </Line>
      {value?.asksForItems ? (
        <Line label="Of which asked for" note="what you get back">
          <Money value={`-${value.asked}`} />
        </Line>
      ) : null}
      <Line label="Price vs value" tone={sale?.vsValue ? (isNegative(sale.vsValue) ? "text-positive" : "text-warning") : ""}>
        <span className="font-mono">{signedPercent(sale?.vsValue ?? null)}</span>
      </Line>
      {sale?.swap ? (
        <p className="py-1 text-xs text-muted">A swap: you get items back, so there's no margin.</p>
      ) : (
        <>
          <Line label="Cost basis">
            {basis === null ? (
              <Link className="text-primary hover:underline" title="No cost basis · Open Inventory" to="/inventory">
                —
              </Link>
            ) : (
              <Money value={`-${basis}`} />
            )}
          </Line>
          <Line label="Margin" strong tone={margin === null ? "text-muted" : isNegative(margin) ? "text-danger" : "text-positive"}>
            {margin === null ? (
              "—"
            ) : (
              <span className="font-mono">
                {isNegative(margin) ? "" : "+"}
                {formatIskSummary(margin)}
                {basis !== null && Number(basis) > 0 ? ` (${signedPercent(String(Number(margin) / Number(basis)))})` : ""}
              </span>
            )}
          </Line>
          {auction && sale?.marginAtBuyout ? (
            <Line label="Margin at buyout" tone={isNegative(sale.marginAtBuyout) ? "text-danger" : "text-positive"}>
              <Signed value={sale.marginAtBuyout} />
            </Line>
          ) : null}
          {history && !isFinished(row.status) ? <p className="py-1 text-xs text-muted">No margin: this contract didn't sell.</p> : null}
        </>
      )}
      <p className="pt-1 text-[0.625rem] text-muted">Contracts pay no sales tax; the broker fee was paid when listed.</p>
    </section>
  );
}

function Bids({ detail }: { detail: ContractDetail }) {
  const top = detail.bids.reduce<ContractDetail["bids"][number] | null>((best, bid) => (!best || Number(bid.amount) > Number(best.amount) ? bid : best), null);
  return (
    <section>
      <SectionHead>Bids · {detail.bids.length}</SectionHead>
      {detail.bids.length === 0 ? (
        <p className="text-xs text-muted">No bids yet.</p>
      ) : (
        <table aria-label="Bids" className="w-full text-xs">
          <tbody>
            {[...detail.bids]
              .sort((a, b) => Date.parse(b.dateBid) - Date.parse(a.dateBid))
              .map((bid) => (
                <tr className={`border-b border-border/50 last:border-0 ${bid === top ? "bg-positive/10" : ""}`} data-top={bid === top ? "true" : undefined} key={bid.bidId}>
                  <td className="py-1 pl-1">
                    <PartyName party={bid.bidder} />
                  </td>
                  <td className={`py-1 text-right ${bid === top ? "text-positive" : ""}`}>
                    <IskCompact value={bid.amount} />
                    {bid === top ? <span className="sr-only"> (top bid)</span> : null}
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

function RouteList({ route }: { route: RouteSystem[] }) {
  return (
    <details className="text-xs">
      <summary className="cursor-pointer text-muted hover:text-foreground">Show the {route.length} systems</summary>
      <ol aria-label="Route" className="mt-1 flex flex-wrap gap-x-2 gap-y-0.5">
        {route.map((system) => (
          <li className="inline-flex items-center gap-1" key={system.solarSystemId}>
            <SecurityDot security={system.security} />
            {system.name ?? system.solarSystemId}
            <span className="font-mono text-muted">{securityLabel(system.security)}</span>
          </li>
        ))}
      </ol>
    </details>
  );
}

function CourierSections({ row, detail, nowMs }: { row: ContractRow; detail: ContractDetail | null; nowMs: number }) {
  const figures = row.courier;
  const accepted = row.dateAccepted;
  const deadline = figures?.deadline ?? null;
  const used =
    accepted && deadline
      ? ((Date.parse(row.dateCompleted ?? new Date(nowMs).toISOString()) - Date.parse(accepted)) / (Date.parse(deadline) - Date.parse(accepted))) * 100
      : 0;
  const cargo = detail?.items.filter((item) => item.isIncluded) ?? [];
  return (
    <>
      <section>
        <SectionHead>Route</SectionHead>
        <ol className="space-y-2 text-xs">
          {[
            ["Pickup", row.startLocation],
            ["Drop-off", row.endLocation],
          ].map(([label, location]) =>
            location && typeof location !== "string" ? (
              <li className="flex gap-2" key={label as string}>
                <MapPin aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-muted" />
                <span className="flex min-w-0 flex-col">
                  <span className="text-[0.625rem] uppercase tracking-wider text-muted">{label as string}</span>
                  <span className="font-medium">{locationName(location)}</span>
                  <SystemLabel location={location} />
                </span>
              </li>
            ) : null,
          )}
        </ol>
        <div className="mt-2 flex flex-wrap items-center gap-2 text-xs text-muted">
          {figures?.jumps != null ? <span><span className="font-mono">{figures.jumps}</span> jumps (shortest)</span> : <span>Route unknown</span>}
          {figures?.viaLowSec ? <Badge square tone="warning">VIA LOW-SEC</Badge> : null}
        </div>
        {detail?.route && detail.route.length > 1 ? <RouteList route={detail.route} /> : null}
      </section>
      <section>
        <SectionHead>Terms</SectionHead>
        <Line label="Reward"><Money value={row.reward} /></Line>
        <Line label="Collateral" note={row.section === "hauling" && row.derived !== null ? "at risk" : row.section === "hauling" ? "at risk while hauling" : undefined} tone={row.derived === "overdue" ? "text-danger" : ""}>
          <Money value={row.collateral} />
        </Line>
        <Line label="Volume">{row.volume ? <span className="font-mono">{formatVolume(row.volume)} m³</span> : dash}</Line>
        <Line label="Reward per jump"><Money value={figures?.rewardPerJump ?? null} /></Line>
        <Line label="Reward per m³"><Money value={figures?.rewardPerM3 ?? null} /></Line>
      </section>
      <section>
        <SectionHead>Deadline</SectionHead>
        <Line label="Accepted">{accepted ? <time dateTime={accepted}>{eveTime(accepted)}</time> : "Not accepted"}</Line>
        {deadline ? (
          <>
            <Line label="Deadline" tone={row.derived === "overdue" ? "text-danger" : ""}>
              <time dateTime={deadline}>{eveTime(deadline)}</time>
            </Line>
            <div className="py-1 text-xs">
              <div className="mb-1 flex items-center justify-between">
                <span className="text-muted">Time used</span>
                <TimeCell nowMs={nowMs} row={row} />
              </div>
              <div aria-label="Time used" aria-valuemax={100} aria-valuemin={0} aria-valuenow={Math.round(Math.min(100, Math.max(0, used)))} role="progressbar">
                <ProgressBar percent={used} tone={row.derived === "overdue" ? "danger" : "primary"} />
              </div>
            </div>
          </>
        ) : null}
      </section>
      {cargo.length > 0 ? (
        <section>
          <SectionHead>Cargo</SectionHead>
          <ItemTable items={cargo} label="Cargo" withBasis={false} />
        </section>
      ) : null}
    </>
  );
}

function Details({ row }: { row: ContractRow }) {
  const courier = row.contractType === "courier";
  const availability =
    row.availability === "personal" && row.assignee ? (
      <span>
        Private to <PartyName party={row.assignee} />
      </span>
    ) : (
      <span className="capitalize">{row.availability}</span>
    );
  const ended = row.section === "history" ? row.endedAt : null;
  return (
    <section>
      <SectionHead>Details</SectionHead>
      <Line label="Availability">{availability}</Line>
      <Line label="Issued by">
        <span className="inline-flex flex-col items-end">
          <PartyName party={row.issuer} />
          {row.forCorporation ? <span className="text-muted">on behalf of {partyName(row.issuerCorporation)}</span> : null}
        </span>
      </Line>
      {row.acceptor ? (
        <Line label="Accepted by">
          <PartyName party={row.acceptor} />
        </Line>
      ) : null}
      <Line label="Issued"><time dateTime={row.dateIssued}>{eveTime(row.dateIssued)}</time></Line>
      <Line label="Expires"><time dateTime={row.dateExpired}>{eveTime(row.dateExpired)}</time></Line>
      {ended ? <Line label="Ended"><time dateTime={ended}>{eveTime(ended)}</time></Line> : null}
      {!courier && row.startLocation ? (
        <Line label="Location">
          <span className="flex flex-col items-end">
            <span>{locationName(row.startLocation)}</span>
            <SystemLabel location={row.startLocation} />
          </span>
        </Line>
      ) : null}
    </section>
  );
}

export function ContractInspector({
  row,
  detail,
  detailError,
  nowMs,
  onClose,
}: {
  row: ContractRow;
  detail: ContractDetail | null;
  detailError: string | null;
  nowMs: number;
  onClose: () => void;
}) {
  const offered = detail?.items.filter((item) => item.isIncluded) ?? [];
  const asked = detail?.items.filter((item) => !item.isIncluded) ?? [];
  const courier = row.contractType === "courier";
  return (
    <PlannerInspectorShell
      closeLabel="Close contract inspector"
      dismissLabel="Dismiss contract inspector"
      eyebrow={typeLabel(row.contractType)}
      onClose={onClose}
      open
      returnFocusRowKey={String(row.contractId)}
      title={itemsSummaryText(row)}
      width="wide"
    >
      <div className="space-y-4 px-3 pb-4">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <Badge square tone={statusTone(row)}>{statusLabel(row).toUpperCase()}</Badge>
          {row.title ? <span className="truncate text-muted">{row.title}</span> : null}
          <span className="ml-auto inline-flex items-center gap-1 font-mono text-muted">
            #{row.contractId}
            <CopyValueButton label="Copy contract ID" value={String(row.contractId)} />
          </span>
        </div>
        {detailError ? <InlineAlert title="Contract details unavailable">{detailError}</InlineAlert> : null}
        {courier ? (
          <CourierSections detail={detail} nowMs={nowMs} row={row} />
        ) : (
          <>
            <PriceLedger row={row} />
            <section>
              <SectionHead>Items offered{detail ? ` · ${offered.length}` : ""}</SectionHead>
              {detail === null && !detailError ? (
                <div aria-label="Loading items" className="space-y-1.5" role="status">
                  <p className="text-xs text-muted">Loading items…</p>
                  <Skeleton className="w-3/4" />
                  <Skeleton className="w-1/2" />
                </div>
              ) : row.itemsPending ? (
                <p className="text-xs text-muted">Loading items… ISK Works fetches them with the next contract sync.</p>
              ) : offered.length === 0 ? (
                <p className="text-xs text-muted">No offered items.</p>
              ) : (
                <ItemTable items={offered} label="Items offered" withBasis />
              )}
            </section>
            {asked.length > 0 ? (
              <section>
                <SectionHead>Items asked for · {asked.length}</SectionHead>
                <p className="pb-1 text-xs text-muted">In return, the issuer receives</p>
                <ItemTable items={asked} label="Items asked for" withBasis={false} />
              </section>
            ) : null}
            {row.contractType === "auction" && detail ? <Bids detail={detail} /> : null}
          </>
        )}
        <Details row={row} />
      </div>
    </PlannerInspectorShell>
  );
}
