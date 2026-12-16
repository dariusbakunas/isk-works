import { useEffect, useState } from "react";

import {
  archiveOrder,
  bulkCreateTickets,
  completeOrder,
  createTicketForRequirement,
  deleteOrder,
  getOrder,
  reserveOrderInventory,
  restoreOrder,
  startOrder,
  type OrderDetail,
  type OrderSummary,
  type ReserveInventoryResult,
  type TicketSummary,
} from "../../api/industry";
import { Badge, ButtonLink, InlineAlert, ProgressBar } from "../../components/primitives";
import { MoneyAmount } from "../../components/money";
import { PlannerInspectorShell } from "../../components/planner-inspector-shell";
import { apiMessage } from "../../api/api-error";
import { formatDate } from "../../lib/formatting";
import { useAsyncAction } from "../../hooks/use-async-action";
import { useStableCallback } from "../../hooks/use-stable-callback";
import {
  orderStatusMeta,
  orderTicketKindMeta,
  orderTicketStatusMeta,
  requirementKindMeta,
} from "./order-meta";
import { ticketEpicIds } from "./board-filters";
import { RemoveEpicDialog, type RemoveEpicChoice } from "./remove-epic-dialog";
import { recordingStateMeta } from "./recording/recording-meta";

function SectionHeading({ children }: { children: React.ReactNode }) {
  return <h3 className="text-[10px] font-semibold uppercase tracking-wide text-muted">{children}</h3>;
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex justify-between gap-2">
      <dt className="text-muted">{label}</dt>
      <dd className="min-w-0 flex-1 truncate text-right text-foreground">{children}</dd>
    </div>
  );
}

// A ticket linked to this Epic, resolved against Board's already-loaded
// TicketSummary list -- a compact row, not a reproduction of OrderTicketCard.
// Clicking pushes the Ticket Inspector on top of this one (see board-page's
// tiny in-rail navigation stack); it never navigates.
function LinkedTicketRow({ onOpen, ticket }: { onOpen: (ticketId: string) => void; ticket: TicketSummary }) {
  const kindMeta = orderTicketKindMeta[ticket.kind];
  const statusMeta = orderTicketStatusMeta[ticket.status];
  const recording = ticket.recording ? recordingStateMeta[ticket.recording.state] : null;
  return (
    <button
      className="flex w-full items-center gap-1.5 rounded-[2px] border border-border bg-panel px-2 py-1.5 text-left text-[11px] hover:border-primary/60"
      onClick={() => onOpen(ticket.id)}
      type="button"
    >
      <span className="font-mono text-[10px] text-muted">{ticket.displayId}</span>
      <span className="min-w-0 flex-1 truncate text-foreground">{ticket.capturedName}</span>
      {recording ? (
        <span aria-hidden="true" title={recording.label}>
          {recording.glyph}
        </span>
      ) : null}
      <Badge square tone={kindMeta.tone}>
        {kindMeta.label}
      </Badge>
      <Badge square tone={statusMeta.tone}>
        {statusMeta.label}
      </Badge>
    </button>
  );
}

