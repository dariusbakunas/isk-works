import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { beforeEach, describe, expect, test, vi } from "vitest";

import type { PlannerPlanets, PlannerRanking, RankedProduct } from "../../../../../api/pi-planner";
import { ApiError } from "../../../../../api/workspace";
import { PlannerPage } from "../planner-page";
import { planTarget, SOLUTION } from "./plan-fixture";
import { PRODUCTS, recommendations } from "./recommendations-fixture";

const api = vi.hoisted(() => ({
  getPlannerPlanets: vi.fn(),
  getPlannerCharacters: vi.fn(),
  getPlannerProducts: vi.fn(),
  recommendPlanets: vi.fn(),
  rankProducts: vi.fn(),
  saveDensities: vi.fn(),
  savePlanetSettings: vi.fn(),
  solvePlan: vi.fn(),
}));
vi.mock("../../../../../api/pi-planner", async () => ({
  ...(await vi.importActual("../../../../../api/pi-planner")),
  ...api,
}));
const plansApi = vi.hoisted(() => ({ savePlan: vi.fn() }));
vi.mock("../../../../../api/pi-plans", async () => ({
  ...(await vi.importActual("../../../../../api/pi-plans")),
  ...plansApi,
}));

// The real selector loads regions and hubs; here it shows its scope and
// picks one staging market.
const STAGING = { regionId: 10_000_009, locationId: 1_035_466_617_946 };
vi.mock("../../../../../components/market-scope-selector", () => ({
  MarketScopeSelector: ({ onChange, scope }: { onChange: (scope: unknown) => void; scope: unknown }) => (
    <button data-scope={JSON.stringify(scope)} onClick={() => onChange(STAGING)} type="button">
      Market scope
    </button>
  ),
}));

const HOME = 30_000_797;

function planets(densityPct: string | null): PlannerPlanets {
  return {
    systems: [{ solarSystemId: HOME, name: "Q-3HS5", securityStatus: "-0.58", regionName: "Insmother", band: "null", jumps: 0 }],
    planets: [
      {
        planetId: 1,
        name: "Q-3HS5 I",
        solarSystemId: HOME,
        jumps: 0,
        typeId: 2015,
        typeName: "Planet (Lava)",
        customsRate: null,
        contested: false,
        settingsUpdatedAt: null,
        resources: ["Base Metals", "Felsic Magma", "Heavy Metals", "Non-CS Crystals", "Suspended Plasma"].map(
          (name, index) => ({
            typeId: 2300 + index,
            name,
            densityPct: index === 0 ? densityPct : null,
            headValue: null,
            updatedAt: index === 0 && densityPct ? "2026-10-31T00:00:00Z" : null,
            defaultDensityPct: "25",
          }),
        ),
      },
    ],
  };
}

function product(overrides: Partial<RankedProduct> = {}): RankedProduct {
  return {
    typeId: 9848,
    name: "Robotics",
    tier: 3,
    iskPerMonth: "1420000000",
    unitsPerHour: "6.5",
    colonies: 5,
    chains: 1,
    inputs: [
      { resourceTypeId: 2300, resourceName: "Base Metals", planetId: 1, planetName: "Q-3HS5 I", source: "scanned", contested: false },
      { resourceTypeId: 2302, resourceName: "Heavy Metals", planetId: 1, planetName: "Q-3HS5 I", source: "default", contested: false },
    ],
    bought: [],
    confidence: "0.5",
    effort: { loginsPerWeekByCharacter: ["2.33"], haulRunsPerWeek: "2.33", stopsPerRun: 5, m3PerRun: "7800" },
    haulConstrainedDays: null,
    ...overrides,
  };
}

const RANKING: PlannerRanking = {
  market: { regionId: 10_000_002, locationId: 60_003_760 },
  priceObservedAt: "2026-10-31T00:00:00Z",
  availableColonies: 5,
  ranked: [product()],
  outOfReach: [
    { typeId: 2867, name: "Broadcast Node", tier: 4, reason: { kind: "needsColonies", needed: 14, available: 5 } },
    { typeId: 2876, name: "Organic Mortar Applicators", tier: 3, reason: { kind: "missingResource", typeId: 2287, name: "Planktic Colonies" } },
    { typeId: 9834, name: "Guidance Systems", tier: 3, reason: { kind: "noPrice" } },
  ],
};

