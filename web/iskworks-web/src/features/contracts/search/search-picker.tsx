import { X, type LucideIcon } from "lucide-react";
import { useEffect, useId, useState, type ReactNode } from "react";

import { useLoad } from "../../../hooks/use-load";

/**
 * A search box that picks one thing (an item, a system, a location). While
 * it isn't being typed in it shows the pick, with a button to clear it.
 */
export function SearchPicker<T>({
  label,
  placeholder,
  icon: Icon,
  selectedName,
  search,
  optionKey,
  renderOption,
  onPick,
  className = "w-56",
}: {
  label: string;
  placeholder: string;
  icon: LucideIcon;
  selectedName: string | null;
  search: (query: string, signal: AbortSignal) => Promise<T[]>;
  optionKey: (option: T) => string;
  renderOption: (option: T) => ReactNode;
  onPick: (option: T | null) => void;
  className?: string;
}) {
  const listId = useId();
  const [text, setText] = useState("");
  const [editing, setEditing] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);

  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(text.trim()), 200);
    return () => window.clearTimeout(timer);
  }, [text]);

  const searching = editing && query.length >= 2;
  const results = useLoad(searching ? (signal) => search(query, signal) : null, `${label}:${query}`);
  const options = searching ? results.data ?? [] : [];

  function pick(option: T | null) {
    setEditing(false);
    setText("");
    setQuery("");
    setActive(0);
    onPick(option);
  }

  return (
    <div className={`relative max-w-full ${className}`}>
      <Icon aria-hidden="true" className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-muted" />
      <input
        aria-activedescendant={searching && options[active] ? `${listId}-${active}` : undefined}
        aria-autocomplete="list"
        aria-controls={listId}
        aria-expanded={searching}
        aria-label={label}
        className={`iw-input w-full pl-7 ${selectedName ? "pr-7" : ""} ${selectedName && !editing ? "text-primary" : ""}`}
        onBlur={() => setEditing(false)}
        onChange={(event) => {
          setEditing(true);
          setText(event.target.value);
          setActive(0);
        }}
        onFocus={() => setEditing(true)}
        onKeyDown={(event) => {
          if (event.key === "Escape") event.currentTarget.blur();
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setActive((index) => Math.max(0, Math.min(options.length - 1, index + (event.key === "ArrowDown" ? 1 : -1))));
          }
          if (event.key === "Enter" && options[active]) {
            event.preventDefault();
            pick(options[active]);
          }
        }}
        placeholder={editing && selectedName ? selectedName : placeholder}
        role="combobox"
        value={editing ? text : selectedName ?? ""}
      />
      {selectedName && !editing ? (
        <button
          aria-label={`Clear ${label.toLowerCase()}`}
          className="absolute right-1 top-1/2 grid h-6 w-6 -translate-y-1/2 place-items-center text-muted hover:text-foreground"
          onClick={() => pick(null)}
          type="button"
        >
          <X aria-hidden="true" className="h-3.5 w-3.5" />
        </button>
      ) : null}
      {searching ? (
        <ul
          aria-label={label}
          className="absolute left-0 top-full z-30 mt-1 max-h-72 min-w-full overflow-y-auto border border-border bg-panel shadow-2xl"
          id={listId}
          role="listbox"
        >
          {results.loading ? (
            <li className="px-2 py-1.5 text-xs text-muted">Searching…</li>
          ) : results.errorMessage ? (
            <li className="px-2 py-1.5 text-xs text-danger" role="alert">{results.errorMessage}</li>
          ) : options.length === 0 ? (
            <li className="px-2 py-1.5 text-xs text-muted">No matches</li>
          ) : (
            options.map((option, index) => (
              <li
                aria-selected={index === active}
                className={`flex cursor-pointer items-center gap-2 whitespace-nowrap px-2 py-1.5 text-xs ${index === active ? "bg-panel-strong" : "hover:bg-panel-strong"}`}
                id={`${listId}-${index}`}
                key={optionKey(option)}
                // Before the input's blur, which would close the list.
                onMouseDown={(event) => {
                  event.preventDefault();
                  pick(option);
                }}
                role="option"
              >
                {renderOption(option)}
              </li>
            ))
          )}
        </ul>
      ) : null}
    </div>
  );
}