// The Board's right-rail inspector for an Epic (backend: Order) -- the
// organizational objective, never the execution engine. Deliberately shows
// no reserved-inventory/allocation/consumption fields (the Order lifecycle
// is inventory-neutral; that accounting lives entirely on Tickets now) and
// never infers this Epic's own lifecycle from its Tickets' progress or vice
// versa -- the two are independent by design.
export function EpicInspector({
  order,
  tickets,
  onClose,
  onChanged,
  onCreateTicket,
  onOpenTicket,
}: {
  order: OrderSummary;
  /** Board's already-loaded ticket list -- linked tickets are resolved
   * against this, never refetched/reconstructed here. */
  tickets: TicketSummary[];
  onClose: () => void;
  onChanged?: () => void;
  /** Opens the canonical Ticket editor prefilled with this Epic -- still
   * editable/removable there, never a second Epic-specific creation form. */
  onCreateTicket?: () => void;
  onOpenTicket: (ticketId: string) => void;
}) {
  // One additional fetch when the inspector opens, for the requirement/
  // linked-ticket detail the Board's lightweight OrderSummary doesn't carry
  // -- mirrors OrderAcquisitionRunDrawer's own detail-fetch pattern. Falls
  // back to the summary already in hand if it fails, so the header/
  // lifecycle controls still work.
  const [detail, setDetail] = useState<OrderDetail | null>(null);
  const [detailError, setDetailError] = useState("");
  const { busy, error, run } = useAsyncAction();
  const [rowBusyId, setRowBusyId] = useState<string | null>(null);
  const [rowError, setRowError] = useState("");
  const [confirmRemove, setConfirmRemove] = useState(false);
  const [reserveResult, setReserveResult] = useState<ReserveInventoryResult | null>(null);

  const loadDetail = useStableCallback(() => {
    setDetailError("");
    getOrder(order.id)
      .then(setDetail)
      .catch((requestError) => setDetailError(apiMessage(requestError)));
  });

  // Refetch when a different Epic is inspected.
  useEffect(() => {
    setDetail(null);
    loadDetail();
  }, [order.id, loadDetail]);

  const statusMeta = orderStatusMeta[order.status];

  // Explicit organizational membership -- `ticket.orderId` is now the
  // authoritative answer to "which tickets does this Epic contain?",
  // including the root Manufacturing/Reaction ticket (it carries
  // `orderId` too, set at creation time). Deliberately NOT resolved via
  // requirement fulfillments or `sourceBuildId` equality anymore: a
  // shared `sourceBuildId` is Build *context*, and a fulfillment link
  // can point at a ticket that belongs to a different Epic entirely (see
  // `link_ticket_to_requirement`) -- neither is Epic membership. A combined
  // ticket has no `orderId`: it belongs to every Epic whose step it does.
  const linkedTickets = tickets.filter((ticket) => ticketEpicIds(ticket).includes(order.id));

  const ticketTotal = linkedTickets.length;
  const ticketComplete = linkedTickets.filter((ticket) => ticket.status === "complete").length;
  const kindBreakdown = { acquisition: 0, manufacturing: 0, reaction: 0, generic: 0, invention: 0 };
  for (const ticket of linkedTickets) kindBreakdown[ticket.kind] += 1;
  const recordedCount = linkedTickets.filter((ticket) => ticket.recording?.state === "recorded").length;

  const needsActionItems = needsActionRows(detail?.requirements ?? []);
  const needsActionRequirementIds = needsActionItems.flatMap((row) => row.requirementIds);
  const unblockedItems = needsActionItems.filter((row) => row.waitsOn.length === 0);
  const blockedCount = needsActionItems.length - unblockedItems.length;

  async function reserveInventory() {
    setReserveResult(null);
    await run(async () => {
      setReserveResult(await reserveOrderInventory(order.id));
      loadDetail();
      onChanged?.();
    });
  }

  async function start() {
    await run(async () => {
      const updated = await startOrder(order.id);
      setDetail(updated);
      onChanged?.();
    });
  }

  async function complete() {
    await run(async () => {
      const updated = await completeOrder(order.id);
      setDetail(updated);
      onChanged?.();
    });
  }

  async function archive() {
    await run(async () => {
      const updated = await archiveOrder(order.id);
      setDetail(updated);
      onChanged?.();
    });
  }

  async function restore() {
    await run(async () => {
      const updated = await restoreOrder(order.id);
      setDetail(updated);
      onChanged?.();
    });
  }

  async function remove(choice: RemoveEpicChoice) {
    setConfirmRemove(false);
    if (choice === "archive") {
      await archive();
      return;
    }
    await run(async () => {
      await deleteOrder(order.id);
      onChanged?.();
      onClose();
    });
  }

  async function createRowTickets(row: NeedsActionRow) {
    setRowError("");
    setRowBusyId(row.key);
    try {
      if (row.requirementIds.length === 1) {
        await createTicketForRequirement(order.id, row.requirementIds[0]);
      } else {
        await bulkCreateTickets(order.id, row.requirementIds);
      }
      loadDetail();
      onChanged?.();
    } catch (requestError) {
      setRowError(apiMessage(requestError));
    } finally {
      setRowBusyId(null);
    }
  }

  async function createAllTickets(busyId: string, requirementIds: string[]) {
    setRowError("");
    setRowBusyId(busyId);
    try {
      await bulkCreateTickets(order.id, requirementIds);
      loadDetail();
      onChanged?.();
    } catch (requestError) {
      setRowError(apiMessage(requestError));
    } finally {
      setRowBusyId(null);
    }
  }

  return (
    <PlannerInspectorShell
      closeLabel="Close Epic inspector"
      eyebrow="Epic"
      onClose={onClose}
      open
      title={order.displayName}
      width="wide"
    >
      <div className="flex-1 space-y-4 px-4 py-3">
        <div className="flex items-center gap-2">
          <Badge square tone={statusMeta.tone}>
            {statusMeta.label}
          </Badge>
          {order.archivedAt ? (
            <Badge square tone="muted">
              Archived
            </Badge>
          ) : null}
        </div>

        {error ? <InlineAlert title="Action did not finish">{error}</InlineAlert> : null}
        {rowError ? <InlineAlert title="Action did not finish">{rowError}</InlineAlert> : null}
        {detailError ? <InlineAlert title="Some details did not load">{detailError}</InlineAlert> : null}

        <dl className="space-y-1 text-xs">
          <SectionHeading>Details</SectionHeading>
          <Row label="Runs">{order.runs.toLocaleString()}</Row>
          <Row label="Source Build revision">{order.sourceBuildRevision}</Row>
          <Row label="Created">{formatDate(order.createdAt)}</Row>
          {order.startedAt ? <Row label="Started">{formatDate(order.startedAt)}</Row> : null}
          {order.completedAt ? <Row label="Completed">{formatDate(order.completedAt)}</Row> : null}
          {order.canceledAt ? <Row label="Canceled">{formatDate(order.canceledAt)}</Row> : null}
          {order.estimatedMaterialCost ? (
            <Row label="Estimated material cost">
              <MoneyAmount value={order.estimatedMaterialCost} />
            </Row>
          ) : null}
        </dl>

        {detail?.inventory && detail.inventory.itemsPlanned > 0 ? (
          <InventorySection
            busy={busy}
            canReserve={!order.canceledAt && !order.archivedAt && !order.completedAt}
            onReserve={() => void reserveInventory()}
            result={reserveResult}
            summary={detail.inventory}
            typeName={(typeId: number) =>
              detail.requirements.find((requirement) => requirement.typeId === typeId)?.capturedName
              ?? `Type ${typeId}`}
          />
        ) : null}

        <div className="space-y-1.5">
          <SectionHeading>Progress</SectionHeading>
          {ticketTotal > 0 ? (
            <>
              <p className="text-xs text-foreground">
                {ticketComplete}/{ticketTotal} tickets complete
              </p>
              <ProgressBar percent={(ticketComplete / ticketTotal) * 100} tone="positive" />
              <p className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-muted">
                {kindBreakdown.acquisition > 0 ? <span>{kindBreakdown.acquisition} acquisition</span> : null}
                {kindBreakdown.manufacturing > 0 ? <span>{kindBreakdown.manufacturing} manufacturing</span> : null}
                {kindBreakdown.reaction > 0 ? <span>{kindBreakdown.reaction} reaction</span> : null}
                {kindBreakdown.generic > 0 ? <span>{kindBreakdown.generic} generic</span> : null}
              </p>
              <p className="text-[10px] text-muted">
                {recordedCount}/{ticketTotal} recorded
              </p>
            </>
          ) : (
            <p className="text-xs text-muted">No tickets yet.</p>
          )}
        </div>

        {order.sourceBuildId ? (
          <div className="space-y-1.5">
            <SectionHeading>Linked Build</SectionHeading>
            {/* A version-3 Epic opens straight into its own Plan view; the
                Build page falls back to free stock if it has since closed. */}
            <ButtonLink
              to={(order.planningSnapshotVersion ?? 1) >= 3
                ? `/builds/${order.sourceBuildId}?view=plan&epic=${order.id}`
                : `/builds/${order.sourceBuildId}`}
            >
              Open build
            </ButtonLink>
          </div>
        ) : null}

        <div className="space-y-1.5">
          <div className="flex items-center justify-between gap-2">
            <SectionHeading>Tickets</SectionHeading>
            {onCreateTicket ? (
              <button
                className="text-[10px] font-semibold uppercase text-primary hover:underline"
                onClick={onCreateTicket}
                type="button"
              >
                + Create ticket
              </button>
            ) : null}
          </div>
          {linkedTickets.length > 0 ? (
            <div className="space-y-1">
              {linkedTickets.map((ticket) => (
                <LinkedTicketRow key={ticket.id} onOpen={onOpenTicket} ticket={ticket} />
              ))}
            </div>
          ) : null}
        </div>

        {needsActionItems.length > 0 ? (
          <div className="space-y-1.5">
            <SectionHeading>Needs Action</SectionHeading>
            {blockedCount > 0 ? (
              <p className="text-[10px] text-muted">
                {unblockedItems.length} can start now · {blockedCount} blocked
              </p>
            ) : null}
            {needsActionItems.length > 1 ? (
              <button
                className="iw-button-secondary w-full"
                disabled={rowBusyId !== null}
                onClick={() => void createAllTickets("__bulk__", needsActionRequirementIds)}
                type="button"
              >
                {rowBusyId === "__bulk__" ? "Creating…" : `Create ${needsActionItems.length} tickets`}
              </button>
            ) : null}
            {blockedCount > 0 && unblockedItems.length > 0 ? (
              <button
                className="iw-button-secondary w-full"
                disabled={rowBusyId !== null}
                onClick={() =>
                  void createAllTickets("__unblocked__", unblockedItems.flatMap((row) => row.requirementIds))}
                title="Create tickets only for work whose inputs are already covered"
                type="button"
              >
                {rowBusyId === "__unblocked__" ? "Creating…" : `Create ${unblockedItems.length} unblocked`}
              </button>
            ) : null}
            <div className="space-y-1">
              {needsActionItems.map((row) => {
                const kindMeta = requirementKindMeta[row.kind];
                return (
                  <div
                    className="flex items-center gap-1.5 rounded-[2px] border border-border bg-panel px-2 py-1.5 text-[11px]"
                    data-needs-action-row=""
                    key={row.key}
                  >
                    <Badge square tone={kindMeta.tone}>
                      {kindMeta.label}
                    </Badge>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-foreground">{row.name}</span>
                      {row.waitsOn.length > 0 ? (
                        <span className="block truncate text-[10px] text-muted" title={row.waitsOn.join(", ")}>
                          Waits on {row.waitsOn.join(", ")}
                        </span>
                      ) : null}
                    </span>
                    {row.waitsOn.length > 0 ? (
                      <Badge square tone="warning">
                        Blocked
                      </Badge>
                    ) : null}
                    <button
                      className="iw-button-secondary shrink-0 px-1.5 py-0.5 text-[10px]"
                      disabled={rowBusyId !== null}
                      onClick={() => void createRowTickets(row)}
                      type="button"
                    >
                      {rowBusyId === row.key ? "Creating…" : "Create ticket"}
                    </button>
                  </div>
                );
              })}
            </div>
          </div>
        ) : null}

        <div className="flex flex-wrap justify-end gap-2 border-t border-border pt-3">
          {order.status === "ready" ? (
            <button className="iw-button-primary" disabled={busy} onClick={() => void start()} type="button">
              Start Epic
            </button>
          ) : null}
          {order.status === "inProgress" ? (
            <button className="iw-button-primary" disabled={busy} onClick={() => void complete()} type="button">
              Mark Epic complete
            </button>
          ) : null}
          {order.archivedAt ? (
            <button className="iw-button-secondary" disabled={busy} onClick={() => void restore()} type="button">
              Restore Epic
            </button>
          ) : null}
          <button
            className="iw-button-secondary"
            disabled={busy}
            onClick={() => setConfirmRemove(true)}
            type="button"
          >
            Remove Epic
          </button>
        </div>
      </div>

      <RemoveEpicDialog
        canArchive={!order.archivedAt}
        onCancel={() => setConfirmRemove(false)}
        onConfirm={(choice) => void remove(choice)}
        open={confirmRemove}
      />
    </PlannerInspectorShell>
  );
}

