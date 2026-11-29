// Fills the demo workspace with fictional industry data through the real
// API, so the README screenshots need no EVE account. Run it against a fresh
// database (see demo/README.md): node demo/seed.mjs
//
// Everything here is made up except what EVE publishes for everyone: static
// data (types, blueprints, systems) and public market prices.

import { JITA, login, sleep } from "./client.mjs";

const api = await login();
const log = (...parts) => console.log("•", ...parts);

// ---- Character -------------------------------------------------------------
// The ESI fixture character (ISKWORKS_ESI_MOCK=1): fixture jobs, market
// orders, colonies, skills and calendar events.

const { connection } = await api.post("/api/eve/connections/authorize");
if (!connection) throw new Error("The API is not in fixture mode. Start it with ISKWORKS_ESI_MOCK=1.");
await api.post(`/api/characters/${connection.id}/sync`);
log("connected", connection.characterName);

// ---- Facilities ------------------------------------------------------------

const structure = (overrides) => ({
  kind: "upwellStructure",
  securityClass: "highSec",
  materialReductionPercent: "1",
  timeReductionPercent: "15",
  jobCostReductionPercent: "3",
  facilityTaxPercent: "1",
  sccSurchargePercent: "4",
  allianceSurchargePercent: "0",
  fixedSupplementalCost: "0",
  notes: "",
  rigs: [],
  ...overrides,
});
const rig = (slotNumber, typeId, typeName, materialReductionPercent, timeReductionPercent) => ({
  slotNumber,
  typeId,
  typeName,
  materialReductionPercent,
  timeReductionPercent,
});

const FACILITIES = [
  structure({
    name: "Perimeter Works",
    role: "manufacturing",
    structureId: 1_099_000_000_001,
    structureTypeId: 35826,
    structureTypeName: "Azbel",
    solarSystemId: 30000144,
    solarSystemName: "Perimeter",
    timeReductionPercent: "20",
    jobCostReductionPercent: "4",
    manualSystemCostIndex: "0.0412",
    rigs: [
      rig(1, 43709, "Standup L-Set Advanced Medium Ship Manufacturing Efficiency I", "2", "20"),
      rig(2, 37174, "Standup L-Set Advanced Component Manufacturing Efficiency I", "2", "20"),
    ],
  }),
  structure({
    name: "Ignoitton Reactor",
    role: "reaction",
    structureId: 1_099_000_000_002,
    structureTypeId: 35836,
    structureTypeName: "Tatara",
    solarSystemId: 30002647,
    solarSystemName: "Ignoitton",
    securityClass: "lowSec",
    materialReductionPercent: "0",
    timeReductionPercent: "25",
    jobCostReductionPercent: "0",
    facilityTaxPercent: "2",
    manualSystemCostIndex: "0.0287",
    rigs: [rig(1, 46496, "Standup L-Set Reactor Efficiency I", "2", "20")],
  }),
];

const facilities = {};
for (const input of FACILITIES) {
  const existing = (await api.get("/api/industry/facilities")).find((facility) => facility.name === input.name);
  facilities[input.role] = existing ?? (await api.post("/api/industry/facilities", input));
}
await api.put("/api/industry/facility-defaults", {
  assignments: ["manufacturing", "reaction"].map((role) => ({
    role,
    filterId: null,
    facilityProfileId: facilities[role].id,
  })),
});
log("facilities", Object.values(facilities).map((facility) => facility.name).join(", "));

// ---- Market prices ---------------------------------------------------------
// Public order books load on demand. Ask for a type's Jita book, then wait
// for it to arrive.

const requestedBooks = new Set();
async function requestBooks(typeIds) {
  for (const typeId of typeIds) {
    if (requestedBooks.has(typeId)) continue;
    requestedBooks.add(typeId);
    const path = `/api/market/items/${typeId}/request?regionId=${JITA.regionId}&locationId=${JITA.locationId}`;
    // A gateway error from ESI pauses the app's requests for a moment.
    for (let attempt = 0; ; attempt += 1) {
      try {
        await api.post(path, {});
        break;
      } catch (error) {
        if (error.status !== 502 || attempt >= 20) throw error;
        await sleep(5000);
      }
    }
  }
}

// Every material below a product, down to raw inputs, so Produce choices
// can be costed.
const walkedProducts = new Set();
async function requestTreeBooks(productTypeId) {
  if (walkedProducts.has(productTypeId)) return;
  walkedProducts.add(productTypeId);
  await requestBooks([productTypeId]);
  const recipe = await api.get(`/api/recipes/for-product/${productTypeId}`);
  if (!recipe) return;
  const plan =
    recipe.mode === "reaction"
      ? await api.get(`/api/reaction-formulas/${recipe.reactionFormulaTypeId}/plan?runs=1`)
      : await api.get(`/api/blueprints/${recipe.blueprintTypeId}/plan?runs=1`);
  for (const material of plan.materials) await requestTreeBooks(material.typeId);
}

// ---- Build plans -----------------------------------------------------------

