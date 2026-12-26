import { ArrowUpRight, ChevronDown, ChevronRight, Factory, FlaskConical, Layers, Rocket, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";

import type { ShoppingEntry, ShoppingList } from "../../api/shopping-list";
import { Private } from "../../observability/private";
import { QuantityInput } from "./quantity-input";
import { focusRing } from "./shopping-list-format";

/** The API's limit for attempts and ships. */
const ENTRY_QUANTITY_MAX = 100_000;

const KINDS: Record<Exclude<ShoppingEntry["kind"], "items">, { icon: LucideIcon; quantity: string; unit: string }> = {
  build: { icon: Factory, quantity: "", unit: "" },
  invention: { icon: FlaskConical, quantity: "Attempts", unit: "attempts" },
  fit: { icon: Rocket, quantity: "Ships", unit: "ships" },
};

function summaryOf(list: ShoppingList): string {
  const parts = [list.epics.length > 0 ? `${list.epics.length} ${list.epics.length === 1 ? "Epic" : "Epics"}` : ""];
  for (const kind of ["build", "invention", "fit"] as const) {
    const total = list.entries.filter((entry) => entry.kind === kind).length;
    if (total > 0) parts.push(`${total} ${kind}${total === 1 ? "" : "s"}`);
  }
  return parts.filter(Boolean).join(", ");
}

function Shortage({ shortItems, problem }: { shortItems: number; problem?: string | null }) {
  if (problem) return <span className="text-warning" title={problem}>Incomplete</span>;
  if (shortItems === 0) return <span className="text-muted">Covered</span>;
  return <span className="text-warning">{shortItems.toLocaleString("en-US")} {shortItems === 1 ? "item" : "items"} short</span>;
}

function SourceRow({ icon: Icon, name, to, extra, children }: { icon: LucideIcon; name: string; to?: string; extra?: ReactNode; children: ReactNode }) {
  return (
    <li className="flex min-h-7 items-center gap-2 border-b border-border px-3 last:border-b-0">
      <Icon aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-muted" />
      <span className="flex min-w-0 flex-1 items-center gap-2">
        {to ? (
          <Link className={`flex min-w-0 items-center gap-1 text-primary hover:underline ${focusRing}`} to={to}>
            <Private className="truncate">{name}</Private>
            <ArrowUpRight aria-hidden="true" className="h-3 w-3 shrink-0" />
          </Link>
        ) : (
          <Private className="truncate">{name}</Private>
        )}
        {extra}
      </span>
      {children}
    </li>
  );
}

/** What the list is for: open Epics, then everything added to it. Items added
 * by hand are changed on their own rows. */
export function ShoppingListSources({
  list,
  open,
  narrow,
  onToggle,
  onIncludeEpics,
  onQuantity,
  onDone,
}: {
  list: ShoppingList;
  open: boolean;
  narrow: boolean;
  onToggle: () => void;
  onIncludeEpics: (include: boolean) => void;
  onQuantity: (id: string, quantity: number) => void;
  onDone: (id: string) => void;
}) {
  const Chevron = open ? ChevronDown : ChevronRight;
  const entries = list.entries.filter((entry) => entry.kind !== "items");
  return (
    <section className="border-b border-border">
      <button
        aria-expanded={open}
        className={`flex min-h-8 w-full items-center gap-2 px-3 text-left hover:bg-hover ${focusRing}`}
        onClick={onToggle}
        type="button"
      >
        <Chevron aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
        <span className="font-semibold">What it’s for</span>
        {open ? null : <span className="ml-auto truncate text-muted">{summaryOf(list) || "Nothing added"}</span>}
      </button>
      {open ? (
        <>
          {list.epics.length + entries.length > 0 ? (
            <ul className="max-h-40 overflow-y-auto border-t border-border">
              {list.epics.map((epic) => (
                <SourceRow icon={Layers} key={epic.orderId} name={epic.displayName} to={`/board?epic=${epic.orderId}`}>
                  <Shortage shortItems={epic.shortItems} />
                  {/* Keeps the shortage in line with the rows that have Done. */}
                  <span aria-hidden="true" className="invisible">Done</span>
                </SourceRow>
              ))}
              {entries.map((entry) => {
                const kind = KINDS[entry.kind as keyof typeof KINDS];
                return (
                  <SourceRow
                    extra={
                      kind.unit ? (
                        <span className="flex shrink-0 items-center gap-1 text-muted">
                          <QuantityInput
                            className="h-6 w-14"
                            label={`${kind.quantity}: ${entry.label}`}
                            max={ENTRY_QUANTITY_MAX}
                            min={1}
                            onCommit={(quantity) => onQuantity(entry.id, quantity)}
                            value={entry.quantity}
                          />
                          {narrow ? null : entry.quantity === 1 ? kind.unit.slice(0, -1) : kind.unit}
                        </span>
                      ) : null
                    }
                    icon={kind.icon}
                    key={entry.id}
                    name={entry.label}
                    to={entry.buildId ? `/builds/${entry.buildId}` : undefined}
                  >
                    <Shortage problem={entry.problem} shortItems={entry.shortItems} />
                    <button
                      aria-label={`Mark ${entry.label} done`}
                      className={`text-primary hover:underline ${focusRing}`}
                      onClick={() => onDone(entry.id)}
                      title="Take it off the list"
                      type="button"
                    >
                      Done
                    </button>
                  </SourceRow>
                );
              })}
            </ul>
          ) : (
            <p className="border-t border-border px-3 py-1.5 text-muted">No builds, invention runs or fittings added.</p>
          )}
          <div className="flex min-h-8 flex-wrap items-center gap-x-3 border-t border-border px-3">
            <button
              aria-checked={list.includeEpics}
              className={`inline-flex items-center gap-2 ${focusRing}`}
              onClick={() => onIncludeEpics(!list.includeEpics)}
              role="switch"
              type="button"
            >
              <span aria-hidden="true" className={`relative h-4 w-7 border ${list.includeEpics ? "border-primary bg-primary/30" : "border-border bg-panel-strong"}`}>
                <span className={`absolute top-0.5 h-2.5 w-2.5 bg-foreground ${list.includeEpics ? "right-0.5" : "left-0.5"}`} />
              </span>
              Include open Epics
            </button>
            {list.includeEpics ? null : <span className="text-muted">Epics still get stock first.</span>}
          </div>
        </>
      ) : null}
    </section>
  );
}
