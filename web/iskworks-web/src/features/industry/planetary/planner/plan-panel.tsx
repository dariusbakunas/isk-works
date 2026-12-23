import { useState } from "react";
import { AlertTriangle, Info, RefreshCw, Search } from "lucide-react";

import type { PlanColony, PlannerSolution, ScanFirst } from "../../../../api/pi-planner";
import { formatIskCompact, formatIskSummary, IskCompact } from "../../../../components/money";
import {
  OperationalTable,
  OperationalTableGroup,
  OperationalTableRow,
  type OperationalColumn,
} from "../../../../components/operational-table";
import { formatQuantity } from "../planetary-format";
import { ColonyTemplateDialog } from "./colony-template-dialog";
import { FlowDiagram } from "./flow-diagram";

const GRID_RESET = [1, 3, 7];
const GRID_HAUL = [1, 3, 7, 14];

/** A saved plan's checklist: which colonies are built in game. */
export interface SetUpChecklist {
  indexes: ReadonlySet<number>;
  onToggle: (index: number, setUp: boolean) => void;
}

const SET_UP_COLUMN: OperationalColumn = { key: "done", label: "Set up", width: "3.5rem" };

const COLUMNS: OperationalColumn[] = [
  { key: "planet", label: "Planet", width: "7rem" },
  { key: "role", label: "Role", width: "6.5rem" },
  { key: "setup", label: "Setup", width: "10rem" },
  { key: "in", label: "In", width: "9rem" },
  { key: "out", label: "Out", width: "9rem" },
  { key: "tax", label: "Tax/mo", width: "4.5rem", align: "right", numeric: true },
  { key: "info", label: "", width: "3.5rem" },
];


/** The command centers to bring, most needed first. With a checklist only
 * the colonies not yet set up count, so the list shrinks as they are ticked. */
