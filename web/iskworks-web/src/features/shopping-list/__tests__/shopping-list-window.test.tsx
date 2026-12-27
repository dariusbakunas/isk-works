import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { beforeEach, expect, test, vi } from "vitest";

import type { ShoppingItem, ShoppingList } from "../../../api/shopping-list";
import { shoppingListChanged } from "../../../components/shopping-list/shopping-list-state";
import { ToolWindowLayer } from "../../../components/tool-windows/tool-window-layer";
import { ToolWindowsProvider } from "../../../components/tool-windows/tool-windows-context";
import { ToolLaunchers } from "../../../components/tool-windows/window-dock";
import { shippingKind } from "../../shipping/shipping-kind";
import { shoppingListKind } from "../shopping-list-kind";

const api = vi.hoisted(() => ({
  getShoppingList: vi.fn(),
  addShoppingItems: vi.fn(),
  setShoppingLine: vi.fn(),
  setShoppingBought: vi.fn(),
  removeShoppingEntry: vi.fn(),
  clearShoppingList: vi.fn(),
  saveShoppingMarket: vi.fn(),
}));
const esi = vi.hoisted(() => ({ beginAuthorization: vi.fn() }));
const sde = vi.hoisted(() => ({ resolveTypes: vi.fn(), searchTypes: vi.fn() }));

vi.mock("../../../api/shopping-list", () => api);
vi.mock("../../../api/esi", async () => ({
  ...(await vi.importActual<typeof import("../../../api/esi")>("../../../api/esi")),
  ...esi,
}));
vi.mock("../../../api/sde", async () => ({
  ...(await vi.importActual<typeof import("../../../api/sde")>("../../../api/sde")),
  ...sde,
}));
vi.mock("../../../components/market-scope-selector", () => ({
  MarketScopeSelector: ({ onChange }: { onChange: (scope: { regionId: number }) => void }) => (
    <button onClick={() => onChange({ regionId: 10000043 })} type="button">Market</button>
  ),
}));

function item(typeId: number, name: string, over: Partial<ShoppingItem>): ShoppingItem {
  return {
    typeId, name, category: "Minerals", quantity: 0, bought: 0, toBuy: 0,
    unitVolumeM3: "0.01", estimatedCost: null, partialEstimate: false, sources: [],
    suggestedBuyPrice: null, ownOrderLeads: false, orders: [], purchases: [], ...over,
  };
}

const ENTRY = { quantity: 1, buildId: null, fitId: null, orderId: null, addedAt: "2026-12-26T12:00:00Z", items: 1, itemsToBuy: 1 };

const NO_TOTALS = { itemsToBuy: 0, estimatedCost: "0", volumeM3: "0", unpricedCount: 0 };

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000 - 1000).toISOString();

function list(over: Partial<ShoppingList> = {}): ShoppingList {
  return {
    market: { regionId: 10000002, locationId: 60003760, name: "Jita" },
    entries: [
      { ...ENTRY, id: "e-build", kind: "build", label: "Harpy", buildId: "b1", quantity: 2 },
      { ...ENTRY, id: "e-inv", kind: "invention", label: "Hammerhead II · Parity Decryptor", quantity: 28, items: 2, itemsToBuy: 0 },
      { ...ENTRY, id: "e-epic", kind: "epic", label: "Revelation batch", orderId: "o1", items: 0, itemsToBuy: 0 },
      { ...ENTRY, id: "e-items", kind: "items", label: "Items" },
    ],
    items: [
      item(1, "Morphite", {
        quantity: 4200, bought: 1150, toBuy: 3050, estimatedCost: "107000000", partialEstimate: true,
        sources: [
          { entryId: "e-build", label: "Harpy", quantity: 4100 },
          { entryId: "e-items", label: "Items", quantity: 100 },
        ],
      }),
      item(2, "Nanotransistors", { quantity: 175, toBuy: 175 }),
      item(3, "Tritanium", { quantity: 500, bought: 500 }),
    ],
    totals: { itemsToBuy: 2, estimatedCost: "107000000", volumeM3: "61.46", unpricedCount: 1 },
    synced: { orders: minutesAgo(12), transactions: minutesAgo(24), ordersNotAllowed: [] },
    ...over,
  };
}

const copied = vi.fn();

beforeEach(() => {
  window.localStorage.clear();
  for (const mock of [...Object.values(api), ...Object.values(esi), ...Object.values(sde)]) mock.mockReset().mockResolvedValue(undefined);
  api.getShoppingList.mockResolvedValue(list());
  sde.searchTypes.mockResolvedValue([]);
  copied.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: copied } });
});

