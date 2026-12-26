import { AlertTriangle, ArrowUpRight, Check, ChevronDown, ChevronRight, ClipboardPaste, Copy, RefreshCw, Truck, X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { Link } from "react-router";

import { beginAuthorization } from "../../api/esi";
import type { MarketScope } from "../../api/industry";
import { resolveTypes } from "../../api/sde";
import {
  addShoppingItems,
  clearShoppingList,
  removeShoppingEntry,
  saveShoppingSettings,
  setShoppingEntryQuantity,
  setShoppingItem,
  type ShoppingItem,
  type ShoppingList,
} from "../../api/shopping-list";
import { AddItem, PasteList } from "../../components/item-entry";
import { MarketScopeSelector } from "../../components/market-scope-selector";
import { IskCompact } from "../../components/money";
import {
  SHIPPING_KIND,
  applyResolved,
  emptyShippingState,
  namesToResolve,
  shippingStateWith,
  type PendingLine,
} from "../../components/shipping/shipping-state";
import { normalizeShoppingListState, type ShoppingListWindowState } from "../../components/shopping-list/shopping-list-state";
import { useToolWindows, type ToolWindowRenderProps } from "../../components/tool-windows/tool-windows-context";
import { CharacterName, Private } from "../../observability/private";
import { useNow } from "../jobs/use-jobs";
import { ago } from "../market-orders/market-orders-format";
import { count, focusRing } from "./shopping-list-format";
import { ItemRow, ItemsHeader, ItemsSkeleton } from "./shopping-list-items";
import { ShoppingListSources } from "./shopping-list-sources";
import { useShoppingList } from "./use-shopping-list";

/** Below this width secondary buttons keep only their icon. */
const NARROW = 490;

/** `Name<TAB>quantity` lines, the shape EVE's Multibuy accepts. */
function multibuyText(items: ShoppingItem[]): string {
  return items.map((item) => `${item.name}\t${item.toBuy}`).join("\n");
}

function marketOf(list: ShoppingList): MarketScope {
  const { regionId, locationId } = list.market;
  return locationId == null ? { regionId } : { regionId, locationId };
}

function CopyMultibuy({ items, className }: { items: ShoppingItem[]; className: string }) {
  const [result, setResult] = useState<"copied" | "failed" | null>(null);
  const text = multibuyText(items);
  // A changed list is no longer what was copied.
  useEffect(() => setResult(null), [text]);
  useEffect(() => {
    if (!result) return;
    const timer = window.setTimeout(() => setResult(null), 2500);
    return () => window.clearTimeout(timer);
  }, [result]);

  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setResult("copied");
    } catch {
      setResult("failed");
    }
  }

  const Icon = result === "copied" ? Check : Copy;
  return (
    <button className={`iw-button-primary gap-1.5 ${className}`} disabled={items.length === 0} onClick={() => void copy()} type="button">
      <Icon aria-hidden="true" className="h-3.5 w-3.5" />
      <span aria-live="polite">
        {result === "copied"
          ? `Copied ${count(items.length)} ${items.length === 1 ? "item" : "items"}`
          : result === "failed"
            ? "Couldn't reach the clipboard"
            : "Copy for Multibuy"}
      </span>
    </button>
  );
}

function Totals({ list }: { list: ShoppingList }) {
  const { itemsToBuy, estimatedCost, volumeM3, unpricedCount, incomplete } = list.totals;
  const badge = "border border-warning/50 bg-warning/10 px-1.5 text-xs text-warning";
  return (
    <>
      <strong className="text-base text-bright">
        <span className="font-mono text-primary">{count(itemsToBuy)}</span> {itemsToBuy === 1 ? "item" : "items"} to buy
      </strong>
      {itemsToBuy > 0 ? (
        <>
          <span>
            {unpricedCount === itemsToBuy ? "—" : <IskCompact value={estimatedCost} />} <span className="text-muted">estimated</span>
          </span>
          <span className="font-mono tabular-nums">{Number(volumeM3).toLocaleString("en-US", { maximumFractionDigits: 1 })} m³</span>
        </>
      ) : null}
      {unpricedCount > 0 ? <span className={badge}>{count(unpricedCount)} without a price</span> : null}
      {incomplete ? <span className={badge}>Incomplete</span> : null}
    </>
  );
}