interface NeedsActionRow {
  key: string;
  kind: OrderDetail["requirements"][number]["kind"];
  name: string;
  /** The requirements its one ticket will serve. */
  requirementIds: string[];
  /** For a production step: its own inputs not yet covered (by stock or a
   * complete ticket), so its ticket would start blocked. Empty for a
   * purchase, which never has prerequisites. */
  waitsOn: string[];
}

/** Requirements still needing a ticket, one row per item -- as the Plan
 * view lists them -- and one ticket per row. A bought item used by several
 * consumers is several requirements sharing one purchase ticket (the bulk
 * endpoint makes one per type); a produced item is several requirements
 * but one production step (`childOccurrenceKey`), whose one ticket serves
 * them all. */
function needsActionRows(requirements: OrderDetail["requirements"]): NeedsActionRow[] {
  const rows = new Map<string, NeedsActionRow>();
  for (const requirement of requirements) {
    if (requirement.state !== "needsAction") continue;
    const step = requirement.kind === "buy" ? null : requirement.childOccurrenceKey;
    const key = step ? `step:${step}` : requirement.kind === "buy" ? `buy:${requirement.typeId}` : requirement.id;
    const row = rows.get(key);
    if (!row) {
      rows.set(key, {
        key,
        kind: requirement.kind,
        name: requirement.capturedName,
        requirementIds: [requirement.id],
        waitsOn: step ? unmetInputs(requirements, step) : [],
      });
    } else if (!step) {
      row.requirementIds.push(requirement.id);
    }
  }
  return [...rows.values()];
}

