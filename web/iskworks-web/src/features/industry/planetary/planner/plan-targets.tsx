import type { ReactNode } from "react";
import { Check } from "lucide-react";

import { MAX_RADIUS, type OutOfReachReason, type PlanTarget } from "../../../../api/pi-planner";
import { formatIskSummary, IskCompact } from "../../../../components/money";
import { jumpCount } from "./planner-format";
import { TypeIcon } from "./product-picker";

/** Scenario changes that may get more of the products made. */
export interface PlanTargetActions {
  addCharacter: () => void;
  allowBuying: () => void;
  estimateUnscanned: () => void;
  showScans: () => void;
  tryRadius: (radius: number) => void;
}

function LinkButton({ children, onClick }: { children: ReactNode; onClick: () => void }) {
  return (
    <button className="min-h-6 text-primary hover:underline" onClick={onClick} type="button">
      {children}
    </button>
  );
}

function units(value: number): string {
  return value.toLocaleString("en-US", { maximumFractionDigits: 0 });
}

function reasonText(reason: OutOfReachReason | null, radius: number): string {
  const range = `No planet within ${jumpCount(radius)}`;
  if (reason?.kind === "missingResource") return `${range} has ${reason.name}`;
  if (reason?.kind === "notScanned") return `${reason.name} isn't scanned yet`;
  if (reason?.kind === "noFactoryPlanet") return `${range} can host its factories`;
  return "It can't be made here";
}

/** Nothing of it is made, though it could be: other products took the room. */
function noneMade(target: PlanTarget): boolean {
  return target.outcome === "short" && Number(target.madePerWeek) < 1;
}

/** Short of what the plan had to make; running part time isn't. */
function fallsShort(target: PlanTarget): boolean {
  return target.outcome === "short" && (target.explicit || noneMade(target));
}

function amountText(target: PlanTarget): ReactNode {
  const made = Number(target.madePerWeek);
  const wanted = Number(target.wantedPerWeek);
  if (!target.explicit) {
    if (noneMade(target)) return "None made in this plan";
    if (target.outcome === "met") return <span className="font-mono">{units(made)} /week</span>;
    // Rounded down, so it never reads as a whole factory.
    const factories = Math.floor((made / wanted) * 10) / 10;
    return (
      <>
        <span className="font-mono">{units(made)} /week</span>
        <span className="text-muted">
          {" · runs part time, "}
          {factories > 0 ? factories.toFixed(1) : "under 0.1"} of a factory
        </span>
      </>
    );
  }
  if (target.outcome === "met" && Math.round(made) > Math.round(wanted)) {
    return (
      <>
        <span className="font-mono">{units(made)} /week</span>
        <span className="text-muted"> · you asked for {units(wanted)}</span>
      </>
    );
  }
  // Rounded down when short, so it never reads as what was asked for.
  const shown = target.outcome === "met" ? made : Math.floor(made);
  return (
    <span className="font-mono">
      {units(shown)} of {units(wanted)} /week
    </span>
  );
}

function Unreachable({
  actions,
  buying,
  radius,
  reason,
}: {
  actions?: PlanTargetActions;
  buying: boolean;
  radius: number;
  reason: OutOfReachReason | null;
}) {
  return (
    <span className="col-span-2 flex flex-wrap items-center gap-x-3 text-warning md:col-span-3">
      {reasonText(reason, radius)}
      {actions && reason?.kind === "notScanned" ? (
        <>
          <LinkButton onClick={actions.showScans}>Show planets to scan</LinkButton>
          <LinkButton onClick={actions.estimateUnscanned}>Estimate unscanned planets</LinkButton>
        </>
      ) : null}
      {actions && reason?.kind !== "notScanned" && radius < MAX_RADIUS ? (
        <LinkButton onClick={() => actions.tryRadius(radius + 1)}>Try {jumpCount(radius + 1)}</LinkButton>
      ) : null}
      {actions && reason?.kind === "missingResource" && !buying ? (
        <LinkButton onClick={actions.allowBuying}>Allow buying intermediates</LinkButton>
      ) : null}
    </span>
  );
}

