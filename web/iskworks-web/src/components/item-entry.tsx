import { Plus } from "lucide-react";
import { useMemo, useRef, useState } from "react";

import { searchTypes, type TypeSearchResult } from "../api/sde";
import { useDebouncedLookup } from "../hooks/use-debounced-lookup";
import { EveTypeImage } from "./eve-type-image";
import { clampQuantity, parseItemList, type PendingLine } from "./shipping/shipping-state";

// The two ways a tool window takes items: one at a time, or a pasted list.

export const itemInputClass =
  "h-7 min-w-0 border border-border bg-background px-2 text-[11px] text-foreground placeholder:text-subtle focus:border-primary focus:outline-none";

/** Finds one item by name and takes its quantity. */
export function AddItem({ onAdd }: { onAdd: (type: TypeSearchResult, quantity: number) => void }) {
  const [query, setQuery] = useState("");
  const [quantity, setQuantity] = useState("1");
  const [searchFailed, setSearchFailed] = useState(false);
  const lookup = useDebouncedLookup<TypeSearchResult>(query, searchTypes, () => setSearchFailed(true));

  // Picking an item only chooses it: the quantity comes next, then Add.
  const [picked, setPicked] = useState<TypeSearchResult | null>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  const quantityInput = useRef<HTMLInputElement>(null);

  function pick(type: TypeSearchResult) {
    setPicked(type);
    setQuery(type.typeName);
    quantityInput.current?.focus();
    quantityInput.current?.select();
  }

  function add() {
    if (!picked) return;
    onAdd(picked, Math.max(1, clampQuantity(Number(quantity))));
    setPicked(null);
    setQuery("");
    setQuantity("1");
    nameInput.current?.focus();
  }

  return (
    <div className="relative flex gap-1">
      <input
        aria-label="Add an item"
        className={`${itemInputClass} flex-1`}
        onChange={(event) => {
          setSearchFailed(false);
          setPicked(null);
          setQuery(event.target.value);
        }}
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          if (picked) add();
          else if (lookup.results[0]) pick(lookup.results[0]);
        }}
        placeholder="Add an item…"
        ref={nameInput}
        value={query}
      />
      <input
        aria-label="Quantity to add"
        className={`${itemInputClass} w-20 text-right font-mono tabular-nums`}
        inputMode="numeric"
        onChange={(event) => setQuantity(event.target.value.replace(/\D/g, ""))}
        onKeyDown={(event) => {
          if (event.key === "Enter") add();
        }}
        ref={quantityInput}
        value={quantity}
      />
      <button
        className="iw-button-primary min-h-7 gap-1 px-2 text-[10px]"
        disabled={!picked}
        onClick={add}
        title={picked ? `Add ${picked.typeName}` : "Pick an item first"}
        type="button"
      >
        <Plus aria-hidden="true" className="h-3 w-3" />
        Add
      </button>
      {!picked && query.trim().length >= 2 ? (
        <ul
          aria-label="Matching items"
          className="absolute left-0 right-0 top-full z-10 mt-px max-h-56 overflow-y-auto border border-border bg-[#151b23] shadow-2xl"
        >
          {lookup.results.map((type) => (
            <li key={type.typeId}>
              <button
                className="flex h-7 w-full items-center gap-2 px-2 text-left text-[10px] hover:bg-[#1a222c] focus-visible:bg-[#1a222c] focus-visible:outline-none"
                onClick={() => pick(type)}
                type="button"
              >
                <EveTypeImage size={18} typeId={type.typeId} typeName={type.typeName} />
                <span className="truncate text-foreground">{type.typeName}</span>
                {type.groupName ? <span className="ml-auto shrink-0 text-[9px] text-subtle">{type.groupName}</span> : null}
              </button>
            </li>
          ))}
          {lookup.results.length === 0 ? (
            <li className="px-2 py-1.5 text-[10px] text-subtle">
              {searchFailed ? "Couldn't search items." : lookup.searching ? "Searching…" : "No items match."}
            </li>
          ) : null}
        </ul>
      ) : null}
    </div>
  );
}

/** Reads a pasted item list into named lines, not yet looked up. */
export function PasteList({ onAdd, onClose }: { onAdd: (lines: PendingLine[]) => void; onClose: () => void }) {
  const [text, setText] = useState("");
  const lines = useMemo(() => parseItemList(text), [text]);
  return (
    <div className="mt-1 border border-border bg-background p-2">
      <textarea
        aria-label="Item list"
        autoFocus
        className="h-28 w-full resize-y border border-border bg-panel p-2 font-mono text-[10px] text-foreground placeholder:text-subtle focus:border-primary focus:outline-none"
        onChange={(event) => setText(event.target.value)}
        placeholder={"Tritanium 12000\nDatacore - Mechanical Engineering 40\n\nor rows copied from an inventory or multibuy window"}
        value={text}
      />
      <div className="mt-1 flex items-center justify-end gap-1">
        <button className="iw-button-secondary min-h-7 text-[10px]" onClick={onClose} type="button">
          Cancel
        </button>
        <button
          className="iw-button-primary min-h-7 text-[10px]"
          disabled={lines.length === 0}
          onClick={() => {
            onAdd(lines);
            onClose();
          }}
          type="button"
        >
          {lines.length > 0 ? `Add ${lines.length.toLocaleString("en-US")} ${lines.length === 1 ? "line" : "lines"}` : "Add items"}
        </button>
      </div>
    </div>
  );
}
