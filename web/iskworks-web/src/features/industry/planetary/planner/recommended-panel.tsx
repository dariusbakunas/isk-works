import { ArrowRight, Check, CircleHelp, Users } from "lucide-react";

import {
  MAX_RADIUS,
  type FactoryPlanet,
  type NamedType,
  type OutOfReachReason,
  type PiPlan,
  type PlanetRef,
  type PlannerRecommendations,
  type RecommendedPlanet,
} from "../../../../api/pi-planner";
import {
  OperationalTable,
  OperationalTableGroup,
  OperationalTableRow,
  type OperationalColumn,
} from "../../../../components/operational-table";
import { PlanetTypeChip } from "../planetary-cells";
import { joinNames, jumpCount, planetTypeKey, ratePercent } from "./planner-format";
import { TypeIcon } from "./product-picker";

const COLUMNS: OperationalColumn[] = [
  { key: "planet", label: "Planet", width: "minmax(8.5rem,1fr)" },
  { key: "system", label: "System", width: "7rem", hideBelow: "tablet" },
  { key: "reading", label: "Reading", width: "7rem" },
  {
    key: "yield",
    label: "Est. yield",
    title: "Units per hour, per extractor head",
    width: "7rem",
    align: "right",
    numeric: true,
  },
  { key: "also", label: "Also has", width: "minmax(9rem,1.4fr)", hideBelow: "tablet" },
];

function PlanetName({ planet }: { planet: PlanetRef }) {
  const type = planetTypeKey(planet.typeName);
  return (
    <span className="flex min-w-0 items-center gap-1.5">
      <PlanetTypeChip type={type} />
      <span className="max-w-full shrink-0 truncate text-xs font-semibold text-foreground">{planet.planetName}</span>
      {planet.contested ? (
        <Users aria-label="Contested: other players extract here" className="h-3 w-3 shrink-0 text-warning" />
      ) : null}
      <span className="min-w-0 truncate text-[0.65rem] capitalize text-muted">{type}</span>
    </span>
  );
}

function SystemName({ planet }: { planet: PlanetRef }) {
  return (
    <span className="truncate text-xs text-muted">
      {planet.systemName} · {jumpCount(planet.jumps)}
    </span>
  );
}

function ResourceChips({ resources }: { resources: NamedType[] }) {
  return (
    // Its own width never widens the column, so the chips wrap.
    <span className="flex w-full flex-wrap gap-1 [contain:inline-size]">
      {resources.map((resource) => (
        <span
          className="whitespace-nowrap rounded-sm border border-border bg-background px-1 text-[0.65rem] text-muted"
          key={resource.typeId}
        >
          {resource.name}
        </span>
      ))}
    </span>
  );
}

function Reading({ planet }: { planet: RecommendedPlanet }) {
  if (planet.source === "default") {
    return (
      <span className="text-xs text-muted underline decoration-dashed underline-offset-4">Not scanned</span>
    );
  }
  const low = planet.belowDefault;
  return (
    <span
      className={`font-mono text-xs ${low ? "text-muted" : planet.source === "headValue" ? "text-primary" : "text-foreground"}`}
      title={low ? "Lower than we assume for an unscanned planet" : undefined}
    >
      {planet.source === "headValue" ? `${Number(planet.headValue)} head value` : `${Number(planet.densityPct)} %`}
    </span>
  );
}

/** Below the tablet size the two hidden columns stack under the planet. */
function PlanetCell({
  alsoHas = [],
  inPlan,
  planet,
}: {
  alsoHas?: NamedType[];
  /** The current plan uses the planet for what the row is about. */
  inPlan: boolean;
  planet: PlanetRef;
}) {
  return (
    // Contained, so a long name never widens the table past a phone.
    <span className="grid w-full min-w-0 gap-0.5 [contain:inline-size]">
      <PlanetName planet={planet} />
      {inPlan ? (
        <span className="flex w-fit items-center gap-1 rounded-sm border border-positive/50 bg-positive/10 px-1 text-[0.65rem] text-positive">
          <Check aria-hidden="true" className="h-3 w-3" />
          In plan
        </span>
      ) : null}
      <span className="grid gap-0.5 sm:hidden">
        <SystemName planet={planet} />
        <ResourceChips resources={alsoHas} />
      </span>
    </span>
  );
}

