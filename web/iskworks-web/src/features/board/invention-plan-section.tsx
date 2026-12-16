import type { ReactNode } from "react";

import type { InventionTicketSnapshot } from "../../api/industry";
import { MoneyAmount } from "../../components/money";
import { formatDuration } from "../../lib/formatting";
import { formatChance } from "../industry/invention/invention-format";
import { formatCopy } from "./invention-ticket";

function Money({ value }: { value: string | null }) {
  return value === null ? <span className="text-muted" title="Unknown">—</span> : <MoneyAmount value={value} />;
}

function times(value: string | null, quantity: number): string | null {
  return value === null ? null : String(Number(value) * quantity);
}

function Line({ label, children, emphasis = false }: { label: string; children: ReactNode; emphasis?: boolean }) {
  return (
    <div
      className={`flex justify-between gap-2 px-2 py-0.5 ${emphasis ? "border-t border-border font-semibold text-foreground" : ""}`}
    >
      <span className={`min-w-0 truncate ${emphasis ? "" : "text-muted"}`}>{label}</span>
      <span className="shrink-0 font-mono tabular-nums">{children}</span>
    </div>
  );
}

/** The Invention page option an Invention ticket froze: what it invents,
 * at what chance, and what one attempt was estimated to cost. */
export function InventionPlanSection({ snapshot, attempts }: { snapshot: InventionTicketSnapshot; attempts: number }) {
  return (
    <section aria-label="Plan" className="space-y-1.5 text-xs">
      <h3 className="text-[10px] font-semibold uppercase tracking-wide text-muted">Plan</h3>
      <p className="text-muted">
        From <span className="text-foreground">{snapshot.sourceBlueprintName}</span>
      </p>
      <p className="text-muted">
        Makes <span className="text-foreground">{snapshot.productName}</span>
      </p>
      <p className="flex flex-wrap items-center gap-x-2">
        <span className="font-mono font-semibold tabular-nums">{formatChance(snapshot.chance)} chance</span>
        <span className="font-mono tabular-nums text-muted">{formatCopy(snapshot.copy)}</span>
      </p>
      {snapshot.inventionFacilityName || snapshot.durationSeconds !== null ? (
        <p className="text-muted">
          {snapshot.inventionFacilityName ? (
            <>
              Facility <span className="text-foreground">{snapshot.inventionFacilityName}</span>
            </>
          ) : null}
          {snapshot.inventionFacilityName && snapshot.durationSeconds !== null ? " · " : null}
          {snapshot.durationSeconds !== null ? (
            <>
              <span className="font-mono tabular-nums text-foreground">{formatDuration(snapshot.durationSeconds)}</span> per
              attempt
            </>
          ) : null}
        </p>
      ) : null}
      <div className="rounded-[2px] border border-border py-0.5">
        {snapshot.materials.map((material) => (
          <Line key={material.typeId} label={`${material.typeName} × ${material.quantityPerAttempt}`}>
            <Money value={times(material.unitPrice, material.quantityPerAttempt)} />
          </Line>
        ))}
        {snapshot.decryptor ? (
          <Line label={snapshot.decryptor.name}>
            <Money value={snapshot.decryptor.unitPrice} />
          </Line>
        ) : null}
        <Line label="Invention job fee">
          <Money value={snapshot.jobFee} />
        </Line>
        <Line label="T1 copy, one run">
          <Money value={snapshot.copyCost} />
        </Line>
        <Line emphasis label="Per attempt">
          <Money value={snapshot.attemptCost} />
        </Line>
      </div>
      <dl className="space-y-0.5">
        <div className="flex justify-between gap-2">
          <dt className="text-muted">{attempts.toLocaleString()} attempts</dt>
          <dd className="font-mono tabular-nums">
            <Money value={times(snapshot.attemptCost, attempts)} />
          </dd>
        </div>
        <div className="flex justify-between gap-2">
          <dt className="text-muted">Expected per copy</dt>
          <dd className="font-mono tabular-nums">
            <Money value={snapshot.costPerCopy} />
          </dd>
        </div>
      </dl>
    </section>
  );
}
