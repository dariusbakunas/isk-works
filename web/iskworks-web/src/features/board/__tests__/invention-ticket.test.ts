import { describe, expect, it } from "vitest";

import type { IndustryJob } from "../../../api/characters";
import { formatCopy, formatSuccessRate, inventionJobOutcome } from "../invention-ticket";

function job(overrides: Partial<IndustryJob>): IndustryJob {
  return {
    jobId: 1,
    activity: "invention",
    activityId: 8,
    status: "delivered",
    blueprintTypeId: 1,
    blueprintName: null,
    productTypeId: 2,
    productName: null,
    runs: 10,
    facilityId: 1,
    facilityName: null,
    solarSystemName: null,
    startDate: null,
    endDate: null,
    ...overrides,
  };
}

describe("inventionJobOutcome", () => {
  it("adds up the attempts and copies of jobs whose outcome is known", () => {
    expect(
      inventionJobOutcome([
        job({ jobId: 1, runs: 10, successfulRuns: 4 }),
        job({ jobId: 2, runs: 2, successfulRuns: 1 }),
        job({ jobId: 3, runs: 16, status: "active", successfulRuns: null }),
      ]),
    ).toEqual({ jobs: 2, attempts: 12, copies: 5 });
  });

  it("is null until a job has an outcome", () => {
    expect(inventionJobOutcome([job({ status: "active" })])).toBeNull();
    expect(inventionJobOutcome([])).toBeNull();
  });
});

describe("formatting", () => {
  it("names a copy's ME, TE and runs", () => {
    expect(formatCopy({ materialEfficiency: 3, timeEfficiency: 2, runs: 13 })).toBe("ME 3 · TE 2 · 13 runs");
  });

  it("rates successes as a percentage to one decimal", () => {
    expect(formatSuccessRate(5, 12)).toBe("41.7%");
    expect(formatSuccessRate(0, 0)).toBe("0.0%");
  });
});
