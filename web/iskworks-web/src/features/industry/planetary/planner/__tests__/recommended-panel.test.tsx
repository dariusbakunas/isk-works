import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, test, vi } from "vitest";

import type { PiPlan, PlannerRecommendations } from "../../../../../api/pi-planner";
import { RecommendedPanel } from "../recommended-panel";
import { SOLUTION } from "./plan-fixture";
import { PRODUCTS, recommendations } from "./recommendations-fixture";

const actions = { onShow: vi.fn(), onTryRadius: vi.fn() };
beforeEach(() => Object.values(actions).forEach((mock) => mock.mockReset()));

function renderPanel(
  overrides: Partial<PlannerRecommendations> = {},
  { plan = null as PiPlan | null, radius = 1, refreshing = false } = {},
) {
  render(
    <RecommendedPanel
      {...actions}
      plan={plan}
      productName={(typeId) => PRODUCTS.find((product) => product.typeId === typeId)?.name ?? "?"}
      radius={radius}
      recommendations={recommendations(overrides)}
      refreshing={refreshing}
    />,
  );
}

function row(planetName: string, index = 0): HTMLElement {
  const table = screen.getByRole("table", { name: "Recommended planets" });
  return within(table).getAllByText(planetName)[index].closest("tr") as HTMLElement;
}

