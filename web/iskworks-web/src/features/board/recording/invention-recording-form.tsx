import { CircleHelp } from "lucide-react";
import { useId, useMemo, useRef, useState } from "react";

import type { IndustryJob } from "../../../api/characters";
import {
  insufficientAvailable,
  previewTicketInvention,
  recordTicketInvention,
  type AvailabilityShortage,
  type InventionRecordingPreview,
  type RecordInventionBody,
  type TicketSummary,
} from "../../../api/industry";
import { quoteInvention, type InventedCopy } from "../../../api/invention";
import { apiMessage } from "../../../api/api-error";
import { IskCompact } from "../../../components/money";
import { MoneyInput } from "../../../components/money-input/money-input";
import { parseMoneyInput, type MoneyInputResult } from "../../../components/money-input/parse-money-input";
import { InlineAlert } from "../../../components/primitives";
import { useLoad } from "../../../hooks/use-load";
import { formatCopy, formatSuccessRate, inventionJobOutcome } from "../invention-ticket";
import { newIdempotencyKey } from "./recording-meta";

interface DecryptorChoice {
  /** `null` for "no decryptor". */
  typeId: number | null;
  name: string;
  copy: InventedCopy | null;
}

const NONE = "none";

function wholeNumber(value: string): number | null {
  const n = Number(value);
  return value.trim() !== "" && Number.isInteger(n) && n >= 0 ? n : null;
}

function choiceKey(typeId: number | null): string {
  return typeId === null ? NONE : String(typeId);
}

/** The finished jobs' outcome not yet recorded: what the next recording
 * most likely covers. Fees are the jobs' cost, shared per attempt. */
function fromJobs(ticket: TicketSummary, jobs: IndustryJob[]) {
  const outcome = inventionJobOutcome(jobs);
  if (!outcome) return null;
  const recorded = (ticket.recordings ?? []).filter((recording) => recording.status === "recorded");
  const recordedAttempts = recorded.reduce((total, recording) => total + (recording.runsCompleted ?? 0), 0);
  const recordedCopies = recorded.reduce((total, recording) => total + (recording.invention?.successfulAttempts ?? 0), 0);
  const attempts = outcome.attempts - recordedAttempts;
  if (attempts <= 0) return null;
  const finished = jobs.filter((job) => job.successfulRuns != null);
  const priced = finished.every((job) => job.cost != null);
  const fees = finished.reduce((total, job) => total + Number(job.cost ?? 0), 0);
  return {
    outcome,
    fees: priced ? fees : null,
    attempts,
    copies: Math.min(attempts, Math.max(0, outcome.copies - recordedCopies)),
    jobFees: priced ? String(Math.round((fees * attempts) / outcome.attempts)) : "",
  };
}

/** Recording an Invention ticket's outcome: the attempts done, how many
 * yielded a copy, the decryptor actually used and what the jobs cost. The
 * server works out what was consumed; this previews it, then records. */
