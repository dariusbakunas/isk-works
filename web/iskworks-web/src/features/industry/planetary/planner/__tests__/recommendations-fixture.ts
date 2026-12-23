import type { PlannerProduct, PlannerRecommendations, RecommendedPlanet } from "../../../../../api/pi-planner";

export const PRODUCTS: PlannerProduct[] = [
  { typeId: 3645, name: "Water", tier: 1 },
  { typeId: 9832, name: "Coolant", tier: 2 },
  { typeId: 9848, name: "Robotics", tier: 3 },
  { typeId: 2867, name: "Broadcast Node", tier: 4 },
];

const BASE = { typeId: 2300, name: "Base Metals" };
const HEAVY = { typeId: 2302, name: "Heavy Metals" };
const CRYSTALS = { typeId: 2303, name: "Non-CS Crystals" };

function planet(number: number, numeral: string, type: string) {
  return {
    planetId: number,
    planetName: `Q-3HS5 ${numeral}`,
    typeId: 2015,
    typeName: `Planet (${type})`,
    systemId: 30_000_797,
    systemName: "Q-3HS5",
    jumps: 0,
    contested: false,
  };
}

function reading(overrides: Partial<RecommendedPlanet>): RecommendedPlanet {
  return {
    ...planet(1, "I", "Lava"),
    source: "scanned",
    densityPct: null,
    headValue: null,
    belowDefault: false,
    unitsPerHourPerHead: "1240.4",
    alsoHas: [],
    ...overrides,
  };
}

/** Robotics around Q-3HS5: every kind of reading, one scan left to do. */
export function recommendations(overrides: Partial<PlannerRecommendations> = {}): PlannerRecommendations {
  return {
    resources: [
      {
        ...BASE,
        neededBy: [9848],
        planets: [
          reading({ densityPct: "62", alsoHas: [HEAVY, CRYSTALS] }),
          reading({ ...planet(2, "II", "Barren"), source: "headValue", headValue: "160", unitsPerHourPerHead: "980" }),
        ],
      },
      {
        ...HEAVY,
        neededBy: [9848],
        planets: [
          reading({ source: "default", unitsPerHourPerHead: "430", alsoHas: [BASE, CRYSTALS] }),
          reading({
            ...planet(12, "XII", "Ice"),
            contested: true,
            densityPct: "12",
            belowDefault: true,
            unitsPerHourPerHead: "210",
          }),
        ],
      },
      { ...CRYSTALS, neededBy: [9848], planets: [reading({ source: "default", unitsPerHourPerHead: "430" })] },
    ],
    factories: { any: [{ ...planet(6, "VI", "Gas"), customsRate: "0.08" }], highTech: [] },
    scanFirst: [{ ...planet(1, "I", "Lava"), resources: [CRYSTALS, HEAVY] }],
    unreachable: [],
    ...overrides,
  };
}
