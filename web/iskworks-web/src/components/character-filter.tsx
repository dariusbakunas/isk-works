import { Check, ChevronDown, Users } from "lucide-react";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";

import { CharacterName, PRIVATE_ATTR } from "../observability/private";

export interface CharacterFilterOption {
  connectionId: string;
  characterName: string;
  /** A short caveat under the name, e.g. "No calendar access". */
  note?: string;
}

/** Character swatches reuse the category palette, by position in the roster. */
export function characterColor(index: number): string {
  return `var(--color-cat-${(index % 8) + 1})`;
}

/**
 * The selection a `CharacterFilter` shows for a page that stores the
 * characters it hides rather than the ones it shows.
 */
export function shownCharacterIds(characters: CharacterFilterOption[], hidden: ReadonlySet<string>): string[] {
  if (!characters.some(({ connectionId }) => hidden.has(connectionId))) return [];
  return characters.filter(({ connectionId }) => !hidden.has(connectionId)).map(({ connectionId }) => connectionId);
}

/** The inverse of `shownCharacterIds`: who to hide for a selection. */
export function hiddenCharacterIds(characters: CharacterFilterOption[], selected: string[]): string[] {
  if (selected.length === 0) return [];
  return characters.filter(({ connectionId }) => !selected.includes(connectionId)).map(({ connectionId }) => connectionId);
}

/**
 * The character multi-select for any view that filters on characters.
 * An empty `selected` means every character; selecting them all one by one
 * reports the same empty list.
 */
export function CharacterFilter({
  characters,
  selected,
  onChange,
}: {
  characters: CharacterFilterOption[];
  selected: string[];
  onChange: (connectionIds: string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);

  useEffect(() => {
    if (!open) return;
    itemRefs.current[0]?.focus();
    const close = () => {
      triggerRef.current?.focus();
      setOpen(false);
    };
    const onPointerDown = (event: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) close();
    };
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const single = selected.length === 1 ? characters.find(({ connectionId }) => connectionId === selected[0]) : undefined;
  const summary = selected.length > 0
    ? single?.characterName ?? `${selected.length} characters`
    : characters.length === 1 ? characters[0].characterName : `All ${characters.length} chars`;

  function toggle(connectionId: string) {
    // From "all", picking one narrows to just that one; emptying goes back to all.
    const next = selected.length === 0
      ? [connectionId]
      : selected.includes(connectionId)
        ? selected.filter((id) => id !== connectionId)
        : [...selected, connectionId];
    onChange(next.length === characters.length ? [] : next);
  }

  function handleMenuKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const count = characters.length + 1;
    const current = itemRefs.current.indexOf(document.activeElement as HTMLButtonElement);
    const direction = event.key === "ArrowDown" ? 1 : -1;
    itemRefs.current[(current + direction + count) % count]?.focus();
  }

  return (
    <div className="relative" ref={rootRef}>
      <button
        aria-expanded={open}
        aria-haspopup="menu"
        aria-label={`Filter by character: ${summary}`}
        className="iw-character-filter-trigger"
        disabled={characters.length === 0}
        onClick={() => setOpen((value) => !value)}
        ref={triggerRef}
        type="button"
      >
        <span aria-hidden="true" className="flex -space-x-1.5">
          {characters
            .map((character, index) => ({ character, index }))
            .filter(({ character }) => selected.length === 0 || selected.includes(character.connectionId))
            .slice(0, 4)
            .map(({ character, index }) => (
              <span
                className="grid h-4 w-4 place-items-center rounded-full border border-panel-strong text-[0.5rem] font-bold text-background"
                key={character.connectionId}
                style={{ background: characterColor(index) }}
              >
                {character.characterName.charAt(0)}
              </span>
            ))}
          {characters.length === 0 ? <Users className="h-3 w-3" /> : null}
        </span>
        <span className="max-w-32 truncate" {...PRIVATE_ATTR}>{summary}</span>
        <ChevronDown aria-hidden="true" className="h-3 w-3" />
      </button>
      {open ? (
        <div className="iw-character-filter-menu" onKeyDown={handleMenuKeyDown} role="menu">
          <button
            className="iw-character-filter-option"
            onClick={() => onChange([])}
            ref={(node) => { itemRefs.current[0] = node; }}
            role="menuitem"
            type="button"
          >
            <span className="w-4">{selected.length === 0 ? <Check aria-hidden="true" className="h-3 w-3 text-primary" /> : null}</span>
            All characters
          </button>
          {characters.map((character, index) => {
            const checked = selected.length === 0 || selected.includes(character.connectionId);
            return (
              <button
                aria-checked={checked}
                aria-label={character.note ? `${character.characterName}, ${character.note.toLowerCase()}` : character.characterName}
                className="iw-character-filter-option"
                key={character.connectionId}
                onClick={() => toggle(character.connectionId)}
                ref={(node) => { itemRefs.current[index + 1] = node; }}
                role="menuitemcheckbox"
                type="button"
              >
                <span className="w-4">{checked ? <Check aria-hidden="true" className="h-3 w-3 text-primary" /> : null}</span>
                <span aria-hidden="true" className="h-2 w-2 shrink-0 rounded-full" style={{ background: characterColor(index) }} />
                <span className="min-w-0">
                  <CharacterName className="block truncate" name={character.characterName} />
                  {character.note ? <span className="block text-[0.625rem] text-muted">{character.note}</span> : null}
                </span>
              </button>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
