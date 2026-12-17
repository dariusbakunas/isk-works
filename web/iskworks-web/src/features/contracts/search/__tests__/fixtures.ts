import type { ContractSearchPage, PublicContractRow } from "../../../../api/contract-search";

export const FORGE = { regionId: 10_000_002, regionName: "The Forge", listedAt: "2026-12-17T12:48:00Z", contractCount: 32_266, itemsPending: 0 };

export function row(overrides: Partial<PublicContractRow> = {}): PublicContractRow {
  return {
    contractId: 1,
    contractType: "item_exchange",
    regionId: 10_000_002,
    title: "cheap abaddon",
    forCorporation: false,
    issuer: { id: 90_000_001, name: "Seller One", mine: false },
    issuerCorporation: { id: 98_000_001, name: "Seller Corp", mine: false },
    dateIssued: "2026-12-16T10:00:00Z",
    dateExpired: "2026-12-30T10:00:00Z",
    startLocation: { locationId: 60_003_760, name: "Jita IV - Moon 4 - Caldari Navy Assembly Plant", solarSystemId: 30_000_142, solarSystemName: "Jita", security: "0.946" },
    jumps: null,
    price: "250000000",
    buyout: null,
    offered: { typeId: 24_692, typeName: "Abaddon", quantity: 1, more: 0 },
    asksForItems: false,
    pricePerUnit: "250000000",
    estimatedValue: "275000000",
    vsMarket: "-0.0909",
    offersBlueprintCopy: false,
    unpricedTypeIds: [],
    blueprint: null,
    courier: null,
    ...overrides,
  };
}

export function page(rows: PublicContractRow[], overrides: Partial<ContractSearchPage> = {}): ContractSearchPage {
  return { generatedAt: "2026-12-17T13:00:00Z", sort: "vsMarket", regions: [FORGE], rows, nextCursor: null, ...overrides };
}
