import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";

import { WithToolWindows } from "../../../test/tool-windows";
import { AddBuildToShoppingList, AddToShoppingList } from "../add-to-shopping-list";
import { shoppingListChanged } from "../shopping-list-state";

const api = vi.hoisted(() => ({ addShoppingBuild: vi.fn(), listedBuildIds: vi.fn() }));
vi.mock("../../../api/shopping-list", () => api);

const ADD = "Add to shopping list";

beforeEach(() => {
  window.localStorage.clear();
  api.addShoppingBuild.mockReset().mockResolvedValue({ entryId: "e1" });
  api.listedBuildIds.mockReset().mockResolvedValue([]);
});

test("adds once, says so, and opens the list only when asked", async () => {
  let finish = () => {};
  const add = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
  render(<AddToShoppingList add={add} />, { wrapper: WithToolWindows });
  fireEvent.click(screen.getByRole("button", { name: ADD }));
  expect(screen.getByRole("button", { name: "Adding…" })).toBeDisabled();
  await act(async () => finish());

  expect(screen.getByRole("status")).toHaveTextContent("Added");
  expect(add).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "View list" }));
  expect(screen.getByRole("dialog", { name: "Shopping list" })).toBeInTheDocument();
});

test("a failure says why and can be tried again", async () => {
  const add = vi.fn().mockRejectedValueOnce(new Error("The list is full.")).mockResolvedValue(undefined);
  render(<AddToShoppingList add={add} />, { wrapper: WithToolWindows });
  fireEvent.click(screen.getByRole("button", { name: ADD }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't add to shopping list. The list is full.");
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("status")).toHaveTextContent("Added");
});

test("renders nothing where there are no tool windows", () => {
  const { container } = render(<AddToShoppingList add={vi.fn()} />);
  expect(container).toBeEmptyDOMElement();
});

test("a Build already on the list says so, until it is taken off", async () => {
  api.listedBuildIds.mockResolvedValue(["b1"]);
  render(<AddBuildToShoppingList buildId="b1" save={async () => "b1"} />, { wrapper: WithToolWindows });
  expect(await screen.findByRole("status")).toHaveTextContent("On shopping list");

  api.listedBuildIds.mockResolvedValue([]);
  act(() => shoppingListChanged());
  expect(await screen.findByRole("button", { name: ADD })).toBeInTheDocument();
});

test("a Build is saved before it is added, and not added when that fails", async () => {
  const save = vi.fn().mockResolvedValueOnce(null).mockResolvedValue("b1");
  render(<AddBuildToShoppingList buildId="b1" save={save} />, { wrapper: WithToolWindows });
  fireEvent.click(screen.getByRole("button", { name: ADD }));
  expect(await screen.findByRole("alert")).toHaveTextContent("couldn't be saved");
  expect(api.addShoppingBuild).not.toHaveBeenCalled();
  api.listedBuildIds.mockResolvedValue(["b1"]);
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(api.addShoppingBuild).toHaveBeenCalledWith("b1"));
  expect(await screen.findByRole("status")).toHaveTextContent("Added");
});