describe("RecommendedPanel", () => {
  test("groups planets by resource and says which product needs it", () => {
    renderPanel();
    expect(screen.getByRole("button", { name: "Collapse Base Metals" })).toHaveTextContent("for Robotics");
    const first = row("Q-3HS5 I");
    expect(within(first).getByText("62 %")).toBeInTheDocument();
    expect(within(first).getByText("1,240")).toBeInTheDocument();
    expect(first).toHaveTextContent("Heavy Metals");
    expect(first).toHaveTextContent("Non-CS Crystals");
    expect(within(row("Q-3HS5 II")).getByText("160 head value")).toBeInTheDocument();
  });

  test("tags the planets the plan uses, for what it uses them", () => {
    const { plan } = SOLUTION;
    const [extractor, factory] = plan.colonies;
    renderPanel({}, {
      plan: {
        ...plan,
        colonies: [
          { ...extractor, planetId: 1, extracts: [{ typeId: 2300, name: "Base Metals", tier: 0, unitsPerHour: "1" }] },
          { ...factory, planetId: 6 },
        ],
      },
    });
    expect(within(row("Q-3HS5 I")).getByText("In plan")).toBeInTheDocument();
    // The same planet's Heavy Metals aren't extracted.
    expect(within(row("Q-3HS5 I", 1)).queryByText("In plan")).toBeNull();
    expect(within(row("Q-3HS5 II")).queryByText("In plan")).toBeNull();
    expect(within(row("Q-3HS5 VI")).getByText("In plan")).toBeInTheDocument();
  });

  test("an unscanned planet never shows a percentage, and its yield is marked as a guess", () => {
    renderPanel();
    const unscanned = row("Q-3HS5 I", 1);
    expect(within(unscanned).getByText("Not scanned")).toBeInTheDocument();
    expect(unscanned.textContent).not.toContain("%");
    expect(within(unscanned).getByText("~430")).toBeInTheDocument();
  });

  test("a reading worse than an unscanned planet says so, and contested is marked", () => {
    renderPanel();
    const low = row("Q-3HS5 XII");
    expect(within(low).getByText("12 %")).toHaveAttribute("title", "Lower than we assume for an unscanned planet");
    expect(within(low).getByLabelText("Contested: other players extract here")).toBeInTheDocument();
  });

  test("scan these first says how much the scans settle and shows each planet", async () => {
    const user = userEvent.setup();
    const scan = recommendations().scanFirst[0];
    renderPanel({
      scanFirst: [scan, { ...scan, planetId: 2, planetName: "Q-3HS5 II", resources: [{ typeId: 2300, name: "Base Metals" }] }],
    });
    const list = screen.getByRole("region", { name: "Scan these first" });
    // Base Metals has a good reading, but this scan is still listed for it.
    expect(within(list).getByText("2 scans cover all 3 resources")).toBeInTheDocument();
    await user.click(within(list).getByRole("button", { name: "Show Q-3HS5 I" }));
    expect(actions.onShow).toHaveBeenCalledWith(1, [2303, 2302]);
  });

  test("resources that already have a good reading don't look forgotten", () => {
    renderPanel();
    expect(screen.getByText("1 scan covers the other 2 resources")).toBeInTheDocument();
  });

  test("scans that settle only some resources don't claim all of them", () => {
    const scan = recommendations().scanFirst[0];
    renderPanel({ scanFirst: [{ ...scan, resources: scan.resources.slice(0, 1) }] });
    expect(screen.getByText("1 scan covers 1 of the 2 resources left")).toBeInTheDocument();
  });

  test("with everything read, one quiet line", () => {
    renderPanel({ scanFirst: [] });
    expect(screen.getByText("Every resource you need has a reading.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Show/ })).toBeNull();
  });

  test("a resource nothing in range has isn't called read", () => {
    const { resources } = recommendations();
    renderPanel({ scanFirst: [], resources: [resources[0], { ...resources[1], planets: [] }] });
    expect(screen.queryByText("Every resource you need has a reading.")).toBeNull();
    expect(screen.getByText("Nothing left to scan. No planet within 1 jump has Heavy Metals.")).toBeInTheDocument();
    expect(screen.getByText("No planet within 1 jump has it.")).toBeInTheDocument();
  });

  test("factory planets show their tax, and P4 ones only for a P4", () => {
    renderPanel();
    expect(screen.getByRole("button", { name: "Collapse Factory planets" })).toBeInTheDocument();
    expect(within(row("Q-3HS5 VI")).getByText("8 % tax")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /P4 factory planets/ })).toBeNull();
  });

  test("a P4 pick adds the planets that can host its plant", () => {
    const { factories } = recommendations();
    renderPanel({ factories: { any: factories.any, highTech: [{ ...factories.any[0], planetId: 4, planetName: "Q-3HS5 IV" }] } });
    expect(screen.getByRole("button", { name: "Collapse P4 factory planets" })).toBeInTheDocument();
    expect(screen.getByLabelText("Only Barren and Temperate planets can host a high-tech plant")).toBeInTheDocument();
  });

  test("a P1 pick needs no factory planets", () => {
    renderPanel({ factories: { any: [], highTech: [] } });
    expect(screen.queryByRole("button", { name: /factory planets/i })).toBeNull();
  });

  test("a product out of reach says why and offers a wider radius", async () => {
    const user = userEvent.setup();
    const unreachable = [
      { typeId: 9832, name: "Coolant", reason: { kind: "missingResource" as const, typeId: 2309, name: "Ionic Solutions" } },
    ];
    renderPanel({ unreachable });
    const note = screen.getByText(/Coolant can't be made/).closest("li") as HTMLElement;
    expect(note).toHaveTextContent("no planet within 1 jump has Ionic Solutions");
    await user.click(within(note).getByRole("button", { name: "Try 2 jumps" }));
    expect(actions.onTryRadius).toHaveBeenCalledWith(2);
  });

  test("at the widest radius there is nothing wider to try", () => {
    renderPanel({ unreachable: [{ typeId: 9848, name: "Robotics", reason: { kind: "noFactoryPlanet" } }] }, { radius: 5 });
    expect(screen.getByText(/no planet within 5 jumps can host its factories/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Try/ })).toBeNull();
  });

  test("while refreshing the last list stays, marked busy", () => {
    renderPanel({}, { refreshing: true });
    expect(screen.getByRole("region", { name: "Recommended planets" })).toHaveAttribute("aria-busy", "true");
    expect(row("Q-3HS5 I")).toBeInTheDocument();
  });
});
