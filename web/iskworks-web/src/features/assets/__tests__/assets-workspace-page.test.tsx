import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { beforeEach, expect, test, vi } from "vitest";

import {
  exportAssets,
  queryAssets,
  syncAssets,
} from "../../../api/assets";
import { AssetsWorkspacePage } from "../assets-workspace-page";
import type { LoadedAssetPage } from "../use-assets-query";
import { WithToolWindows } from "../../../test/tool-windows";

vi.mock("../../../api/assets", async (importOriginal) => ({
  ...await importOriginal<typeof import("../../../api/assets")>(),
  exportAssets: vi.fn(),
  queryAssets: vi.fn(),
  syncAssets: vi.fn(),
}));

const page: LoadedAssetPage = {
  rows: [{
    eveItemId: 9001,
    typeId: 34,
    typeName: "Tritanium",
    quantity: 27_075,
    packagedVolume: "0.01",
    totalPackagedVolume: "270.75",
    ownerId: "owner",
    ownerName: "Valka",
    connectionId: "connection",
    characterId: 2112345678,
    characterName: "Valka",
    locationId: 60003760,
    locationName: "Jita IV - Moon 4 - Caldari Navy Assembly Plant",
    locationFlag: "Hangar",
    containerItemId: 8001,
    containerName: "Minerals",
    groupId: 18,
    groupName: "Mineral",
    assetKind: "material",
    observedAt: "2026-08-06T12:00:00Z",
    blueprint: null,
    reconciliation: {
      state: "difference",
      observedOwnerTypeQuantity: 27_075,
      accountedOwnerTypeQuantity: 20_000,
      scope: "ownerType",
    },
    isContainer: false,
    contentCount: 0,
  }],
  total: 1,
  nextCursor: null,
  summary: {
    locationCount: 1,
    characterCount: 1,
    stackCount: 1,
    totalQuantity: 27_075,
    totalPackagedVolume: "270.7500",
    latestObservedAt: "2026-08-06T12:00:00Z",
    unresolvedLocationCount: 0,
    syncStates: [],
  },
  facets: {
    characters: [{ value: "connection", label: "Valka", count: 1 }, { value: "connection-2", label: "Freya", count: 0 }],
    locations: [{ value: "60003760", label: "Jita IV - Moon 4", count: 1 }],
    assetKinds: [],
    groups: [{ value: "18", label: "Mineral", count: 1 }],
    blueprintKinds: [],
    reconciliationStates: [],
  },
};

beforeEach(() => {
  window.localStorage.clear();
  vi.mocked(queryAssets).mockReset().mockResolvedValue(page);
  vi.mocked(exportAssets).mockReset();
  vi.mocked(syncAssets).mockReset().mockResolvedValue([]);
});

test("renders a dense flat asset table and opens contextual details", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);

  expect(await screen.findByRole("table", { name: "Synchronized assets" })).toBeInTheDocument();
  expect(screen.getAllByText("270.75 m³")).toHaveLength(2);
  expect(screen.getByText("27,075")).toBeInTheDocument();
  expect(screen.queryByText("Unresolved container")).not.toBeInTheDocument();

  fireEvent.click(screen.getByText("Tritanium"));
  const inspector = screen.getByRole("complementary", { name: "Selected asset" });
  expect(inspector).toBeInTheDocument();
  expect(inspector).toHaveTextContent("Minerals");
  expect(screen.getByRole("link", { name: "View in Inventory" })).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Close asset details" }));
  expect(screen.queryByRole("complementary", { name: "Selected asset" })).not.toBeInTheDocument();
});

test("a sync refused as too soon is not a failure and disables Sync with the time left", async () => {
  vi.mocked(syncAssets).mockResolvedValue([
    { connectionId: "c1", characterName: "Pilot", succeeded: false, runs: [], error: "too soon", retryAfterSeconds: 17, tooSoon: true },
  ]);
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByRole("table", { name: "Synchronized assets" });

  fireEvent.click(screen.getByRole("button", { name: "Sync" }));

  expect(await screen.findByText("Synced moments ago; nothing new to fetch yet.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Sync in 17s" })).toBeDisabled();
});