function factoryRows(group: string, planets: FactoryPlanet[], inPlan: (planetId: number) => boolean) {
  return planets.map((planet) => (
    <OperationalTableRow
      cells={{
        planet: <PlanetCell inPlan={inPlan(planet.planetId)} planet={planet} />,
        system: <SystemName planet={planet} />,
        reading: <span className="font-mono text-xs">{ratePercent(planet.customsRate)} % tax</span>,
      }}
      interactive={false}
      key={planet.planetId}
      rowKey={`${group}-${planet.planetId}`}
    />
  ));
}

function ScanFirst({
  onShow,
  radius,
  recommendations,
}: {
  onShow: (planetId: number, resourceTypeIds: number[]) => void;
  radius: number;
  recommendations: PlannerRecommendations;
}) {
  const { resources, scanFirst } = recommendations;
  const missing = resources.filter((resource) => resource.planets.length === 0);
  return (
    <section aria-label="Scan these first" className="border-b border-border">
      <div className="flex min-h-8 flex-wrap items-center gap-x-2 bg-panel-strong px-3 py-1">
        <h3 className="text-sm font-semibold">Scan these first</h3>
        {scanFirst.length > 0 ? (
          <span className="text-xs text-muted">{coverage(recommendations)}</span>
        ) : null}
      </div>
      {scanFirst.length === 0 ? (
        <p className="px-3 py-2 text-xs text-muted">
          {missing.length === 0
            ? "Every resource you need has a reading."
            : `Nothing left to scan. No planet within ${jumpCount(radius)} has ${joinNames(missing.map((resource) => resource.name))}.`}
        </p>
      ) : (
        <ul>
          {scanFirst.map((scan) => (
            <li
              className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-1 border-t border-border px-3 py-1.5 sm:grid-cols-[13rem_minmax(0,1fr)_auto]"
              key={scan.planetId}
            >
              <span className="grid min-w-0">
                <PlanetName planet={scan} />
                <SystemName planet={scan} />
              </span>
              <span className="order-last col-span-2 sm:order-none sm:col-span-1">
                <ResourceChips resources={scan.resources} />
              </span>
              <button
                aria-label={`Show ${scan.planetName}`}
                className="flex min-h-6 items-center gap-1 text-xs text-primary hover:underline"
                onClick={() =>
                  onShow(
                    scan.planetId,
                    scan.resources.map((resource) => resource.typeId),
                  )
                }
                type="button"
              >
                Show
                <ArrowRight aria-hidden="true" className="h-3 w-3" />
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function unreachableText(reason: OutOfReachReason, radius: number): string {
  const range = `no planet within ${jumpCount(radius)}`;
  if (reason.kind === "missingResource") return `${range} has ${reason.name}`;
  if (reason.kind === "noFactoryPlanet") return `${range} can host its factories`;
  return "nothing in range supports it";
}

/** What the listed scans settle, next to what still needs one. */
function coverage({ resources, scanFirst }: PlannerRecommendations): string {
  const settled = new Set(scanFirst.flatMap((scan) => scan.resources.map((resource) => resource.typeId)));
  const left = resources.filter(
    (resource) =>
      settled.has(resource.typeId) ||
      !resource.planets.some((planet) => planet.source !== "default" && !planet.belowDefault),
  ).length;
  const scans = `${scanFirst.length} ${scanFirst.length === 1 ? "scan covers" : "scans cover"}`;
  const noun = left === 1 ? "resource" : "resources";
  if (settled.size < left) return `${scans} ${settled.size} of the ${left} ${noun} left`;
  if (left < resources.length) return `${scans} the other ${left === 1 ? "" : `${left} `}${noun}`;
  return `${scans} ${left === 1 ? "the one resource" : `all ${left} resources`}`;
}

/** The planets to use for the picked products, and which to scan first. */
export function RecommendedPanel({
  onShow,
  onTryRadius,
  plan,
  productName,
  radius,
  recommendations,
  refreshing,
}: {
  /** Go to a planet's empty readings in the Planets panel. */
  onShow: (planetId: number, resourceTypeIds: number[]) => void;
  onTryRadius: (radius: number) => void;
  /** The plan for this very scenario, once it is solved. */
  plan: PiPlan | null;
  productName: (typeId: number) => string;
  radius: number;
  recommendations: PlannerRecommendations;
  /** Newer recommendations are on their way. */
  refreshing: boolean;
}) {
  const { factories, resources, unreachable } = recommendations;
  const extracts = (planetId: number, resourceTypeId: number) =>
    plan?.colonies.some(
      (colony) => colony.planetId === planetId && colony.extracts.some((extract) => extract.typeId === resourceTypeId),
    ) ?? false;
  const hostsFactory = (planetId: number) =>
    plan?.colonies.some((colony) => colony.planetId === planetId && colony.role === "factory") ?? false;
  return (
    <section
      aria-busy={refreshing || undefined}
      aria-label="Recommended planets"
      className={`iw-panel min-w-0 overflow-hidden ${refreshing ? "opacity-60" : ""}`}
    >
      {unreachable.length > 0 ? (
        <ul className="border-b border-border px-3 py-1.5">
          {unreachable.map((product) => (
            <li className="flex flex-wrap items-center gap-x-2 py-0.5 text-xs text-warning" key={product.typeId}>
              <span>
                {product.name} can't be made: {unreachableText(product.reason, radius)}.
              </span>
              {radius < MAX_RADIUS ? (
                <button className="text-primary hover:underline" onClick={() => onTryRadius(radius + 1)} type="button">
                  Try {jumpCount(radius + 1)}
                </button>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
      <ScanFirst onShow={onShow} radius={radius} recommendations={recommendations} />
      <OperationalTable ariaLabel="Recommended planets" columns={COLUMNS} onSelectRow={() => {}} selectedRowKey={null}>
        {resources.map((resource) => (
          <OperationalTableGroup
            emptyMessage={`No planet within ${jumpCount(radius)} has it.`}
            groupKey={`resource-${resource.typeId}`}
            itemCount={resource.planets.length}
            key={resource.typeId}
            label={resource.name}
            labelCase="normal"
            leading={<TypeIcon name={resource.name} typeId={resource.typeId} />}
            showCount={false}
            summary={`for ${joinNames(resource.neededBy.map(productName))}`}
          >
            {resource.planets.map((planet) => (
              <OperationalTableRow
                cells={{
                  planet: (
                    <PlanetCell
                      alsoHas={planet.alsoHas}
                      inPlan={extracts(planet.planetId, resource.typeId)}
                      planet={planet}
                    />
                  ),
                  system: <SystemName planet={planet} />,
                  reading: <Reading planet={planet} />,
                  yield: (
                    <span className={`text-xs ${planet.source === "default" ? "text-muted" : ""}`}>
                      {planet.source === "default" ? "~" : ""}
                      {Math.round(Number(planet.unitsPerHourPerHead)).toLocaleString("en-US")}
                    </span>
                  ),
                  also: <ResourceChips resources={planet.alsoHas} />,
                }}
                interactive={false}
                key={planet.planetId}
                rowKey={`${resource.typeId}-${planet.planetId}`}
              />
            ))}
          </OperationalTableGroup>
        ))}
        {factories.any.length > 0 ? (
          <OperationalTableGroup
            groupKey="factories"
            itemCount={factories.any.length}
            label="Factory planets"
            labelCase="normal"
            showCount={false}
          >
            {factoryRows("factory", factories.any, hostsFactory)}
          </OperationalTableGroup>
        ) : null}
        {factories.highTech.length > 0 ? (
          <OperationalTableGroup
            groupKey="p4-factories"
            itemCount={factories.highTech.length}
            label="P4 factory planets"
            labelCase="normal"
            showCount={false}
            trailing={
              <span title="Only Barren and Temperate planets can host a high-tech plant">
                <CircleHelp
                  aria-label="Only Barren and Temperate planets can host a high-tech plant"
                  className="h-3.5 w-3.5 text-muted"
                />
              </span>
            }
          >
            {factoryRows("p4", factories.highTech, hostsFactory)}
          </OperationalTableGroup>
        ) : null}
      </OperationalTable>
      <p className="border-t border-border px-3 py-2 text-xs text-muted">
        Best planets for each resource on its own. The plan weighs everything together and may use others.
      </p>
    </section>
  );
}
