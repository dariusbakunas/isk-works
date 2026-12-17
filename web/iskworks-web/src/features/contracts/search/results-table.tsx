import type { ReactNode } from "react";

import type { PublicContractRow, SearchSort } from "../../../api/contract-search";
import { OperationalTable, OperationalTableRow, type OperationalColumn } from "../../../components/operational-table";
import { Skeleton } from "../contract-cells";
import {
  BlueprintCell,
  EstimateCell,
  ExpiresCell,
  IssuerCell,
  ItemCell,
  LocationCell,
  MarketCell,
  Money,
  PriceCell,
  QuantityCell,
  RouteCell,
  VolumeCell,
} from "./search-cells";
import { sortDirection } from "./search-format";

const SKELETON_ROWS = 8;

function columns(courier: boolean, blueprints: boolean, sort: SearchSort, onSort: (sort: SearchSort) => void): OperationalColumn[] {
  const sorted = (key: SearchSort) => ({ direction: sort === key ? sortDirection(key, courier) : null, onToggle: () => onSort(key) });
  const expires: OperationalColumn = { key: "expires", label: "Expires", width: "minmax(4.5rem,0.6fr)", align: "right", sort: sorted("expires") };
  const issuer: OperationalColumn = { key: "issuer", label: "Issuer", width: "minmax(8rem,1fr)", hideBelow: "desktop" };
  if (courier) {
    return [
      { key: "route", label: "Route", width: "minmax(12rem,1.8fr)" },
      { key: "reward", label: "Reward", width: "minmax(5rem,0.7fr)", align: "right", sort: sorted("price") },
      { key: "perJump", label: "Reward / jump", width: "minmax(6rem,0.7fr)", align: "right", hideBelow: "tablet" },
      { key: "perM3", label: "Reward / m³", width: "minmax(5.5rem,0.7fr)", align: "right", hideBelow: "tablet" },
      { key: "collateral", label: "Collateral", width: "minmax(5.5rem,0.7fr)", align: "right" },
      { key: "volume", label: "Volume", width: "minmax(6rem,0.8fr)", align: "right", hideBelow: "desktop" },
      { key: "days", label: "Days to complete", width: "minmax(5rem,0.6fr)", align: "right", hideBelow: "desktop" },
      issuer,
      expires,
    ];
  }
  return [
    { key: "item", label: "Item", width: "minmax(12rem,2fr)" },
    { key: "qty", label: "Qty", width: "minmax(3.5rem,0.4fr)", align: "right", hideBelow: "tablet" },
    { key: "price", label: "Price", width: "minmax(5.5rem,0.8fr)", align: "right", sort: sorted("price") },
    { key: "perUnit", label: "Per unit", width: "minmax(5.5rem,0.7fr)", align: "right", hideBelow: "tablet", sort: sorted("pricePerUnit") },
    { key: "estimate", label: "Est. value", width: "minmax(5.5rem,0.7fr)", align: "right", hideBelow: "desktop" },
    { key: "vsMarket", label: "vs market", width: "minmax(5rem,0.6fr)", align: "right", sort: sorted("vsMarket") },
    ...(blueprints ? [{ key: "blueprint", label: "Blueprint", width: "minmax(11rem,1.3fr)", hideBelow: "desktop" as const }] : []),
    { key: "location", label: "Location", width: "minmax(10rem,1.6fr)", hideBelow: "tablet" },
    issuer,
    expires,
  ];
}

function cells(row: PublicContractRow, nowMs: number) {
  const courier = row.courier;
  return {
    item: <ItemCell row={row} />,
    qty: <QuantityCell row={row} />,
    price: <PriceCell row={row} />,
    perUnit: <Money value={row.pricePerUnit} />,
    estimate: <EstimateCell row={row} />,
    vsMarket: <MarketCell vsMarket={row.vsMarket} />,
    blueprint: <BlueprintCell row={row} />,
    location: <LocationCell jumps={row.jumps} location={row.startLocation} />,
    issuer: <IssuerCell row={row} />,
    expires: <ExpiresCell iso={row.dateExpired} nowMs={nowMs} />,
    route: <RouteCell row={row} />,
    reward: <Money value={courier?.reward ?? null} />,
    perJump: <Money value={courier?.rewardPerJump ?? null} />,
    perM3: <Money value={courier?.rewardPerM3 ?? null} />,
    collateral: <Money value={courier?.collateral ?? null} />,
    volume: <VolumeCell volume={courier?.volume ?? null} />,
    days: courier?.daysToComplete != null ? <span className="font-mono">{courier.daysToComplete} d</span> : null,
  };
}

/** One row per contract, in the API's order. Sorting asks the API again. */
export function ResultsTable({
  rows,
  courier,
  sort,
  onSort,
  selectedId,
  onSelect,
  nowMs,
  loading,
  appending,
  footer,
}: {
  rows: PublicContractRow[];
  courier: boolean;
  sort: SearchSort;
  onSort: (sort: SearchSort) => void;
  selectedId: number | null;
  onSelect: (contractId: number) => void;
  nowMs: number;
  loading: boolean;
  appending: boolean;
  footer?: ReactNode;
}) {
  const shown = columns(courier, rows.some((row) => row.blueprint !== null), sort, onSort);
  const skeletons = loading ? SKELETON_ROWS : appending ? 3 : 0;
  return (
    <OperationalTable
      ariaLabel="Public contracts"
      columns={shown}
      footer={footer}
      onSelectRow={(key) => onSelect(Number(key))}
      selectedRowKey={selectedId === null ? null : String(selectedId)}
    >
      <tbody aria-busy={loading || appending}>
        {loading ? null : rows.map((row) => <OperationalTableRow cells={cells(row, nowMs)} key={row.contractId} rowKey={String(row.contractId)} />)}
        {Array.from({ length: skeletons }, (_, index) => (
          <OperationalTableRow
            cells={Object.fromEntries(shown.map((column) => [column.key, <Skeleton className={column.align === "right" ? "ml-auto w-14" : "w-3/4"} key={column.key} />]))}
            interactive={false}
            key={`skeleton-${index}`}
            rowKey={`skeleton-${index}`}
          />
        ))}
      </tbody>
    </OperationalTable>
  );
}
