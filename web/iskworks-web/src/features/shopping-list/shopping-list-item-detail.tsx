import type { ReactNode } from "react";
import { Link } from "react-router";

import type { ShoppingItem, ShoppingOrder, ShoppingPurchase } from "../../api/shopping-list";
import { CopyValueButton } from "../../components/copy-value-button";
import { splitExactDecimal } from "../../components/money";
import { CharacterName } from "../../observability/private";
import { ago } from "../market-orders/market-orders-format";
import { count, focusRing } from "./shopping-list-format";

/** `48510.0000` as `48,510`. */
function priceText(value: string): string {
  const { integerPart, fractionalPart } = splitExactDecimal(value);
  return fractionalPart ? `${integerPart}.${fractionalPart}` : integerPart;
}

/** Finance's list of this item's purchases, from the oldest one counted. */
function recordLink(item: ShoppingItem): string {
  const oldest = item.purchases.reduce((first, { transactedAt }) => Math.min(first, Date.parse(transactedAt)), Date.now());
  const params = new URLSearchParams({
    typeId: String(item.typeId),
    itemLabel: item.name,
    direction: "expense",
    dateFrom: new Date(oldest).toISOString().slice(0, 10),
    dateTo: new Date().toISOString().slice(0, 10),
  });
  return `/finance/transactions?${params}`;
}

export function DetailHeading({ children, action }: { children: ReactNode; action?: ReactNode }) {
  return (
    <div className="flex items-baseline justify-between gap-2 border-b border-border pb-1">
      <h4 className="text-xs font-semibold uppercase tracking-wide text-muted">{children}</h4>
      {action}
    </div>
  );
}

function CopyField({ label, shown, value, copyLabel, title }: { label: string; shown: string; value: string; copyLabel: string; title?: string }) {
  return (
    <span className="inline-flex min-h-7 items-center gap-1.5 border border-border bg-panel-strong px-2" title={title}>
      <span className="text-muted">{label}</span>
      <b className="font-mono tabular-nums text-foreground">{shown}</b>
      <CopyValueButton label={copyLabel} value={value} />
    </span>
  );
}

/** What to type into a buy order: the price to beat the others, and how many. */
export function BuyOrder({ item, stationMarket }: { item: ShoppingItem; stationMarket: boolean }) {
  if (item.toBuy === 0 && item.onOrder === 0) return null;
  const price = item.suggestedBuyPrice === null ? null : priceText(item.suggestedBuyPrice);
  // With nothing left to buy, the price is only good for an order already up.
  const heading = item.toBuy > 0 ? "Place a buy order" : "Your buy order";
  return (
    <section aria-label={heading}>
      <DetailHeading>{heading}</DetailHeading>
      <div className="flex flex-wrap items-center gap-1.5 pb-2.5 pt-1.5">
        {price !== null ? (
          <CopyField
            copyLabel={`Copy suggested price of ${item.name}`}
            label="Suggested price"
            shown={price}
            title="One step above the best buy order here."
            value={price.replaceAll(",", "")}
          />
        ) : item.ownOrderLeads ? (
          <span className="text-positive">Your order leads</span>
        ) : (
          <span className="text-muted">
            {stationMarket ? "No buy orders here to compare with." : "Pick a station as the market to get a suggested price."}
          </span>
        )}
        {item.toBuy > 0 ? (
          <CopyField copyLabel={`Copy order quantity of ${item.name}`} label="Quantity" shown={count(item.toBuy)} value={String(item.toBuy)} />
        ) : null}
      </div>
    </section>
  );
}

const line = "flex min-h-7 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 py-0.5 last:border-b-0";

function OrderLine({ order }: { order: ShoppingOrder }) {
  return (
    <li className={line}>
      <span className="min-w-0">
        <CharacterName name={order.characterName} />
        <span className="text-muted"> · {order.locationName ?? "Unknown location"}</span>
      </span>
      <span className="tabular-nums">
        {count(order.volumeRemain)} left at {priceText(order.price)}
      </span>
    </li>
  );
}

function PurchaseLine({ purchase, nowMs }: { purchase: ShoppingPurchase; nowMs: number }) {
  return (
    <li className={line}>
      <CharacterName name={purchase.characterName} />
      <span className="tabular-nums">
        {count(purchase.quantity)} at {priceText(purchase.unitPrice)}
        <span className="text-muted"> · {ago(purchase.transactedAt, nowMs)}</span>
      </span>
    </li>
  );
}

/** The open buy orders and unrecorded purchases that cover part of the need. */
export function OrdersAndPurchases({ item, nowMs }: { item: ShoppingItem; nowMs: number }) {
  return (
    <>
      {item.orders.length > 0 ? (
        <section aria-label="On order" className="pt-2">
          <DetailHeading>On order</DetailHeading>
          <ul>{item.orders.map((order) => <OrderLine key={order.orderId} order={order} />)}</ul>
        </section>
      ) : null}
      {item.purchases.length > 0 ? (
        <section aria-label="Bought, not in inventory yet" className="pt-2">
          <DetailHeading
            action={<Link className={`shrink-0 text-primary hover:underline ${focusRing}`} to={recordLink(item)}>Record in Finance</Link>}
          >
            Bought, not in inventory yet
          </DetailHeading>
          <ul>
            {item.purchases.map((purchase) => <PurchaseLine key={purchase.observationId} nowMs={nowMs} purchase={purchase} />)}
          </ul>
        </section>
      ) : null}
    </>
  );
}