async function open() {
  render(
    <MemoryRouter>
      <ToolWindowsProvider kinds={[shoppingListKind, shippingKind]}>
        <ToolLaunchers expanded />
        <ToolWindowLayer />
      </ToolWindowsProvider>
    </MemoryRouter>,
  );
  fireEvent.click(screen.getByRole("button", { name: "Shopping list" }));
  return screen.findByRole("dialog", { name: "Shopping list" });
}

test("shows what is left to buy, what it is for, and what is bought", async () => {
  const dialog = await open();
  const morphite = await within(dialog).findByRole("listitem", { name: "Morphite" });
  expect(morphite).toHaveTextContent("3,050");
  expect(morphite).toHaveTextContent("1,150 ticked off");
  expect(morphite).toHaveTextContent("≥ 107M");
  expect(within(dialog).getByText("1 without a price")).toBeInTheDocument();
  expect(within(dialog).getByText("61.5 m³")).toBeInTheDocument();

  const source = (name: string) => within(dialog).getByRole("button", { name: `Remove ${name}` }).closest("li")!;
  expect(source("Harpy")).toHaveTextContent("Harpy× 21 item to buy");
  expect(within(dialog).getByRole("link", { name: "Harpy" })).toHaveAttribute("href", "/builds/b1");
  expect(source("Hammerhead II · Parity Decryptor")).toHaveTextContent("28 attemptsBought");
  expect(source("Revelation batch")).toHaveTextContent("Covered by stock");
  expect(within(dialog).getByRole("link", { name: "Revelation batch" })).toHaveAttribute("href", "/board?epic=o1");

  // Bought items are counted but folded away.
  expect(within(dialog).queryByRole("listitem", { name: "Tritanium" })).not.toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: /Bought · 1/ }));
  expect(within(dialog).getByRole("listitem", { name: "Tritanium" })).toHaveTextContent("500");

  fireEvent.click(within(dialog).getByRole("button", { name: /What it’s for/ }));
  expect(within(dialog).getByText("1 Epic, 1 build, 1 invention")).toBeInTheDocument();
});

test("items are ticked off as bought, put back, or ticked off all at once", async () => {
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("checkbox", { name: "Morphite bought" }));
  await waitFor(() => expect(api.setShoppingBought).toHaveBeenLastCalledWith([1], true));

  fireEvent.click(within(dialog).getByRole("button", { name: /Bought · 1/ }));
  const tritanium = within(dialog).getByRole("checkbox", { name: "Tritanium bought" });
  expect(tritanium).toBeChecked();
  fireEvent.click(tritanium);
  await waitFor(() => expect(api.setShoppingBought).toHaveBeenLastCalledWith([3], false));

  fireEvent.click(within(dialog).getByRole("button", { name: "Mark all bought" }));
  await waitFor(() => expect(api.setShoppingBought).toHaveBeenLastCalledWith([1, 2], true));
});

test("copies for Multibuy and sends the same items to Shipping", async () => {
  const dialog = await open();
  await within(dialog).findByRole("listitem", { name: "Morphite" });
  fireEvent.click(within(dialog).getAllByRole("button", { name: "Copy for Multibuy" })[0]);
  expect(copied).toHaveBeenCalledWith("Morphite\t3050\nNanotransistors\t175");
  expect((await within(dialog).findAllByText("Copied 2 items")).length).toBeGreaterThan(0);

  sde.resolveTypes.mockResolvedValue([]);
  fireEvent.click(within(dialog).getByRole("button", { name: "Send to shipping calculator" }));
  await waitFor(() => expect(sde.resolveTypes).toHaveBeenCalledWith(["Morphite", "Nanotransistors"]));
});

test("an item opens into what it is for, where each quantity can be changed", async () => {
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: "Expand Morphite" }));
  const morphite = within(dialog).getByRole("listitem", { name: "Morphite" });

  const build = within(morphite).getByLabelText("Morphite for Harpy");
  expect(build).toHaveValue("4,100");
  fireEvent.change(build, { target: { value: "250" } });
  expect(api.setShoppingLine).not.toHaveBeenCalled();
  fireEvent.blur(build);
  await waitFor(() => expect(api.setShoppingLine).toHaveBeenCalledWith("e-build", 1, 250));
  await waitFor(() => expect(api.getShoppingList).toHaveBeenCalledTimes(2));

  fireEvent.click(within(morphite).getByRole("button", { name: "Remove Morphite for Added by you" }));
  await waitFor(() => expect(api.setShoppingLine).toHaveBeenCalledWith("e-items", 1, 0));
});

test("an entry can be removed and the market picked", async () => {
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: "Remove Harpy" }));
  await waitFor(() => expect(api.removeShoppingEntry).toHaveBeenCalledWith("e-build"));
  fireEvent.click(within(dialog).getByRole("button", { name: "Market" }));
  await waitFor(() => expect(api.saveShoppingMarket).toHaveBeenCalledWith({ regionId: 10000043 }));
});

