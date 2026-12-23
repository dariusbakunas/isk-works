import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { Check, ChevronRight, Search, X } from "lucide-react";

import { MAX_TARGETS, type PlannerProduct } from "../../../../api/pi-planner";
import { EveTypeImage } from "../../../../components/eve-type-image";
import { cleanAmount, type ProductPick } from "./planner-format";

const TITLE = "What do you want to make?";
const TIERS = [4, 3, 2, 1] as const;

function Tier({ tier }: { tier: number }) {
  return <span className="shrink-0 rounded-sm border border-border px-1 text-[0.65rem] text-muted">P{tier}</span>;
}

/** Decorative: the name always stands next to it. */
export function TypeIcon({ name, typeId }: { name: string; typeId: number }) {
  return (
    <span aria-hidden="true" className="shrink-0">
      <EveTypeImage size={20} typeId={typeId} typeName={name} />
    </span>
  );
}

function PickChip({
  name,
  onAmount,
  onRemove,
  pick,
  tier,
}: {
  name: string;
  onAmount: (perWeek: string | null) => void;
  onRemove: () => void;
  pick: ProductPick;
  tier: number | null;
}) {
  const errorId = useId();
  const stored = pick.perWeek ?? "";
  const [text, setText] = useState(stored);
  useEffect(() => setText(stored), [stored]);
  // Escape blurs after reverting; that blur must not keep the typed amount.
  const reverting = useRef(false);
  const invalid = text !== "" && cleanAmount(text) === null;

  const commit = () => {
    if (reverting.current) {
      reverting.current = false;
      return;
    }
    if (invalid) return;
    const amount = cleanAmount(text);
    setText(amount ?? "");
    if (amount !== pick.perWeek) onAmount(amount);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      commit();
    } else if (event.key === "Escape") {
      // Not the sheet's Escape: it only gives up this amount.
      event.stopPropagation();
      reverting.current = true;
      setText(stored);
      event.currentTarget.blur();
    }
  };

  return (
    <div className="min-w-0">
      <div
        className={`flex h-8 min-w-0 items-center gap-1.5 rounded-md border bg-background pl-1.5 ${
          invalid ? "border-destructive" : "border-border"
        }`}
      >
        <TypeIcon name={name} typeId={pick.typeId} />
        <span className="min-w-0 truncate text-xs font-semibold">{name}</span>
        {tier === null ? null : <Tier tier={tier} />}
        <span className="ml-auto flex items-center gap-1 border-l border-border pl-1.5">
          <input
            aria-describedby={invalid ? errorId : undefined}
            aria-invalid={invalid || undefined}
            aria-label={`${name} amount per week`}
            className="h-6 w-20 rounded-sm bg-transparent px-1 text-right font-mono text-xs outline-none placeholder:font-sans placeholder:text-faint focus:ring-2 focus:ring-primary/60"
            inputMode="numeric"
            onBlur={commit}
            onChange={(event) => setText(event.target.value.replace(/\D/g, "").slice(0, 8))}
            onKeyDown={onKeyDown}
            placeholder="any amount"
            title={text === "" ? "Plans at least one factory's output, then more if it pays." : undefined}
            value={text}
          />
          <span className="text-xs text-muted">/week</span>
        </span>
        <button
          aria-label={`Remove ${name}`}
          className="grid h-full w-7 shrink-0 place-items-center text-muted hover:text-foreground"
          onClick={onRemove}
          type="button"
        >
          <X aria-hidden="true" className="h-3.5 w-3.5" />
        </button>
      </div>
      {invalid ? (
        <p className="mt-0.5 text-xs text-destructive" id={errorId}>
          Must be above 0
        </p>
      ) : null}
    </div>
  );
}

