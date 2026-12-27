import { ChevronDown, ChevronRight } from "lucide-react";

import type { ShoppingItem, ShoppingItemSource } from "../../api/shopping-list";
import { CopyValueButton } from "../../components/copy-value-button";
import { EveTypeImage } from "../../components/eve-type-image";
import { IskCompact } from "../../components/money";
import { TypeInfoButton } from "../../components/type-info/type-info-button";
import { Private } from "../../observability/private";
import { QuantityInput } from "./quantity-input";
import { count, focusRing } from "./shopping-list-format";
import { BuyOrder, DetailHeading, OrdersAndPurchases } from "./shopping-list-item-detail";

/** The API's limit for one line. */
const LINE_MAX = 1_000_000_000_000;
const COLUMNS = "grid grid-cols-[16px_minmax(0,1fr)_104px_88px] items-center gap-x-2";

export function ItemsHeader({ updating }: { updating: boolean }) {
  return (
    <div className={`${COLUMNS} sticky top-0 z-[1] min-h-7 border-b border-border bg-panel-strong px-2.5 text-xs font-semibold uppercase tracking-wide text-muted`}>
      <span />
      <span className="flex items-center gap-2">
        Item
        {updating ? <span className="font-normal normal-case tracking-normal text-primary" role="status">Updating…</span> : null}
      </span>
      <span className="pr-4 text-right text-primary">To buy</span>
      <span className="pr-6 text-right">Est. cost</span>
    </div>
  );
}

function Cost({ item }: { item: ShoppingItem }) {
  if (item.toBuy === 0) return <span className="text-muted">—</span>;
  if (item.estimatedCost === null) return <span className="text-muted" title="Nothing for sale here to price it.">—</span>;
  if (!item.partialEstimate) return <IskCompact value={item.estimatedCost} />;
  return (
    <span className="whitespace-nowrap" title={`Not enough on sale here to price all ${count(item.toBuy)}.`}>
      ≥ <IskCompact title="" value={item.estimatedCost} />
    </span>
  );
}

function SourceLine({ item, source, own, onSet }: { item: ShoppingItem; source: ShoppingItemSource; own: boolean; onSet: (quantity: number) => void }) {
  const name = own ? "Added by you" : source.label;
  return (
    <li className="flex min-h-7 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 py-0.5 last:border-b-0">
      {own ? <span>{name}</span> : <Private className="min-w-0 truncate">{name}</Private>}
      <span className="flex items-center gap-2">
        <QuantityInput className="h-6 w-28" label={`${item.name} for ${name}`} max={LINE_MAX} min={0} onCommit={onSet} value={source.quantity} />
        <button aria-label={`Remove ${item.name} for ${name}`} className={`text-primary hover:underline ${focusRing}`} onClick={() => onSet(0)} type="button">
          Remove
        </button>
      </span>
    </li>
  );
}

/** What is known about the item besides its quantity; nothing here changes it. */
function hintsOf(item: ShoppingItem): string {
  const sum = (amounts: number[]) => amounts.reduce((total, amount) => total + amount, 0);
  const onOrder = sum(item.orders.map((order) => order.volumeRemain));
  const purchased = sum(item.purchases.map((purchase) => purchase.quantity));
  return [
    item.toBuy > 0 && item.bought > 0 ? `${count(item.bought)} ticked off` : "",
    onOrder > 0 ? `${count(onOrder)} on order` : "",
    purchased > 0 ? `${count(purchased)} purchased, not in inventory yet` : "",
  ].filter(Boolean).join(" · ");
}

/** One item: what is left to buy, and opened, how to order it, what it is for
 * and the orders and purchases there are for it. */
export function ItemRow({
  item,
  itemsEntryId,
  nowMs,
  open,
  stationMarket,
  onToggle,
  onSet,
  onBought,
}: {
  item: ShoppingItem;
  /** The entry that holds the items added by hand. */
  itemsEntryId: string | undefined;
  nowMs: number;
  open: boolean;
  /** The list's market is one station, so there are orders to outbid. */
  stationMarket: boolean;
  onToggle: () => void;
  onSet: (entryId: string, quantity: number) => void;
  onBought: (bought: boolean) => void;
}) {
  const bought = item.toBuy === 0;
  const hints = hintsOf(item);
  const Chevron = open ? ChevronDown : ChevronRight;
  return (
    <li aria-label={item.name} className={`group border-b border-border ${open ? "bg-[#121b25]" : "hover:bg-hover"}`}>
      <div className={`${COLUMNS} px-2.5 py-1.5`}>
        <input
          aria-label={`${item.name} bought`}
          checked={bought}
          className="h-4 w-4 accent-primary [color-scheme:dark]"
          onChange={(event) => onBought(event.target.checked)}
          title={bought ? "Put it back" : "Tick off as bought"}
          type="checkbox"
        />
        <span className="flex min-w-0 items-center gap-1.5">
          <EveTypeImage size={24} typeId={item.typeId} typeName={item.name} />
          <span className="truncate font-semibold text-foreground" title={item.name}>{item.name}</span>
          <TypeInfoButton alwaysVisible name={item.name} typeId={item.typeId} />
        </span>
        <span className="flex items-center justify-end gap-1.5">
          <b className={`font-mono text-base tabular-nums ${bought ? "text-muted" : "text-primary"}`}>{count(bought ? item.quantity : item.toBuy)}</b>
          {item.toBuy > 0 ? (
            <CopyValueButton label={`Copy quantity of ${item.name}`} revealOnHover value={String(item.toBuy)} />
          ) : (
            <span className="w-3" />
          )}
        </span>
        <span className="flex items-center justify-end gap-0.5">
          <Cost item={item} />
          <button
            aria-expanded={open}
            aria-label={`${open ? "Collapse" : "Expand"} ${item.name}`}
            className={`grid h-6 w-6 shrink-0 place-items-center text-muted hover:text-foreground ${focusRing}`}
            onClick={onToggle}
            type="button"
          >
            <Chevron aria-hidden="true" className="h-3.5 w-3.5" />
          </button>
        </span>
        {hints ? <span className="col-span-3 col-start-2 pl-[30px] text-muted">{hints}</span> : null}
      </div>
      {open ? (
        <div className="border-t border-border bg-background px-3 py-2">
          <BuyOrder item={item} stationMarket={stationMarket} />
          <DetailHeading>What it’s for</DetailHeading>
          <ul>
            {item.sources.map((source) => (
              <SourceLine
                item={item}
                key={source.entryId}
                onSet={(quantity) => onSet(source.entryId, quantity)}
                own={source.entryId === itemsEntryId}
                source={source}
              />
            ))}
          </ul>
          <OrdersAndPurchases item={item} nowMs={nowMs} />
        </div>
      ) : null}
    </li>
  );
}

export function ItemsSkeleton() {
  return (
    <div aria-busy="true" aria-label="Loading shopping list">
      {Array.from({ length: 5 }, (_, index) => (
        <div className="flex h-[54px] items-center gap-2 border-b border-border px-3 motion-safe:animate-pulse" key={index}>
          <span className="h-6 w-6 bg-border" />
          <span className="h-2.5 w-2/5 bg-border" />
          <span className="ml-auto h-2.5 w-12 bg-border" />
        </div>
      ))}
    </div>
  );
}
