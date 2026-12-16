import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { IndustryJob } from "../../../../api/characters";
import type { InventionRecordingPreview } from "../../../../api/industry";
import type { InventionOption, InventionQuoteResponse } from "../../../../api/invention";
import { ApiError } from "../../../../api/workspace";
import { inventionTicketFixture } from "../../__tests__/fixtures";
import { InventionRecordingForm } from "../invention-recording-form";

const api = vi.hoisted(() => ({
  previewTicketInvention: vi.fn(),
  recordTicketInvention: vi.fn(),
  updateTicketStatus: vi.fn(),
}));
const invention = vi.hoisted(() => ({ quoteInvention: vi.fn() }));

vi.mock("../../../../api/industry", async () => {
  const actual = await vi.importActual<typeof import("../../../../api/industry")>("../../../../api/industry");
  return { ...actual, ...api };
});
vi.mock("../../../../api/invention", async () => {
  const actual = await vi.importActual<typeof import("../../../../api/invention")>("../../../../api/invention");
  return { ...actual, ...invention };
});

const PARITY = 34_208;
const PROCESS = 34_206;

function option(typeId: number | null, name: string, copy: InventionOption["copy"]): InventionOption {
  return {
    decryptor: typeId === null ? null : { typeId, name } as InventionOption["decryptor"],
    copy,
  } as InventionOption;
}

const QUOTE = {
  inventionDataAvailable: true,
  quote: {
    options: [
      option(null, "No decryptor", { materialEfficiency: 2, timeEfficiency: 4, runs: 10 }),
      option(PARITY, "Parity Decryptor", { materialEfficiency: 3, timeEfficiency: 2, runs: 13 }),
      option(PROCESS, "Process Decryptor", { materialEfficiency: 5, timeEfficiency: 10, runs: 10 }),
    ],
  },
} as unknown as InventionQuoteResponse;

