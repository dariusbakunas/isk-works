import { describe, expect, test } from "vitest";

import { contractSearchParams } from "../../../../api/contract-search";
import { DEFAULT_SEARCH, parseIskAmount, readSearchState, searchQuery, writeSearchState, type SearchState } from "../url-state";

const FORGE = 10_000_002;
const DOMAIN = 10_000_043;

describe("parseIskAmount", () => {
  test.each([
    ["", undefined],
    ["  ", undefined],
    ["250m", "250000000"],
    ["1.2b", "1200000000"],
    ["1,500,000", "1500000"],
    ["12.5k", "12500"],
    ["0.25", "0.25"],
    ["2.5M", "2500000"],
    ["007", "7"],
    ["-5", null],
    ["1.2.3", null],
    ["lots", null],
  ])("%s → %s", (raw, expected) => {
    expect(parseIskAmount(raw)).toBe(expected);
  });
});

describe("search URL state", () => {
  test("defaults read from an empty URL and write nothing", () => {
    const state = readSearchState(new URLSearchParams());

    expect(state).toEqual(DEFAULT_SEARCH);
    expect(state.regionIds).toEqual([FORGE]);
    expect(writeSearchState(state).toString()).toBe("");
  });

  test("every control round-trips through the URL", () => {
    const state: SearchState = {
      regionIds: [FORGE, DOMAIN],
      contractType: "auction",
      item: { kind: "type", id: 12_006, name: "Ishtar Blueprint", blueprint: true },
      match: "exact",
      blueprint: "bpc",
      minMe: "10",
      minTe: "",
      minRuns: "5",
      minPrice: "250m",
      maxPrice: "1.2b",
      showSwaps: true,
      location: { id: 60_003_760, name: "Jita 4-4" },
      near: { id: 30_000_142, name: "Jita" },
      maxJumps: 2,
      sort: "pricePerUnit",
    };

    const params = writeSearchState(state);

    expect(readSearchState(params)).toEqual(state);
    expect(params.get("region")).toBe("10000002,10000043");
    expect(params.get("item")).toBe("type:12006");
  });

  test("malformed values fall back to their defaults", () => {
    const state = readSearchState(
      new URLSearchParams("region=forge&kind=loan&item=planet:4&match=fuzzy&bp=x&jumps=99&sort=cheapest&near=abc"),
    );

    expect(state).toEqual({ ...DEFAULT_SEARCH, maxJumps: 20 });
  });

  test("the API query carries the picked filter, parsed prices and the blueprint row", () => {
    const query = searchQuery({
      ...DEFAULT_SEARCH,
      item: { kind: "group", id: 27, name: "Battleship", blueprint: false },
      minPrice: "250m",
      maxPrice: "nonsense",
      near: { id: 30_000_142, name: "Jita" },
      maxJumps: 2,
      blueprint: "bpc",
      minMe: "10",
    });

    expect(query.groupIds).toEqual([27]);
    expect(query.typeIds).toEqual([]);
    expect(query.minPrice).toBe("250000000");
    expect(query.maxPrice).toBeNull();
    // The blueprint row only applies to a blueprint filter.
    expect(query.blueprint).toBeNull();
    expect(contractSearchParams(query).toString()).toBe(
      "region=10000002&group=27&match=contains&minPrice=250000000&nearSystem=30000142&maxJumps=2",
    );
  });

  test("a blueprint filter sends its row; BPOs drop the runs minimum", () => {
    const base = {
      ...DEFAULT_SEARCH,
      item: { kind: "type" as const, id: 12_006, name: "Ishtar Blueprint", blueprint: true },
      minMe: "10",
      minRuns: "5",
    };

    expect(contractSearchParams(searchQuery({ ...base, blueprint: "bpc" })).get("minRuns")).toBe("5");
    const original = contractSearchParams(searchQuery({ ...base, blueprint: "bpo" }));
    expect(original.get("blueprint")).toBe("bpo");
    expect(original.get("minRuns")).toBeNull();
    expect(original.get("minMe")).toBe("10");
  });

  test("couriers drop item filters and swaps", () => {
    const params = contractSearchParams(
      searchQuery({
        ...DEFAULT_SEARCH,
        contractType: "courier",
        item: { kind: "type", id: 12_005, name: "Ishtar", blueprint: false },
        showSwaps: true,
      }),
    );

    expect(params.toString()).toBe("region=10000002&contractType=courier");
  });
});
