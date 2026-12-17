import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";

import { QueryBar } from "../query-bar";
import type { RegionOption } from "../search-format";
import { DEFAULT_SEARCH, type SearchState } from "../url-state";

const NOW = Date.parse("2026-12-17T13:00:00Z");
const REGIONS: RegionOption[] = [
  { regionId: 10_000_002, regionName: "The Forge", coverage: { regionId: 10_000_002, regionName: "The Forge", listedAt: "2026-12-17T12:48:00Z", contractCount: 32_266, itemsPending: 0 } },
  { regionId: 10_000_043, regionName: "Domain", coverage: { regionId: 10_000_043, regionName: "Domain", listedAt: "2026-12-17T12:54:00Z", contractCount: 8_320, itemsPending: 1_240 } },
  { regionId: 10_000_032, regionName: "Sinq Laison", coverage: null },
];
const BLUEPRINT = { kind: "type" as const, id: 12_006, name: "Ishtar Blueprint", blueprint: true };

function renderBar(state: Partial<SearchState> = {}) {
  const onChange = vi.fn();
  const onClear = vi.fn();
  render(<QueryBar nowMs={NOW} onChange={onChange} onClear={onClear} regions={REGIONS} state={{ ...DEFAULT_SEARCH, ...state }} />);
  return { onChange, onClear };
}

afterEach(() => vi.restoreAllMocks());

describe("QueryBar", () => {
  test("the blueprint row shows only for a blueprint filter, and BPOs have no runs", () => {
    renderBar({ item: { kind: "group", id: 27, name: "Battleship", blueprint: false } });
    expect(screen.queryByRole("group", { name: "Blueprint kind" })).not.toBeInTheDocument();
  });

  test("a blueprint item shows BPC / BPO / Any and the minimums", () => {
    const { onChange } = renderBar({ item: BLUEPRINT, blueprint: "bpo" });

    expect(screen.getByRole("group", { name: "Blueprint kind" })).toBeInTheDocument();
    expect(screen.getByLabelText("Min ME")).toBeEnabled();
    expect(screen.getByLabelText("Min runs")).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "BPC" }));
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ blueprint: "bpc" }));
  });

  test("couriers swap the item controls out and price becomes reward", () => {
    renderBar({ contractType: "courier", item: BLUEPRINT });

    expect(screen.queryByRole("combobox", { name: "Item" })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Item match" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Hide swaps" })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Blueprint kind" })).not.toBeInTheDocument();
    expect(screen.getByLabelText("Reward min")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Near system" })).toBeInTheDocument();
  });

  test("picking an item from the filter search resets the blueprint row and sort", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      expect(String(input)).toContain("/api/types/filters/search?q=batt");
      return Response.json([
        { kind: "group", id: 27, name: "Battleship", detail: "Ship", blueprint: false },
        { kind: "marketGroup", id: 1_376, name: "Battleships", detail: "Standard Ships", blueprint: false },
      ]);
    });
    const { onChange } = renderBar({ minMe: "10", sort: "price" });

    fireEvent.change(screen.getByRole("combobox", { name: "Item" }), { target: { value: "batt" } });
    const option = await screen.findByRole("option", { name: /Battleships/ });
    expect(within(option).getByText("Market group · Standard Ships")).toBeInTheDocument();
    fireEvent.mouseDown(screen.getByRole("option", { name: /^Battleship Group/ }));

    expect(onChange).toHaveBeenCalledWith(
      expect.objectContaining({ item: { kind: "group", id: 27, name: "Battleship", blueprint: false }, minMe: "", sort: null }),
    );
  });

  test("prices commit after typing stops, and a bad amount says so", async () => {
    const { onChange } = renderBar();

    fireEvent.change(screen.getByLabelText("Price min"), { target: { value: "250m" } });
    expect(onChange).not.toHaveBeenCalled();
    await waitFor(() => expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ minPrice: "250m" })));

    fireEvent.change(screen.getByLabelText("Price max"), { target: { value: "lots" } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Enter ISK such as 250m or 1.2b");
  });

  test("the region picker shows each region's index state and keeps one picked", () => {
    const { onChange } = renderBar();

    fireEvent.click(screen.getByRole("button", { name: "Regions" }));
    const list = screen.getByRole("list", { name: "Regions" });
    expect(within(list).getByText("listed 12 min ago · 32,266")).toBeInTheDocument();
    expect(within(list).getByText("indexing · 1,240 items pending")).toBeInTheDocument();
    expect(within(list).getByText("not indexed yet")).toBeInTheDocument();

    fireEvent.click(within(list).getByLabelText("The Forge"));
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.click(within(list).getByLabelText("Domain"));
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ regionIds: [10_000_002, 10_000_043] }));
  });

  test("hide swaps toggles and clear filters clears", () => {
    const { onChange, onClear } = renderBar();

    const swaps = screen.getByRole("button", { name: "Hide swaps" });
    expect(swaps).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(swaps);
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ showSwaps: true }));
    fireEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(onClear).toHaveBeenCalled();
  });
});
