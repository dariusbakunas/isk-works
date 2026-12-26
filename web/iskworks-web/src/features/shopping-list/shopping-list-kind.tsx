import { ShoppingCart } from "lucide-react";

import {
  SHOPPING_LIST_KIND,
  shoppingListWindowState,
  type ShoppingListWindowState,
} from "../../components/shopping-list/shopping-list-state";
import type { ToolWindowKind } from "../../components/tool-windows/tool-windows-context";
import { ShoppingListWindow } from "./shopping-list-window";

/** The shopping list tool window: what is left to buy for everything on it. */
export const shoppingListKind: ToolWindowKind<ShoppingListWindowState> = {
  kind: SHOPPING_LIST_KIND,
  icon: ShoppingCart,
  title: () => "Shopping list",
  defaultSize: { w: 560, h: 640 },
  minSize: { w: 400, h: 320 },
  // There is one list: opening it again keeps what is expanded.
  merge: (current) => current,
  scrollsOwnContent: true,
  launcher: {
    label: "Shopping list",
    keywords: ["shopping", "cart", "buy", "multibuy", "materials", "short", "missing"],
    initialState: shoppingListWindowState,
  },
  render: (props) => <ShoppingListWindow {...props} />,
};
