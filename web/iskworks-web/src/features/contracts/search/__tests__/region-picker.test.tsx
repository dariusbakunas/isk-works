import { fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import { RegionPicker } from "../region-picker";
import type { RegionOption } from "../search-format";

const NOW = Date.parse("2026-12-17T13:00:00Z");
const FORGE: RegionOption = { regionId: 10_000_002, regionName: "The Forge", coverage: { regionId: 10_000_002, regionName: "The Forge", listedAt: "2026-12-17T12:48:00Z", contractCount: 32_266, itemsPending: 0 } };
const DOMAIN: RegionOption = { regionId: 10_000_043, regionName: "Domain", coverage: { regionId: 10_000_043, regionName: "Domain", listedAt: "2026-12-17T12:54:00Z", contractCount: 8_320, itemsPending: 0 } };
const AMARR: RegionOption = { regionId: 10_000_054, regionName: "Aridia", coverage: null };
const SINQ: RegionOption = { regionId: 10_000_032, regionName: "Sinq Laison", coverage: null };

function rows() {
  return within(screen.getByRole("list", { name: "Regions" }))
    .getAllByRole("checkbox")
    .map((box) => box.getAttribute("aria-label"));
}

describe("RegionPicker", () => {
  test("rows keep their place while the panel is open, and picked ones lead when it reopens", () => {
    const onChange = vi.fn();
    const { rerender } = render(<RegionPicker nowMs={NOW} onChange={onChange} options={[FORGE, DOMAIN, AMARR, SINQ]} selected={[FORGE.regionId]} />);

    fireEvent.click(screen.getByRole("button", { name: "Regions" }));
    expect(rows()).toEqual(["The Forge", "Domain", "Aridia", "Sinq Laison"]);

    fireEvent.click(screen.getByLabelText("Sinq Laison"));
    expect(onChange).toHaveBeenCalledWith([FORGE.regionId, SINQ.regionId]);
    // The new pick is searched, so it gains index coverage too.
    const indexed = { ...SINQ, coverage: { regionId: SINQ.regionId, regionName: "Sinq Laison", listedAt: null, contractCount: 0, itemsPending: 0 } };
    rerender(<RegionPicker nowMs={NOW} onChange={onChange} options={[FORGE, DOMAIN, AMARR, indexed]} selected={[FORGE.regionId, SINQ.regionId]} />);
    expect(rows()).toEqual(["The Forge", "Domain", "Aridia", "Sinq Laison"]);

    fireEvent.click(screen.getByRole("button", { name: "Regions" }));
    fireEvent.click(screen.getByRole("button", { name: "Regions" }));
    expect(rows()).toEqual(["Sinq Laison", "The Forge", "Domain", "Aridia"]);
  });
});
