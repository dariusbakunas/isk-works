import { ChevronDown, Globe2 } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";

import type { RegionCoverage } from "../../../api/contract-search";
import { indexStatus, type RegionOption } from "./search-format";

/** Several regions at once, each with its index state ("listed 12 min ago ·
 * 32,266", "indexing · 1,240 items pending", "not indexed yet"). At least
 * one stays picked. */
export function RegionPicker({
  options,
  selected,
  nowMs,
  onChange,
}: {
  options: RegionOption[];
  selected: number[];
  nowMs: number;
  onChange: (regionIds: number[]) => void;
}) {
  const panelId = useId();
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState("");
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (event: MouseEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [open]);

  // The order is set when the panel opens, so ticking a box (or the index
  // state a new search brings back) doesn't move rows under the pointer.
  const [order, setOrder] = useState<number[]>([]);

  const name = (regionId: number) => options.find((option) => option.regionId === regionId)?.regionName ?? `Region ${regionId}`;
  const needle = filter.trim().toLowerCase();
  const position = (option: RegionOption) => {
    const index = order.indexOf(option.regionId);
    return index === -1 ? order.length : index;
  };
  const shown = options
    .filter((option) => !needle || option.regionName.toLowerCase().includes(needle))
    .sort((a, b) => position(a) - position(b) || a.regionName.localeCompare(b.regionName));

  function toggleOpen() {
    if (!open) setOrder(openingOrder(options, selected));
    setOpen(!open);
  }

  function toggle(regionId: number) {
    if (!selected.includes(regionId)) onChange([...selected, regionId]);
    else if (selected.length > 1) onChange(selected.filter((id) => id !== regionId));
  }

  return (
    <div
      className="relative"
      onKeyDown={(event) => {
        if (event.key === "Escape" && open) {
          event.stopPropagation();
          setOpen(false);
        }
      }}
      ref={root}
    >
      <button
        aria-controls={panelId}
        aria-expanded={open}
        aria-label="Regions"
        className="iw-input inline-flex w-auto items-center gap-1.5"
        onClick={toggleOpen}
        type="button"
      >
        <Globe2 aria-hidden="true" className="h-3.5 w-3.5 text-muted" />
        <span className="max-w-40 truncate">{name(selected[0])}</span>
        {selected.length > 1 ? <span className="text-muted">+{selected.length - 1}</span> : null}
        <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 text-muted" />
      </button>
      {open ? (
        <div
          className="absolute left-0 top-full z-30 mt-1 w-[26rem] max-w-[calc(100vw-1.5rem)] border border-border bg-panel shadow-2xl"
          id={panelId}
        >
          <div className="border-b border-border p-1.5">
            <input
              aria-label="Find a region"
              autoFocus
              className="iw-input w-full"
              onChange={(event) => setFilter(event.target.value)}
              placeholder="Find a region…"
              value={filter}
            />
          </div>
          <div className="flex justify-between border-b border-border px-2 py-1 text-[0.625rem] font-semibold uppercase tracking-wider text-muted">
            <span>Region</span>
            <span>Index status</span>
          </div>
          <ul aria-label="Regions" className="max-h-80 overflow-y-auto">
            {shown.map((option) => (
              <li key={option.regionId}>
                <label className="flex cursor-pointer items-center justify-between gap-3 border-b border-border px-2 py-1.5 text-xs last:border-0 hover:bg-panel-strong">
                  <span className="flex items-center gap-2">
                    <input aria-label={option.regionName} checked={selected.includes(option.regionId)} onChange={() => toggle(option.regionId)} type="checkbox" />
                    {option.regionName}
                  </span>
                  <RegionStatus coverage={option.coverage} nowMs={nowMs} />
                </label>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}

/** Picked and indexed regions first, then the rest, each by name. */
function openingOrder(options: RegionOption[], selected: number[]): number[] {
  const rank = (option: RegionOption) => (selected.includes(option.regionId) ? 0 : option.coverage ? 1 : 2);
  return [...options].sort((a, b) => rank(a) - rank(b) || a.regionName.localeCompare(b.regionName)).map((option) => option.regionId);
}

function RegionStatus({ coverage, nowMs }: { coverage: RegionCoverage | null; nowMs: number }) {
  const status = indexStatus(coverage, nowMs);
  return <span className={`whitespace-nowrap ${status.tone === "warning" ? "text-warning" : "text-muted"}`}>{status.text}</span>;
}