function commandFor(build) {
  const { materialPricingPolicy, outputPricingPolicy, facilityEivManual, ...planning } = build.draftPlanning.input;
  return {
    recipe: { mode: build.recipe.kind, blueprintTypeId: build.recipe.blueprintTypeId },
    runs: build.runs,
    ...planning,
    buildId: build.id,
  };
}

async function createPlan({ name, blueprintTypeId, runs, me, te }) {
  const existing = (await api.get("/api/builds")).find((build) => build.name === name);
  if (existing) return api.get(`/api/builds/${existing.id}`);

  const build = await api.post("/api/builds", {
    name,
    recipe: { mode: "manufacturing", blueprintTypeId },
    runs,
    notes: "",
    draftPlanning: {
      materialScope: JITA,
      outputScope: JITA,
      manualPriceListId: null,
      expectedManualPriceListRevision: null,
      materialPricingPolicy: "lowestSell",
      outputPricingPolicy: "lowestSell",
      pricingSelections: [],
      blueprintSelection: {
        mode: "manual",
        kind: "copy",
        materialEfficiency: me,
        timeEfficiency: te,
        licensedRuns: runs,
        notes: "",
      },
      manufacturingFacility: {
        facilityProfileId: facilities.manufacturing.id,
        blueprintMe: me,
        blueprintTe: te,
        estimatedItemValue: null,
      },
      reactionFacility: { facilityProfileId: facilities.reaction.id, estimatedItemValue: null },
      facilityEivManual: false,
      componentResolutions: [],
      fulfillmentScopes: [],
    },
  });
  // Registers the plan's direct materials and its product for pricing, then
  // everything a deeper Produce choice could need.
  await api.post("/api/build-plans/preview", commandFor(build));
  await requestTreeBooks(build.recipe.products[0].typeId);

  // Let the optimizer decide Buy vs Produce once the plan is fully priced.
  const options = { minSavingPercent: "2", includeWithoutBlueprint: true, exclude: [] };
  for (let attempt = 0; attempt < 60; attempt += 1) {
    const proposal = await api.post(`/api/builds/${build.id}/optimize-sourcing/preview`, options);
    const unpriced = proposal.warnings.filter((warning) => warning.kind === "no_buy_price");
    if (proposal.currentCost === null || unpriced.length > 0) {
      await requestBooks(unpriced.map((warning) => warning.typeId));
      await sleep(3000);
      continue;
    }
    if (proposal.changes.length > 0) {
      const outcome = await api.post(`/api/builds/${build.id}/optimize-sourcing/apply`, {
        fingerprint: proposal.fingerprint,
        changes: proposal.changes.map((change) => ({ typeId: change.typeId, sourcing: change.to })),
      });
      log(name, "sourcing:", outcome.applied.length, "components produced,", outcome.failed.length, "failed");
    }
    return api.get(`/api/builds/${build.id}`);
  }
  throw new Error(`${name}: prices never completed. Is the worker running (adjusted prices)?`);
}

const PLANS = [
  { name: "Ishtar", blueprintTypeId: 12006, runs: 5, me: 2, te: 4 },
  { name: "Sabre", blueprintTypeId: 22457, runs: 10, me: 2, te: 4 },
  { name: "Hammerhead II", blueprintTypeId: 2186, runs: 300, me: 2, te: 4 },
  { name: "Vexor", blueprintTypeId: 971, runs: 20, me: 10, te: 20 },
];
const plans = {};
for (const plan of PLANS) {
  plans[plan.name] = await createPlan(plan);
  log("plan", plan.name, plans[plan.name].id);
}

// ---- Inventory -------------------------------------------------------------
// Some of the Ishtar plan's bought inputs are already on hand, in varying
// amounts, so coverage and shortages both show.

async function worksheet(build, includeDownstream) {
  return api.post(`/api/builds/${build.id}/worksheet`, {
    command: commandFor(build),
    focusedProducerId: null,
    includeDownstream,
  });
}

/** Stocks a share of each bought input; shares cycle over the rows. */
async function stock(kind, rows, shares, sourceReference) {
  const balances = new Map((await api.get("/api/inventory")).map((item) => [item.balance.key.typeId, item.balance]));
  let stocked = 0;
  for (const [index, row] of rows.entries()) {
    const quantity = Math.round(row.requiredQuantity * shares[index % shares.length]);
    if (quantity === 0) continue;
    await api.post(`/api/inventory/${kind}`, {
      typeId: row.typeId,
      typeName: row.typeName,
      quantity,
      unitCost: row.unitCost,
      costQuality: kind === "purchases" ? "known" : "estimated",
      sourceReference,
      note: "",
      effectiveAt: new Date().toISOString(),
      expectedRevision: balances.get(row.typeId)?.revision ?? 0,
      acknowledgeZeroCost: false,
    });
    stocked += 1;
  }
  return stocked;
}
const boughtRows = (projection) =>
  projection.groups.flatMap((group) => group.rows).filter((row) => row.sourcing === "buy" && row.unitCost !== null);