function Result({ target }: { target: PlanTarget }) {
  const short = fallsShort(target);
  const met = target.explicit && target.outcome === "met";
  const loss = Number(target.iskPerMonth) < 0;
  const share = Math.min(100, Math.floor((Number(target.madePerWeek) / Math.max(1, Number(target.wantedPerWeek))) * 100));
  const percent = target.outcome === "met" ? 100 : share;
  return (
    <>
      {/* On a phone the ISK sits next to the name, above the amount. */}
      <span className="text-right md:order-last">
        <IskCompact
          className={loss ? "text-danger" : ""}
          title={
            loss
              ? `${formatIskSummary(target.iskPerMonth)} · Costs more in tax and bought inputs than it sells for`
              : undefined
          }
          value={target.iskPerMonth}
        />{" "}
        <span className="text-muted">ISK/mo</span>
      </span>
      <span className={`col-span-2 md:col-span-1 ${short ? "text-warning" : ""}`}>
        {amountText(target)}
        {target.unpriced ? <span className="block text-muted">No market price: sales counted as 0</span> : null}
      </span>
      <span
        aria-label={`${target.name} made`}
        aria-valuemax={100}
        aria-valuemin={0}
        aria-valuenow={percent}
        className="col-span-2 h-1.5 bg-border md:col-span-1"
        role="progressbar"
      >
        <i
          className={`block h-full ${short ? "bg-warning" : met ? "bg-success" : "bg-primary"}`}
          style={{ width: `${percent}%` }}
        />
      </span>
    </>
  );
}

/** How each picked product came out in the plan. */
export function PlanTargets({
  actions,
  buying,
  onClear,
  radius,
  solving = false,
  targets,
}: {
  /** Absent in a saved plan, whose scenario is fixed. */
  actions?: PlanTargetActions;
  /** The scenario already buys intermediates. */
  buying: boolean;
  /** Plan the best mix instead. */
  onClear?: () => void;
  radius: number;
  /** A newer plan is on its way. */
  solving?: boolean;
  /** Empty until the plan is in. */
  targets: PlanTarget[];
}) {
  return (
    <section aria-busy={solving || undefined} aria-label="Your products" className="iw-panel mb-2 min-w-0 text-xs">
      <div className="flex min-h-8 items-center gap-2 px-3 py-1">
        <h3 className="text-sm font-semibold">Your products</h3>
        {onClear ? (
          <span className="ml-auto">
            <LinkButton onClick={onClear}>Show the best mix</LinkButton>
          </span>
        ) : null}
      </div>
      <div className={solving ? "pointer-events-none opacity-50" : undefined}>
        <ul>
          {targets.map((target) => (
            <li
              className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1 border-t border-border px-3 py-1.5 md:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)_minmax(0,0.6fr)_7rem]"
              key={target.typeId}
            >
              <span className="flex min-w-0 items-center gap-2">
                <TypeIcon name={target.name} typeId={target.typeId} />
                <b className="truncate">{target.name}</b>
                {target.explicit && target.outcome === "met" ? (
                  <Check aria-label="Met" className="h-3.5 w-3.5 shrink-0 text-success" />
                ) : null}
              </span>
              {target.outcome === "unreachable" ? (
                <Unreachable actions={actions} buying={buying} radius={radius} reason={target.reason} />
              ) : (
                <Result target={target} />
              )}
            </li>
          ))}
        </ul>
        {actions && targets.some(fallsShort) ? (
          <div className="flex flex-wrap items-center gap-x-4 border-t border-border bg-warning/10 px-3 py-1.5">
            <p>This is the best plan found for these characters and planets.</p>
            <LinkButton onClick={actions.addCharacter}>Add a character</LinkButton>
            {radius < MAX_RADIUS ? (
              <LinkButton onClick={() => actions.tryRadius(radius + 1)}>Try {jumpCount(radius + 1)}</LinkButton>
            ) : null}
            {buying ? null : <LinkButton onClick={actions.allowBuying}>Allow buying intermediates</LinkButton>}
          </div>
        ) : null}
      </div>
    </section>
  );
}
