import type {
  ContractCharacter,
  ContractDetail,
  ContractItemLine,
  ContractLocation,
  ContractRow,
  ContractsOverview,
  WorkspaceRole,
} from "../../../api/contracts";

// The prototype's mock rows (spec §6 notes), as the API returns them.

export const NOW = new Date("2026-12-16T12:00:00Z");
export const ANA = "11111111-1111-1111-1111-111111111111";
export const RHO = "22222222-2222-2222-2222-222222222222";
const ANA_ID = 2_119_000_001;
const RHO_ID = 2_119_000_002;

const hours = (count: number) => new Date(NOW.getTime() + count * 3_600_000).toISOString();

export const JITA: ContractLocation = {
  locationId: 60_003_760,
  name: "Jita IV - Moon 4 - Caldari Navy Assembly Plant",
  solarSystemId: 30_000_142,
  solarSystemName: "Jita",
  security: "0.945913",
};
export const AMARR: ContractLocation = {
  locationId: 60_008_494,
  name: "Amarr VIII (Oris) - Emperor Family Academy",
  solarSystemId: 30_002_187,
  solarSystemName: "Amarr",
  security: "1.0",
};

export function character(overrides: Partial<ContractCharacter> = {}): ContractCharacter {
  return {
    connectionId: ANA,
    eveCharacterId: ANA_ID,
    characterName: "Ana Belle",
    corporationId: 98_000_001,
    allianceId: null,
    contractsScopeMissing: false,
    contractsSyncedAt: hours(-0.2),
    contractsSyncError: null,
    ...overrides,
  };
}

const rho = character({ connectionId: RHO, eveCharacterId: RHO_ID, characterName: "Rho Kestrel" });

const role = (connectionId: string, kind: WorkspaceRole["role"]): WorkspaceRole => ({
  connectionId,
  eveCharacterId: connectionId === ANA ? ANA_ID : RHO_ID,
  role: kind,
});

const ana = { id: ANA_ID, name: "Ana Belle", mine: true };
const rhoParty = { id: RHO_ID, name: "Rho Kestrel", mine: true };

export function row(contractId: number, overrides: Partial<ContractRow> = {}): ContractRow {
  return {
    contractId,
    contractType: "item_exchange",
    status: "outstanding",
    availability: "public",
    forCorporation: false,
    title: null,
    section: "issued",
    derived: null,
    roles: [role(ANA, "issuer")],
    issuer: ana,
    issuerCorporation: { id: 98_000_001, name: "Belle Industries", mine: false },
    assignee: null,
    acceptor: null,
    dateIssued: hours(-36),
    dateExpired: hours(9 * 24 + 4),
    dateAccepted: null,
    dateCompleted: null,
    endedAt: null,
    startLocation: JITA,
    endLocation: JITA,
    price: null,
    buyout: null,
    reward: null,
    collateral: null,
    volume: null,
    topBid: null,
    bidCount: 0,
    itemsPending: false,
    itemsSummary: null,
    value: null,
    sale: null,
    courier: null,
    ...overrides,
  };
}

/** "Ishtar + 14 more", without the unpriced dose: 361M value, +42M margin. */
export const fittedIshtar = row(803_065_142, {
  title: "PvE Ishtar, fitted",
  price: "342000000",
  itemsSummary: { typeId: 12_005, typeName: "Ishtar", more: 14 },
  value: { offered: "361000000", asked: "0", value: "361000000", unpricedTypes: 0, unvaluedBlueprints: 1, asksForItems: false },
  sale: { costBasis: "300000000", margin: "42000000", marginAtBuyout: null, vsValue: "-0.0526", swap: false },
});

export const expiredInjectors = row(802_981_643, {
  derived: "expired",
  price: "1840000000",
  startLocation: AMARR,
  dateExpired: hours(-72),
  itemsSummary: { typeId: 40_520, typeName: "Large Skill Injector", more: 0 },
  value: { offered: "1790000000", asked: "0", value: "1790000000", unpricedTypes: 0, unvaluedBlueprints: 0, asksForItems: false },
  sale: { costBasis: "1630000000", margin: "210000000", marginAtBuyout: null, vsValue: "0.0279", swap: false },
});

export const cruiserSwap = row(803_110_512, {
  title: "Cruiser swap",
  price: "35000000",
  itemsSummary: { typeId: 17_843, typeName: "Vexor Navy Issue", more: 1 },
  value: { offered: "47900000", asked: "12000000", value: "35900000", unpricedTypes: 1, unvaluedBlueprints: 0, asksForItems: true },
  sale: { costBasis: "37100000", margin: null, marginAtBuyout: null, vsValue: "-0.0251", swap: true },
});

export const assignedPaste = row(803_091_036, {
  section: "assignedToMe",
  availability: "personal",
  roles: [role(RHO, "assignee")],
  issuer: { id: 90_000_004, name: "Kael Rourke", mine: false },
  assignee: rhoParty,
  price: "20000000",
  itemsSummary: { typeId: 28_668, typeName: "Nanite Repair Paste", more: 0 },
});