let location = "";
function Spy() {
  location = useLocation().search;
  return null;
}

function renderPage(path = `/planetary/planner?system=${HOME}`, state?: unknown) {
  const [pathname, search = ""] = path.split("?");
  return render(
    <MemoryRouter initialEntries={[{ pathname, search: search ? `?${search}` : "", state }]}>
      <Routes>
        <Route
          element={
            <>
              <PlannerPage />
              <Spy />
            </>
          }
          path="/planetary/planner"
        />
      </Routes>
    </MemoryRouter>,
  );
}

beforeEach(() => {
  window.localStorage.clear();
  Object.values(api).forEach((mock) => mock.mockReset());
  Object.values(plansApi).forEach((mock) => mock.mockReset());
  api.getPlannerPlanets.mockResolvedValue(planets("40"));
  api.getPlannerCharacters.mockResolvedValue([]);
  api.getPlannerProducts.mockResolvedValue(PRODUCTS);
  api.recommendPlanets.mockResolvedValue(recommendations());
  api.rankProducts.mockResolvedValue(RANKING);
  api.saveDensities.mockResolvedValue(undefined);
});

describe("PlannerPage", () => {
  test("without a home system it shows the three steps", () => {
    renderPage("/planetary/planner");
    expect(screen.getByText("Plan planetary production")).toBeInTheDocument();
    expect(screen.getByText("Pick your home system.")).toBeInTheDocument();
    expect(api.getPlannerPlanets).not.toHaveBeenCalled();
  });

  test("says the planner is a work in progress until dismissed", async () => {
    const { unmount } = renderPage("/planetary/planner");
    const note = screen.getByRole("note", { name: "Work in progress" });
    expect(note).toHaveTextContent("still being tuned");

    await userEvent.click(within(note).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("note", { name: "Work in progress" })).not.toBeInTheDocument();

    unmount();
    renderPage("/planetary/planner");
    expect(screen.queryByRole("note", { name: "Work in progress" })).not.toBeInTheDocument();
  });

  test("ranks the products with effort, inputs and confidence", async () => {
    renderPage();
    const products = await screen.findByRole("table", { name: "Products" });
    expect(within(products).getByText("Robotics")).toBeInTheDocument();
    expect(within(products).getByText("1.4B")).toHaveAttribute("title", expect.stringContaining("1,420,000,000"));
    expect(within(products).getByText(/2\.3 logins/)).toBeInTheDocument();
    expect(within(products).getByText("Heavy Metals")).toHaveAttribute("data-unscanned", "true");
    expect(within(products).getByText("Base Metals")).not.toHaveAttribute("data-unscanned");
    expect(within(products).getByLabelText("Confidence 50 %")).toHaveAttribute("data-filled", "2");
    expect(api.rankProducts).toHaveBeenCalledWith(
      expect.objectContaining({ homeSystemId: HOME, radius: 1, resetDays: 3, haulDays: 3, upliftAtLogin: true }),
    );
    expect(screen.getByText("1 system · 1 planet")).toBeInTheDocument();
  });

  test("prices at the workspace's market until another is picked", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("Robotics");
    expect(api.rankProducts).toHaveBeenLastCalledWith(expect.objectContaining({ market: null }));
    const picker = screen.getByRole("button", { name: "Market scope" });
    // What the ranking was priced at.
    await waitFor(() =>
      expect(picker).toHaveAttribute("data-scope", JSON.stringify({ regionId: 10_000_002, locationId: 60_003_760 })),
    );

    await user.click(picker);
    await waitFor(() => expect(api.rankProducts).toHaveBeenLastCalledWith(expect.objectContaining({ market: STAGING })));
    expect(location).toContain("market=10000009%3A1035466617946");
    expect(picker).toHaveAttribute("data-scope", JSON.stringify(STAGING));

    await user.click(screen.getByRole("button", { name: "Use workspace default" }));
    await waitFor(() => expect(api.rankProducts).toHaveBeenLastCalledWith(expect.objectContaining({ market: null })));
    expect(location).not.toContain("market=");
  });

  test("a market in the URL is the one ranked and solved at", async () => {
    api.solvePlan.mockResolvedValue(SOLUTION);
    renderPage(`/planetary/planner?system=${HOME}&market=10000009`, { view: "plan" });
    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenCalledWith(expect.objectContaining({ market: { regionId: 10_000_009 } })),
    );
    expect(api.rankProducts).toHaveBeenCalledWith(expect.objectContaining({ market: { regionId: 10_000_009 } }));
  });

  test("out of reach is collapsed and offers each reason's action", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("Robotics");
    expect(screen.queryByText("Broadcast Node")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Expand Out of reach" }));
    expect(screen.getByText("Needs 14 colonies — your characters have 5")).toBeInTheDocument();
    expect(screen.getByText("No market price yet")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try 2 jumps" }));
    expect(location).toContain("radius=2");
    await user.click(screen.getByRole("button", { name: "Add a character" }));
    expect(screen.getAllByTestId("scenario-character")).toHaveLength(2);
  });

  test("scenario changes go to the URL and characters to storage", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("Robotics");
    await user.click(within(screen.getByRole("radiogroup", { name: "Haul every" })).getByRole("radio", { name: "7d" }));
    expect(location).toContain("haul=7");
    await user.click(screen.getByLabelText("Uplift to skyhook at each login"));
    expect(location).toContain("uplift=0");

    const raise = screen.getByRole("button", { name: "Raise Command Center Upgrades" });
    await user.click(raise);
    expect(raise).toBeDisabled();
    expect(JSON.parse(window.localStorage.getItem("iskworks.piPlanner.characters") ?? "[]")[0].commandCenterUpgrades).toBe(5);
    await waitFor(() =>
      expect(api.rankProducts).toHaveBeenLastCalledWith(
        expect.objectContaining({ haulDays: 7, upliftAtLogin: false, characters: [{ interplanetaryConsolidation: 4, commandCenterUpgrades: 5 }] }),
      ),
    );
  });

  test("a systems limit goes to the URL and the solve, and clears", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue(SOLUTION);
    renderPage();
    await screen.findByText("Robotics");
    await user.click(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" }));
    await screen.findByRole("table", { name: "Colonies" });

    const limit = screen.getByLabelText("Max systems per character");
    await user.type(limit, "1");
    expect(location).toContain("sys=1");
    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenLastCalledWith(expect.objectContaining({ maxSystemsPerCharacter: 1 })),
    );

    await user.clear(limit);
    expect(location).not.toContain("sys=");
    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenLastCalledWith(expect.objectContaining({ maxSystemsPerCharacter: null })),
    );
  });

  test("the scenario is remembered when the planner is opened again without one", async () => {
    const user = userEvent.setup();
    const first = renderPage();
    await screen.findByText("Robotics");
    await user.click(screen.getByLabelText("One character per hotspot"));
    await user.click(within(screen.getByRole("radiogroup", { name: "Haul every" })).getByRole("radio", { name: "7d" }));
    first.unmount();

    // Arriving from the navigation: no query at all.
    renderPage("/planetary/planner");
    await screen.findByText("Robotics");
    expect(screen.getByLabelText("One character per hotspot")).toBeChecked();
    await waitFor(() =>
      expect(api.rankProducts).toHaveBeenLastCalledWith(
        expect.objectContaining({ homeSystemId: HOME, haulDays: 7, exclusiveHotspots: true }),
      ),
    );
    // The next change keeps the remembered settings and puts them in the URL.
    await user.click(screen.getByLabelText("Buy intermediates"));
    expect(location).toContain(`system=${HOME}`);
    expect(location).toContain("solo=1");
    expect(location).toContain("buy=1");
  });

  test("a link's own scenario wins over the remembered one, and is remembered next", async () => {
    window.localStorage.setItem("iskworks.piPlanner.settings", "system=30000142&solo=1");
    const first = renderPage();
    await screen.findByText("Robotics");
    expect(screen.getByLabelText("One character per hotspot")).not.toBeChecked();
    expect(api.getPlannerPlanets).toHaveBeenLastCalledWith(HOME, 1);
    first.unmount();

    renderPage("/planetary/planner");
    await screen.findByText("Robotics");
    expect(api.getPlannerPlanets).toHaveBeenLastCalledWith(HOME, 1);
    expect(screen.getByLabelText("One character per hotspot")).not.toBeChecked();
  });

  test("one character per hotspot goes to the URL and the solve", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue(SOLUTION);
    renderPage();
    await screen.findByText("Robotics");
    await user.click(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" }));
    await screen.findByRole("table", { name: "Colonies" });
    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenLastCalledWith(expect.objectContaining({ exclusiveHotspots: false })),
    );

    await user.click(screen.getByLabelText("One character per hotspot"));
    expect(location).toContain("solo=1");
    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenLastCalledWith(expect.objectContaining({ exclusiveHotspots: true })),
    );
  });

  test("saves the plan on screen with the scenario's character names", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue(SOLUTION);
    plansApi.savePlan.mockResolvedValue({ id: "plan-9", name: "Mine" });
    window.localStorage.setItem(
      "iskworks.piPlanner.characters",
      JSON.stringify([{ name: "Valka", interplanetaryConsolidation: 4, commandCenterUpgrades: 4, eveCharacterId: 2_119_000_001 }]),
    );
    renderPage();
    await screen.findByText("Robotics");
    await user.click(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" }));
    await screen.findByRole("table", { name: "Colonies" });

    await user.click(screen.getByRole("button", { name: "Save plan" }));
    const dialog = screen.getByRole("dialog", { name: "Save plan" });
    const name = within(dialog).getByLabelText("Name");
    expect((name as HTMLInputElement).value).toMatch(/^Q-3HS5 · Mechanical Parts · /);
    await user.clear(name);
    await user.type(name, "Mine");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));

    expect(plansApi.savePlan).toHaveBeenCalledWith({
      name: "Mine",
      scenario: expect.objectContaining({
        homeSystemId: HOME,
        characters: [{ interplanetaryConsolidation: 4, commandCenterUpgrades: 4 }],
        characterNames: ["Valka"],
        eveCharacterIds: [2_119_000_001],
        targets: [],
      }),
      solution: SOLUTION,
    });
    expect(await screen.findByRole("link", { name: "Open saved plan" })).toHaveAttribute("href", "/planetary/plans/plan-9");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  test("arriving from a saved plan opens the Plan tab", async () => {
    api.solvePlan.mockResolvedValue(SOLUTION);
    renderPage(`/planetary/planner?system=${HOME}`, { view: "plan" });
    expect(await screen.findByRole("table", { name: "Colonies" })).toBeInTheDocument();
  });

  test("an empty plan can't be saved", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue({ ...SOLUTION, plan: { ...SOLUTION.plan, colonies: [], flows: [] } });
    renderPage();
    await screen.findByText("Robotics");
    await user.click(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" }));
    expect(await screen.findByRole("button", { name: "Save plan" })).toBeDisabled();
  });

  test("add character picks one connected character at a time", async () => {
    const user = userEvent.setup();
    api.getPlannerCharacters.mockResolvedValue([
      { eveCharacterId: 1, name: "Valka", interplanetaryConsolidation: 5, commandCenterUpgrades: 3 },
      { eveCharacterId: 2, name: "Alt", interplanetaryConsolidation: null, commandCenterUpgrades: null },
      { eveCharacterId: 3, name: "Hauler", interplanetaryConsolidation: 2, commandCenterUpgrades: 2 },
    ]);
    renderPage();
    await screen.findByText("Robotics");
    await user.click(screen.getByRole("button", { name: "Add character" }));
    await user.click(screen.getByRole("menuitem", { name: "Valka · IC 5 · CCU 3" }));
    // Picking a real character replaces the starting placeholder.
    let rows = screen.getAllByTestId("scenario-character");
    expect(rows).toHaveLength(1);
    expect(within(rows[0]).getByText("Valka")).toBeInTheDocument();
    expect(within(rows[0]).getByText("→ 6 planets")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Add character" }));
    expect(screen.queryByRole("menuitem", { name: /Valka/ })).toBeNull();
    await user.click(screen.getByRole("menuitem", { name: "Alt · skills not synced" }));
    rows = screen.getAllByTestId("scenario-character");
    expect(rows).toHaveLength(2);
    expect(within(rows[1]).getByText("→ 1 planet")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Add character" }));
    expect(screen.queryByRole("menuitem", { name: /^All/ })).toBeNull();
    await user.click(screen.getByRole("menuitem", { name: "Custom character" }));
    expect(screen.getAllByTestId("scenario-character")).toHaveLength(3);
  });

  test("add character can add every connected character at once", async () => {
    const user = userEvent.setup();
    api.getPlannerCharacters.mockResolvedValue([
      { eveCharacterId: 1, name: "Valka", interplanetaryConsolidation: 5, commandCenterUpgrades: 3 },
      { eveCharacterId: 2, name: "Alt", interplanetaryConsolidation: 4, commandCenterUpgrades: 4 },
    ]);
    renderPage();
    await screen.findByText("Robotics");
    await user.click(screen.getByRole("button", { name: "Add character" }));
    await user.click(screen.getByRole("menuitem", { name: "All 2 not yet added" }));
    const rows = screen.getAllByTestId("scenario-character");
    expect(rows.map((row) => within(row).getByText(/Valka|Alt/).textContent)).toEqual(["Valka", "Alt"]);
  });

  test("with nothing scanned a banner links to the unscanned planets", async () => {
    const user = userEvent.setup();
    api.getPlannerPlanets.mockResolvedValue(planets(null));
    renderPage();
    await screen.findByText("No planets scanned yet");
    await user.click(screen.getByRole("button", { name: "Show not scanned" }));
    expect(screen.getByRole("tab", { name: "Not scanned" })).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByLabelText("Heavy Metals density percent"));
    await user.keyboard("50{Enter}");
    expect(screen.queryByText("No planets scanned yet")).toBeNull();
  });

  test("unscanned planets stay out of the plan until estimates are on", async () => {
    const user = userEvent.setup();
    api.getPlannerPlanets.mockResolvedValue(planets(null));
    api.rankProducts.mockResolvedValue({
      ...RANKING,
      ranked: [],
      outOfReach: [
        { typeId: 9848, name: "Robotics", tier: 3, reason: { kind: "notScanned", typeId: 2302, name: "Heavy Metals" } },
      ],
    });
    renderPage();
    await screen.findByText("No planets scanned yet");
    await waitFor(() =>
      expect(api.rankProducts).toHaveBeenLastCalledWith(expect.objectContaining({ estimateUnscanned: false })),
    );
    // Nothing is buildable yet, but that's down to scanning, not the scenario.
    expect(screen.queryByText(/Nothing can be built/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Expand Out of reach" }));
    expect(screen.getByText("Not scanned: Heavy Metals — no planet within 1 jump has a reading")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Estimate unscanned planets" }));
    expect(location).toContain("estimate=1");
    expect(screen.getByLabelText("Estimate unscanned planets")).toBeChecked();
    await waitFor(() =>
      expect(api.rankProducts).toHaveBeenLastCalledWith(expect.objectContaining({ estimateUnscanned: true })),
    );
  });

  test("nothing feasible offers a wider radius and buying", async () => {
    const user = userEvent.setup();
    api.rankProducts.mockResolvedValue({ ...RANKING, ranked: [] });
    renderPage();
    expect(await screen.findByText("Nothing can be built within 1 jump with these characters.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Allow buying intermediates" }));
    expect(location).toContain("buy=1");
  });

  test("an SDE without planner data asks for a re-import", async () => {
    api.getPlannerPlanets.mockRejectedValue(
      new ApiError(409, { code: "sde_missing_planner_data", message: "Re-import the SDE." }),
    );
    renderPage();
    expect(await screen.findByText("Planet data needs an SDE re-import")).toBeInTheDocument();
    expect(screen.getByText("make sde-import SDE_PATH=…")).toBeInTheDocument();
  });
});

describe("PlannerPage plan tab", () => {
  const solution = {
    ...SOLUTION,
    plan: {
      ...SOLUTION.plan,
      colonies: SOLUTION.plan.colonies.map((colony) => ({ ...colony, planetId: 1, planetName: "Q-3HS5 I" })),
      sharedHotspots: [],
    },
    whatIfs: {
      ...SOLUTION.whatIfs,
      scanFirst: [
        {
          planetId: 1,
          planetName: "Q-3HS5 I",
          resourceTypeId: 2302,
          resourceName: "Heavy Metals",
          source: "default" as const,
          iskPerMonth: "90000000",
        },
      ],
    },
  };

  test("solves on opening and scan-first rings the reading", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue(solution);
    renderPage();
    await screen.findByText("Robotics");
    expect(api.solvePlan).not.toHaveBeenCalled();

    await user.click(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" }));
    expect(await screen.findByRole("table", { name: "Colonies" })).toBeInTheDocument();
    expect(api.solvePlan).toHaveBeenCalledWith(expect.objectContaining({ homeSystemId: HOME }));

    await user.click(screen.getByRole("button", { name: /Q-3HS5 I · Heavy Metals/ }));
    expect(
      within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Scan & rank" }),
    ).toHaveAttribute("aria-selected", "true");
    const cell = screen.getByLabelText("Heavy Metals density percent").closest("[data-testid='density-cell']");
    expect(cell).toHaveAttribute("data-highlighted", "true");
    expect(document.activeElement).toBe(screen.getByLabelText("Heavy Metals density percent"));
  });

  test("plan this solves for one product until the best mix is back", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue(solution);
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Plan Robotics" }));
    expect(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(location).toContain("make=9848");
    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenLastCalledWith(
        expect.objectContaining({ targets: [{ typeId: 9848, unitsPerWeek: null }] }),
      ),
    );
    await user.click(screen.getByRole("button", { name: "Show the best mix" }));
    expect(location).not.toContain("make=");
    await waitFor(() => expect(api.solvePlan).toHaveBeenLastCalledWith(expect.objectContaining({ targets: [] })));
    expect(screen.queryByRole("button", { name: "Show the best mix" })).toBeNull();
  });

  test("plan this after the best mix never shows the best mix as the product's plan", async () => {
    const user = userEvent.setup();
    // The best mix answers; the product's solve is still running.
    api.solvePlan.mockImplementation((scenario: { targets: unknown[] }) =>
      scenario.targets.length === 0 ? Promise.resolve(solution) : new Promise(() => {}),
    );
    renderPage();
    await screen.findByText("Robotics");
    const sections = screen.getByRole("tablist", { name: "Planner sections" });
    await user.click(within(sections).getByRole("tab", { name: "Plan" }));
    expect(await screen.findByRole("table", { name: "Colonies" })).toBeInTheDocument();
    expect(api.solvePlan).toHaveBeenCalledTimes(1);

    await user.click(within(sections).getByRole("tab", { name: "Scan & rank" }));
    await user.click(screen.getByRole("button", { name: "Plan Robotics" }));

    await waitFor(() =>
      expect(api.solvePlan).toHaveBeenLastCalledWith(
        expect.objectContaining({ targets: [{ typeId: 9848, unitsPerWeek: null }] }),
      ),
    );
    // One solve for the product, and none repeating the best mix on the way.
    expect(api.solvePlan).toHaveBeenCalledTimes(2);
    expect(screen.getByText("Optimising colonies…")).toBeInTheDocument();
    expect(screen.queryByRole("table", { name: "Colonies" })).toBeNull();
  });

  test("a resource extracted on two planets is listed once", async () => {
    const base = { resourceTypeId: 2300, resourceName: "Base Metals", planetName: "Q-3HS5 I", contested: false };
    api.rankProducts.mockResolvedValue({
      ...RANKING,
      ranked: [
        product({
          typeId: 2398,
          name: "Reactive Metals",
          tier: 1,
          inputs: [
            { ...base, planetId: 1, source: "scanned" },
            { ...base, planetId: 2, planetName: "Q-3HS5 II", source: "default" },
          ],
        }),
      ],
    });
    renderPage();
    const products = await screen.findByRole("table", { name: "Products" });
    const inputs = within(products).getAllByText("Base Metals");
    expect(inputs).toHaveLength(1);
    expect(inputs[0]).toHaveAttribute("data-unscanned", "true");
  });

  test("a solve past its deadline says so", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockRejectedValue(
      new ApiError(408, { code: "solve_timeout", message: "The plan took too long to solve." }),
    );
    renderPage();
    await screen.findByText("Robotics");
    await user.click(within(screen.getByRole("tablist", { name: "Planner sections" })).getByRole("tab", { name: "Plan" }));
    expect(await screen.findByText("Solve timed out")).toBeInTheDocument();
    expect(screen.getByText("The plan took too long to solve.")).toBeInTheDocument();
  });
});