export function InventionRecordingForm({
  ticket,
  jobs = [],
  onCancel,
  onRecorded,
}: {
  ticket: TicketSummary;
  jobs?: IndustryJob[];
  onCancel: () => void;
  onRecorded: () => void;
}) {
  const snapshot = ticket.inventionSnapshot ?? null;
  const remaining = ticket.recording?.remainingQuantity ?? ticket.quantity ?? 0;
  const suggestion = useMemo(() => fromJobs(ticket, jobs), [ticket, jobs]);
  const planned = choiceKey(snapshot?.decryptor?.typeId ?? null);

  const [attempts, setAttempts] = useState(String(suggestion?.attempts ?? remaining));
  const [succeeded, setSucceeded] = useState(suggestion ? String(suggestion.copies) : "");
  const [decryptor, setDecryptor] = useState(planned);
  const [fees, setFees] = useState(suggestion?.jobFees ?? "");
  const [feesResult, setFeesResult] = useState<MoneyInputResult>(() => parseMoneyInput(suggestion?.jobFees ?? "", { final: true }));
  const [other, setOther] = useState("");
  const [otherResult, setOtherResult] = useState<MoneyInputResult>(() => parseMoneyInput("", { final: true }));
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [shortages, setShortages] = useState<AvailabilityShortage[] | null>(null);
  const [preview, setPreview] = useState<InventionRecordingPreview | null>(null);
  const idempotencyKeyRef = useRef(newIdempotencyKey());
  const copiesErrorId = useId();

  // Every decryptor and the copy it yields, from a quote of the product:
  // copies don't depend on skills, so no character is needed.
  const productTypeId = snapshot?.productTypeId ?? null;
  const quote = useLoad(
    productTypeId === null ? null : (signal) => quoteInvention({ productTypeId }, signal),
    `invention-decryptors:${productTypeId}`,
  );
  const choices = useMemo<DecryptorChoice[]>(() => {
    const fromQuote = (quote.data?.quote?.options ?? []).map((option) => ({
      typeId: option.decryptor?.typeId ?? null,
      name: option.decryptor?.name ?? "No decryptor",
      copy: option.copy,
    }));
    if (fromQuote.length > 0) return fromQuote;
    // Until the quote answers: the planned option, and none.
    const plannedChoice: DecryptorChoice = {
      typeId: snapshot?.decryptor?.typeId ?? null,
      name: snapshot?.decryptor?.name ?? "No decryptor",
      copy: snapshot?.copy ?? null,
    };
    return plannedChoice.typeId === null
      ? [plannedChoice]
      : [{ typeId: null, name: "No decryptor", copy: null }, plannedChoice];
  }, [quote.data, snapshot]);
  const chosen = choices.find((choice) => choiceKey(choice.typeId) === decryptor) ?? null;
  const plannedName = snapshot?.decryptor?.name ?? "no decryptor";

  const attemptCount = wholeNumber(attempts);
  const copyCount = wholeNumber(succeeded);
  const tooMany = attemptCount !== null && copyCount !== null && copyCount > attemptCount;
  const countsValid = attemptCount !== null && attemptCount > 0 && copyCount !== null && !tooMany;
  const feesValid = feesResult.status === "empty" || feesResult.status === "valid";
  const otherValid = otherResult.status === "empty" || otherResult.status === "valid";
  const canPreview = countsValid && feesValid && otherValid && !busy && snapshot !== null;

  const consumed = [
    ...(snapshot?.materials ?? []).map((material) => ({
      key: `material:${material.typeId}`,
      name: material.typeName,
      quantity: material.quantityPerAttempt * (attemptCount ?? 0),
    })),
    ...(chosen && chosen.typeId !== null
      ? [{ key: `decryptor:${chosen.typeId}`, name: chosen.name, quantity: attemptCount ?? 0 }]
      : []),
  ];

  function body(): RecordInventionBody {
    const decryptorTypeId = chosen?.typeId ?? null;
    const otherCost = otherResult.status === "valid" ? (otherResult.canonical as string) : "";
    return {
      idempotencyKey: idempotencyKeyRef.current,
      attempts: attemptCount ?? 0,
      succeeded: copyCount ?? 0,
      ...(decryptorTypeId !== null ? { decryptorTypeId } : {}),
      jobFees: feesResult.status === "valid" ? (feesResult.canonical as string) : "0",
      ...(otherCost && Number(otherCost) !== 0 ? { otherCost } : {}),
      ...(note.trim() ? { note: note.trim() } : {}),
    };
  }

  function showFailure(requestError: unknown) {
    const shortage = insufficientAvailable(requestError);
    if (shortage) setShortages(shortage.shortages);
    else setError(apiMessage(requestError));
  }

  async function requestPreview() {
    if (!canPreview) return;
    setBusy(true);
    setError("");
    setShortages(null);
    try {
      setPreview(await previewTicketInvention(ticket.id, body()));
    } catch (requestError) {
      showFailure(requestError);
    } finally {
      setBusy(false);
    }
  }

  async function record() {
    setBusy(true);
    setError("");
    try {
      await recordTicketInvention(ticket.id, body());
      idempotencyKeyRef.current = newIdempotencyKey();
      onRecorded();
    } catch (requestError) {
      // Stock moved since the preview: back to the form to say so.
      if (insufficientAvailable(requestError)) setPreview(null);
      showFailure(requestError);
    } finally {
      setBusy(false);
    }
  }

  function applyJobs() {
    if (!suggestion) return;
    setAttempts(String(suggestion.attempts));
    setSucceeded(String(suggestion.copies));
    setFees(suggestion.jobFees);
    setFeesResult(parseMoneyInput(suggestion.jobFees, { final: true }));
  }

  if (preview) {
    return (
      <InventionPreviewStep
        busy={busy}
        copies={copyCount ?? 0}
        error={error}
        fees={feesResult.status === "valid" ? (feesResult.canonical as string) : "0"}
        onBack={() => {
          setPreview(null);
          setError("");
        }}
        onConfirm={() => void record()}
        other={otherResult.status === "valid" ? (otherResult.canonical as string) : ""}
        preview={preview}
      />
    );
  }

  return (
    <form
      aria-label="Record invention"
      className="iw-dialog-pane"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void requestPreview();
      }}
    >
      <div className="iw-dialog-body space-y-2 text-xs">
        {suggestion ? (
          <div className="flex items-start gap-2 rounded-[2px] border border-primary/40 bg-primary/10 px-2 py-1.5">
            <CircleHelp aria-hidden="true" className="mt-px h-3.5 w-3.5 shrink-0 text-primary" />
            <span className="min-w-0 flex-1">
              From {suggestion.outcome.jobs} finished {suggestion.outcome.jobs === 1 ? "job" : "jobs"}:{" "}
              {suggestion.outcome.attempts.toLocaleString()} attempts, {suggestion.outcome.copies.toLocaleString()} copies, fees{" "}
              {suggestion.fees !== null ? <IskCompact value={String(suggestion.fees)} /> : "unknown"}
            </span>
            <button className="shrink-0 font-semibold text-primary hover:underline" onClick={applyJobs} type="button">
              Use
            </button>
          </div>
        ) : null}

        <div className="grid grid-cols-2 gap-2">
          <div className="space-y-0.5">
            <label className="block font-medium text-muted">
              Attempts
              <input
                className="iw-input mt-0.5 font-mono"
                inputMode="numeric"
                min={1}
                onChange={(event) => setAttempts(event.target.value)}
                step={1}
                type="number"
                value={attempts}
              />
            </label>
            <span className="block text-[10px] text-muted">
              {Math.max(0, remaining - (attemptCount ?? 0)).toLocaleString()} left on this ticket
            </span>
          </div>
          <div className="space-y-0.5">
            <label className="block font-medium text-muted">
              Succeeded
              <input
                aria-describedby={tooMany ? copiesErrorId : undefined}
                aria-invalid={tooMany || undefined}
                className={`iw-input mt-0.5 font-mono ${tooMany ? "border-danger" : ""}`}
                inputMode="numeric"
                min={0}
                onChange={(event) => setSucceeded(event.target.value)}
                step={1}
                type="number"
                value={succeeded}
              />
            </label>
            {attemptCount && copyCount !== null && !tooMany ? (
              <span className="block font-mono text-[10px] tabular-nums text-muted">
                {formatSuccessRate(copyCount, attemptCount)}
              </span>
            ) : null}
          </div>
        </div>
        {tooMany ? (
          <p className="text-danger" id={copiesErrorId} role="alert">
            More copies than attempts.
          </p>
        ) : null}

        <div className="space-y-0.5">
          <label className="block font-medium text-muted">
            Decryptor used
            <select className="iw-input mt-0.5" onChange={(event) => setDecryptor(event.target.value)} value={decryptor}>
              {choices.map((choice) => (
                <option key={choiceKey(choice.typeId)} value={choiceKey(choice.typeId)}>
                  {choice.name}
                </option>
              ))}
            </select>
          </label>
          {decryptor !== planned ? <span className="block text-[10px] text-muted">Planned {plannedName}.</span> : null}
        </div>

        {chosen?.copy ? (
          <p className="flex items-center gap-2">
            <span className="text-muted">Copy</span>
            <span className="font-mono tabular-nums">{formatCopy(chosen.copy)}</span>
          </p>
        ) : null}

        <div className="rounded-[2px] border border-border">
          <p className="border-b border-border px-2 py-1 text-[10px] font-semibold uppercase tracking-wide text-muted">
            Consumed
          </p>
          <ul aria-label="Consumed" className="divide-y divide-border/70">
            {consumed.map((item) => (
              <li className="px-2 py-0.5 font-mono tabular-nums" key={item.key}>
                {item.quantity.toLocaleString()} × {item.name}
              </li>
            ))}
          </ul>
          <p className="border-t border-border px-2 py-1 text-[10px] text-muted">Taken from inventory at average cost.</p>
        </div>

        <div className="grid grid-cols-2 gap-2">
          <label className="block font-medium text-muted">
            Job fees (ISK)
            <MoneyInput
              aria-label="Job fees (ISK)"
              className="mt-0.5"
              onClear={() => setFees("")}
              onCommit={setFees}
              onValueChange={setFeesResult}
              value={fees}
            />
          </label>
          <label className="block font-medium text-muted">
            Other cost (ISK)
            <MoneyInput
              aria-label="Other cost (ISK)"
              className="mt-0.5"
              onClear={() => setOther("")}
              onCommit={setOther}
              onValueChange={setOtherResult}
              placeholder="Optional"
              value={other}
            />
          </label>
        </div>
        <p className="text-[10px] text-muted">Other cost: what inventory doesn't hold, e.g. the T1 copy runs.</p>

        <label className="block font-medium text-muted">
          Note <span className="font-normal">(optional)</span>
          <input className="iw-input mt-0.5" onChange={(event) => setNote(event.target.value)} value={note} />
        </label>

        {error ? <InlineAlert title="Recording did not finish">{error}</InlineAlert> : null}
        {shortages ? <Shortages shortages={shortages} /> : null}
      </div>

      <div className="iw-dialog-footer">
        <button className="iw-button-secondary" disabled={busy} onClick={onCancel} type="button">
          Cancel
        </button>
        <button className="iw-button-primary" disabled={!canPreview} type="submit">
          {busy ? "Previewing…" : "Preview"}
        </button>
      </div>
    </form>
  );
}