/** The names of a step's own inputs (requirements of that operation) not
 * yet covered by stock or completed work -- the same rule the server's
 * ticket blockers use, so a ticket created now would start blocked on
 * exactly these. */
function unmetInputs(requirements: OrderDetail["requirements"], step: string): string[] {
  const names = requirements
    .filter((requirement) => requirement.operationOccurrenceKey === step)
    .filter((requirement) => requirement.state !== "satisfied" && requirement.state !== "inventorySatisfied")
    .map((requirement) => requirement.capturedName);
  return [...new Set(names)];
}

/** How many of the items the Epic planned to take from stock it holds
 * (counted per item -- units of different items don't add up), and the
 * explicit "Reserve inventory" (e.g. after restoring an archived Epic,
 * whose reservations were released). */
function InventorySection({
  summary,
  canReserve,
  busy,
  result,
  onReserve,
  typeName,
}: {
  summary: { itemsPlanned: number; itemsHeld: number };
  typeName: (typeId: number) => string;
  canReserve: boolean;
  busy: boolean;
  result: ReserveInventoryResult | null;
  onReserve: () => void;
}) {
  const missing = summary.itemsPlanned - summary.itemsHeld;
  return (
    <div className="space-y-1.5">
      <SectionHeading>Inventory</SectionHeading>
      <p className="text-xs text-foreground">
        Stock reserved for {summary.itemsHeld.toLocaleString()} of {summary.itemsPlanned.toLocaleString()}{" "}
        item{summary.itemsPlanned === 1 ? "" : "s"} planned from stock
      </p>
      <ProgressBar
        percent={(summary.itemsHeld / summary.itemsPlanned) * 100}
        tone={missing === 0 ? "positive" : "warning"}
      />
      {canReserve && missing > 0 ? (
        <button className="iw-button-secondary" disabled={busy} onClick={onReserve} type="button">
          Reserve inventory
        </button>
      ) : null}
      {result && result.shortfalls.length > 0 ? (
        <InlineAlert title="Not enough free stock" tone="warning">
          {result.shortfalls
            .map((shortfall) =>
              `${typeName(shortfall.typeId)}: ${(shortfall.wanted - shortfall.free).toLocaleString()} short`)
            .join(" · ")}
        </InlineAlert>
      ) : null}
    </div>
  );
}