function CommandCenters({
  characterNames,
  colonies,
  setUp,
}: {
  characterNames: string[];
  colonies: PlanColony[];
  setUp?: SetUpChecklist;
}) {
  // A plan saved before command centers were listed may not name them.
  if (!colonies.some((colony) => colony.commandCenter)) return null;
  const byType = new Map<number, { name: string; count: number; byCharacter: Map<number, number> }>();
  for (const colony of colonies) {
    if (!colony.commandCenter || setUp?.indexes.has(colony.index)) continue;
    const entry = byType.get(colony.commandCenter.typeId) ?? {
      name: colony.commandCenter.name,
      count: 0,
      byCharacter: new Map<number, number>(),
    };
    entry.count += 1;
    entry.byCharacter.set(colony.character, (entry.byCharacter.get(colony.character) ?? 0) + 1);
    byType.set(colony.commandCenter.typeId, entry);
  }
  const types = [...byType.values()].sort((a, b) => b.count - a.count || a.name.localeCompare(b.name));
  const total = types.reduce((sum, type) => sum + type.count, 0);
  return (
    <section aria-label="Command centers" className="rounded-md border border-border px-3 py-2 text-xs">
      <h3 className="flex items-center gap-2 text-[0.65rem] uppercase text-muted">
        {setUp ? "Command centers to place" : "Command centers needed"}
        <span
          aria-label={`${total} ${total === 1 ? "command center" : "command centers"}`}
          className="rounded-sm border border-border px-1 font-mono text-foreground"
        >
          {total}
        </span>
      </h3>
      {total === 0 ? (
        <p className="mt-1 text-success">Every command center is placed.</p>
      ) : (
        <ul className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1">
          {types.map((type) => (
            <li
              key={type.name}
              // Each character founds their own colonies, so brings their own.
              title={[...type.byCharacter]
                .sort(([a], [b]) => a - b)
                .map(([character, count]) => `${characterNames[character] ?? `Character ${character + 1}`} ${count}`)
                .join(" · ")}
            >
              <b className="font-mono">{type.count}</b> × {type.name}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function percent(share: string): string {
  return `${Math.round(Number(share) * 100)} %`;
}

function rateLines(rates: { name: string; unitsPerHour: string }[]) {
  return rates.map((rate) => (
    <span className="block truncate leading-5" key={rate.name}>
      {rate.name} {formatQuantity(Number(rate.unitsPerHour))}/h
    </span>
  ));
}

function setup(colony: PlanColony): string {
  const parts = [];
  if (colony.setup.ecus > 0) parts.push(`${colony.setup.ecus} ECU × ${Math.round(colony.setup.heads / colony.setup.ecus)} heads`);
  for (const processor of colony.setup.processors) parts.push(`${processor.count} ${processor.name}`);
  return parts.join(" · ");
}

function Tile({ label, title, value }: { label: string; title?: string; value: string }) {
  return (
    <div className="flex min-h-12 flex-col justify-center border-r border-border px-3 last:border-r-0" title={title}>
      <span className="text-[0.65rem] uppercase text-muted">{label}</span>
      <b className="font-mono text-sm text-foreground">{value}</b>
    </div>
  );
}

function ScanFirstList({
  entries,
  onScanFirst,
}: {
  entries: ScanFirst[];
  /** Absent in a saved plan: there is no Planets view to jump to. */
  onScanFirst?: (planetId: number, resourceTypeId: number) => void;
}) {
  const Entry = onScanFirst ? "button" : "div";
  return (
    <ul className="space-y-1">
      {entries.map((entry) => (
        <li key={`${entry.planetId}:${entry.resourceTypeId}`}>
          <Entry
            className={`flex w-full items-center gap-2 rounded-sm px-1 py-0.5 text-left ${onScanFirst ? "hover:bg-primary/10" : ""}`}
            onClick={onScanFirst ? () => onScanFirst(entry.planetId, entry.resourceTypeId) : undefined}
            title={
              entry.decidesTarget
                ? undefined
                : entry.source === "default"
                  ? `At a typical density, this reading alone adds ${formatIskSummary(entry.iskPerMonth)}/mo`
                  : `10 points lower costs ${formatIskSummary(entry.iskPerMonth)}/mo`
            }
            type={onScanFirst ? "button" : undefined}
          >
            <span className="min-w-0 flex-1 truncate">
              {entry.planetName} · {entry.resourceName}
              {entry.source === "default" ? <span className="ml-1 text-warning">not scanned</span> : null}
              {entry.decidesTarget ? (
                <span className="block text-warning">Decides whether your products are met</span>
              ) : null}
            </span>
            {entry.decidesTarget ? null : (
              <span className="font-mono text-muted">
                {Number(entry.iskPerMonth) < 1
                  ? "0"
                  : `${entry.source === "default" ? "+" : "−"}${formatIskCompact(entry.iskPerMonth)}`}
              </span>
            )}
          </Entry>
        </li>
      ))}
    </ul>
  );
}

/** This what-if's plan doesn't meet the picked products, whatever it earns. */
function ShortMark({ short }: { short: boolean | undefined }) {
  if (!short) return null;
  return (
    <span className="ml-1 inline-block align-middle text-warning" title="Falls short of your products">
      <AlertTriangle aria-label="Falls short of your products" className="h-3 w-3" role="img" />
    </span>
  );
}

/** The optimised plan: what each character sets up, how goods move, and what-ifs. */
export function PlanPanel({
  characterNames,
  haulDays,
  onCadence,
  onScanFirst,
  resetDays,
  setUp,
  solution,
  solving,
}: {
  characterNames: string[];
  haulDays: number;
  /** Absent for a saved plan, whose cadence is fixed. */
  onCadence?: (resetDays: number, haulDays: number) => void;
  /** Absent for a saved plan. */
  onScanFirst?: (planetId: number, resourceTypeId: number) => void;
  resetDays: number;
  /** A saved plan's set-up ticks: adds a checkbox per colony. */
  setUp?: SetUpChecklist;
  solution: PlannerSolution;
  solving: boolean;
}) {
  const columns = setUp ? [SET_UP_COLUMN, ...COLUMNS] : COLUMNS;
  // A saved plan shows the grid without changing its cadence.
  const CadenceCell = onCadence ? "button" : "div";
  const [hovered, setHovered] = useState<number | null>(null);
  const [templateFor, setTemplateFor] = useState<PlanColony | null>(null);
  const { plan, whatIfs } = solution;
  const logins = plan.effort.loginsPerWeekByCharacter.map(Number);
  const systems = plan.systemsByCharacter;
  const averageLogins = logins.length ? logins.reduce((sum, value) => sum + value, 0) / logins.length : 0;
  const hotspots = new Set(plan.sharedHotspots.map((hotspot) => `${hotspot.planetId}:${hotspot.resourceTypeId}`));
  const sharedWith = (colony: PlanColony, typeId: number) =>
    hotspots.has(`${colony.planetId}:${typeId}`)
      ? [
          ...new Set(
            plan.colonies
              .filter(
                (other) =>
                  other.character !== colony.character &&
                  other.planetId === colony.planetId &&
                  other.extracts.some((extract) => extract.typeId === typeId),
              )
              .map((other) => characterNames[other.character] ?? `Character ${other.character + 1}`),
          ),
        ]
      : [];
  const sharedPlanets = new Set(plan.sharedHotspots.map((hotspot) => hotspot.planetId)).size;
  const characters = [...new Set(plan.colonies.map((colony) => colony.character))].sort((a, b) => a - b);
  const best = Math.max(1, ...whatIfs.perCharacter.map(Number));
  // What the systems limit costs; the node-limited search can put the
  // limited plan above the free one, which reads as costing nothing.
  const limitCost =
    whatIfs.withoutSystemLimit === null ? null : Number(whatIfs.withoutSystemLimit) - Number(plan.iskPerMonth);
  const limitCheap =
    limitCost !== null && limitCost < Math.abs(Number(whatIfs.withoutSystemLimit)) * 0.01;

  // The plan misses a product that it would make without the limit.
  const limitDecides =
    whatIfs.withoutSystemLimitShort === false && (plan.targets ?? []).some((target) => target.outcome !== "met");
  const anyShort =
    whatIfs.withoutSystemLimitShort ||
    whatIfs.perCharacterShort?.some(Boolean) ||
    whatIfs.perRadius.some((entry) => entry.short) ||
    whatIfs.grid.some((cell) => cell.short);

  if (plan.colonies.length === 0) {
    // Each picked product gives its own reason, in the strip above.
    if (plan.targets?.length) return null;
    const unscanned = whatIfs.scanFirst.filter((entry) => entry.source === "default");
    if (unscanned.length > 0) {
      return (
        <div className="mx-auto max-w-md p-6 text-sm">
          <p className="mb-2 text-center text-muted">
            Nothing you have scanned can be planned yet. Scanning these would start a plan:
          </p>
          <ScanFirstList entries={unscanned} onScanFirst={onScanFirst} />
        </div>
      );
    }
    return (
      <div className="p-6 text-center text-sm text-muted">
        No colony pays with these prices and planets. Try a wider radius or allow buying intermediates.
      </div>
    );
  }

  return (
    <div aria-busy={solving || undefined} className="relative">
      {templateFor?.template ? (
        <ColonyTemplateDialog
          onClose={() => setTemplateFor(null)}
          planetName={templateFor.planetName}
          template={templateFor.template}
        />
      ) : null}
      {solving ? (
        <div className="absolute right-3 top-3 z-20 flex items-center gap-2 rounded-md border border-primary/50 bg-panel px-3 py-2 text-xs shadow-xl" role="status">
          <RefreshCw aria-hidden="true" className="h-3.5 w-3.5 animate-spin text-primary" />
          Optimising…
        </div>
      ) : null}
      <div className={solving ? "pointer-events-none opacity-50" : undefined}>
        <div className="grid grid-cols-2 border-b border-border sm:grid-cols-4">
          <Tile label="ISK/mo" value={formatIskCompact(plan.iskPerMonth)} title={formatIskSummary(plan.iskPerMonth)} />
          <Tile label="Colonies" value={`${plan.colonies.length} of ${solution.availableColonies}`} />
          <Tile label="Customs tax/mo" value={`−${formatIskCompact(plan.customsTaxPerMonth)}`} />
          <Tile label="Sales/mo" value={formatIskCompact(plan.salesPerMonth)} />
        </div>
        <p className="px-3 pt-2 text-[0.65rem] uppercase text-muted">
          Effort · reset every {resetDays}d · haul every {haulDays}d
        </p>
        <div className="grid grid-cols-2 border-b border-border sm:grid-cols-4">
          <Tile
            label="Logins/week"
            title={`Per character: ${logins.map((value) => value.toFixed(1)).join(", ")}. A reset and a haul on the same day count once.`}
            value={`${averageLogins.toFixed(1)} per character`}
          />
          <Tile label="Haul runs/week" value={Number(plan.effort.haulRunsPerWeek).toFixed(1)} />
          <Tile label="Stops per run" title="Customs offices visited each run" value={String(plan.effort.stopsPerRun)} />
          <Tile label="Per run" title="Size your hauler for this" value={`${Math.round(Number(plan.effort.m3PerRun)).toLocaleString("en-US")} m³`} />
        </div>
        <div className="grid items-start gap-3 p-3 min-[1900px]:grid-cols-[minmax(0,1fr)_17rem]">
          <div className="min-w-0 space-y-3">
            {plan.systemsOverLimit ? (
              <p className="flex items-start gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-1.5 text-xs" role="note">
                <AlertTriangle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warning" />
                <span>
                  The systems limit couldn't be met exactly: some characters visit more systems than it allows. Each
                  character's system count is in its header below.
                </span>
              </p>
            ) : null}
            {sharedPlanets > 0 ? (
              <p className="flex items-start gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-1.5 text-xs" role="note">
                <AlertTriangle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-warning" />
                <span>
                  On {sharedPlanets} {sharedPlanets === 1 ? "planet" : "planets"} more than one of your characters
                  extracts the same resource. Their heads drain one hotspot, so real yields there fall below these
                  estimates sooner. Rows marked <b className="text-warning">shared</b> are the ones affected.
                </span>
              </p>
            ) : null}
            <CommandCenters characterNames={characterNames} colonies={plan.colonies} setUp={setUp} />
            <OperationalTable ariaLabel="Colonies" columns={columns} onSelectRow={() => {}} selectedRowKey={null}>
              {characters.map((character) => {
                const mine = plan.colonies.filter((colony) => colony.character === character);
                const name = characterNames[character] ?? `Character ${character + 1}`;
                const done = setUp ? mine.filter((colony) => setUp.indexes.has(colony.index)).length : 0;
                return (
                  <OperationalTableGroup
                    groupKey={`character-${character}`}
                    itemCount={mine.length}
                    key={character}
                    label={name}
                    labelCase="normal"
                    labelPrivate
                    summary={
                      <span className="font-mono text-xs">
                        {mine.length} {mine.length === 1 ? "colony" : "colonies"}
                        {systems[character] !== undefined
                          ? ` · ${systems[character]} ${systems[character] === 1 ? "system" : "systems"}`
                          : null}
                        {logins[character] !== undefined ? ` · ${logins[character].toFixed(1)} logins/wk` : null}
                        {setUp ? ` · ${done} of ${mine.length} set up` : null}
                      </span>
                    }
                  >
                    {mine.map((colony) => {
                      const shared = colony.extracts
                        .map((extract) => ({ name: extract.name, with: sharedWith(colony, extract.typeId) }))
                        .filter((entry) => entry.with.length > 0);
                      return (
                        <OperationalTableRow
                          cells={{
                            done: setUp ? (
                              <input
                                aria-label={`${colony.planetName} set up (${name})`}
                                checked={setUp.indexes.has(colony.index)}
                                className="h-3.5 w-3.5 accent-primary"
                                onChange={(event) => setUp.onToggle(colony.index, event.target.checked)}
                                type="checkbox"
                              />
                            ) : null,
                            planet: (
                              <span
                                className={`block rounded-sm px-1 ${hovered === colony.index ? "ring-1 ring-primary" : ""}`}
                                onMouseEnter={() => setHovered(colony.index)}
                                onMouseLeave={() => setHovered(null)}
                              >
                                <b className="block truncate text-xs">{colony.planetName}</b>
                                <small className="text-muted">{colony.jumps} j</small>
                              </span>
                            ),
                            role: (
                              <span
                                className={`rounded-sm border px-1.5 py-0.5 text-[0.65rem] ${
                                  colony.role === "factory"
                                    ? "border-reaction/50 bg-reaction/10 text-reaction"
                                    : "border-positive/50 bg-positive/10 text-positive"
                                }`}
                              >
                                {colony.role === "factory" ? "Factory" : "Extract + refine"}
                              </span>
                            ),
                            setup: (
                              <span className="block text-xs text-muted">
                                <span className="line-clamp-2" title={setup(colony)}>
                                  {setup(colony)}
                                </span>
                                {colony.setup.extraStorage > 0 ? (
                                  <span className="mt-0.5 block w-fit rounded-sm border border-primary/40 bg-primary/10 px-1 text-[0.6rem] text-primary">
                                    +{colony.setup.extraStorage} storage
                                  </span>
                                ) : null}
                              </span>
                            ),
                            in: (
                              <span className="block text-xs text-muted">
                                {rateLines(colony.role === "extraction" ? colony.extracts : colony.imports)}
                                {shared.map((entry) => (
                                  <span
                                    className="mt-0.5 flex w-fit max-w-full items-center gap-1 rounded-sm border border-warning/40 bg-warning/10 px-1 text-[0.6rem] text-warning"
                                    data-private=""
                                    key={entry.name}
                                    title={`${entry.with.join(", ")} also ${entry.with.length === 1 ? "extracts" : "extract"} ${entry.name} on this planet. Heads on one hotspot drain it together, so real yields fall below this estimate sooner.`}
                                  >
                                    <AlertTriangle aria-hidden="true" className="h-3 w-3 shrink-0" />
                                    <span className="truncate">shared with {entry.with.join(", ")}</span>
                                  </span>
                                ))}
                              </span>
                            ),
                            out: <span className="block text-xs">{rateLines(colony.exports)}</span>,
                            tax: (
                              <span className="font-mono text-xs text-warning">
                                −<IskCompact value={colony.taxPerMonth} />
                              </span>
                            ),
                            info: (
                              <span className="flex items-center gap-2">
                                {colony.template ? (
                                  <button
                                    aria-label={`Show the template for ${colony.planetName}`}
                                    className="text-muted hover:text-primary"
                                    onClick={() => setTemplateFor(colony)}
                                    title="Structure layout and EVE template"
                                    type="button"
                                  >
                                    <Search aria-hidden="true" className="h-3.5 w-3.5" />
                                  </button>
                                ) : null}
                              <span
                                title={`Planet ${Number(colony.onPlanetM3).toLocaleString("en-US")} m³ between logins · skyhook ${Number(
                                  colony.skyhookM3,
                                ).toLocaleString("en-US")} / 35,000 m³ · CPU ${percent(colony.cpuUsed)} · power ${percent(colony.powerUsed)}`}
                              >
                                <Info
                                  aria-label={`CPU ${percent(colony.cpuUsed)}, power ${percent(colony.powerUsed)}`}
                                  className="h-3.5 w-3.5 text-muted"
                                />
                              </span>
                              </span>
                            ),
                          }}
                          interactive={false}
                          key={colony.index}
                          rowKey={String(colony.index)}
                        />
                      );
                    })}
                  </OperationalTableGroup>
                );
              })}
            </OperationalTable>
            <div>
              <h3 className="iw-eyebrow mb-1 text-muted">Product flow</h3>
              <FlowDiagram characterNames={characterNames} hovered={hovered} onHover={setHovered} plan={plan} />
            </div>
          </div>
          <aside aria-label="What-ifs" className="grid gap-4 text-xs sm:grid-cols-2 min-[1900px]:grid-cols-1">
            {anyShort ? (
              <p className="flex items-center text-muted sm:col-span-2 min-[1900px]:col-span-1">
                <AlertTriangle aria-hidden="true" className="mr-1 h-3 w-3 text-warning" />
                <span>falls short of your products</span>
              </p>
            ) : null}
            <section>
              <h3 className="iw-eyebrow mb-1 text-muted">Profit vs effort</h3>
              <table className="w-full border-collapse" aria-label="Profit vs effort">
                <thead>
                  <tr>
                    <th className="p-1 text-left text-[0.6rem] font-normal text-muted">Reset / haul</th>
                    {GRID_HAUL.map((haul) => (
                      <th className="p-1 text-[0.6rem] font-normal text-muted" key={haul} scope="col">
                        {haul}d
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {GRID_RESET.map((reset) => (
                    <tr key={reset}>
                      <th className="p-1 text-left text-[0.6rem] font-normal text-muted" scope="row">
                        {reset}d
                      </th>
                      {GRID_HAUL.map((haul) => {
                        const cell = whatIfs.grid.find((entry) => entry.resetDays === reset && entry.haulDays === haul);
                        const current = reset === resetDays && haul === haulDays;
                        return (
                          <td className="p-0.5" key={haul}>
                            <CadenceCell
                              aria-label={`Reset every ${reset}d, haul every ${haul}d${cell?.short ? ", falls short of your products" : ""}`}
                              aria-pressed={onCadence ? current : undefined}
                              className={`w-full rounded-sm border px-1 py-1 text-left ${
                                current ? "border-primary bg-primary/15" : "border-border hover:border-primary/60"
                              }`}
                              onClick={onCadence ? () => onCadence(reset, haul) : undefined}
                              title={cell ? `${formatIskSummary(cell.iskPerMonth)}/mo · ${Number(cell.loginsPerWeek).toFixed(1)} logins per week` : undefined}
                              type={onCadence ? "button" : undefined}
                            >
                              <b className="block whitespace-nowrap font-mono text-[0.7rem]">
                                {cell ? formatIskCompact(cell.iskPerMonth) : "—"}
                                <ShortMark short={cell?.short} />
                              </b>
                              <span className="block text-[0.6rem] text-muted">
                                {cell ? `${Number(cell.loginsPerWeek).toFixed(1)} logins` : ""}
                              </span>
                            </CadenceCell>
                          </td>
                        );
                      })}
                    </tr>
                  ))}
                </tbody>
              </table>
            </section>
            <section>
              <h3 className="iw-eyebrow mb-1 text-muted">Per character</h3>
              <ol className="space-y-1">
                {whatIfs.perCharacter.map((isk, index) => (
                  <li className="grid grid-cols-[4.5rem_1fr_4.5rem] items-center gap-2" key={index}>
                    <span className="text-muted">
                      {index + 1} {index === 0 ? "character" : "chars"}
                    </span>
                    <span className="h-1.5 bg-border">
                      <i className="block h-full bg-primary" style={{ width: `${Math.max(0, (Number(isk) / best) * 100)}%` }} />
                    </span>
                    <span className="text-right font-mono">
                      <IskCompact value={isk} />
                      <ShortMark short={whatIfs.perCharacterShort?.[index]} />
                    </span>
                  </li>
                ))}
              </ol>
            </section>
            <section>
              <h3 className="iw-eyebrow mb-1 text-muted">Radius</h3>
              <div className="flex flex-wrap gap-1">
                {whatIfs.perRadius.map((entry) => (
                  <span className="rounded-sm border border-border px-1.5 py-0.5 font-mono" data-radius={entry.jumps} key={entry.jumps}>
                    {entry.jumps}j <IskCompact value={entry.iskPerMonth} />
                    <ShortMark short={entry.short} />
                  </span>
                ))}
              </div>
            </section>
            {limitCost !== null ? (
              <section>
                <h3 className="iw-eyebrow mb-1 text-muted">System limit</h3>
                {limitDecides ? (
                  <p>
                    Without the system limit your products are met, at{" "}
                    <IskCompact value={whatIfs.withoutSystemLimit ?? "0"} />
                    /mo
                  </p>
                ) : limitCheap ? (
                  <p>The system limit costs almost nothing.</p>
                ) : (
                  <p>
                    Without the system limit:{" "}
                    <span className="font-mono">
                      +<IskCompact value={String(limitCost)} />
                    </span>
                    /mo
                    <ShortMark short={whatIfs.withoutSystemLimitShort} />
                  </p>
                )}
              </section>
            ) : null}
            {whatIfs.scanFirst.length > 0 ? (
              <section>
                <h3 className="iw-eyebrow mb-1 text-muted">Scan these first</h3>
                <ScanFirstList entries={whatIfs.scanFirst} onScanFirst={onScanFirst} />
              </section>
            ) : null}
          </aside>
        </div>
      </div>
    </div>
  );
}