describe("PlannerPage with products picked", () => {
  const picker = () => screen.getByRole("region", { name: "What do you want to make?" });
  const search = () => within(picker()).getByRole("combobox", { name: "Add a product" });
  const lastTargets = (mock: { mock: { lastCall?: unknown[] } }) =>
    (mock.mock.lastCall?.[0] as { targets?: unknown }).targets;

  test("products can be picked before a home system, which it then asks for", async () => {
    const user = userEvent.setup();
    renderPage("/planetary/planner");
    await waitFor(() => expect(search()).toBeEnabled());
    await user.type(search(), "robo{Enter}");
    await user.type(search(), "cool{Enter}");
    expect(location).toBe("?make=9848%2C9832");
    expect(screen.getByText("Pick a home system to see planets for Robotics and Coolant.")).toBeInTheDocument();
    expect(screen.queryByText("Plan planetary production")).toBeNull();
    expect(api.recommendPlanets).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Choose a home system" }));
    expect(screen.getByLabelText("Home system")).toHaveFocus();
  });

  test("without picks there is only the ranking", async () => {
    renderPage();
    await screen.findByRole("table", { name: "Products" });
    expect(screen.queryByRole("tablist", { name: "Ranking view" })).toBeNull();
    expect(screen.queryByText("Scan these first")).toBeNull();
    expect(api.recommendPlanets).not.toHaveBeenCalled();
  });

  test("picks show recommended planets, and all products stay a tab away", async () => {
    const user = userEvent.setup();
    renderPage(`/planetary/planner?system=${HOME}&make=9848:1000,9832`);
    expect(await screen.findByRole("table", { name: "Recommended planets" })).toBeInTheDocument();
    expect(screen.queryByRole("table", { name: "Products" })).toBeNull();
    expect(api.recommendPlanets).toHaveBeenCalledTimes(1);
    expect(api.recommendPlanets).toHaveBeenCalledWith(
      expect.objectContaining({
        homeSystemId: HOME,
        targets: [
          { typeId: 9848, unitsPerWeek: "1000" },
          { typeId: 9832, unitsPerWeek: null },
        ],
      }),
    );
    // The ranking ignores the picks, so it isn't asked again for them.
    expect(api.rankProducts).toHaveBeenCalledTimes(1);
    expect(lastTargets(api.rankProducts)).toBeUndefined();

    const tabs = screen.getByRole("tablist", { name: "Ranking view" });
    await user.click(within(tabs).getByRole("tab", { name: "All products" }));
    expect(screen.getByRole("table", { name: "Products" })).toBeInTheDocument();
    // Adding a product comes back to its planets.
    await user.type(search(), "water{Enter}");
    expect(screen.getByRole("table", { name: "Recommended planets" })).toBeInTheDocument();
  });

  test("a saved reading refreshes the recommendations", async () => {
    const user = userEvent.setup();
    renderPage(`/planetary/planner?system=${HOME}&make=9848`);
    await screen.findByRole("table", { name: "Recommended planets" });
    expect(api.recommendPlanets).toHaveBeenCalledTimes(1);
    await user.click(screen.getByLabelText("Heavy Metals density percent"));
    await user.keyboard("50{Enter}");
    await waitFor(() => expect(api.recommendPlanets).toHaveBeenCalledTimes(2), { timeout: 2_000 });
  });

  test("Show rings and focuses the planet's first empty reading, whatever was filtered", async () => {
    const user = userEvent.setup();
    renderPage(`/planetary/planner?system=${HOME}&make=9848`);
    await screen.findByRole("table", { name: "Recommended planets" });
    await user.type(screen.getByRole("searchbox", { name: "Search planets" }), "nothing like it");
    await user.click(screen.getByRole("tab", { name: "Scanned" }));
    expect(screen.queryByLabelText("Heavy Metals density percent")).toBeNull();

    // The server lists Non-CS Crystals first; the scan list is alphabetical.
    await user.click(screen.getByRole("button", { name: "Show Q-3HS5 I" }));
    const input = screen.getByLabelText("Heavy Metals density percent");
    expect(input).toHaveFocus();
    expect(input.closest("[data-testid='density-cell']")).toHaveAttribute("data-highlighted", "true");
  });

  test("an old plan= link solves for its product", async () => {
    api.solvePlan.mockResolvedValue(SOLUTION);
    renderPage(`/planetary/planner?system=${HOME}&plan=9848`, { view: "plan" });
    await screen.findByRole("table", { name: "Colonies" });
    expect(lastTargets(api.solvePlan)).toEqual([{ typeId: 9848, unitsPerWeek: null }]);
  });

  const planned = (...targets: Parameters<typeof planTarget>[0][]) => ({
    ...SOLUTION,
    plan: { ...SOLUTION.plan, targets: targets.map((target) => planTarget(target)) },
  });
  const strip = () => screen.getByRole("region", { name: "Your products" });

  test("the plan says how each pick came out, and a short one changes the scenario", async () => {
    const user = userEvent.setup();
    api.solvePlan.mockResolvedValue(planned({ outcome: "short", madePerWeek: "620.00" }));
    renderPage(`/planetary/planner?system=${HOME}&make=9848:1000`, { view: "plan" });
    await screen.findByRole("table", { name: "Colonies" });
    expect(strip()).toHaveTextContent("620 of 1,000 /week");

    await user.click(within(strip()).getByRole("button", { name: "Try 2 jumps" }));
    expect(location).toContain("radius=2");
    expect(location).toContain("make=9848%3A1000");
    await user.click(within(strip()).getByRole("button", { name: "Allow buying intermediates" }));
    expect(location).toContain("buy=1");
    await user.click(within(strip()).getByRole("button", { name: "Add a character" }));
    await waitFor(() =>
      expect((api.solvePlan.mock.lastCall?.[0] as { characters: unknown[] }).characters).toHaveLength(2),
    );
  });

  test("when nothing can be made only the reasons show, and they lead to the scans", async () => {
    const user = userEvent.setup();
    const solved = planned({ outcome: "unreachable", reason: { kind: "notScanned", typeId: 2302, name: "Heavy Metals" } });
    api.solvePlan.mockResolvedValue({ ...solved, plan: { ...solved.plan, colonies: [], flows: [] } });
    renderPage(`/planetary/planner?system=${HOME}&make=9848`, { view: "plan" });
    expect(await screen.findByText("Heavy Metals isn't scanned yet")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Plan" })).toBeNull();
    expect(screen.queryByText(/Scanning these would start a plan/)).toBeNull();

    await user.click(within(strip()).getByRole("button", { name: "Show planets to scan" }));
    expect(screen.getByRole("region", { name: "Scan these first" })).toBeVisible();
  });

  test("recommended planets are tagged only while the plan answers these picks", async () => {
    const user = userEvent.setup();
    const solved = planned({});
    const [colony] = solved.plan.colonies;
    solved.plan = {
      ...solved.plan,
      colonies: [{ ...colony, planetId: 1, extracts: [{ typeId: 2300, name: "Base Metals", tier: 0, unitsPerHour: "1" }] }],
    };
    api.solvePlan.mockResolvedValue(solved);
    renderPage(`/planetary/planner?system=${HOME}&make=9848`);
    await screen.findByRole("table", { name: "Recommended planets" });
    expect(screen.queryByText("In plan")).toBeNull();

    const sections = screen.getByRole("tablist", { name: "Planner sections" });
    await user.click(within(sections).getByRole("tab", { name: "Plan" }));
    await screen.findByRole("table", { name: "Colonies" });
    await user.click(within(sections).getByRole("tab", { name: "Scan & rank" }));
    expect(screen.getAllByText("In plan")).toHaveLength(1);

    await user.type(within(picker()).getByLabelText("Robotics amount per week"), "1000{Enter}");
    expect(screen.queryByText("In plan")).toBeNull();
  });

  test("an amount is asked for once it is entered, and picks stay when the scenario changes", async () => {
    const user = userEvent.setup();
    renderPage(`/planetary/planner?system=${HOME}&make=9848`);
    await screen.findByRole("table", { name: "Recommended planets" });
    await user.type(within(picker()).getByLabelText("Robotics amount per week"), "1000{Enter}");
    expect(location).toContain("make=9848%3A1000");
    await waitFor(() => expect(lastTargets(api.recommendPlanets)).toEqual([{ typeId: 9848, unitsPerWeek: "1000" }]));

    await user.click(screen.getByLabelText("Buy intermediates"));
    expect(location).toContain("buy=1");
    expect(location).toContain("make=9848%3A1000");
  });

  test("picks are remembered, and still there after the next scenario change", async () => {
    const user = userEvent.setup();
    const first = renderPage(`/planetary/planner?system=${HOME}&make=9848`);
    await screen.findByRole("table", { name: "Recommended planets" });
    first.unmount();

    renderPage("/planetary/planner");
    await screen.findByRole("table", { name: "Recommended planets" });
    expect(within(picker()).getByRole("button", { name: "Remove Robotics" })).toBeInTheDocument();
    await user.click(screen.getByLabelText("Buy intermediates"));
    expect(location).toContain("make=9848");
    expect(within(picker()).getByRole("button", { name: "Remove Robotics" })).toBeInTheDocument();
  });
});
