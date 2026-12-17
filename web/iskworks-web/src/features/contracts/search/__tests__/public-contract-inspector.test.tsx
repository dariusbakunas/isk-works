import { fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, describe, expect, test, vi } from "vitest";

import type { PublicContractDetail } from "../../../../api/contract-search";
import { ToolWindowsProvider } from "../../../../components/tool-windows/tool-windows-context";
import { forgetContractsTabs } from "../../contracts-tabs";
import { ContractSearchPage } from "../contract-search-page";
import { FORGE, page, row } from "./fixtures";

function LocationProbe() {
  return <output data-testid="location">{useLocation().search}</output>;
}

function detail(overrides: Partial<PublicContractDetail> = {}): PublicContractDetail {
  return {
    ...row({ asksForItems: true }),
    goneAt: null,
    priceScope: { regionId: 10_000_002, locationId: null },
    offeredItems: [
      { recordId: 1, typeId: 24_692, typeName: "Abaddon", quantity: 1, blueprint: null, averagePrice: "275000000", lineAverage: "275000000", lowestSell: "280000000", lineLowestSell: "280000000" },
      { recordId: 2, typeId: 24_693, typeName: "Abaddon Blueprint", quantity: 1, blueprint: { copy: true, materialEfficiency: 10, timeEfficiency: 20, runs: 3 }, averagePrice: null, lineAverage: null, lowestSell: null, lineLowestSell: null },
    ],
    wantedItems: [
      { recordId: 3, typeId: 34, typeName: "Tritanium", quantity: 1_000, blueprint: null, averagePrice: "4", lineAverage: "4000", lowestSell: "5", lineLowestSell: "5000" },
    ],
    bids: null,
    ...overrides,
  };
}

function mockApi(answer: () => Response) {
  return vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = new URL(String(input), "http://localhost");
    if (url.pathname === "/api/market/regions") return Response.json([{ regionId: 10_000_002, regionName: "The Forge" }]);
    if (url.pathname === "/api/contracts/public/regions") return Response.json([FORGE]);
    if (url.pathname === "/api/contracts/search") return Response.json(page([row({ asksForItems: true })]));
    if (url.pathname === "/api/contracts/public/1") return answer();
    throw new Error(`unexpected ${url}`);
  });
}

function renderPage(path: string) {
  render(
    <ToolWindowsProvider kinds={[]}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route element={<><ContractSearchPage /><LocationProbe /></>} path="/contracts/search" />
        </Routes>
      </MemoryRouter>
    </ToolWindowsProvider>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
  forgetContractsTabs();
});

describe("PublicContractInspector", () => {
  test("clicking a row opens it with offered and wanted items at both prices", async () => {
    mockApi(() => Response.json(detail()));
    renderPage("/contracts/search");

    fireEvent.click(await screen.findByText("Abaddon"));
    expect(screen.getByTestId("location")).toHaveTextContent("contract=1");

    const offered = await screen.findByRole("table", { name: "Items offered" });
    expect(within(offered).getByText("BPC · ME 10 · TE 20 · 3 runs")).toBeInTheDocument();
    expect(within(offered).getByText("not valued")).toBeInTheDocument();
    expect(within(offered).getAllByRole("button", { name: /Show info/ }).length).toBe(2);
    expect(screen.getByRole("table", { name: "Items asked for" })).toHaveTextContent("Tritanium");
    // 280m offered at lowest sell, less 5,000 asked for.
    expect(screen.getByText("lowest sell in The Forge")).toBeInTheDocument();
    // A blueprint copy has no market, so it doesn't make the total partial.
    expect(screen.getByText("279,995,000 ISK")).toBeInTheDocument();
    expect(screen.queryByText("PARTIAL")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy contract ID" })).toBeInTheDocument();
  });

  test("lowest sell is partial when an item has no sell order", async () => {
    const base = detail();
    mockApi(() =>
      Response.json(
        detail({
          offeredItems: [base.offeredItems[0], { ...base.offeredItems[0], recordId: 9, typeId: 31_055, typeName: "Large Trimark Armor Pump II", lowestSell: null, lineLowestSell: null }],
        }),
      ),
    );
    renderPage("/contracts/search?contract=1");

    expect(await screen.findByText("PARTIAL")).toBeInTheDocument();
  });

  test("an auction lists its bids, highest first", async () => {
    mockApi(() =>
      Response.json(
        detail({
          contractType: "auction",
          bids: [
            { bidId: 2, amount: "260000000", dateBid: "2026-12-17T11:00:00Z" },
            { bidId: 1, amount: "250000000", dateBid: "2026-12-17T10:00:00Z" },
          ],
        }),
      ),
    );
    renderPage("/contracts/search?contract=1");

    const bids = await screen.findByRole("table", { name: "Bids" });
    expect(within(bids).getAllByRole("row")[0]).toHaveTextContent("(top bid)");
    expect(screen.getByText("Bids · 2")).toBeInTheDocument();
  });

  test("a contract ESI no longer lists says it's gone", async () => {
    mockApi(() => Response.json({ code: "not_found", message: "Contract not found." }, { status: 404 }));
    renderPage("/contracts/search?contract=1");

    expect(await screen.findByText("This contract is gone")).toBeInTheDocument();
    expect(screen.queryByText("Contract details unavailable")).not.toBeInTheDocument();
  });

  test("closing drops the contract from the URL", async () => {
    mockApi(() => Response.json(detail()));
    renderPage("/contracts/search?contract=1");

    fireEvent.click(await screen.findByRole("button", { name: "Close contract inspector" }));
    expect(screen.getByTestId("location")).not.toHaveTextContent("contract=");
  });
});