test("debounces search before querying the server", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");
  vi.mocked(queryAssets).mockClear();

  fireEvent.change(screen.getByRole("textbox", { name: "Search assets" }), {
    target: { value: "trit" },
  });

  expect(queryAssets).not.toHaveBeenCalled();
  await waitFor(() => expect(queryAssets).toHaveBeenCalledWith(
    expect.objectContaining({ search: "trit" }),
  ));
});

test("returns the asset table to the top when filters change", async () => {
  vi.mocked(queryAssets).mockResolvedValue({
    ...page,
    facets: {
      ...page.facets,
      locations: [
        ...page.facets.locations,
        { value: "60008494", label: "Amarr VIII - Emperor Family Academy", count: 1 },
      ],
    },
  });
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);

  await screen.findByText("Tritanium");
  const viewport = screen.getByRole("table", { name: "Synchronized assets" }).closest<HTMLElement>("[data-operational-table-scroll]");
  const workspace = document.querySelector<HTMLElement>("[data-assets-workspace]");
  expect(viewport).not.toBeNull();
  expect(workspace).not.toBeNull();
  viewport!.scrollTop = 480;
  workspace!.scrollTop = 320;

  fireEvent.click(screen.getByRole("checkbox", { name: /Jita IV - Moon 4/i }));

  await waitFor(() => expect(queryAssets).toHaveBeenLastCalledWith(
    expect.objectContaining({ locationIds: [60008494] }),
  ));
  expect(viewport!.scrollTop).toBe(0);
  expect(workspace!.scrollTop).toBe(0);
});

test("filters by character and back to all characters", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");
  vi.mocked(queryAssets).mockClear();

  fireEvent.click(screen.getByRole("button", { name: /Filter by character/ }));
  fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /Valka/i }));
  await waitFor(() => expect(queryAssets).toHaveBeenCalledWith(
    expect.objectContaining({ connectionIds: ["connection"] }),
  ));

  fireEvent.click(screen.getByRole("menuitem", { name: "All characters" }));
  await waitFor(() => expect(queryAssets).toHaveBeenLastCalledWith(
    expect.objectContaining({ connectionIds: [] }),
  ));
});

test("supports selecting none and all locations", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");
  vi.mocked(queryAssets).mockClear();

  fireEvent.click(screen.getByRole("button", { name: "Select no locations" }));
  expect(screen.getByText("No synchronized assets match these filters.")).toBeInTheDocument();
  expect(queryAssets).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("checkbox", { name: /Jita IV - Moon 4/i }));
  await waitFor(() => expect(queryAssets).toHaveBeenCalledWith(
    expect.objectContaining({ locationIds: [60003760] }),
  ));

  fireEvent.click(screen.getByRole("button", { name: "Select all locations" }));
  await waitFor(() => expect(queryAssets).toHaveBeenLastCalledWith(
    expect.objectContaining({ locationIds: [] }),
  ));
});

test("supports selecting none and all asset kinds", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");
  vi.mocked(queryAssets).mockClear();

  fireEvent.click(screen.getByRole("button", { name: "Select no asset kinds" }));
  expect(screen.getByText("No synchronized assets match these filters.")).toBeInTheDocument();
  expect(queryAssets).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("checkbox", { name: "Material" }));
  await waitFor(() => expect(queryAssets).toHaveBeenCalledWith(
    expect.objectContaining({ assetKinds: ["material"] }),
  ));

  fireEvent.click(screen.getByRole("button", { name: "Select all asset kinds" }));
  await waitFor(() => expect(queryAssets).toHaveBeenLastCalledWith(
    expect.objectContaining({ assetKinds: [] }),
  ));
});