export const overdueHaul = row(803_096_031, {
  contractType: "courier",
  status: "in_progress",
  section: "hauling",
  derived: "overdue",
  roles: [role(RHO, "acceptor")],
  issuer: { id: 90_000_005, name: "Iris Calder", mine: false },
  acceptor: rhoParty,
  reward: "6500000",
  collateral: "450000000",
  volume: "8900",
  startLocation: AMARR,
  endLocation: JITA,
  dateAccepted: hours(-52),
  courier: {
    jumps: 9,
    rewardPerJump: "722222.22",
    rewardPerM3: "730.34",
    viaLowSec: true,
    minSecurity: "0.4",
    collateral: "450000000",
    deadline: hours(-4),
  },
});

export const altTransfer = row(803_101_436, {
  section: "betweenMyCharacters",
  availability: "personal",
  roles: [role(ANA, "issuer"), role(RHO, "assignee")],
  assignee: rhoParty,
  price: "0",
  itemsSummary: { typeId: 34, typeName: "Tritanium", more: 0 },
});

export const cancelledDeleted = row(802_451_034, {
  status: "deleted",
  section: "history",
  price: "29000000",
  endedAt: "2026-11-08T12:00:00Z",
  itemsSummary: { typeId: 31_718, typeName: "Core Defense Field Extender II", more: 0 },
  value: { offered: "25000000", asked: "0", value: "25000000", unpricedTypes: 0, unvaluedBlueprints: 0, asksForItems: false },
  sale: { costBasis: "26000000", margin: null, marginAtBuyout: null, vsValue: "0.16", swap: false },
});

export const finishedCerberus = row(802_451_030, {
  status: "finished",
  section: "history",
  price: "224000000",
  dateCompleted: "2026-11-14T12:00:00Z",
  endedAt: "2026-11-14T12:00:00Z",
  itemsSummary: { typeId: 11_993, typeName: "Cerberus", more: 0 },
  value: { offered: "235000000", asked: "0", value: "235000000", unpricedTypes: 0, unvaluedBlueprints: 0, asksForItems: false },
  sale: { costBasis: "192000000", margin: "32000000", marginAtBuyout: null, vsValue: "-0.0468", swap: false },
});

export const pendingItems = row(803_110_444, {
  title: "Ship and fittings",
  price: "115000000",
  itemsPending: true,
});

export function overview(overrides: Partial<ContractsOverview> = {}): ContractsOverview {
  return {
    generatedAt: NOW.toISOString(),
    characters: [character(), rho],
    priceScope: { regionId: 10_000_002, locationId: 60_003_760 },
    stargatesMissing: false,
    summary: {
      listedCount: 2,
      listedValue: "377000000",
      expiredCount: 1,
      expiredItemValue: "1790000000",
      assignedToMe: 1,
      haulingCount: 1,
      collateralAtRisk: "450000000",
      nextDeadline: null,
      overdueCount: 1,
    },
    sections: [
      { section: "issued", count: 3, total: "2217000000", expired: "1840000000" },
      { section: "assignedToMe", count: 1, total: "20000000", expired: "0" },
      { section: "hauling", count: 1, total: "450000000", expired: "0" },
      { section: "betweenMyCharacters", count: 1, total: "0", expired: "0" },
    ],
    historyMonths: [{ year: 2026, month: 11, count: 2, finishedTotal: "224000000" }],
    rows: [fittedIshtar, expiredInjectors, cruiserSwap, assignedPaste, overdueHaul, altTransfer, cancelledDeleted, finishedCerberus],
    ...overrides,
  };
}

function line(recordId: number, name: string, overrides: Partial<ContractItemLine> = {}): ContractItemLine {
  return {
    recordId,
    typeId: recordId,
    typeName: name,
    quantity: 1,
    isIncluded: true,
    blueprintCopy: false,
    blueprint: false,
    unitPrice: null,
    lineValue: null,
    unitCost: null,
    lineCost: null,
    ...overrides,
  };
}

export function detail(source: ContractRow): ContractDetail {
  const items: Record<number, ContractItemLine[]> = {
    [fittedIshtar.contractId]: [
      line(1, "Ishtar", { unitPrice: "278000000", lineValue: "278000000", unitCost: "231000000", lineCost: "231000000" }),
      line(2, "Hammerhead II Blueprint", { blueprintCopy: true, blueprint: true }),
    ],
    [cruiserSwap.contractId]: [
      line(10, "Vexor Navy Issue", { unitPrice: "47900000", lineValue: "47900000", unitCost: "37100000", lineCost: "37100000" }),
      line(11, "Compact Drone Navigation Computer"),
      line(12, "Vexor", { isIncluded: false, unitPrice: "12000000", lineValue: "12000000" }),
    ],
  };
  return { ...source, items: items[source.contractId] ?? [], bids: [], route: null };
}
