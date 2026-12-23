import { useState } from "react";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, test, vi } from "vitest";

import type { ProductPick } from "../planner-format";
import { ProductPicker } from "../product-picker";
import { PRODUCTS } from "./recommendations-fixture";

let picks: ProductPick[] = [];
function Harness({ initial, products = PRODUCTS }: { initial: ProductPick[]; products?: typeof PRODUCTS | null }) {
  const [current, setCurrent] = useState(initial);
  picks = current;
  return <ProductPicker error={null} onChange={setCurrent} onRetry={vi.fn()} picks={current} products={products} />;
}

function renderPicker(initial: ProductPick[] = [], products?: typeof PRODUCTS | null) {
  render(<Harness initial={initial} products={products} />);
  return screen.getByRole("combobox", { name: "Add a product" });
}

const ROBOTICS = { typeId: 9848, perWeek: null };
const COOLANT = { typeId: 9832, perWeek: null };

describe("ProductPicker", () => {
  test("lists products by tier, highest first, and adds one", async () => {
    const user = userEvent.setup();
    const search = renderPicker();
    expect(screen.getByText("Leave empty to plan the most profitable mix.")).toBeInTheDocument();
    await user.click(search);
    const groups = within(screen.getByRole("listbox")).getAllByRole("group");
    expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual(["P4", "P3", "P2", "P1"]);
    await user.click(screen.getByRole("option", { name: /Coolant/ }));
    expect(picks).toEqual([COOLANT]);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(search).toHaveValue("");
    expect(screen.queryByText("Leave empty to plan the most profitable mix.")).toBeNull();
  });

  test("works from the keyboard, skipping what is already picked", async () => {
    const user = userEvent.setup();
    const search = renderPicker([ROBOTICS]);
    // "o" matches Broadcast Node, Robotics (picked) and Coolant.
    await user.type(search, "o");
    const picked = screen.getByRole("option", { name: /Robotics/ });
    expect(picked).toHaveAttribute("aria-disabled", "true");
    expect(picked).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{ArrowDown}");
    expect(search).toHaveAttribute("aria-activedescendant", screen.getByRole("option", { name: /Coolant/ }).id);
    await user.keyboard("{Enter}");
    expect(picks).toEqual([ROBOTICS, COOLANT]);

    await user.type(search, "zzz");
    expect(screen.getByText("No matching products.")).toBeInTheDocument();
    await user.keyboard("{Enter}{Escape}");
    expect(screen.queryByText("No matching products.")).toBeNull();
    expect(picks).toHaveLength(2);
  });

  test("clicking a picked product changes nothing", async () => {
    const user = userEvent.setup();
    await user.click(renderPicker([ROBOTICS]));
    await user.click(screen.getByRole("option", { name: /Robotics/ }));
    expect(picks).toEqual([ROBOTICS]);
  });

  test("removes one, and clears all from two up", async () => {
    const user = userEvent.setup();
    renderPicker([ROBOTICS, COOLANT]);
    await user.click(screen.getByRole("button", { name: "Remove Robotics" }));
    expect(picks).toEqual([COOLANT]);
    expect(screen.queryByRole("button", { name: "Clear all" })).toBeNull();
  });

  test("clear all removes every pick", async () => {
    const user = userEvent.setup();
    renderPicker([ROBOTICS, COOLANT]);
    await user.click(screen.getByRole("button", { name: "Clear all" }));
    expect(picks).toEqual([]);
  });

  test("an amount is kept on leaving the field, and Escape reverts it", async () => {
    const user = userEvent.setup();
    renderPicker([ROBOTICS]);
    const amount = screen.getByLabelText("Robotics amount per week");
    expect(amount).toHaveAttribute("placeholder", "any amount");
    expect(amount).toHaveAttribute("title", "Plans at least one factory's output, then more if it pays.");
    await user.type(amount, "1,0a00");
    expect(picks).toEqual([ROBOTICS]);
    await user.tab();
    expect(picks).toEqual([{ typeId: 9848, perWeek: "1000" }]);

    await user.type(amount, "5{Escape}");
    expect(amount).toHaveValue("1000");
    await user.clear(amount);
    await user.tab();
    expect(picks).toEqual([ROBOTICS]);
  });

  test("zero is refused and the last amount still counts", async () => {
    const user = userEvent.setup();
    renderPicker([{ typeId: 9848, perWeek: "500" }]);
    const amount = screen.getByLabelText("Robotics amount per week");
    await user.clear(amount);
    await user.type(amount, "0{Enter}");
    expect(amount).toHaveAttribute("aria-invalid", "true");
    expect(amount).toHaveAccessibleDescription("Must be above 0");
    expect(picks).toEqual([{ typeId: 9848, perWeek: "500" }]);
  });

  test("ten products is the most", () => {
    const search = renderPicker(Array.from({ length: 10 }, (_, index) => ({ typeId: index + 1, perWeek: null })));
    expect(search).toBeDisabled();
    expect(search).toHaveAttribute("placeholder", "10 products at most");
  });

  test("waits for the product list", () => {
    expect(renderPicker([], null)).toBeDisabled();
  });

  test("on a phone the picks are a summary that opens a sheet", async () => {
    const user = userEvent.setup();
    renderPicker([ROBOTICS, COOLANT]);
    const summary = screen.getByRole("button", { name: "Products: Robotics, Coolant" });
    await user.click(summary);
    const sheet = screen.getByRole("dialog", { name: "What do you want to make?" });
    await user.type(within(sheet).getByRole("combobox"), "water{Enter}");
    expect(within(sheet).getByLabelText("Water amount per week")).toHaveAttribute("inputmode", "numeric");
    expect(picks).toHaveLength(3);
    await user.click(within(sheet).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(summary).toHaveFocus();
  });
});
