import { ArrowUpRight, ChevronDown, ChevronRight, Factory, FlaskConical, Layers, Rocket, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";

import type { ShoppingEntry, ShoppingList } from "../../api/shopping-list";
import { Private } from "../../observability/private";
import { count, focusRing } from "./shopping-list-format";

type Kind = Exclude<ShoppingEntry["kind"], "items">;

const KINDS: Record<Kind, { icon: LucideIcon; one: string; many: string }> = {
  epic: { icon: Layers, one: "Epic", many: "Epics" },
  build: { icon: Factory, one: "build", many: "builds" },
  invention: { icon: FlaskConical, one: "invention", many: "inventions" },
  fit: { icon: Rocket, one: "fit", many: "fits" },
};

type Source = ShoppingEntry & { kind: Kind };

/** Everything but the loose items, which are changed on their own rows. */
function sourcesOf(list: ShoppingList): Source[] {
  return list.entries.filter((entry): entry is Source => entry.kind !== "items");
}

function summaryOf(sources: Source[]): string {
  return (Object.keys(KINDS) as Kind[])
    .map((kind) => {
      const total = sources.filter((source) => source.kind === kind).length;
      return total > 0 ? `${total} ${total === 1 ? KINDS[kind].one : KINDS[kind].many}` : "";
    })
    .filter(Boolean)
    .join(", ");
}

/** What the quantity counts: `× 2`, `28 attempts` or `3 ships`. */
function amountOf({ kind, quantity }: Source): string | null {
  const units = quantity === 1 ? "" : "s";
  if (kind === "invention") return `${count(quantity)} attempt${units}`;
  if (kind === "fit") return `${count(quantity)} ship${units}`;
  return quantity > 1 ? `× ${count(quantity)}` : null;
}

function linkOf({ buildId, orderId }: Source): string | undefined {
  if (buildId) return `/builds/${buildId}`;
  return orderId ? `/board?epic=${orderId}` : undefined;
}

function LeftToBuy({ items, itemsToBuy }: Source) {
  if (items === 0) return <span className="text-muted">Covered by stock</span>;
  if (itemsToBuy === 0) return <span className="text-positive">Bought</span>;
  return <span className="text-muted">{count(itemsToBuy)} {itemsToBuy === 1 ? "item" : "items"} to buy</span>;
}

function SourceRow({ icon: Icon, name, to, amount, children }: { icon: LucideIcon; name: string; to?: string; amount: string | null; children: ReactNode }) {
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
        {amount ? <span className="shrink-0 text-muted">{amount}</span> : null}
      </span>
      {children}
    </li>
  );
}

/** What the list is for. */
export function ShoppingListSources({
  list,
  open,
  onToggle,
  onRemove,
}: {
  list: ShoppingList;
  open: boolean;
  onToggle: () => void;
  onRemove: (id: string) => void;
}) {
  const sources = sourcesOf(list);
  if (sources.length === 0) return null;
  const Chevron = open ? ChevronDown : ChevronRight;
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
        {open ? null : <span className="ml-auto truncate text-muted">{summaryOf(sources)}</span>}
      </button>
      {open ? (
        <ul className="max-h-40 overflow-y-auto border-t border-border">
          {sources.map((source) => (
            <SourceRow amount={amountOf(source)} icon={KINDS[source.kind].icon} key={source.id} name={source.label} to={linkOf(source)}>
              <LeftToBuy {...source} />
              <button
                aria-label={`Remove ${source.label}`}
                className={`text-primary hover:underline ${focusRing}`}
                onClick={() => onRemove(source.id)}
                title="Take off the list everything this added"
                type="button"
              >
                Remove
              </button>
            </SourceRow>
          ))}
        </ul>
      ) : null}
    </section>
  );
}