/** Inputs recording can't take: short in inventory, or held by other
 * Epics' reservations (an invention takes free stock only). */
function Shortages({ shortages }: { shortages: AvailabilityShortage[] }) {
  const short = shortages.filter((shortage) => shortage.holders.length === 0);
  const reserved = shortages.filter((shortage) => shortage.holders.length > 0);
  return (
    <>
      {short.length > 0 ? (
        <InlineAlert title="Not enough stock">
          {short.map((shortage) => (
            <span className="block" key={shortage.typeId}>
              Not enough in inventory: {shortage.typeName} (have {(shortage.own + shortage.free).toLocaleString()}, need{" "}
              {shortage.needed.toLocaleString()}).
            </span>
          ))}
        </InlineAlert>
      ) : null}
      {reserved.length > 0 ? (
        <InlineAlert title="Reserved stock" tone="warning">
          {reserved.map((shortage) => (
            <span className="block" key={shortage.typeId}>
              {shortage.typeName} is reserved by another Epic: {shortage.holders.map((holder) => holder.displayName).join(", ")}.
            </span>
          ))}
        </InlineAlert>
      ) : null}
    </>
  );
}

function costOut(line: InventionRecordingPreview["lines"][number]): string {
  return String(Number(line.current.totalHistoricalCost) - Number(line.resulting.totalHistoricalCost));
}