function ProductSearch({
  onAdd,
  picks,
  products,
}: {
  onAdd: (typeId: number) => void;
  picks: ProductPick[];
  /** `null` until they are loaded. */
  products: PlannerProduct[] | null;
}) {
  const listId = useId();
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const full = picks.length >= MAX_TARGETS;
  const needle = query.trim().toLowerCase();
  const picked = new Set(picks.map((pick) => pick.typeId));
  const groups = TIERS.map((tier) => ({
    tier,
    products: (products ?? []).filter(
      (product) => product.tier === tier && product.name.toLowerCase().includes(needle),
    ),
  })).filter((group) => group.products.length > 0);
  const choices = groups.flatMap((group) => group.products).filter((product) => !picked.has(product.typeId));
  const hot = choices[Math.min(active, choices.length - 1)];
  const shown = open && !full && products !== null;
  const optionId = (typeId: number) => `${listId}-${typeId}`;

  const add = (typeId: number) => {
    onAdd(typeId);
    setQuery("");
    setActive(0);
    setOpen(false);
  };
  const move = (step: number) => {
    const next = shown ? Math.max(0, Math.min(choices.length - 1, active + step)) : 0;
    setOpen(true);
    setActive(next);
    const typeId = choices[next]?.typeId;
    if (typeId !== undefined) document.getElementById(optionId(typeId))?.scrollIntoView?.({ block: "nearest" });
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      move(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (shown && hot) add(hot.typeId);
    } else if (event.key === "Escape" && shown) {
      event.stopPropagation();
      setOpen(false);
    }
  };

  return (
    <div className="relative w-full md:w-60">
      <Search
        aria-hidden="true"
        className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted"
      />
      <input
        aria-activedescendant={shown && hot ? optionId(hot.typeId) : undefined}
        aria-autocomplete="list"
        aria-controls={shown ? listId : undefined}
        aria-expanded={shown}
        aria-label="Add a product"
        className="iw-input min-h-8 pl-7 text-sm"
        disabled={full || products === null}
        onBlur={() => setOpen(false)}
        onChange={(event) => {
          setQuery(event.target.value);
          setActive(0);
          setOpen(true);
        }}
        onClick={() => setOpen(true)}
        onKeyDown={onKeyDown}
        placeholder={full ? `${MAX_TARGETS} products at most` : "Add a product…"}
        role="combobox"
        value={query}
      />
      {shown ? (
        <div
          aria-label="Products by tier"
          className="absolute left-0 top-full z-40 mt-1 max-h-80 w-full overflow-y-auto rounded-md border border-border bg-panel-strong shadow-xl md:w-72"
          id={listId}
          // Pressing the list, or its scrollbar, must not blur the search.
          onMouseDown={(event) => event.preventDefault()}
          role="listbox"
        >
          {groups.map((group) => (
            <div aria-label={`P${group.tier}`} key={group.tier} role="group">
              <div aria-hidden="true" className="bg-background px-2 py-1 text-[0.65rem] font-semibold text-muted">
                P{group.tier}
              </div>
              {group.products.map((product) => {
                const isPicked = picked.has(product.typeId);
                return (
                  <div
                    aria-disabled={isPicked || undefined}
                    aria-selected={isPicked}
                    className={`flex min-h-8 items-center gap-2 px-2 text-sm ${
                      isPicked ? "text-muted" : "cursor-pointer hover:bg-primary/10"
                    } ${product === hot ? "bg-primary/15" : ""}`}
                    id={optionId(product.typeId)}
                    key={product.typeId}
                    onClick={() => {
                      if (!isPicked) add(product.typeId);
                    }}
                    role="option"
                  >
                    <TypeIcon name={product.name} typeId={product.typeId} />
                    <span className="min-w-0 flex-1 truncate">{product.name}</span>
                    {isPicked ? <Check aria-hidden="true" className="h-3.5 w-3.5 text-positive" /> : null}
                    <Tier tier={product.tier} />
                  </div>
                );
              })}
            </div>
          ))}
          {groups.length === 0 ? <p className="p-2 text-sm text-muted">No matching products.</p> : null}
        </div>
      ) : null}
    </div>
  );
}

interface PickerProps {
  onChange: (picks: ProductPick[]) => void;
  picks: ProductPick[];
  /** `null` until they are loaded. */
  products: PlannerProduct[] | null;
}

function nameOf(products: PlannerProduct[] | null, typeId: number): string {
  if (products === null) return "Loading…";
  return products.find((product) => product.typeId === typeId)?.name ?? `Type ${typeId}`;
}

