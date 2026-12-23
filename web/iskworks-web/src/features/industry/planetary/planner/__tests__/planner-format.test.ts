import { afterEach, describe, expect, test, vi } from "vitest";

import {
  cleanDensityInput,
  DEFAULT_CHARACTERS,
  DEFAULT_SETTINGS,
  joinNames,
  loadCharacters,
  loadPicks,
  loadSettings,
  percentRate,
  picksFromSnapshot,
  picksToQuery,
  planetTypeKey,
  ratePercent,
  resourceCode,
  settingsFromQuery,
  settingsToQuery,
  storeCharacters,
  storePicks,
  storeSettings,
  type ScenarioSettings,
} from "../planner-format";

afterEach(() => {
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("planner-format", () => {
  test("labels", () => {
    expect(planetTypeKey("Planet (Barren)")).toBe("barren");
    expect(planetTypeKey("Gas")).toBe("gas");
    expect(resourceCode("Base Metals")).toBe("BM");
    expect(resourceCode("Non-CS Crystals")).toBe("NC");
    expect(resourceCode("Autotrophs")).toBe("AU");
    expect(cleanDensityInput("4a2.55x")).toBe("42.55");
    expect(cleanDensityInput("1234")).toBe("123");
    expect(ratePercent("0.1")).toBe("10");
    expect(percentRate("7.5")).toBe("0.075");
    expect(percentRate("101")).toBeNull();
  });

  test("the scenario round-trips through the URL and defaults stay off it", () => {
    expect(settingsToQuery(DEFAULT_SETTINGS, new URLSearchParams()).toString()).toBe("");
    const settings: ScenarioSettings = {
      homeSystemId: 30_000_797,
      radius: 3,
      defaultCustomsRate: "0.05",
      resetDays: 7,
      haulDays: 14,
      upliftAtLogin: false,
      buyIntermediates: true,
      maxColonies: 6,
      maxSystemsPerCharacter: 2,
      exclusiveHotspots: true,
      estimateUnscanned: true,
      market: { regionId: 10_000_009, locationId: 1_035_466_617_946 },
    };
    const query = settingsToQuery(settings, new URLSearchParams("tab=x"));
    expect(query.get("tab")).toBe("x");
    expect(settingsFromQuery(query)).toEqual(settings);
  });

  test("a region-wide market round-trips, and a bad one is the workspace default", () => {
    const regionWide: ScenarioSettings = { ...DEFAULT_SETTINGS, market: { regionId: 10_000_009 } };
    const query = settingsToQuery(regionWide, new URLSearchParams());
    expect(query.get("market")).toBe("10000009");
    expect(settingsFromQuery(query)).toEqual(regionWide);
    expect(settingsFromQuery(new URLSearchParams("market=x:1")).market).toBeNull();
    expect(settingsFromQuery(new URLSearchParams("market=10000009:x")).market).toBeNull();
  });

  test("bad query values fall back to defaults", () => {
    expect(settingsFromQuery(new URLSearchParams("system=abc&radius=9&reset=5&tax=200&max=0&sys=junk"))).toEqual(
      DEFAULT_SETTINGS,
    );
  });

  test("the last scenario is remembered and a URL's own settings win", () => {
    expect(loadSettings(new URLSearchParams())).toEqual(DEFAULT_SETTINGS);
    const settings: ScenarioSettings = {
      ...DEFAULT_SETTINGS,
      homeSystemId: 30_000_797,
      radius: 2,
      exclusiveHotspots: true,
      maxSystemsPerCharacter: 1,
    };
    storeSettings(settings);
    // A bare URL, or one carrying only other keys, falls back to what was stored.
    expect(loadSettings(new URLSearchParams())).toEqual(settings);
    expect(loadSettings(new URLSearchParams("plan=9848"))).toEqual(settings);
    // A URL with any setting of its own is the whole scenario.
    expect(loadSettings(new URLSearchParams("system=30000142"))).toEqual({
      ...DEFAULT_SETTINGS,
      homeSystemId: 30_000_142,
    });
    // Back to the defaults is remembered too.
    storeSettings(DEFAULT_SETTINGS);
    expect(loadSettings(new URLSearchParams())).toEqual(DEFAULT_SETTINGS);
  });

  test("unreadable stored settings fall back to defaults", () => {
    window.localStorage.setItem("iskworks.piPlanner.settings", "system=abc&radius=99");
    expect(loadSettings(new URLSearchParams())).toEqual(DEFAULT_SETTINGS);
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    expect(loadSettings(new URLSearchParams())).toEqual(DEFAULT_SETTINGS);
  });

  test("a zero systems limit reads as none", () => {
    expect(settingsFromQuery(new URLSearchParams("sys=0")).maxSystemsPerCharacter).toBeNull();
    expect(settingsFromQuery(new URLSearchParams("sys=1")).maxSystemsPerCharacter).toBe(1);
  });

  test("a prefilled character keeps its EVE id", () => {
    storeCharacters([{ name: "Valka", interplanetaryConsolidation: 4, commandCenterUpgrades: 5, eveCharacterId: 2_119_000_001 }]);
    expect(loadCharacters()[0].eveCharacterId).toBe(2_119_000_001);
    window.localStorage.setItem("iskworks.piPlanner.characters", JSON.stringify([{ name: "X", eveCharacterId: "junk" }]));
    expect(loadCharacters()[0]).not.toHaveProperty("eveCharacterId");
  });

  test("characters are remembered, clamped, and survive blocked storage", () => {
    storeCharacters([{ name: "Valka", interplanetaryConsolidation: 4, commandCenterUpgrades: 5 }]);
    expect(loadCharacters()).toEqual([{ name: "Valka", interplanetaryConsolidation: 4, commandCenterUpgrades: 5 }]);

    window.localStorage.setItem(
      "iskworks.piPlanner.characters",
      JSON.stringify([{ interplanetaryConsolidation: 9, commandCenterUpgrades: -2 }]),
    );
    expect(loadCharacters()).toEqual([{ name: "Character 1", interplanetaryConsolidation: 5, commandCenterUpgrades: 0 }]);

    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    expect(loadCharacters()).toEqual(DEFAULT_CHARACTERS);
    expect(() => storeCharacters(DEFAULT_CHARACTERS)).not.toThrow();
  });
});

describe("picks", () => {
  const read = (query: string) => loadPicks(new URLSearchParams(query));

  test("round-trip through the URL", () => {
    const picks = [
      { typeId: 9848, perWeek: "1000" },
      { typeId: 9832, perWeek: null },
    ];
    const query = picksToQuery(picks, new URLSearchParams("system=1&plan=5"));
    expect(query.get("make")).toBe("9848:1000,9832");
    expect(query.get("system")).toBe("1");
    // An old link's own key doesn't linger next to the new one.
    expect(query.has("plan")).toBe(false);
    expect(loadPicks(query)).toEqual(picks);
    expect(picksToQuery([], query).has("make")).toBe(false);
  });

  test("an old plan= link is one pick, and make= wins over it", () => {
    expect(read("plan=9848")).toEqual([{ typeId: 9848, perWeek: null }]);
    expect(read("plan=9848&make=9832")).toEqual([{ typeId: 9832, perWeek: null }]);
    expect(read("plan=junk")).toEqual([]);
  });

  test("junk is dropped, a repeated product counts once and ten is the most", () => {
    expect(read("make=abc,-4,0,,1.5,9848:x,9832:0,2393:-1,3695:0800")).toEqual([
      { typeId: 9848, perWeek: null },
      { typeId: 9832, perWeek: null },
      { typeId: 2393, perWeek: null },
      { typeId: 3695, perWeek: "800" },
    ]);
    expect(read("make=9848:5,9848:7")).toEqual([{ typeId: 9848, perWeek: "5" }]);
    expect(read(`make=${Array.from({ length: 12 }, (_, index) => index + 1).join(",")}`)).toHaveLength(10);
  });

  test("are remembered until a link brings its own scenario", () => {
    expect(read("")).toEqual([]);
    const picks = [{ typeId: 9848, perWeek: "1000" }];
    storePicks(picks);
    expect(read("")).toEqual(picks);
    expect(read("make=9832")).toEqual([{ typeId: 9832, perWeek: null }]);
    // A shared or loaded scenario without picks is the best mix.
    expect(read("system=30000142")).toEqual([]);
    storePicks([]);
    expect(read("")).toEqual([]);
  });

  test("survive blocked storage", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    expect(read("")).toEqual([]);
    expect(() => storePicks([{ typeId: 1, perWeek: null }])).not.toThrow();
  });

  test("come back from a saved plan, old or new", () => {
    expect(picksFromSnapshot({ targets: [{ typeId: 9848, unitsPerWeek: "1000" }], targetTypeId: 5 })).toEqual([
      { typeId: 9848, perWeek: "1000" },
    ]);
    expect(picksFromSnapshot({ targetTypeId: 9848 })).toEqual([{ typeId: 9848, perWeek: null }]);
    expect(picksFromSnapshot({ targetTypeId: null })).toEqual([]);
  });

  test("names read as a sentence", () => {
    expect(joinNames(["Robotics"])).toBe("Robotics");
    expect(joinNames(["Robotics", "Coolant"])).toBe("Robotics and Coolant");
    expect(joinNames(["Robotics", "Coolant", "Water"])).toBe("Robotics, Coolant and Water");
  });
});