function InventionPreviewStep({
  preview,
  copies,
  fees,
  other,
  busy,
  error,
  onBack,
  onConfirm,
}: {
  preview: InventionRecordingPreview;
  copies: number;
  fees: string;
  other: string;
  busy: boolean;
  error: string;
  onBack: () => void;
  onConfirm: () => void;
}) {
  const consumed = preview.lines.reduce((total, line) => total + Number(costOut(line)), 0);
  return (
    <div className="iw-dialog-pane">
      <div className="iw-dialog-body space-y-2 text-xs">
        <div className="rounded-[2px] border border-border">
          <p className="border-b border-border px-2 py-1 text-[10px] font-semibold uppercase tracking-wide text-muted">
            Inventory changes
          </p>
          <table className="w-full table-fixed" data-private="">
            <thead className="text-muted">
              <tr className="border-b border-border text-left">
                <th className="w-[46%] px-2 py-1 font-medium" scope="col">Item</th>
                <th className="px-1 py-1 text-right font-medium" scope="col">On hand</th>
                <th className="px-1 py-1 text-right font-medium" scope="col">After</th>
                <th className="px-2 py-1 text-right font-medium" scope="col">Cost out</th>
              </tr>
            </thead>
            <tbody>
              {preview.lines.map((line) => (
                <tr className="border-b border-border/70 last:border-b-0" key={line.typeId}>
                  <th className="px-2 py-1 text-left font-normal" scope="row">{line.typeName}</th>
                  <td className="px-1 text-right font-mono tabular-nums text-muted">{line.current.quantity.toLocaleString()}</td>
                  <td className="px-1 text-right font-mono tabular-nums">{line.resulting.quantity.toLocaleString()}</td>
                  <td className="px-2 text-right"><IskCompact value={costOut(line)} /></td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <dl className="rounded-[2px] border border-border py-0.5">
          <CostLine label="Consumed inputs" value={String(consumed)} />
          <CostLine label="Job fees" value={fees} />
          <CostLine label="Other cost" value={other} />
          <div className="flex justify-between gap-2 border-t border-border px-2 py-1 font-semibold">
            <dt>Batch cost</dt>
            <dd><IskCompact value={preview.totalCost} /></dd>
          </div>
        </dl>
        {copies > 0 && preview.costPerCopy ? (
          <div className="space-y-1 rounded-[2px] border border-positive/50 bg-positive/10 px-2 py-1.5">
            <p className="font-semibold text-positive">
              {copies.toLocaleString()} {copies === 1 ? "copy" : "copies"} · <IskCompact value={preview.costPerCopy} /> each
            </p>
            <p className="font-mono tabular-nums">{formatCopy(preview.copy)}</p>
            <p className="text-muted">The cost appears in Blueprints once the copies are synced.</p>
          </div>
        ) : (
          <InlineAlert title="No copies" tone="warning">
            <IskCompact value={preview.writtenOffCost} /> will be written off.
          </InlineAlert>
        )}
        {error ? <InlineAlert title="Recording did not finish">{error}</InlineAlert> : null}
      </div>
      <div className="iw-dialog-footer">
        <button className="iw-button-secondary" disabled={busy} onClick={onBack} type="button">
          Back
        </button>
        <button className="iw-button-primary" disabled={busy} onClick={onConfirm} type="button">
          {busy ? "Recording…" : copies > 0 ? "Record invention" : "Record and write off"}
        </button>
      </div>
    </div>
  );
}

function CostLine({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between gap-2 px-2 py-0.5">
      <dt className="text-muted">{label}</dt>
      <dd>{value && Number(value) !== 0 ? <IskCompact value={value} /> : <span className="text-muted">—</span>}</dd>
    </div>
  );
}
