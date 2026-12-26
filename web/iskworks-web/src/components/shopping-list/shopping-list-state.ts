import { useEffect } from "react";

import { useStableCallback } from "../../hooks/use-stable-callback";

/** The tool window kind the shopping list registers as. */
export const SHOPPING_LIST_KIND = "shopping-list";

/** What the window remembers: only what is expanded. The list itself is on
 * the server. */
export interface ShoppingListWindowState {
  /** The items whose detail is open. */
  openItems: number[];
  sourcesOpen: boolean;
  coveredOpen: boolean;
}

export function shoppingListWindowState(): ShoppingListWindowState {
  return { openItems: [], sourcesOpen: true, coveredOpen: false };
}

/** Stored state, made safe to render. */
export function normalizeShoppingListState(state: unknown): ShoppingListWindowState {
  const value = (state ?? {}) as Partial<ShoppingListWindowState>;
  return {
    openItems: Array.isArray(value.openItems) ? value.openItems : [],
    sourcesOpen: value.sourcesOpen !== false,
    coveredOpen: value.coveredOpen === true,
  };
}

const listeners = new Set<() => void>();

/** Tells everything that shows the list that it changed on the server. */
export function shoppingListChanged(): void {
  for (const listener of [...listeners]) listener();
}

/** Calls `callback` whenever the list changed. */
export function useShoppingListChanges(callback: () => void): void {
  const latest = useStableCallback(callback);
  useEffect(() => {
    listeners.add(latest);
    return () => {
      listeners.delete(latest);
    };
  }, [latest]);
}