const freshWorkspace = (await api.get("/api/inventory")).length === 0;
if (freshWorkspace) {
  const rows = boughtRows(await worksheet(plans.Ishtar, true));
  const stocked = await stock("opening-balance", rows, [1.25, 1, 0.6, 1, 0.35, 0, 1.1, 0.8], "Demo opening stock");
  log("inventory", stocked, "types stocked");
}

// ---- Epics and Board tickets -----------------------------------------------

async function createEpic(build, { inProgress, complete }) {
  const existing = (await api.get("/api/orders")).find((order) => order.sourceBuildId === build.id);
  if (existing) return existing;
  const epic = await api.post(`/api/builds/${build.id}/orders`, commandFor(await api.get(`/api/builds/${build.id}`)));
  const tickets = [];
  for (const operation of epic.productionPlan?.operations ?? []) {
    tickets.push(await api.post(`/api/orders/${epic.id}/operations/${encodeURIComponent(operation.occurrenceKey)}/ticket`));
  }
  // Spread the tickets over the Board's lanes: the deepest steps are done,
  // the next ones are running.
  const steps = tickets.filter((ticket) => ticket.id !== epic.rootTicketId);
  for (const [index, ticket] of steps.entries()) {
    const status = index < complete ? "complete" : index < complete + inProgress ? "inProgress" : null;
    if (status) await api.patch(`/api/tickets/${ticket.id}`, { status });
  }
  log("epic", build.name, tickets.length, "tickets");
  return epic;
}

await createEpic(plans.Ishtar, { complete: 6, inProgress: 5 });
await createEpic(plans["Hammerhead II"], { complete: 2, inProgress: 2 });
if (!(await api.get("/api/tickets")).some((ticket) => ticket.kind === "generic")) {
  // The Ishtar Epic now holds the opening stock. A later delivery stays
  // free, so the plan itself shows coverage too.
  const rows = boughtRows(await worksheet(plans.Ishtar, false));
  await stock("purchases", rows, [1, 0.7, 1, 0.4, 1], "Demo delivery");

  await api.post("/api/tickets", { kind: "generic", capturedName: "Haul reaction output to Perimeter" });
  await api.post("/api/tickets", { kind: "generic", capturedName: "Refuel Ignoitton Reactor" });
}

// ---- Fitting ---------------------------------------------------------------

const ISHTAR_FIT = `[Ishtar, Sentry Ishtar]
Drone Damage Amplifier II
Drone Damage Amplifier II
Drone Damage Amplifier II
Damage Control II
Nanofiber Internal Structure II

50MN Microwarpdrive II
Large Shield Extender II
Large Shield Extender II
Multispectrum Shield Hardener II
Omnidirectional Tracking Link II

Drone Link Augmentor II

Medium Core Defense Field Extender I
Medium Core Defense Field Extender I

Garde II x5
Hammerhead II x5
Hobgoblin II x5
`;
if ((await api.get("/api/fittings")).length === 0) {
  const fit = await api.post("/api/fittings/import", { text: ISHTAR_FIT });
  // Asking for the cost registers every fitted item for pricing.
  for (let attempt = 0; attempt < 20; attempt += 1) {
    const cost = await api.get(`/api/fittings/${fit.id}/cost`);
    if (!JSON.stringify(cost).includes('"unpriced":true') && attempt > 0) break;
    await sleep(3000);
  }
  log("fit imported");
}

// ---- Planetary plan --------------------------------------------------------

if ((await api.get("/api/planetary/plans")).length === 0) {
  const scenario = {
    homeSystemId: 30000797,
    radius: 1,
    characters: [{ interplanetaryConsolidation: 5, commandCenterUpgrades: 5 }],
    defaultCustomsRate: "0.1",
    resetDays: 3,
    haulDays: 3,
    upliftAtLogin: true,
    buyIntermediates: false,
    estimateUnscanned: true,
  };
  const solution = await api.post("/api/planetary/planner/solve", scenario);
  await api.post("/api/planetary/plans", {
    name: "Q-3HS5 six-planet chain",
    scenario: { ...scenario, characterNames: [connection.characterName] },
    solution,
  });
  log("planetary plan saved");
}

// ---- Calendar --------------------------------------------------------------

const inDays = (days, hourUtc) => {
  const at = new Date();
  at.setUTCDate(at.getUTCDate() + days);
  at.setUTCHours(hourUtc, 0, 0, 0);
  return at.toISOString();
};
const upcoming = await api.get(
  `/api/calendar?from=${encodeURIComponent(inDays(0, 0))}&to=${encodeURIComponent(inDays(14, 0))}`,
);
if (!upcoming.some((milestone) => milestone.kind === "custom")) {
  const entries = [
    [1, 19, "Freighter run: Jita to Perimeter", "Minerals and components for the Ishtar batch."],
    [2, 18, "Pull reaction output", "Ignoitton Reactor, three lines."],
    [4, 20, "List Ishtars in Jita", ""],
    [6, 17, "Reset extractors", ""],
  ];
  for (const [days, hour, title, description] of entries) {
    await api.post("/api/calendar/entries", {
      occursAt: inDays(days, hour),
      timeZone: "UTC",
      title,
      description,
      connectionId: null,
    });
  }
  log("calendar entries added");
}

log("done");