function Notice({ tone, onDismiss, dismissLabel, children }: { tone: "warning" | "danger"; onDismiss?: () => void; dismissLabel?: string; children: ReactNode }) {
  const colors = tone === "warning" ? "border-warning/50 bg-warning/10 text-warning" : "border-danger/60 bg-danger/10 text-foreground";
  return (
    <div className={`flex items-start gap-2 border-b px-3 py-1.5 ${colors}`} role="alert">
      <AlertTriangle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" />
      <p className="min-w-0 flex-1">{children}</p>
      {onDismiss ? (
        <button aria-label={dismissLabel} className={`grid h-5 w-5 shrink-0 place-items-center hover:text-foreground ${focusRing}`} onClick={onDismiss} type="button">
          <X aria-hidden="true" className="h-3 w-3" />
        </button>
      ) : null}
    </div>
  );
}

const linkClass = `text-primary hover:underline ${focusRing}`;

async function reauthorize() {
  const started = await beginAuthorization();
  if (!started.fixtureMode) window.location.assign(started.authorizationUrl);
}

/** Named one by one up to this many, then counted. */
const NAMES_SHOWN = 3;

function OrdersNotAllowed({ names }: { names: string[] }) {
  const shown = names.length > NAMES_SHOWN + 1 ? names.slice(0, NAMES_SHOWN) : names;
  const others = names.length - shown.length;
  return (
    <p className="border-b border-border bg-primary/5 px-3 py-1.5 text-muted" role="status">
      {shown.map((name, index) => (
        <span key={name}>
          {index === 0 ? "" : index === shown.length - 1 && others === 0 ? " and " : ", "}
          <CharacterName className="text-foreground" name={name} />
        </span>
      ))}
      {others > 0 ? ` and ${count(others)} others` : ""} {names.length === 1 ? "hasn't" : "haven't"} allowed access to market orders, so their
      orders aren't counted.{" "}
      <button className={linkClass} onClick={() => void reauthorize()} type="button">Refresh permissions</button>
    </p>
  );
}

function SyncTimes({ synced, nowMs }: { synced: ShoppingList["synced"]; nowMs: number }) {
  return (
    <span className="mr-auto text-muted">
      {synced.orders ? `Orders synced ${ago(synced.orders, nowMs)}` : "Orders not synced yet"}
      {" · "}
      {synced.transactions ? `Purchases ${ago(synced.transactions, nowMs)}` : "Purchases not synced yet"}
    </span>
  );
}

/** The shopping list: what is left to buy for Epics, Builds, invention runs,
 * fits and loose items together. */
