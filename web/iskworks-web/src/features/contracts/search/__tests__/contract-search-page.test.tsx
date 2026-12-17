import { fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, describe, expect, test, vi } from "vitest";

import type { ContractSearchPage as SearchPage } from "../../../../api/contract-search";
import { forgetContractsTabs } from "../../contracts-tabs";
import { ContractSearchPage } from "../contract-search-page";
import { FORGE, page, row } from "./fixtures";

function LocationProbe() {
  const location = useLocation();
  return <output data-testid="location">{location.search}</output>;
}

/** Answers every request; `pages` serves the searches in order. */
function mockApi(pages: (url: URL) => SearchPage) {
  const searches: URL[] = [];
  const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = new URL(String(input), "http://localhost");
    if (url.pathname === "/api/market/regions") return Response.json([{ regionId: 10_000_002, regionName: "The Forge" }]);
    if (url.pathname === "/api/contracts/public/regions") return Response.json([FORGE]);
    if (url.pathname === "/api/contracts/search") {
      searches.push(url);
      return Response.json(pages(url));
    }
    throw new Error(`unexpected ${url}`);
  });
  return { fetch, searches };
}

function renderPage(path = "/contracts/search") {
  render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route element={<><ContractSearchPage /><LocationProbe /></>} path="/contracts/search" />
      </Routes>
    </MemoryRouter>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
  forgetContractsTabs();
});

describe("ContractSearchPage", () => {
  test("shows each contract with money compact and vs market toned", async () => {
    mockApi(() =>
      page([
        row(),
        row({ contractId: 2, offered: { typeId: 24_692, typeName: "Abaddon", quantity: 1, more: 2 }, vsMarket: "0.35", asksForItems: true, title: null }),
      ]),
    );
    renderPage();

    const table = await screen.findByRole("table", { name: "Public contracts" });
    expect(within(table).getByText("Abaddon")).toBeInTheDocument();
    expect(within(table).getByText("Abaddon + 2 more")).toBeInTheDocument();
    expect(within(table).getByText("−9.1%")).toHaveClass("text-positive");
    expect(within(table).getByText("+35.0%")).toHaveClass("text-danger");
    expect(within(table).getByText("+ wants items")).toBeInTheDocument();
    expect(screen.getByText("2 results")).toBeInTheDocument();
  });

  test("load more appends the next page from its cursor", async () => {
    const { searches } = mockApi((url) =>
      url.searchParams.get("cursor") ? page([row({ contractId: 3, offered: { typeId: 641, typeName: "Megathron", quantity: 1, more: 0 } })]) : page([row()], { nextCursor: "abc" }),
    );
    renderPage();

    expect(await screen.findByText("1+ results")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Load more" }));
    expect(await screen.findByText("Megathron")).toBeInTheDocument();
    expect(screen.getByText("Abaddon")).toBeInTheDocument();
    expect(searches.at(-1)?.searchParams.get("cursor")).toBe("abc");
    expect(screen.queryByRole("button", { name: "Load more" })).not.toBeInTheDocument();
  });

  test("sorting asks the API again and lands in the URL", async () => {
    const { searches } = mockApi(() => page([row()]));
    renderPage();
    await screen.findByText("Abaddon");

    fireEvent.change(screen.getByRole("combobox", { name: "Sort results" }), { target: { value: "price" } });
    await screen.findByText("Abaddon");
    expect(screen.getByTestId("location")).toHaveTextContent("sort=price");
    expect(searches.at(-1)?.searchParams.get("sort")).toBe("price");
  });

  test("couriers show the route and reward columns", async () => {
    mockApi(() =>
      page(
        [
          row({
            contractType: "courier",
            offered: null,
            courier: {
              endLocation: { locationId: 60_008_494, name: "Amarr VIII", solarSystemId: 30_002_187, solarSystemName: "Amarr", security: "1.0" },
              routeJumps: 9,
              reward: "12000000",
              collateral: "500000000",
              volume: "12500",
              rewardPerJump: "1333333.33",
              rewardPerM3: "960",
              daysToComplete: 3,
            },
          }),
        ],
        { sort: "price" },
      ),
    );
    renderPage("/contracts/search?kind=courier");

    const table = await screen.findByRole("table", { name: "Public contracts" });
    expect(within(table).getByRole("columnheader", { name: /Reward \/ jump/ })).toBeInTheDocument();
    expect(within(table).queryByRole("columnheader", { name: /vs market/ })).not.toBeInTheDocument();
    expect(within(table).getByText("Amarr")).toBeInTheDocument();
  });

  test("no results offers each filter to drop and clear filters", async () => {
    mockApi(() => page([]));
    renderPage("/contracts/search?min=250m&swaps=1");

    expect(await screen.findByText("No contracts match.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Remove Price 250m – any" }));
    expect(screen.getByTestId("location")).not.toHaveTextContent("min=");
    fireEvent.click(screen.getAllByRole("button", { name: "Clear filters" }).at(-1)!);
    expect(screen.getByTestId("location")).toHaveTextContent(/^$/);
  });

  test("a region being indexed says so, and partial reads warn", async () => {
    mockApi(() =>
      page([row()], {
        regions: [
          { regionId: 10_000_043, regionName: "Domain", listedAt: null, contractCount: 0, itemsPending: 1_240 },
          { ...FORGE, itemsPending: 37 },
        ],
      }),
    );
    renderPage("/contracts/search?region=10000002,10000043");

    expect(await screen.findByText(/Indexing Domain: the first fill takes about an hour/)).toBeInTheDocument();
    expect(screen.getByText(/contracts in The Forge are still being read/)).toBeInTheDocument();
  });

  test("a blueprint copy is not valued and unpriced items make it partial", async () => {
    mockApi(() =>
      page([
        row({ estimatedValue: null, vsMarket: null, offersBlueprintCopy: true, blueprint: { copy: true, materialEfficiency: 10, timeEfficiency: 20, runs: 5 } }),
        row({ contractId: 2, unpricedTypeIds: [99] }),
      ]),
    );
    renderPage();

    const table = await screen.findByRole("table", { name: "Public contracts" });
    expect(within(table).getByText("not valued")).toBeInTheDocument();
    expect(within(table).getByText("partial")).toBeInTheDocument();
    expect(within(table).getAllByText("BPC · ME 10 · TE 20 · 5 runs").length).toBeGreaterThan(0);
  });

  test("a failed search shows the error with retry", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://localhost");
      if (url.pathname === "/api/contracts/search") return Response.json({ code: "internal", message: "boom" }, { status: 500 });
      return Response.json([]);
    });
    renderPage();

    expect(await screen.findByText("Could not load public contracts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });
});
