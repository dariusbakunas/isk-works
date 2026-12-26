import { Info, ShoppingCart } from "lucide-react";
import type { ReactNode } from "react";

import { SHOPPING_LIST_KIND } from "../components/shopping-list/shopping-list-state";
import { ToolWindowLayer } from "../components/tool-windows/tool-window-layer";
import { ToolWindowsProvider, type ToolWindowKind } from "../components/tool-windows/tool-windows-context";
import { TYPE_INFO_KIND, currentEntry, mergeTypeInfo, type TypeInfoWindowState } from "../components/type-info/type-info-state";

/** A Type Info stand-in for page tests: titled by the type, no fetching. */
export const stubTypeInfoKind: ToolWindowKind<TypeInfoWindowState> = {
  kind: TYPE_INFO_KIND,
  icon: Info,
  title: (state) => currentEntry(state).name ?? `Type ${currentEntry(state).typeId}`,
  defaultSize: { w: 480, h: 560 },
  minSize: { w: 360, h: 280 },
  merge: mergeTypeInfo,
  render: ({ state }) => <p>Type {currentEntry(state).typeId}</p>,
};

/** A shopping list stand-in: only its title. */
export const stubShoppingListKind: ToolWindowKind<unknown> = {
  kind: SHOPPING_LIST_KIND,
  icon: ShoppingCart,
  title: () => "Shopping list",
  defaultSize: { w: 560, h: 640 },
  minSize: { w: 400, h: 320 },
  render: () => null,
};

const STUB_KINDS = [stubTypeInfoKind, stubShoppingListKind];

/** Renders `children` with tool windows (the stub kinds) available. */
export function WithToolWindows({ children }: { children: ReactNode }) {
  return (
    <ToolWindowsProvider kinds={STUB_KINDS}>
      {children}
      <ToolWindowLayer />
    </ToolWindowsProvider>
  );
}