function PickerFields({ onChange, picks, products }: PickerProps) {
  return (
    <>
      <ProductSearch
        onAdd={(typeId) => onChange([...picks, { typeId, perWeek: null }])}
        picks={picks}
        products={products}
      />
      {picks.map((pick) => (
        <PickChip
          key={pick.typeId}
          name={nameOf(products, pick.typeId)}
          onAmount={(perWeek) =>
            onChange(picks.map((other) => (other.typeId === pick.typeId ? { ...other, perWeek } : other)))
          }
          onRemove={() => onChange(picks.filter((other) => other.typeId !== pick.typeId))}
          pick={pick}
          tier={products?.find((product) => product.typeId === pick.typeId)?.tier ?? null}
        />
      ))}
      {picks.length > 1 ? (
        <button className="h-8 text-xs text-primary hover:underline" onClick={() => onChange([])} type="button">
          Clear all
        </button>
      ) : null}
      {picks.length === 0 ? (
        <p className="flex min-h-8 items-center text-xs text-muted">Leave empty to plan the most profitable mix.</p>
      ) : null}
    </>
  );
}

function PickerSheet({ onClose, ...fields }: PickerProps & { onClose: () => void }) {
  const titleId = useId();
  const frame = useRef<HTMLElement>(null);
  // Not the search box: focusing it would open the phone's keyboard at once.
  useEffect(() => frame.current?.focus(), []);
  return (
    <div className="fixed inset-0 z-50 flex items-end bg-black/70 md:hidden" role="presentation">
      <section
        aria-labelledby={titleId}
        aria-modal="true"
        className="iw-dialog iw-dialog-frame h-[80dvh] w-full rounded-b-none p-4 outline-none"
        onKeyDown={(event) => {
          if (event.key === "Escape") onClose();
        }}
        ref={frame}
        role="dialog"
        tabIndex={-1}
      >
        <h2 className="text-base font-semibold" id={titleId}>
          {TITLE}
        </h2>
        <div className="iw-dialog-body mt-3 flex flex-col gap-2">
          <PickerFields {...fields} />
        </div>
        <div className="iw-dialog-footer">
          <button className="iw-button-primary" onClick={onClose} type="button">
            Done
          </button>
        </div>
      </section>
    </div>
  );
}

/** The products to make, picked before anything else. None plans the best mix. */
export function ProductPicker({
  error,
  onRetry,
  ...fields
}: PickerProps & {
  /** Why the products could not be loaded. */
  error: string | null;
  onRetry: () => void;
}) {
  const [sheet, setSheet] = useState(false);
  const summary = useRef<HTMLButtonElement>(null);
  const { picks, products } = fields;
  const names = picks.map((pick) => nameOf(products, pick.typeId)).join(", ");
  return (
    <section aria-label={TITLE} className="iw-panel mb-3 px-3 py-2">
      <div className="flex flex-col gap-x-3 gap-y-1 md:flex-row md:items-start">
        <h2 className="shrink-0 text-sm font-semibold md:leading-8">{TITLE}</h2>
        <button
          aria-label={names ? `Products: ${names}` : undefined}
          className="iw-input flex items-center justify-between gap-2 text-left md:hidden"
          onClick={() => setSheet(true)}
          ref={summary}
          type="button"
        >
          <span className={`min-w-0 truncate ${names ? "" : "text-muted"}`}>{names || "Add a product…"}</span>
          <ChevronRight aria-hidden="true" className="h-4 w-4 shrink-0 text-muted" />
        </button>
        <div className="hidden min-w-0 flex-1 flex-wrap items-start gap-2 md:flex">
          <PickerFields {...fields} />
        </div>
      </div>
      {error ? (
        <p className="mt-1 text-xs text-destructive">
          Products could not be loaded. {error}{" "}
          <button className="underline" onClick={onRetry} type="button">
            Retry
          </button>
        </p>
      ) : null}
      {sheet ? (
        <PickerSheet
          {...fields}
          onClose={() => {
            setSheet(false);
            summary.current?.focus();
          }}
        />
      ) : null}
    </section>
  );
}