export function ShoppingListWindow({ state: stored, setState, width }: ToolWindowRenderProps<ShoppingListWindowState>) {
  const state = normalizeShoppingListState(stored);
  const windows = useToolWindows();
  const { data: list, loading, loadFailed, updating, retry, change, failed, dismissFailed } = useShoppingList();
  const [pasting, setPasting] = useState(false);
  const [unmatched, setUnmatched] = useState<string[]>([]);
  const [clearing, setClearing] = useState(false);
  const narrow = width < NARROW;
  const nowMs = useNow();

  const toBuy = list?.items.filter((item) => item.toBuy > 0) ?? [];
  const covered = list?.items.filter((item) => item.toBuy === 0) ?? [];
  const itemsEntryId = list?.entries.find((entry) => entry.kind === "items")?.id;
  const empty = list !== null && list.entries.length === 0 && list.epics.length === 0;

  function addPasted(lines: PendingLine[]) {
    setUnmatched([]);
    change(async () => {
      const types = await resolveTypes(namesToResolve(lines));
      const found = applyResolved(emptyShippingState(), lines, types);
      setUnmatched(found.unmatched);
      if (found.items.length > 0) {
        await addShoppingItems(found.items.map(({ typeId, quantity }) => ({ typeId, quantity })));
      }
    });
  }

  function toggleItem(typeId: number) {
    const openItems = state.openItems.includes(typeId)
      ? state.openItems.filter((id) => id !== typeId)
      : [...state.openItems, typeId];
    setState({ ...state, openItems });
  }

  const row = (item: ShoppingItem) => (
    <ItemRow
      item={item}
      itemsEntryId={itemsEntryId}
      key={item.typeId}
      nowMs={nowMs}
      onSet={(quantity) => change(() => setShoppingItem(item.typeId, quantity))}
      onToggle={() => toggleItem(item.typeId)}
      open={state.openItems.includes(item.typeId)}
      stationMarket={list?.market.locationId != null}
    />
  );

  if (loadFailed && !list) {
    return (
      <div className="space-y-2 px-3 py-5 text-sm" role="alert">
        <p className="flex items-center gap-2">
          <AlertTriangle aria-hidden="true" className="h-4 w-4 text-danger" />
          Couldn't load the shopping list.
        </p>
        <button className="iw-button-secondary gap-1.5" onClick={retry} type="button">
          <RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />
          Try again
        </button>
      </div>
    );
  }

  const CoveredChevron = state.coveredOpen ? ChevronDown : ChevronRight;
  return (
    <div className="flex min-h-0 flex-1 flex-col text-sm">
      <header className="shrink-0 space-y-1.5 border-b border-border bg-panel-strong px-3 py-2">
        <div className="flex min-h-5 flex-wrap items-center gap-x-3 gap-y-1">
          {list ? <Totals list={list} /> : <span className="h-4 w-2/3 bg-border motion-safe:animate-pulse" />}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <CopyMultibuy className="max-md:hidden" items={toBuy} />
          <button
            aria-label="Send to shipping calculator"
            className="iw-button-secondary px-2"
            disabled={toBuy.length === 0}
            onClick={() => windows?.open(SHIPPING_KIND, shippingStateWith(toBuy.map((item) => ({ name: item.name, quantity: item.toBuy }))))}
            title="Send to shipping calculator"
            type="button"
          >
            <Truck aria-hidden="true" className="h-4 w-4" />
          </button>
          {list ? (
            <div aria-label="Market for estimates" className="ml-auto" role="group">
              <MarketScopeSelector
                onChange={(market) => change(() => saveShoppingSettings({ market, includeEpics: list.includeEpics }))}
                scope={marketOf(list)}
              />
            </div>
          ) : null}
        </div>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
        {failed ? (
          <Notice dismissLabel="Dismiss" onDismiss={dismissFailed} tone="danger">
            That change wasn't saved. {failed.message}{" "}
            <button className={linkClass} onClick={failed.retry} type="button">Try again</button>
          </Notice>
        ) : null}
        {loadFailed && list ? (
          <Notice tone="danger">
            Couldn't update the list, so it may be out of date.{" "}
            <button className={linkClass} onClick={retry} type="button">Try again</button>
          </Notice>
        ) : null}
        {unmatched.length > 0 ? (
          <Notice dismissLabel="Dismiss unmatched names" onDismiss={() => setUnmatched([])} tone="warning">
            No item named: <span className="text-foreground">{unmatched.join(", ")}</span>
          </Notice>
        ) : null}
        {list?.entries.filter((entry) => entry.problem).map((entry) => (
          <Notice key={entry.id} tone="warning">
            <Private>{entry.label}</Private> isn't counted. {entry.problem}{" "}
            {entry.buildId ? (
              <Link className={`inline-flex items-center gap-0.5 ${linkClass}`} to={`/builds/${entry.buildId}`}>
                Open build <ArrowUpRight aria-hidden="true" className="h-3 w-3" />
              </Link>
            ) : null}
          </Notice>
        ))}

        {list && list.synced.ordersNotAllowed.length > 0 ? <OrdersNotAllowed names={list.synced.ordersNotAllowed} /> : null}

        {list ? (
          <>
            <ShoppingListSources
              list={list}
              narrow={narrow}
              onDone={(id) => change(() => removeShoppingEntry(id))}
              onIncludeEpics={(includeEpics) => change(() => saveShoppingSettings({ market: marketOf(list), includeEpics }))}
              onQuantity={(id, quantity) => change(() => setShoppingEntryQuantity(id, quantity))}
              onToggle={() => setState({ ...state, sourcesOpen: !state.sourcesOpen })}
              open={state.sourcesOpen}
            />
            <section aria-label="Add items" className="border-b border-border px-2.5 py-2">
              <div className="flex gap-1">
                <div className="min-w-0 flex-1">
                  <AddItem onAdd={(type, quantity) => change(() => addShoppingItems([{ typeId: type.typeId, quantity }]))} />
                </div>
                <button
                  aria-expanded={pasting}
                  aria-label="Paste list"
                  className="iw-button-secondary min-h-7 shrink-0 gap-1 text-[10px]"
                  onClick={() => setPasting((open) => !open)}
                  title="Paste list"
                  type="button"
                >
                  <ClipboardPaste aria-hidden="true" className="h-3 w-3" />
                  {narrow ? null : "Paste list"}
                </button>
              </div>
              {pasting ? <PasteList onAdd={addPasted} onClose={() => setPasting(false)} /> : null}
            </section>
          </>
        ) : null}

        <ItemsHeader updating={updating} />
        {loading ? <ItemsSkeleton /> : null}
        {empty ? (
          <p className="px-3 py-4 text-muted">
            Bring shortages from Builds, Invention, Fittings or item info into one list, or add items above.
          </p>
        ) : null}
        {list && list.items.length > 0 ? (
          <div aria-busy={updating || undefined} className={updating ? "opacity-65" : ""}>
            {toBuy.length === 0 && !list.totals.incomplete ? (
              <p className="flex items-center gap-2 border-b border-border px-3 py-2">
                <Check aria-hidden="true" className="h-4 w-4 text-positive" />
                Everything is in stock, bought or on order.
              </p>
            ) : null}
            <ul>{toBuy.map(row)}</ul>
            {covered.length > 0 ? (
              <>
                <button
                  aria-expanded={state.coveredOpen}
                  className={`flex min-h-8 w-full items-center gap-1.5 border-b border-border px-3 text-left text-muted hover:bg-hover ${focusRing}`}
                  onClick={() => setState({ ...state, coveredOpen: !state.coveredOpen })}
                  type="button"
                >
                  <CoveredChevron aria-hidden="true" className="h-3.5 w-3.5" />
                  Nothing to buy · {count(covered.length)}
                </button>
                {state.coveredOpen ? <ul>{covered.map(row)}</ul> : null}
              </>
            ) : null}
          </div>
        ) : null}
      </div>

      <footer className="shrink-0 border-t border-border bg-panel-strong px-3 py-1 md:pr-6">
        {list ? (
          clearing ? (
            <div aria-label="Clear the list?" className="flex min-h-7 flex-wrap items-center justify-end gap-2" role="group">
              <span className="mr-auto text-muted">Remove everything you added? Open Epics stay.</span>
              <button className="iw-button-secondary min-h-6" onClick={() => setClearing(false)} type="button">Cancel</button>
              <button
                className="iw-button-danger min-h-6"
                onClick={() => {
                  setClearing(false);
                  change(clearShoppingList);
                }}
                type="button"
              >
                Clear
              </button>
            </div>
          ) : (
            <div className="flex min-h-7 flex-wrap items-center justify-end gap-x-3">
              <SyncTimes nowMs={nowMs} synced={list.synced} />
              {list.entries.length > 0 ? (
                <button className={linkClass} onClick={() => setClearing(true)} type="button">Clear list</button>
              ) : null}
            </div>
          )
        ) : null}
        <CopyMultibuy className="my-1 w-full md:hidden" items={toBuy} />
      </footer>
    </div>
  );
}
