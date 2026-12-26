import { useEffect, useRef, useState } from "react";

import { itemInputClass } from "../../components/item-entry";

/** A whole number that is saved when the field is left or Enter is pressed;
 * Escape puts the old one back. */
export function QuantityInput({
  value,
  label,
  min,
  max,
  onCommit,
  className = "",
}: {
  value: number;
  label: string;
  min: number;
  max: number;
  onCommit: (value: number) => void;
  className?: string;
}) {
  // What was typed stays until the new value comes back from the server.
  const [draft, setDraft] = useState<string | null>(null);
  const dropped = useRef(false);
  useEffect(() => setDraft(null), [value]);

  function commit() {
    if (dropped.current || !draft) {
      dropped.current = false;
      setDraft(null);
      return;
    }
    const next = Math.min(max, Math.max(min, Number(draft)));
    if (next === value) setDraft(null);
    else {
      setDraft(String(next));
      onCommit(next);
    }
  }

  return (
    <input
      aria-label={label}
      className={`${itemInputClass} text-right font-mono tabular-nums ${className}`}
      inputMode="numeric"
      onBlur={commit}
      onChange={(event) => setDraft(event.target.value.replace(/\D/g, ""))}
      onFocus={(event) => event.target.select()}
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
        // The window blurs the field on Escape.
        if (event.key === "Escape") dropped.current = true;
      }}
      value={draft === null ? value.toLocaleString("en-US") : draft === "" ? "" : Number(draft).toLocaleString("en-US")}
    />
  );
}
