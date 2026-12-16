import { fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { ContractsOverview } from "../../../api/contracts";
import { WithToolWindows } from "../../../test/tool-windows";
import { ContractsPage } from "../contracts-page";
import {
  ANA,
  character,
  cruiserSwap,
  detail,
  fittedIshtar,
  NOW,
  overdueHaul,
  overview,
  pendingItems,
  RHO,
} from "./fixtures";

function stubFetch(body: ContractsOverview = overview()) {
  return vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    if (url.endsWith("/api/contracts/refresh") && init?.method === "POST") {
      return Response.json([{ connectionId: ANA, characterName: "Ana Belle", outcome: "skipped" }]);
    }
    const match = url.match(/\/api\/contracts\/(\d+)$/);
    if (match) {
      const source = body.rows.find((row) => row.contractId === Number(match[1]));
      return source ? Response.json(detail(source)) : new Response(null, { status: 404 });
    }
    return Response.json(body);
  });
}

function LocationProbe() {
  const current = useLocation();
  return <div data-testid="location">{current.search}</div>;
}

function renderPage(path = "/contracts") {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route element={<><ContractsPage /><LocationProbe /></>} path="/contracts" />
      </Routes>
    </MemoryRouter>,
    { wrapper: WithToolWindows },
  );
}

async function table() {
  return screen.findByRole("table", { name: "Contracts" });
}

function rowFor(container: HTMLElement, text: string) {
  return within(container).getByText(text).closest("tr")!;
}