test("supports selecting none and all item groups", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");
  vi.mocked(queryAssets).mockClear();
  fireEvent.click(screen.getByRole("button", { name: "Item group filters" }));

  fireEvent.click(screen.getByRole("button", { name: "Select no item groups" }));
  expect(screen.getByText("No synchronized assets match these filters.")).toBeInTheDocument();
  expect(queryAssets).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("checkbox", { name: "Mineral" }));
  await waitFor(() => expect(queryAssets).toHaveBeenCalledWith(
    expect.objectContaining({ groupIds: [18] }),
  ));

  fireEvent.click(screen.getByRole("button", { name: "Select all item groups" }));
  await waitFor(() => expect(queryAssets).toHaveBeenLastCalledWith(
    expect.objectContaining({ groupIds: [] }),
  ));
});

test("items open in Type Info from the table", async () => {
  window.localStorage.clear();
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>, { wrapper: WithToolWindows });
  const table = await screen.findByRole("table", { name: "Synchronized assets" });
  const buttons = await within(table).findAllByRole("button", { name: /^Show info: / });
  const name = buttons[0].getAttribute("aria-label")!.replace("Show info: ", "");
  fireEvent.click(buttons[0]);
  expect(screen.getByRole("dialog", { name })).toBeInTheDocument();
});

test("a focused asset row opens the inspector with Enter", async () => {
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  const table = await screen.findByRole("table", { name: "Synchronized assets" });
  const row = within(table).getByText("Tritanium").closest("tr")!;
  row.focus();
  fireEvent.keyDown(row, { key: "Enter" });
  expect(await screen.findByRole("complementary", { name: "Selected asset" })).toBeInTheDocument();
  expect(row).toHaveAttribute("aria-selected", "true");
});

test("the selected asset's inspector opens its item in Type Info", async () => {
  window.localStorage.clear();
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>, { wrapper: WithToolWindows });
  fireEvent.click(await screen.findByText("Tritanium"));
  const inspector = await screen.findByRole("complementary", { name: "Selected asset" });
  fireEvent.click(within(inspector).getByRole("button", { name: "Show info: Tritanium" }));
  expect(screen.getByRole("dialog", { name: "Tritanium" })).toHaveTextContent("Type 34");
});

test("Export lets you pick columns, starting from the visible table columns", async () => {
  vi.mocked(exportAssets).mockResolvedValue(new Blob(["Item\n"], { type: "text/csv" }));
  const createObjectURL = vi.fn(() => "blob:assets");
  const revokeObjectURL = vi.fn();
  vi.stubGlobal("URL", Object.assign(URL, { createObjectURL, revokeObjectURL }));
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");

  fireEvent.click(screen.getByRole("button", { name: "Export" }));
  const dialog = screen.getByRole("dialog", { name: "Export assets" });
  expect(dialog).toHaveTextContent("1 asset stack matching");
  expect(within(dialog).getByRole("checkbox", { name: "Observed" })).toBeChecked();
  fireEvent.click(within(dialog).getByRole("button", { name: "None" }));
  fireEvent.click(within(dialog).getByRole("checkbox", { name: "Location" }));
  fireEvent.click(within(dialog).getByRole("checkbox", { name: "Item" }));
  fireEvent.click(within(dialog).getByRole("button", { name: "Export CSV" }));

  await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  // Picks come out in table order, not click order.
  expect(exportAssets).toHaveBeenCalledWith(expect.objectContaining({ sort: "item" }), ["item", "location"]);
  expect(click).toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Export" }));
  expect(within(screen.getByRole("dialog")).getByRole("checkbox", { name: "Observed" })).not.toBeChecked();
  expect(within(screen.getByRole("dialog")).getByRole("checkbox", { name: "Item" })).toBeChecked();
  click.mockRestore();
  vi.unstubAllGlobals();
});

