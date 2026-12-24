import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";

import { edgeWeight, edges } from "../flow-diagram";
import { PlanPanel } from "../plan-panel";
import { planTarget, SOLUTION } from "./plan-fixture";

function renderPanel(solving = false, solution = SOLUTION) {
  const onCadence = vi.fn();
  const onScanFirst = vi.fn();
  render(
    <PlanPanel
      characterNames={["Valka", "Alt"]}
      haulDays={3}
      onCadence={onCadence}
      onScanFirst={onScanFirst}
      resetDays={3}
      solution={solution}
      solving={solving}
    />,
  );
  return { onCadence, onScanFirst };
}

describe("PlanPanel", () => {
  test("a systems limit shows what it costs, and almost nothing reads as such", () => {
    const priced = { ...SOLUTION, whatIfs: { ...SOLUTION.whatIfs, withoutSystemLimit: "1520000000" } };
    renderPanel(false, priced);
    const limit = screen.getByText(/Without the system limit/);
    expect(limit).toHaveTextContent("+100M");
    expect(limit.querySelector("[title]")).toHaveAttribute("title", expect.stringContaining("100,000,000"));
    cleanup();

    // The node-limited search can land a limited plan above the free one.
    renderPanel(false, { ...SOLUTION, whatIfs: { ...SOLUTION.whatIfs, withoutSystemLimit: "1400000000" } });
    expect(screen.getByText("The system limit costs almost nothing.")).toBeInTheDocument();
  });

  test("no systems limit, no system-limit what-if", () => {
    renderPanel();
    expect(screen.queryByText(/system limit/)).not.toBeInTheDocument();
  });

  test("a plan over the systems limit warns", () => {
    renderPanel(false, { ...SOLUTION, plan: { ...SOLUTION.plan, systemsOverLimit: true } });
    expect(screen.getByText(/The systems limit couldn't be met exactly/)).toBeInTheDocument();
  });

  test("summarises the plan and lists colonies per character", () => {
    renderPanel();
    expect(screen.getAllByText("1.4B")[0].closest("[title]")).toHaveAttribute(
      "title",
      expect.stringContaining("1,420,000,000"),
    );
    expect(screen.getByText("3 of 4")).toBeInTheDocument();
    expect(screen.getByText("7,800 m³")).toBeInTheDocument();
    // formatIskSummary already ends in " ISK"; titles must not add another.
    for (const titled of document.querySelectorAll("[title]")) {
      expect(titled.getAttribute("title")).not.toMatch(/ISK ISK/);
    }

    const colonies = screen.getByRole("table", { name: "Colonies" });
    expect(within(colonies).getByText("Valka")).toBeInTheDocument();
    expect(within(colonies).getByText("Alt")).toBeInTheDocument();
    expect(within(colonies).getByText(/2 colonies · 1 system · /)).toBeInTheDocument();
    expect(within(colonies).getByText(/1 colony · 1 system · /)).toBeInTheDocument();
    expect(within(colonies).getByText("Factory")).toBeInTheDocument();
    expect(within(colonies).getAllByText("Extract + refine")).toHaveLength(2);
    expect(within(colonies).getByText("+1 storage")).toBeInTheDocument();
    // Both extractors on Q-3HS5 IV share the Base Metals hotspot.
    expect(within(colonies).getByText("shared with Alt").closest("[title]")).toHaveAttribute(
      "title",
      expect.stringContaining("Alt also extracts Base Metals on this planet"),
    );
    expect(within(colonies).getByText("shared with Valka")).toBeInTheDocument();
    expect(screen.getByRole("note")).toHaveTextContent("On 1 planet more than one of your characters extracts the same resource");
  });

  test("lists the command centers the plan needs, by type", () => {
    renderPanel();
    const list = screen.getByRole("region", { name: "Command centers" });
    expect(within(list).getByText("Command centers needed")).toBeInTheDocument();
    expect(within(list).getByLabelText("3 command centers")).toBeInTheDocument();
    const items = within(list).getAllByRole("listitem");
    expect(items.map((item) => item.textContent)).toEqual(["2 × Barren Command Center", "1 × Lava Command Center"]);
    // Each character brings their own.
    expect(items[0]).toHaveAttribute("title", "Valka 1 · Alt 1");
    expect(items[1]).toHaveAttribute("title", "Valka 1");
  });

  test("a checklist lists only the command centers still to place", () => {
    const panel = (indexes: number[]) => (
      <PlanPanel
        characterNames={["Valka", "Alt"]}
        haulDays={3}
        resetDays={3}
        setUp={{ indexes: new Set(indexes), onToggle: vi.fn() }}
        solution={SOLUTION}
        solving={false}
      />
    );
    const { rerender } = render(panel([]));
    const list = screen.getByRole("region", { name: "Command centers" });
    expect(within(list).getByText("Command centers to place")).toBeInTheDocument();
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);

    // Valka's Barren colony is set up: one Barren left, for Alt.
    rerender(panel([0]));
    expect(within(list).getByLabelText("2 command centers")).toBeInTheDocument();
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "1 × Barren Command Center",
      "1 × Lava Command Center",
    ]);
    expect(within(list).getAllByRole("listitem")[0]).toHaveAttribute("title", "Alt 1");

    rerender(panel([0, 1, 2]));
    expect(within(list).queryAllByRole("listitem")).toHaveLength(0);
    expect(within(list).getByText("Every command center is placed.")).toBeInTheDocument();
  });

  test("a plan that doesn't name its command centers shows no list", () => {
    const unnamed = {
      ...SOLUTION,
      plan: { ...SOLUTION.plan, colonies: SOLUTION.plan.colonies.map((colony) => ({ ...colony, commandCenter: null })) },
    };
    renderPanel(false, unnamed);
    expect(screen.queryByRole("region", { name: "Command centers" })).toBeNull();
  });

  test("the magnifier opens a colony's template", async () => {
    const user = userEvent.setup();
    renderPanel();
    await user.click(screen.getAllByRole("button", { name: "Show the template for Q-3HS5 IV" })[0]);
    expect(screen.getByRole("dialog", { name: "Q-3HS5 IV template" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  test("hovering a colony lights its flow node", () => {
    renderPanel();
    const node = () => document.querySelector('[data-colony="1"] rect');
    expect(node()).toHaveClass("stroke-border");
    fireEvent.mouseEnter(within(screen.getByRole("table", { name: "Colonies" })).getByText("Q-3HS5 V"));
    expect(node()).toHaveClass("stroke-primary");
    // Cross-character links are dashed.
    expect(document.querySelectorAll("path[data-cross]")).toHaveLength(1);
  });

  test("the grid highlights the current cadence and adopts a clicked one", async () => {
    const user = userEvent.setup();
    const { onCadence } = renderPanel();
    expect(screen.getByRole("button", { name: "Reset every 3d, haul every 3d" })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Reset every 7d, haul every 14d" }));
    expect(onCadence).toHaveBeenCalledWith(7, 14);
  });

  test("scan these first points at the reading", async () => {
    const user = userEvent.setup();
    const { onScanFirst } = renderPanel();
    const unscanned = screen.getByRole("button", { name: /Q-3HS5 IV · Base Metals/ });
    // An unscanned reading shows what scanning it could add.
    expect(unscanned).toHaveTextContent("+120M");
    expect(unscanned).toHaveAttribute("title", expect.stringMatching(/alone adds 120,000,000 ISK\/mo$/));
    await user.click(unscanned);
    expect(onScanFirst).toHaveBeenCalledWith(4, 2267);
  });

  test("an empty plan points at the readings worth scanning", async () => {
    const user = userEvent.setup();
    const onScanFirst = vi.fn();
    render(
      <PlanPanel
        characterNames={["Valka"]}
        haulDays={3}
        onCadence={vi.fn()}
        onScanFirst={onScanFirst}
        resetDays={3}
        solution={{ ...SOLUTION, plan: { ...SOLUTION.plan, colonies: [], flows: [], inputs: [], sharedHotspots: [] } }}
        solving={false}
      />,
    );
    expect(screen.getByText(/Nothing you have scanned can be planned yet/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Q-3HS5 IV · Base Metals/ }));
    expect(onScanFirst).toHaveBeenCalledWith(4, 2267);
  });

  test("an empty plan for picked products leaves the reasons to their strip", () => {
    const { container } = render(
      <PlanPanel
        characterNames={["Valka"]}
        haulDays={3}
        resetDays={3}
        solution={{ ...SOLUTION, plan: { ...SOLUTION.plan, colonies: [], targets: [planTarget({ outcome: "unreachable" })] } }}
        solving={false}
      />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  test("marks only the what-ifs that fall short of the picked products", () => {
    const { whatIfs } = SOLUTION;
    renderPanel(false, {
      ...SOLUTION,
      whatIfs: {
        ...whatIfs,
        perCharacterShort: [true, false],
        perRadius: whatIfs.perRadius.map((entry) => ({ ...entry, short: entry.jumps === 0 })),
        grid: whatIfs.grid.map((cell) => ({ ...cell, short: cell.resetDays === 7 && cell.haulDays === 14 })),
        withoutSystemLimit: "1520000000",
        withoutSystemLimitShort: true,
      },
    });
    const aside = screen.getByRole("complementary", { name: "What-ifs" });
    const marks = within(aside).getAllByRole("img", { name: "Falls short of your products" });
    expect(marks.map((mark) => mark.closest("li, td, p, [data-radius]")?.textContent)).toEqual([
      expect.stringMatching(/^1\.5B/),
      expect.stringMatching(/^1 character/),
      expect.stringMatching(/^0j/),
      expect.stringMatching(/^Without the system limit/),
    ]);
    // Not only on hover: a phone has none.
    expect(within(aside).getByText("falls short of your products")).toBeInTheDocument();
  });

  test("a plan saved before the flags existed has no marks", () => {
    renderPanel();
    expect(screen.queryByRole("img", { name: "Falls short of your products" })).toBeNull();
    expect(screen.queryByText("falls short of your products")).toBeNull();
  });

  test("a system limit that keeps the products from being met says so", () => {
    renderPanel(false, {
      ...SOLUTION,
      plan: { ...SOLUTION.plan, targets: [planTarget({ outcome: "short", madePerWeek: "10.00" })] },
      // Meeting them costs ISK, which isn't "costs almost nothing".
      whatIfs: { ...SOLUTION.whatIfs, withoutSystemLimit: "1300000000", withoutSystemLimitShort: false },
    });
    expect(screen.getByText(/Without the system limit your products are met/)).toHaveTextContent("1.3B");
    expect(screen.queryByText(/almost nothing/)).toBeNull();
  });

  test("a loss-making what-if draws no bar", () => {
    renderPanel(false, { ...SOLUTION, whatIfs: { ...SOLUTION.whatIfs, perCharacter: ["-5000000", "1420000000"] } });
    const bar = screen.getByText("-5M").closest("li")?.querySelector("i") as HTMLElement;
    expect(bar.style.width).toBe("0%");
  });

  test("a reading that decides whether the products are met says that, not its ISK", () => {
    const [entry] = SOLUTION.whatIfs.scanFirst;
    renderPanel(false, { ...SOLUTION, whatIfs: { ...SOLUTION.whatIfs, scanFirst: [{ ...entry, decidesTarget: true }] } });
    const button = screen.getByRole("button", { name: /Q-3HS5 IV · Base Metals/ });
    expect(button).toHaveTextContent("Decides whether your products are met");
    expect(button).not.toHaveTextContent("120M");
  });

  test("solving dims the previous result under a spinner", () => {
    renderPanel(true);
    expect(screen.getByRole("status")).toHaveTextContent("Optimising");
  });

  test("edges merge per link and weigh in three steps", () => {
    const links = edges(SOLUTION.plan.flows);
    expect(links).toHaveLength(3);
    expect(edgeWeight(30, 30)).toBe(5);
    expect(edgeWeight(15, 30)).toBe(3);
    expect(edgeWeight(5, 30)).toBe(1.5);
  });
});