function groupHeader(container: HTMLElement, label: string) {
  return within(container).getByText(label).closest("tr")!;
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("Contracts", () => {
  test("groups active contracts by section, with the section totals", async () => {
    stubFetch();
    renderPage();

    expect(screen.getByRole("status", { name: "Loading contracts" })).toBeInTheDocument();
    const contracts = await table();
    const tiles = screen.getAllByTestId("contract-tile");
    expect(tiles.map((tile) => tile.textContent)).toEqual([
      expect.stringContaining("For sale377M2 contracts"),
      expect.stringContaining("Expired, to collect11.8B in items"),
      expect.stringContaining("Assigned to me1waiting for you"),
      expect.stringContaining("Hauling1"),
    ]);
    // Issued excludes couriers and brackets the expired listing.
    expect(groupHeader(contracts, "Issued by me")).toHaveTextContent("2.2B · 1.8B expired");
    expect(groupHeader(contracts, "Hauling")).toHaveTextContent("450M collateral");
    // History stays out of Active; expired issued contracts stay in.
    expect(within(contracts).queryByText("Cerberus")).not.toBeInTheDocument();
    expect(within(rowFor(contracts, "Large Skill Injector"))).toBeTruthy();
    expect(rowFor(contracts, "Large Skill Injector")).toHaveTextContent("items to collect");
    expect(within(contracts).getByText("Ishtar + 14 more")).toBeInTheDocument();
    // Between my characters starts collapsed.
    expect(within(contracts).queryByText("Tritanium")).not.toBeInTheDocument();
  });

  test("a swap shows value but no margin", async () => {
    stubFetch();
    renderPage();
    const swap = rowFor(await table(), "Vexor Navy Issue + 1 more");
    expect(swap).toHaveTextContent("+ ITEMS");
    expect(swap).toHaveTextContent("35.9M");
    expect(within(swap).getByTitle("A swap: the issuer gets items back, so there's no margin")).toHaveTextContent("—");
  });

  test("an overdue haul counts down in red", async () => {
    stubFetch();
    renderPage();
    const haul = rowFor(await table(), "8,900 m³ cargo");
    const overdue = within(haul).getByText("overdue 4h");
    expect(overdue).toHaveClass("text-danger");
    expect(haul).toHaveTextContent("VIA LOW-SEC");
    expect(haul).toHaveTextContent("9 jumps");
    expect(haul).toHaveTextContent("722.2K/jump");
  });

  test("clicking a tile filters to it and its chip removes the filter", async () => {
    stubFetch();
    renderPage("/contracts?type=courier&attention=1");
    await table();

    fireEvent.click(screen.getAllByTestId("contract-tile")[1]);
    expect(screen.getByTestId("location")).toHaveTextContent("?tile=collect");
    const contracts = screen.getByRole("table", { name: "Contracts" });
    expect(within(contracts).getByText("Large Skill Injector")).toBeInTheDocument();
    expect(within(contracts).queryByText("Ishtar + 14 more")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Remove Expired, to collect filter" }));
    expect(screen.getByTestId("location")).toHaveTextContent(/^$/);
    expect(within(contracts).getByText("Ishtar + 14 more")).toBeInTheDocument();
  });

  test("History renames the time column, groups by month and hides unsold margins", async () => {
    stubFetch();
    renderPage("/contracts?attention=1&tile=collect");
    await table();

    fireEvent.change(screen.getByRole("combobox", { name: "Status" }), { target: { value: "history" } });
    // History clears filters nothing in it can match.
    expect(screen.getByTestId("location")).toHaveTextContent("?status=history");
    const contracts = screen.getByRole("table", { name: "Contracts" });
    expect(within(contracts).getByRole("columnheader", { name: "Ended" })).toBeInTheDocument();
    expect(groupHeader(contracts, "November 2026")).toHaveTextContent("224M finished");
    expect(rowFor(contracts, "Cerberus")).toHaveTextContent("+32M");
    expect(rowFor(contracts, "Core Defense Field Extender II")).not.toHaveTextContent("+");
    expect(within(rowFor(contracts, "Cerberus")).getByTitle("At today's prices")).toBeInTheDocument();
  });

  test("the inspector's ledger sums price, cost basis and margin", async () => {
    stubFetch();
    renderPage(`/contracts?contract=${fittedIshtar.contractId}`);

    const inspector = await screen.findByRole("complementary", { name: /Ishtar \+ 14 more/ });
    const lines = within(inspector).getAllByTestId("ledger-line").map((line) => line.textContent);
    expect(lines).toEqual(
      expect.arrayContaining([
        expect.stringMatching(/^Price342,000,000(\.00)? ISK$/),
        expect.stringMatching(/^Cost basis-300,000,000(\.00)? ISK$/),
        expect.stringMatching(/^Margin\+42,000,000(\.00)? ISK \(\+14\.0%\)$/),
      ]),
    );
    expect(await within(inspector).findByRole("table", { name: "Items offered" })).toHaveTextContent("Hammerhead II Blueprint");
    expect(within(inspector).getByRole("table", { name: "Items offered" })).toHaveTextContent("not valued");
    // Only a swap asks for items in return.
    expect(within(inspector).queryByRole("table", { name: "Items asked for" })).not.toBeInTheDocument();
    expect(within(inspector).getByText("Contracts pay no sales tax; the broker fee was paid when listed.")).toBeInTheDocument();
  });

  test("a swap's inspector lists what it asks for, without a margin", async () => {
    stubFetch();
    renderPage(`/contracts?contract=${cruiserSwap.contractId}`);
    const inspector = await screen.findByRole("complementary", { name: /Vexor Navy Issue/ });
    expect(await within(inspector).findByRole("table", { name: "Items asked for" })).toHaveTextContent("Vexor");
    expect(within(inspector).getByText("A swap: you get items back, so there's no margin.")).toBeInTheDocument();
  });

  test("a courier's inspector has its route and deadline, and no cargo without items", async () => {
    stubFetch();
    renderPage(`/contracts?contract=${overdueHaul.contractId}`);
    const inspector = await screen.findByRole("complementary", { name: /8,900 m³ cargo/ });
    expect(within(inspector).getByText("Pickup")).toBeInTheDocument();
    expect(within(inspector).getByText("Drop-off")).toBeInTheDocument();
    expect(within(inspector).getByRole("progressbar", { name: "Time used" })).toBeInTheDocument();
    expect(within(inspector).queryByText("Cargo")).not.toBeInTheDocument();
  });

  test("items not fetched yet show as loading", async () => {
    stubFetch(overview({ rows: [pendingItems] }));
    renderPage();
    const pending = rowFor(await table(), "Loading items…");
    expect(within(pending).getByText("Value loading")).toBeInTheDocument();
  });

  test("filtering a character keeps alliance-assigned contracts with their issuer", async () => {
    stubFetch();
    renderPage(`/contracts?character=${RHO}`);
    const contracts = await table();
    expect(within(contracts).getByText("Nanite Repair Paste")).toBeInTheDocument();
    expect(within(contracts).queryByText("Ishtar + 14 more")).not.toBeInTheDocument();
  });

  test("no matches offers to clear the filters", async () => {
    stubFetch();
    renderPage("/contracts?q=nothing-like-this");
    fireEvent.click(await screen.findByRole("button", { name: "Clear filters" }));
    expect(await table()).toBeInTheDocument();
  });

  test("no contracts says when they show up", async () => {
    stubFetch(overview({ rows: [] }));
    renderPage();
    expect(await screen.findByText("No active contracts")).toBeInTheDocument();
  });

  test("a character without the scope gets a banner; all of them, the whole page", async () => {
    stubFetch(overview({ characters: [character(), character({ connectionId: RHO, characterName: "Rho Kestrel", contractsScopeMissing: true })] }));
    const { unmount } = renderPage();
    expect(await screen.findByText("1 character hasn't granted contract access")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh permissions" })).toBeInTheDocument();
    unmount();

    stubFetch(overview({ characters: [character({ contractsScopeMissing: true })], rows: [] }));
    renderPage();
    expect(await screen.findByText("Ana Belle hasn't granted contract access")).toBeInTheDocument();
    expect(screen.queryByRole("table", { name: "Contracts" })).not.toBeInTheDocument();
  });

  test("refreshing says when nothing was due", async () => {
    const fetch = stubFetch();
    renderPage();
    await table();
    fireEvent.click(screen.getByRole("button", { name: "Refresh contracts" }));
    expect(await screen.findByText("Nothing was due: contracts sync at most every 15 minutes.")).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledWith(expect.stringContaining("/api/contracts/refresh"), expect.objectContaining({ method: "POST" }));
  });
});
