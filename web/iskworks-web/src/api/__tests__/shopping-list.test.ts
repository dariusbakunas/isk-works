import { afterEach, describe, expect, test, vi } from "vitest";

import {
  addShoppingBuild,
  addShoppingFit,
  addShoppingInvention,
  addShoppingItems,
  clearShoppingList,
  getShoppingList,
  listedBuildIds,
  removeShoppingEntry,
  saveShoppingSettings,
  setShoppingEntryQuantity,
  setShoppingItem,
} from "../shopping-list";

function respondWith(body: unknown, status = 200) {
  const fetchMock = vi.fn(async () => new Response(status === 204 ? null : JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock as unknown as ReturnType<typeof vi.fn>;
}

function sent(fetchMock: ReturnType<typeof vi.fn>) {
  return fetchMock.mock.calls.map(([url, init]) => [init?.method ?? "GET", url, init?.body ? JSON.parse(init.body) : undefined]);
}

describe("shopping list api", () => {
  afterEach(() => vi.unstubAllGlobals());

  test("reads the list and the Builds on it", async () => {
    const fetchMock = respondWith({ buildIds: ["b1"] });
    await getShoppingList();
    expect(await listedBuildIds()).toEqual(["b1"]);
    expect(sent(fetchMock)).toEqual([
      ["GET", "/api/shopping-list", undefined],
      ["GET", "/api/shopping-list/builds", undefined],
    ]);
  });

  test("adds each kind of entry", async () => {
    const fetchMock = respondWith({ entryId: "e1" }, 201);
    await addShoppingBuild("b1");
    await addShoppingFit("f1", 2);
    await addShoppingInvention({ label: "Ishtar", attempts: 3, lines: [{ typeId: 34, quantity: 2 }] });
    const url = "/api/shopping-list/entries";
    expect(sent(fetchMock)).toEqual([
      ["POST", url, { kind: "build", buildId: "b1" }],
      ["POST", url, { kind: "fit", fitId: "f1", quantity: 2 }],
      ["POST", url, { kind: "invention", label: "Ishtar", attempts: 3, lines: [{ typeId: 34, quantity: 2 }] }],
    ]);
  });

  test("changes and removes what is on the list", async () => {
    const fetchMock = respondWith(null, 204);
    await addShoppingItems([{ typeId: 34, quantity: 5 }]);
    await setShoppingItem(34, 0);
    await setShoppingEntryQuantity("e1", 4);
    await removeShoppingEntry("e1");
    await saveShoppingSettings({ market: { regionId: 10000002, locationId: 60003760 }, includeEpics: false });
    await clearShoppingList();
    expect(sent(fetchMock)).toEqual([
      ["POST", "/api/shopping-list/items", [{ typeId: 34, quantity: 5 }]],
      ["PUT", "/api/shopping-list/items/34", { quantity: 0 }],
      ["PATCH", "/api/shopping-list/entries/e1", { quantity: 4 }],
      ["DELETE", "/api/shopping-list/entries/e1", undefined],
      ["PUT", "/api/shopping-list/settings", { market: { regionId: 10000002, locationId: 60003760 }, includeEpics: false }],
      ["DELETE", "/api/shopping-list", undefined],
    ]);
  });
});