test("Escape drops a half-typed quantity", async () => {
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: "Expand Morphite" }));
  const own = within(dialog).getByLabelText("Morphite for Added by you");
  own.focus();
  fireEvent.change(own, { target: { value: "3" } });
  fireEvent.keyDown(own, { key: "Escape" });
  expect(own).toHaveValue("100");
  expect(own).not.toHaveFocus();
  expect(api.setShoppingLine).not.toHaveBeenCalled();
});

test("a pasted list is added by name, and unknown names are reported", async () => {
  sde.resolveTypes.mockResolvedValue([{ typeId: 34, typeName: "Tritanium", packagedVolumeM3: "0.01" }]);
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: "Paste list" }));
  fireEvent.change(within(dialog).getByLabelText("Item list"), { target: { value: "Tritanium\t100\nTritanium 5\nTritanum 7" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "Add 3 lines" }));
  await waitFor(() => expect(api.addShoppingItems).toHaveBeenCalledWith([{ typeId: 34, quantity: 105 }]));
  expect(await within(dialog).findByText("Tritanum 7")).toBeInTheDocument();
});

test("a failed change is reported and can be tried again", async () => {
  const dialog = await open();
  api.removeShoppingEntry.mockRejectedValueOnce(new Error("offline"));
  fireEvent.click(await within(dialog).findByRole("button", { name: "Remove Harpy" }));
  const alert = await within(dialog).findByRole("alert");
  expect(alert).toHaveTextContent("That change wasn't saved");
  fireEvent.click(within(alert).getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(api.removeShoppingEntry).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(within(dialog).queryByRole("alert")).not.toBeInTheDocument());
});

test("a list that stock covers says so", async () => {
  api.getShoppingList.mockResolvedValue(list({ items: [], totals: NO_TOTALS }));
  const dialog = await open();
  expect(await within(dialog).findByText("Stock covers everything on the list.")).toBeInTheDocument();
});

test("an empty list says how to fill it", async () => {
  api.getShoppingList.mockResolvedValue(list({
    entries: [], items: [], totals: NO_TOTALS,
  }));
  const dialog = await open();
  expect(await within(dialog).findByText(/Add what a Build, Epic, invention or fit is missing/)).toBeInTheDocument();
  expect(within(dialog).getAllByRole("button", { name: "Copy for Multibuy" })[0]).toBeDisabled();
  expect(within(dialog).queryByRole("button", { name: "Clear list" })).not.toBeInTheDocument();
});

test("clearing asks first", async () => {
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: "Clear list" }));
  expect(api.clearShoppingList).not.toHaveBeenCalled();
  fireEvent.click(within(within(dialog).getByRole("group", { name: "Clear the list?" })).getByRole("button", { name: "Clear" }));
  await waitFor(() => expect(api.clearShoppingList).toHaveBeenCalled());
});

test("reads the list again when it changed elsewhere or the app regains focus", async () => {
  const dialog = await open();
  await within(dialog).findByRole("listitem", { name: "Morphite" });
  act(() => shoppingListChanged());
  await waitFor(() => expect(api.getShoppingList).toHaveBeenCalledTimes(2));
  fireEvent.focus(window);
  await waitFor(() => expect(api.getShoppingList).toHaveBeenCalledTimes(3));
});

test("a list that can't be loaded offers another try", async () => {
  api.getShoppingList.mockRejectedValueOnce(new Error("down"));
  const dialog = await open();
  expect(await within(dialog).findByText("Couldn't load the shopping list.")).toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: "Try again" }));
  expect(await within(dialog).findByRole("listitem", { name: "Morphite" })).toBeInTheDocument();
});

const ORDER = { orderId: 7, characterName: "Aura Starfall", locationName: "Jita IV - Moon 4", price: "48400.0000", volumeRemain: 1000 };

/** Opens the window with one item, already expanded. */
async function openItem(over: Partial<ShoppingItem>, market = list().market) {
  api.getShoppingList.mockResolvedValue(list({ market, items: [item(1, "Morphite", { quantity: 2050, toBuy: 2050, ...over })] }));
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: "Expand Morphite" }));
  return within(dialog).getByRole("listitem", { name: "Morphite" });
}

test("an item offers the price and quantity for a buy order", async () => {
  const morphite = await openItem({ suggestedBuyPrice: "48510.5000" });
  const order = within(morphite).getByRole("region", { name: "Place a buy order" });
  expect(order).toHaveTextContent("Suggested price48,510.5");
  fireEvent.click(within(order).getByRole("button", { name: "Copy suggested price of Morphite" }));
  expect(copied).toHaveBeenLastCalledWith("48510.5");
  fireEvent.click(within(order).getByRole("button", { name: "Copy order quantity of Morphite" }));
  expect(copied).toHaveBeenLastCalledWith("2050");
});

