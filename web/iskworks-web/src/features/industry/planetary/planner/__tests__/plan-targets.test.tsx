import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, test, vi } from "vitest";

import type { PlanTarget } from "../../../../../api/pi-planner";
import { PlanTargets } from "../plan-targets";
import { planTarget as target } from "./plan-fixture";

const actions = {
  addCharacter: vi.fn(),
  allowBuying: vi.fn(),
  estimateUnscanned: vi.fn(),
  showScans: vi.fn(),
  tryRadius: vi.fn(),
};
beforeEach(() => Object.values(actions).forEach((mock) => mock.mockReset()));

function renderStrip(targets: PlanTarget[], { buying = false, radius = 0, readOnly = false } = {}) {
  render(<PlanTargets actions={readOnly ? undefined : actions} buying={buying} radius={radius} targets={targets} />);
}

function row(name: string): HTMLElement {
  return screen.getByText(name, { selector: "b" }).closest("li") as HTMLElement;
}

describe("PlanTargets", () => {
  test("a met amount is ticked, and more than asked says what was asked", () => {
    renderStrip([
      target({ name: "Coolant", wantedPerWeek: "800.00", madePerWeek: "800.00", iskPerMonth: "73400000" }),
      target({ typeId: 3689, name: "Mechanical Parts", wantedPerWeek: "800.00", madePerWeek: "1150.40" }),
    ]);
    expect(row("Coolant")).toHaveTextContent("800 of 800 /week");
    expect(within(row("Coolant")).getByLabelText("Met")).toBeInTheDocument();
    expect(within(row("Coolant")).getByText("73.4M")).toHaveAttribute("title", "73,400,000 ISK");
    expect(row("Mechanical Parts")).toHaveTextContent("1,150 /week · you asked for 800");
    expect(screen.queryByText(/best plan found/)).toBeNull();
  });

  test("a short amount never rounds up to what was asked, and offers what may help once", async () => {
    const user = userEvent.setup();
    renderStrip([
      target({ outcome: "short", wantedPerWeek: "1000.00", madePerWeek: "999.80" }),
      target({ typeId: 9832, name: "Coolant", outcome: "short", wantedPerWeek: "800.00", madePerWeek: "400.00" }),
    ]);
    expect(row("Robotics")).toHaveTextContent("999 of 1,000 /week");
    expect(within(row("Robotics")).queryByLabelText("Met")).toBeNull();
    expect(within(row("Coolant")).getByRole("progressbar")).toHaveAttribute("aria-valuenow", "50");
    expect(screen.getAllByText("This is the best plan found for these characters and planets.")).toHaveLength(1);

    await user.click(screen.getByRole("button", { name: "Add a character" }));
    await user.click(screen.getByRole("button", { name: "Try 1 jump" }));
    await user.click(screen.getByRole("button", { name: "Allow buying intermediates" }));
    expect(actions.addCharacter).toHaveBeenCalled();
    expect(actions.tryRadius).toHaveBeenCalledWith(1);
    expect(actions.allowBuying).toHaveBeenCalled();
  });

  test("options already in use aren't offered", () => {
    renderStrip([target({ outcome: "short", madePerWeek: "10.00" })], { buying: true, radius: 5 });
    expect(screen.getByRole("button", { name: "Add a character" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Try/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /buying/ })).toBeNull();
  });

  test("less than one factory without an amount runs part time, which isn't a warning", () => {
    renderStrip([
      target({ explicit: false, outcome: "short", wantedPerWeek: "168.00", madePerWeek: "67.20" }),
      target({ typeId: 9832, name: "Coolant", explicit: false, outcome: "short", wantedPerWeek: "840.00", madePerWeek: "12.00" }),
    ]);
    expect(row("Robotics")).toHaveTextContent("67 /week · runs part time, 0.4 of a factory");
    expect(row("Coolant")).toHaveTextContent("12 /week · runs part time, under 0.1 of a factory");
    expect(row("Robotics").querySelector(".text-warning")).toBeNull();
    expect(screen.queryByText(/best plan found/)).toBeNull();
  });

  test("a product the plan has no room for says none is made", () => {
    renderStrip([target({ explicit: false, outcome: "short", wantedPerWeek: "168.00", madePerWeek: "0.00" })]);
    expect(row("Robotics")).toHaveTextContent("None made in this plan");
    expect(screen.getByText(/best plan found/)).toBeInTheDocument();
  });

  test("a loss explains itself, and a missing price says its sales count as 0", () => {
    renderStrip([
      target({ iskPerMonth: "-1200000" }),
      target({ typeId: 9832, name: "Coolant", iskPerMonth: "0", unpriced: true }),
    ]);
    expect(within(row("Robotics")).getByText("-1.2M")).toHaveAttribute(
      "title",
      "-1,200,000 ISK · Costs more in tax and bought inputs than it sells for",
    );
    expect(row("Coolant")).toHaveTextContent("No market price: sales counted as 0");
  });

  test("a product that can't be made gives its reason and what to try", async () => {
    const user = userEvent.setup();
    const unreachable = { outcome: "unreachable", madePerWeek: "0.00" } as const;
    renderStrip([
      target({ ...unreachable, name: "Industrial Fibers", typeId: 1, reason: { kind: "missingResource", typeId: 2305, name: "Autotrophs" } }),
      target({ ...unreachable, name: "Coolant", typeId: 2, reason: { kind: "notScanned", typeId: 2309, name: "Ionic Solutions" } }),
      target({ ...unreachable, name: "Broadcast Node", typeId: 3, reason: { kind: "noFactoryPlanet" } }),
    ]);
    const fibers = row("Industrial Fibers");
    expect(fibers).toHaveTextContent("No planet within 0 jumps has Autotrophs");
    expect(within(fibers).queryByRole("progressbar")).toBeNull();
    expect(fibers).not.toHaveTextContent("ISK");
    await user.click(within(fibers).getByRole("button", { name: "Try 1 jump" }));
    expect(actions.tryRadius).toHaveBeenCalledWith(1);
    expect(within(fibers).getByRole("button", { name: "Allow buying intermediates" })).toBeInTheDocument();

    const coolant = row("Coolant");
    expect(coolant).toHaveTextContent("Ionic Solutions isn't scanned yet");
    await user.click(within(coolant).getByRole("button", { name: "Show planets to scan" }));
    await user.click(within(coolant).getByRole("button", { name: "Estimate unscanned planets" }));
    expect(actions.showScans).toHaveBeenCalled();
    expect(actions.estimateUnscanned).toHaveBeenCalled();

    expect(row("Broadcast Node")).toHaveTextContent("No planet within 0 jumps can host its factories");
    // Nothing falls short of an amount here: each row has its own way on.
    expect(screen.queryByText(/best plan found/)).toBeNull();
  });

  test("a saved plan's results have nothing to click", () => {
    renderStrip(
      [
        target({ outcome: "short", madePerWeek: "10.00" }),
        target({ typeId: 2, name: "Coolant", outcome: "unreachable", reason: { kind: "notScanned", typeId: 1, name: "Noble Gas" } }),
      ],
      { readOnly: true },
    );
    expect(row("Robotics")).toHaveTextContent("10 of 1,000 /week");
    expect(screen.queryByRole("button")).toBeNull();
  });
});