function job(overrides: Partial<IndustryJob>): IndustryJob {
  return {
    jobId: 1,
    activity: "invention",
    activityId: 8,
    status: "delivered",
    blueprintTypeId: 2_174,
    blueprintName: null,
    productTypeId: 12_066,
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

const JOBS = [
  job({ jobId: 1, runs: 10, successfulRuns: 4, cost: "178000" }),
  job({ jobId: 2, runs: 2, successfulRuns: 1, cost: "36000" }),
];

function line(typeId: number, typeName: string, from: number, to: number, cost: [string, string]) {
  return {
    typeId,
    typeName,
    effect: "consumed" as const,
    current: { quantity: from, totalHistoricalCost: cost[0], averageUnitCost: null },
    resulting: { quantity: to, totalHistoricalCost: cost[1], averageUnitCost: null },
  };
}

const PREVIEW = {
  lines: [
    line(20_418, "Datacore - Electronic Engineering", 96, 72, ["9120000", "6840000"]),
    line(PARITY, "Parity Decryptor", 36, 24, ["38304000", "25536000"]),
  ],
  copy: { materialEfficiency: 3, timeEfficiency: 2, runs: 13 },
  totalCost: "17902000",
  costPerCopy: "3580400",
  writtenOffCost: "0",
} as unknown as InventionRecordingPreview;

function renderForm(jobs: IndustryJob[] = JOBS, onRecorded = vi.fn()) {
  render(
    <InventionRecordingForm jobs={jobs} onCancel={() => {}} onRecorded={onRecorded} ticket={inventionTicketFixture()} />,
  );
  return onRecorded;
}

const attempts = () => screen.getByRole("spinbutton", { name: "Attempts" });
const succeeded = () => screen.getByRole("spinbutton", { name: "Succeeded" });

describe("InventionRecordingForm", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    invention.quoteInvention.mockResolvedValue(QUOTE);
    api.previewTicketInvention.mockResolvedValue(PREVIEW);
  });

  it("starts from the finished jobs: attempts, copies and fees", () => {
    renderForm();

    expect(screen.getByText("From 2 finished jobs: 12 attempts, 5 copies, fees")).toBeInTheDocument();
    expect(attempts()).toHaveValue(12);
    expect(succeeded()).toHaveValue(5);
    expect(screen.getByText("16 left on this ticket")).toBeInTheDocument();
    expect(screen.getByText("41.7%")).toBeInTheDocument();
    const consumed = screen.getByRole("list", { name: "Consumed" });
    expect(within(consumed).getByText("24 × Datacore - Electronic Engineering")).toBeInTheDocument();
    expect(within(consumed).getByText("12 × Parity Decryptor")).toBeInTheDocument();
  });

  it("without finished jobs starts on the attempts left", () => {
    renderForm([]);

    expect(screen.queryByText(/finished jobs/)).not.toBeInTheDocument();
    expect(attempts()).toHaveValue(28);
    expect(succeeded()).toHaveValue(null);
  });

  it("follows a different decryptor in the copy and what is consumed", async () => {
    const user = userEvent.setup();
    renderForm();

    await user.selectOptions(await screen.findByRole("combobox", { name: "Decryptor used" }), String(PROCESS));

    expect(screen.getByText("Planned Parity Decryptor.")).toBeInTheDocument();
    expect(screen.getByText("ME 5 · TE 10 · 10 runs")).toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "Consumed" })).getByText("12 × Process Decryptor")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Preview" }));
    expect(api.previewTicketInvention.mock.calls[0][1]).toMatchObject({ decryptorTypeId: PROCESS });
  });

  it("previews the inventory and the cost per copy, then records", async () => {
    const user = userEvent.setup();
    const onRecorded = renderForm();
    api.recordTicketInvention.mockResolvedValue({});

    await user.click(screen.getByRole("button", { name: "Preview" }));

    expect(await screen.findByText("Inventory changes")).toBeInTheDocument();
    expect(screen.getByText("Batch cost")).toBeInTheDocument();
    expect(screen.getByText(/5 copies ·/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Record invention" }));

    await waitFor(() => expect(onRecorded).toHaveBeenCalled());
    expect(api.recordTicketInvention).toHaveBeenCalledWith("ticket-104", {
      idempotencyKey: expect.any(String),
      attempts: 12,
      succeeded: 5,
      decryptorTypeId: PARITY,
      jobFees: "214000",
    });
    expect(api.updateTicketStatus).not.toHaveBeenCalled();
  });

  it("says what is written off when no attempt succeeded", async () => {
    const user = userEvent.setup();
    api.previewTicketInvention.mockResolvedValue({ ...PREVIEW, costPerCopy: null, writtenOffCost: "17902000" });
    renderForm();

    await user.clear(succeeded());
    await user.type(succeeded(), "0");
    await user.click(screen.getByRole("button", { name: "Preview" }));

    expect(await screen.findByText(/will be written off/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Record and write off" })).toBeInTheDocument();
  });

  it("refuses more copies than attempts", async () => {
    const user = userEvent.setup();
    renderForm();

    await user.clear(succeeded());
    await user.type(succeeded(), "13");

    expect(screen.getByText("More copies than attempts.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Preview" })).toBeDisabled();
  });

  it("names an input that is short, and one other Epics reserved", async () => {
    const user = userEvent.setup();
    const shortage = (holders: { orderId: string; displayName: string; quantity: number }[]) =>
      new ApiError(409, {
        code: "insufficient_available",
        message: "Other Epics have reserved stock this recording needs.",
        shortages: [{ typeId: PARITY, typeName: "Parity Decryptor", needed: 12, own: 0, free: 8, holders }],
      } as never);
    api.previewTicketInvention
      .mockRejectedValueOnce(shortage([]))
      .mockRejectedValueOnce(shortage([{ orderId: "epic-b", displayName: "Manufacture Ishkur", quantity: 10 }]));
    renderForm();

    await user.click(screen.getByRole("button", { name: "Preview" }));
    expect(await screen.findByText("Not enough in inventory: Parity Decryptor (have 8, need 12).")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Preview" }));
    expect(await screen.findByText("Parity Decryptor is reserved by another Epic: Manufacture Ishkur.")).toBeInTheDocument();
    expect(attempts()).toHaveValue(12);
  });
});