test("a bought item with an order still up offers only the price", async () => {
  api.getShoppingList.mockResolvedValue(list({
    items: [item(3, "Tritanium", { quantity: 500, bought: 500, suggestedBuyPrice: "4.51", orders: [ORDER] })],
  }));
  const dialog = await open();
  expect(await within(dialog).findByText("Everything is bought.")).toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: /Bought · 1/ }));
  fireEvent.click(within(dialog).getByRole("button", { name: "Expand Tritanium" }));
  const order = within(dialog).getByRole("region", { name: "Your buy order" });
  expect(order).toHaveTextContent("Suggested price4.51");
  expect(order).not.toHaveTextContent("Quantity");
});

test.each([
  ["Your order leads", { ownOrderLeads: true }, 60003760],
  ["No buy orders here to compare with.", {}, 60003760],
  ["Pick a station as the market to get a suggested price.", {}, null],
])("without a price to copy it says why: %s", async (text, over, locationId) => {
  const morphite = await openItem(over, { regionId: 10000002, locationId, name: "Jita" });
  expect(within(morphite).getByText(text)).toBeInTheDocument();
  expect(within(morphite).queryByRole("button", { name: /suggested price/ })).not.toBeInTheDocument();
});

test("a bought item has nothing to order", async () => {
  const dialog = await open();
  fireEvent.click(await within(dialog).findByRole("button", { name: /Bought · 1/ }));
  fireEvent.click(within(dialog).getByRole("button", { name: "Expand Tritanium" }));
  expect(within(dialog).queryByRole("region", { name: "Place a buy order" })).not.toBeInTheDocument();
});

test("an item lists its orders and purchases, with a link to record them", async () => {
  const morphite = await openItem({
    orders: [ORDER],
    purchases: [
      { observationId: "p2", characterName: "Aura Starfall", quantity: 20, unitPrice: "97400", transactedAt: minutesAgo(120) },
      { observationId: "p1", characterName: "Aura Starfall", quantity: 5, unitPrice: "4.51", transactedAt: "2026-10-02T23:30:00Z" },
    ],
  });
  expect(morphite).toHaveTextContent("1,000 on order · 25 purchased, not in inventory yet");
  // They are only shown: all of it is still to buy.
  expect(within(morphite).getByRole("region", { name: "Place a buy order" })).toHaveTextContent("Quantity2,050");
  expect(within(morphite).getByRole("region", { name: "On order" })).toHaveTextContent(
    "Aura Starfall · Jita IV - Moon 41,000 left at 48,400",
  );
  const bought = within(morphite).getByRole("region", { name: "Bought, not in inventory yet" });
  expect(bought).toHaveTextContent("Aura Starfall20 at 97,400 · 2h 0m ago");
  expect(bought).toHaveTextContent("5 at 4.51");
  const link = new URL(within(bought).getByRole("link", { name: "Record in Finance" }).getAttribute("href")!, "http://x");
  expect(link.pathname).toBe("/finance/transactions");
  expect(Object.fromEntries(link.searchParams)).toMatchObject({
    typeId: "1", itemLabel: "Morphite", direction: "expense", dateFrom: "2026-10-02",
  });
});

test("the footer says when orders and purchases were synced", async () => {
  const dialog = await open();
  expect(await within(dialog).findByText("Orders synced 12m ago · Purchases 24m ago")).toBeInTheDocument();
  api.getShoppingList.mockResolvedValue(list({ synced: { orders: null, transactions: null, ordersNotAllowed: [] } }));
  act(() => shoppingListChanged());
  expect(await within(dialog).findByText("Orders not synced yet · Purchases not synced yet")).toBeInTheDocument();
});

test.each([
  [["Aura"], "Aura hasn't allowed access"],
  [["Aura", "Bo"], "Aura and Bo haven't allowed access"],
  [["Aura", "Bo", "Cy", "Di"], "Aura, Bo, Cy and Di haven't allowed access"],
  [["Aura", "Bo", "Cy", "Di", "Ed"], "Aura, Bo, Cy and 2 others haven't allowed access"],
])("names the characters whose orders can't be read: %j", async (ordersNotAllowed, text) => {
  esi.beginAuthorization.mockResolvedValue({ fixtureMode: true, authorizationUrl: "" });
  api.getShoppingList.mockResolvedValue(list({ synced: { orders: null, transactions: null, ordersNotAllowed } }));
  const dialog = await open();
  const refresh = await within(dialog).findByRole("button", { name: "Refresh permissions" });
  expect(refresh.parentElement).toHaveTextContent(`${text} to market orders, so their orders aren't shown.`);
  fireEvent.click(refresh);
  expect(esi.beginAuthorization).toHaveBeenCalled();
});