test("a failed asset export keeps the dialog open with the error", async () => {
  vi.mocked(exportAssets).mockRejectedValue(new Error("Export broke"));
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Tritanium");

  fireEvent.click(screen.getByRole("button", { name: "Export" }));
  fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Export CSV" }));

  expect(await within(screen.getByRole("dialog")).findByRole("alert")).toHaveTextContent("Export broke");
});

test("a container's contents open in a dialog grouped by slot, and nested containers drill in", async () => {
  const base = page.rows[0];
  const ship = { ...base, eveItemId: 7001, typeId: 12005, typeName: "Ishtar", quantity: 1, containerItemId: null, containerName: null, groupName: "Heavy Assault Cruiser", assetKind: "container", isContainer: true, contentCount: 3 };
  const drone = { ...base, eveItemId: 7002, typeId: 2476, typeName: "Berserker II", quantity: 5, containerItemId: 7001, locationFlag: "DroneBay", groupName: "Combat Drone" };
  const module = { ...base, eveItemId: 7003, typeId: 3841, typeName: "Assault Damage Control II", quantity: 1, containerItemId: 7001, locationFlag: "LoSlot0", groupName: "Damage Control" };
  const can = { ...base, eveItemId: 7004, typeId: 3297, typeName: "Small Secure Container", quantity: 1, containerItemId: 7001, locationFlag: "Cargo", groupName: "Secure Cargo Container", isContainer: true, contentCount: 1 };
  const loot = { ...base, eveItemId: 7005, typeId: 34, typeName: "Tritanium", quantity: 10, containerItemId: 7004, locationFlag: "Unlocked" };
  vi.mocked(queryAssets).mockImplementation(async (query) => {
    if (query.containerItemId === 7001) return { ...page, rows: [drone, module, can], total: 3 };
    if (query.containerItemId === 7004) return { ...page, rows: [loot], total: 1 };
    return { ...page, rows: [ship], total: 1 };
  });
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  await screen.findByText("Ishtar");

  fireEvent.click(screen.getByRole("button", { name: "Show contents of Ishtar (3 items)" }));
  // The button keeps its click: the inspector stays shut.
  expect(screen.queryByRole("complementary", { name: "Selected asset" })).not.toBeInTheDocument();
  const dialog = screen.getByRole("dialog", { name: "Ishtar contents" });
  expect(queryAssets).toHaveBeenCalledWith(expect.objectContaining({ connectionIds: ["connection"], containerItemId: 7001 }));
  await within(dialog).findByText("Berserker II");
  const groups = within(dialog).getAllByText(/^(Low slots|Drone bay|Cargo hold)$/).map((node) => node.textContent);
  expect(groups).toEqual(["Low slots", "Drone bay", "Cargo hold"]);

  fireEvent.click(within(dialog).getByRole("button", { name: "Show contents of Small Secure Container (1 item)" }));
  const nested = await screen.findByRole("dialog", { name: "Small Secure Container contents" });
  expect(await within(nested).findByText("Tritanium")).toBeInTheDocument();
  fireEvent.click(within(within(nested).getByRole("navigation", { name: "Container path" })).getByRole("button", { name: "Ishtar" }));
  expect(await screen.findByRole("dialog", { name: "Ishtar contents" })).toBeInTheDocument();

  // Focus stays on the button that opened it; Escape from there still closes.
  fireEvent.keyDown(screen.getByRole("button", { name: "Show contents of Ishtar (3 items)" }), { key: "Escape" });
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
});

test("the inspector offers a container's contents", async () => {
  vi.mocked(queryAssets).mockResolvedValue({ ...page, rows: [{ ...page.rows[0], typeName: "Ishtar", isContainer: true, contentCount: 2 }] });
  render(<MemoryRouter><AssetsWorkspacePage /></MemoryRouter>);
  fireEvent.click(await screen.findByText("Ishtar"));

  fireEvent.click(screen.getByRole("button", { name: "Show contents (2)" }));
  expect(screen.getByRole("dialog", { name: "Ishtar contents" })).toBeInTheDocument();
});
