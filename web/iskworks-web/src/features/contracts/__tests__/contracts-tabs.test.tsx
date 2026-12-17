import { fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router";
import { afterEach, describe, expect, test } from "vitest";

import { ContractsTabs, forgetContractsTabs } from "../contracts-tabs";

function Where() {
  const location = useLocation();
  return <div data-testid="where">{`${location.pathname}${location.search}`}</div>;
}

function renderAt(path: string) {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <Routes>
        <Route element={<><ContractsTabs /><Where /></>} path="/contracts" />
        <Route element={<><ContractsTabs /><Where /></>} path="/contracts/search" />
      </Routes>
    </MemoryRouter>,
  );
}

afterEach(() => forgetContractsTabs());

describe("ContractsTabs", () => {
  test("the tabs are links, and the current one is marked", () => {
    renderAt("/contracts/search");

    expect(screen.getByRole("link", { name: "Search" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "My contracts" })).not.toHaveAttribute("aria-current");
    expect(screen.queryByText("SOON")).not.toBeInTheDocument();
  });

  test("switching tabs keeps each tab's own filters", () => {
    renderAt("/contracts?type=courier&attention=1");

    fireEvent.click(screen.getByRole("link", { name: "Search" }));
    expect(screen.getByTestId("where")).toHaveTextContent(/^\/contracts\/search$/);

    fireEvent.click(screen.getByRole("link", { name: "My contracts" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/contracts?type=courier&attention=1");
  });
});
