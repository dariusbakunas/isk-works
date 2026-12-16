import { AlertTriangle, Lock, RefreshCw, Search, X } from "lucide-react";
import { useMemo } from "react";
import { Link, useSearchParams } from "react-router";

import { beginAuthorization } from "../../api/esi";
import type { ContractCharacter, ContractRow, ContractsOverview, ContractSection } from "../../api/contracts";
import { formatIskCompact, formatIskSummary } from "../../components/money";
import { OperationalTable, OperationalTableGroup, OperationalTableRow, type OperationalColumn } from "../../components/operational-table";
import { Badge, EmptyState, InlineAlert, PageHeader, Panel } from "../../components/primitives";
import { CharacterName } from "../../observability/private";
import { CharacterCell, ContractCell, CounterpartyCell, MarginCell, PriceCell, RouteCell, StatusCell, TimeCell, ValueCell } from "./contract-cells";
import { ContractInspector } from "./contract-inspector";
import {
  duration,
  involvesCharacter,
  matchesStatus,
  matchesTile,
  monthKey,
  monthLabel,
  needsAttention,
  rowCharacter,
  searchMatches,
  SECTION_ORDER,
  sectionLabel,
  tileLabel,
  type ContractTile,
  type StatusFilter,
  type TypeFilter,
} from "./contracts-format";
import { useContractDetail, useContracts, useNow } from "./use-contracts";

function columns(history: boolean): OperationalColumn[] {
  return [
    { key: "character", label: "Character", width: "8.5rem", hideBelow: "desktop" },
    { key: "contract", label: "Contract", width: "minmax(12rem, 1fr)", sticky: true },
    { key: "status", label: "Status", width: "6.5rem" },
    { key: "price", label: "Price / Reward", width: "7rem", align: "right", numeric: true },
    { key: "value", label: "Value", width: "6.5rem", align: "right", numeric: true, hideBelow: "desktop" },
    { key: "margin", label: "Margin / Collateral", width: "7.5rem", align: "right", numeric: true },
    { key: "route", label: "Location / Route", width: "minmax(9rem, 0.8fr)", hideBelow: "tablet" },
    { key: "counterparty", label: "Counterparty", width: "9rem", hideBelow: "desktop" },
    { key: "time", label: history ? "Ended" : "Expires / Deadline", width: "6rem", align: "right" },
  ];
}

const TILES: ContractTile[] = ["sale", "collect", "assigned", "hauling"];
const TYPES: { value: TypeFilter; label: string }[] = [
  { value: "all", label: "All" },
  { value: "item_exchange", label: "Item exchange" },
  { value: "auction", label: "Auction" },
  { value: "courier", label: "Courier" },
];

interface Group {
  key: string;
  label: string;
  rows: ContractRow[];
  summary: string | null;
  summaryTitle?: string;
  collapsed: boolean;
}

function PageSkeleton() {
  const block = "animate-pulse rounded-[2px] bg-panel-strong";
  return (
    <div aria-busy="true" aria-label="Loading contracts" className="space-y-3" role="status">
      <div className="grid grid-cols-2 gap-2 lg:grid-cols-4">
        {Array.from({ length: 4 }, (_, index) => <div className={`${block} h-16`} key={index} />)}
      </div>
      <div className="space-y-1">
        {Array.from({ length: 8 }, (_, index) => <div className={`${block} h-9 w-full`} key={index} />)}
      </div>
    </div>
  );
}

async function reauthorize() {
  const started = await beginAuthorization();
  if (!started.fixtureMode) window.location.assign(started.authorizationUrl);
}

function namesList(characters: ContractCharacter[]) {
  return characters.map((character, index) => (
    <span key={character.connectionId}>
      {index > 0 ? (index === characters.length - 1 ? " and " : ", ") : ""}
      <CharacterName className="font-semibold" name={character.characterName} />
    </span>
  ));
}

function ago(iso: string | null, nowMs: number): string {
  if (!iso) return "never";
  return nowMs - Date.parse(iso) < 60_000 ? "just now" : `${duration(iso, nowMs)} ago`;
}

function Tile({
  tile,
  active,
  value,
  detail,
  tone,
  onToggle,
}: {
  tile: ContractTile;
  active: boolean;
  value: string;
  detail: string;
  tone: string;
  onToggle: () => void;
}) {
  return (
    <button
      aria-pressed={active}
      className={`iw-panel min-w-0 px-3 py-2 text-left ${active ? "border-primary/60 bg-primary/10" : "hover:bg-panel-strong"}`}
      data-testid="contract-tile"
      onClick={onToggle}
      type="button"
    >
      <span className="block text-[0.625rem] font-semibold uppercase tracking-wider text-muted">{tileLabel(tile)}</span>
      <span className={`mt-0.5 block whitespace-nowrap font-mono text-lg font-bold tabular-nums ${tone}`}>{value}</span>
      <span className="mt-0.5 block text-[0.625rem] text-muted">{detail}</span>
    </button>
  );
}

/** A section's total from the server, while no filter narrowed it. */
function sectionSummary(data: ContractsOverview, section: ContractSection, shown: number): { text: string; title: string } | null {
  const total = data.sections.find((entry) => entry.section === section);
  if (!total || total.count !== shown) return null;
  if (section === "hauling") return { text: `${formatIskCompact(total.total)} collateral`, title: formatIskSummary(total.total) };
  const expired = Number(total.expired) > 0 ? ` · ${formatIskCompact(total.expired)} expired` : "";
  return { text: `${formatIskCompact(total.total)}${expired}`, title: formatIskSummary(total.total) };
}

// Contracts: every contract the workspace's characters issued, accepted or
// were assigned, valued at the workspace's market, with what each sale
// earns over cost and what each haul pays.
export function ContractsPage() {
  const { data, loading, errorMessage, retry, refresh, syncing, refreshing, lastRefresh, refreshError } = useContracts();
  const nowMs = useNow();
  const [params, setParams] = useSearchParams();
  const typeFilter = (TYPES.some((option) => option.value === params.get("type")) ? params.get("type") : "all") as TypeFilter;
  const status = (["history", "all"].includes(params.get("status") ?? "") ? params.get("status") : "active") as StatusFilter;
  const tile = (TILES.includes(params.get("tile") as ContractTile) ? params.get("tile") : null) as ContractTile | null;
  const attention = params.get("attention") === "1";
  const character = params.get("character") ?? "";
  const query = params.get("q") ?? "";
  const selectedId = params.has("contract") ? Number(params.get("contract")) : null;
  const detail = useContractDetail(selectedId);

  function update(change: (next: URLSearchParams) => void) {
    const next = new URLSearchParams(params);
    change(next);
    setParams(next, { replace: true });
  }
  function clearFilters() {
    update((next) => {
      for (const key of ["type", "status", "tile", "attention", "character", "q"]) next.delete(key);
    });
  }

  const visible = useMemo(
    () =>
      (data?.rows ?? []).filter(
        (row) =>
          (typeFilter === "all" || row.contractType === typeFilter) &&
          matchesStatus(row, status) &&
          matchesTile(row, tile) &&
          (!attention || needsAttention(row)) &&
          (!character || involvesCharacter(row, character)) &&
          searchMatches(row, query),
      ),
    [data, typeFilter, status, tile, attention, character, query],
  );

  const groups = useMemo<Group[]>(() => {
    if (!data) return [];
    const active: Group[] = SECTION_ORDER.flatMap((section) => {
      const rows = visible.filter((row) => row.section === section);
      if (rows.length === 0) return [];
      const summary = sectionSummary(data, section, rows.length);
      return [{ key: section, label: sectionLabel(section), rows, summary: summary?.text ?? null, summaryTitle: summary?.title, collapsed: section === "betweenMyCharacters" }];
    });
    const history = visible.filter((row) => row.section === "history");
    const months = new Map<string, Group>();
    for (const row of history) {
      const when = row.endedAt ? monthKey(row.endedAt) : null;
      const key = when ? `${when.year}-${String(when.month).padStart(2, "0")}` : "undated";
      let group = months.get(key);
      if (!group) {
        const total = when ? data.historyMonths.find((month) => month.year === when.year && month.month === when.month) : undefined;
        group = { key, label: when ? monthLabel(when.year, when.month) : "Undated", rows: [], summary: null, collapsed: false };
        if (total) {
          group.summary = `${formatIskCompact(total.finishedTotal)} finished`;
          group.summaryTitle = `${formatIskSummary(total.finishedTotal)} from finished contracts · ${total.count} total`;
        }
        months.set(key, group);
      }
      group.rows.push(row);
    }
    const historyGroups = [...months.values()].sort((a, b) => (a.key === "undated" ? 1 : b.key === "undated" ? -1 : b.key.localeCompare(a.key)));
    for (const group of historyGroups) {
      const total = data.historyMonths.find((month) => `${month.year}-${String(month.month).padStart(2, "0")}` === group.key);
      if (total && total.count !== group.rows.length) group.summary = null;
    }
    return [...active, ...historyGroups];
  }, [data, visible]);

  const selected = useMemo(() => data?.rows.find((row) => row.contractId === selectedId) ?? null, [data, selectedId]);

  const header = (
    <PageHeader eyebrow="Trade" title="Contracts">
      Your characters' contracts: what's for sale and what it earns over cost, what waits for you, and what you're hauling.
    </PageHeader>
  );
  const tabs = (
    <div aria-label="Contracts views" className="mb-3 flex items-stretch gap-2 border-b border-border" role="tablist">
      <button aria-selected="true" className="border-b-2 border-primary px-2 py-1.5 text-sm font-semibold text-foreground" role="tab" type="button">
        My contracts
      </button>
      <button aria-disabled="true" aria-selected="false" className="flex items-center gap-1.5 px-2 py-1.5 text-sm text-muted" disabled role="tab" type="button">
        Search <Badge square tone="muted">SOON</Badge>
      </button>
    </div>
  );

  if (loading && !data) return <>{header}{tabs}<PageSkeleton /></>;
  if (errorMessage && !data) {
    return (
      <>
        {header}
        {tabs}
        <InlineAlert title="Contracts unavailable">
          {errorMessage} <button className="underline" onClick={retry} type="button">Retry</button>
        </InlineAlert>
      </>
    );
  }
  if (!data) return null;

  const { characters, summary } = data;
  if (characters.length === 0) {
    return (
      <>
        {header}
        {tabs}
        <Panel>
          <EmptyState action={<Link className="iw-button-primary" to="/characters">Connect a character</Link>} title="No characters connected">
            Connect an EVE character with the contracts permission to see its contracts here.
          </EmptyState>
        </Panel>
      </>
    );
  }

  const missingScope = characters.filter((entry) => entry.contractsScopeMissing);
  const scopeButton = (
    <button className="iw-button-secondary inline-flex shrink-0 items-center gap-1" onClick={() => void reauthorize()} type="button">
      <Lock aria-hidden="true" className="h-3.5 w-3.5" /> Refresh permissions
    </button>
  );
  if (missingScope.length === characters.length) {
    return (
      <>
        {header}
        {tabs}
        <Panel>
          <EmptyState action={scopeButton} title={characters.length === 1 ? `${characters[0].characterName} hasn't granted contract access` : "No character has granted contract access"}>
            ISK Works needs the <code className="break-all">esi-contracts.read_character_contracts.v1</code> scope to read contracts. Re-authorize to grant it.
          </EmptyState>
        </Panel>
      </>
    );
  }

  const syncFailed = characters.filter((entry) => !entry.contractsScopeMissing && entry.contractsSyncError);
  const syncedAt =
    characters
      .filter((entry) => !entry.contractsScopeMissing)
      .map((entry) => entry.contractsSyncedAt)
      .filter((value): value is string => value !== null)
      .sort()[0] ?? null;
  const filtered = typeFilter !== "all" || tile !== null || attention || character !== "" || query !== "";
  const nothingDue = lastRefresh !== null && lastRefresh.length > 0 && lastRefresh.every((outcome) => outcome.outcome === "skipped");
  const refreshFailed = lastRefresh?.filter((outcome) => outcome.outcome === "failed") ?? [];

  const tileValues: Record<ContractTile, { value: string; detail: string; tone: string; title?: string }> = {
    sale: {
      value: formatIskCompact(summary.listedValue),
      detail: `${summary.listedCount} ${summary.listedCount === 1 ? "contract" : "contracts"}`,
      tone: "text-foreground",
    },
    collect: {
      value: String(summary.expiredCount),
      detail: `${formatIskCompact(summary.expiredItemValue)} in items`,
      tone: summary.expiredCount ? "text-warning" : "text-muted",
    },
    assigned: {
      value: String(summary.assignedToMe),
      detail: summary.assignedToMe ? "waiting for you" : "nothing waiting",
      tone: summary.assignedToMe ? "text-primary" : "text-muted",
    },
    hauling: {
      value: String(summary.haulingCount),
      detail: `${summary.nextDeadline ? `next deadline ${duration(summary.nextDeadline, nowMs)}` : "no upcoming deadlines"} · ${formatIskCompact(summary.collateralAtRisk)} at risk`,
      tone: summary.overdueCount ? "text-danger" : "text-foreground",
    },
  };
  const segment = (active: boolean) =>
    `border px-2 py-1 text-xs first:rounded-l-[2px] last:rounded-r-[2px] ${active ? "border-primary/60 bg-primary/10 text-foreground" : "border-border text-muted hover:text-foreground"}`;

  return (
    <>
      {header}
      {tabs}
      <div className="space-y-3">
        <div className="flex items-center justify-end gap-2 text-xs text-muted">
          <span aria-live="polite">
            {syncing ? "Syncing contracts…" : nothingDue ? "Nothing was due: contracts sync at most every 15 minutes." : `Synced ${ago(syncedAt, nowMs)}`}
          </span>
          <button aria-label="Refresh contracts" className="iw-button-secondary inline-flex items-center gap-1" disabled={syncing} onClick={() => void refresh()} type="button">
            <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${syncing || refreshing ? "animate-spin" : ""}`} />
            Refresh
          </button>
        </div>

        {missingScope.length > 0 ? (
          <div className="flex flex-col gap-2 rounded-md border border-warning/60 bg-warning/10 px-3 py-2 text-sm sm:flex-row sm:items-center sm:justify-between" role="status">
            <span className="flex items-start gap-2 text-warning">
              <AlertTriangle aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
              <span>
                <span className="block font-semibold">
                  {missingScope.length} character{missingScope.length === 1 ? " hasn't" : "s haven't"} granted contract access
                </span>
                <span className="text-xs">
                  {namesList(missingScope)} {missingScope.length === 1 ? "is" : "are"} missing the{" "}
                  <code className="break-all">esi-contracts.read_character_contracts.v1</code> scope. Their contracts won't appear until you re-authorize.
                </span>
              </span>
            </span>
            {scopeButton}
          </div>
        ) : null}
        {syncFailed.length > 0 ? (
          <InlineAlert title="Some contracts couldn't be synced" tone="warning">
            {namesList(syncFailed)}: {syncFailed[0].contractsSyncError}. ISK Works retries automatically.
          </InlineAlert>
        ) : null}
        {refreshError || refreshFailed.length > 0 ? (
          <InlineAlert title="Refresh failed" tone="warning">
            {refreshError ?? `${refreshFailed.map((outcome) => outcome.characterName).join(", ")} couldn't be synced. ISK Works retries automatically.`}
          </InlineAlert>
        ) : null}

        <div className="grid grid-cols-2 gap-2 lg:grid-cols-4">
          {TILES.map((entry) => (
            <Tile
              active={tile === entry}
              detail={tileValues[entry].detail}
              key={entry}
              onToggle={() =>
                update((next) => {
                  // A tile is a view of its own: it resets the other filters.
                  for (const key of ["type", "status", "attention", "q"]) next.delete(key);
                  if (tile === entry) next.delete("tile");
                  else next.set("tile", entry);
                })
              }
              tile={entry}
              tone={tileValues[entry].tone}
              value={tileValues[entry].value}
            />
          ))}
        </div>

        <div aria-label="Filter contracts" className="flex flex-wrap items-center gap-2" role="search">
          <div aria-label="Contract type" className="flex" role="group">
            {TYPES.map((option) => (
              <button
                aria-pressed={typeFilter === option.value}
                className={segment(typeFilter === option.value)}
                key={option.value}
                onClick={() => update((next) => (option.value === "all" ? next.delete("type") : next.set("type", option.value)))}
                type="button"
              >
                {option.label}
              </button>
            ))}
          </div>
          <label>
            <span className="sr-only">Character</span>
            <select
              className="iw-input"
              data-private=""
              onChange={(event) => update((next) => (event.target.value ? next.set("character", event.target.value) : next.delete("character")))}
              value={character}
            >
              <option value="">All characters</option>
              {characters.map((entry) => (
                <option key={entry.connectionId} value={entry.connectionId}>
                  {entry.characterName}
                </option>
              ))}
            </select>
          </label>
          <label>
            <span className="sr-only">Status</span>
            <select
              className="iw-input"
              onChange={(event) =>
                update((next) => {
                  const value = event.target.value as StatusFilter;
                  if (value === "active") next.delete("status");
                  else next.set("status", value);
                  // Nothing in History needs attention or sits on a tile.
                  if (value === "history") {
                    next.delete("attention");
                    next.delete("tile");
                  }
                })
              }
              value={status}
            >
              <option value="active">Active</option>
              <option value="history">History</option>
              <option value="all">All</option>
            </select>
          </label>
          <button
            aria-pressed={attention}
            className={`inline-flex items-center gap-1 rounded-[2px] border px-2 py-1 text-xs ${attention ? "border-warning/60 bg-warning/10 text-warning" : "border-border text-muted hover:text-foreground"}`}
            onClick={() => update((next) => (attention ? next.delete("attention") : next.set("attention", "1")))}
            type="button"
          >
            <AlertTriangle aria-hidden="true" className="h-3.5 w-3.5" /> Needs attention
          </button>
          <label className="relative">
            <Search aria-hidden="true" className="pointer-events-none absolute left-2 top-1/2 h-4 w-4 -translate-y-1/2 text-muted" />
            <span className="sr-only">Search items or titles</span>
            <input
              className="iw-input w-56 pl-8"
              onChange={(event) => update((next) => (event.target.value ? next.set("q", event.target.value) : next.delete("q")))}
              placeholder="Search items or titles…"
              type="search"
              value={query}
            />
          </label>
          {tile ? (
            <button
              aria-label={`Remove ${tileLabel(tile)} filter`}
              className="inline-flex items-center gap-1 rounded-[2px] border border-primary/60 bg-primary/10 px-2 py-1 text-xs text-primary"
              onClick={() => update((next) => next.delete("tile"))}
              type="button"
            >
              {tileLabel(tile)} <X aria-hidden="true" className="h-3 w-3" />
            </button>
          ) : null}
        </div>

        {visible.length === 0 ? (
          <Panel>
            {filtered ? (
              <EmptyState action={<button className="iw-button-secondary" onClick={clearFilters} type="button">Clear filters</button>} title="No matching contracts">
                No contracts match the current filters.
              </EmptyState>
            ) : status === "history" ? (
              <EmptyState title="No completed contracts">Finished, cancelled and expired contracts show up here.</EmptyState>
            ) : (
              <EmptyState title="No active contracts">Contracts your characters issue, accept or are assigned show up here within 15 minutes.</EmptyState>
            )}
          </Panel>
        ) : (
          <OperationalTable
            ariaLabel="Contracts"
            columns={columns(status === "history")}
            footer={
              <div className="flex items-center justify-between px-2 py-1 text-[0.625rem] text-muted">
                <span>
                  {visible.length} {visible.length === 1 ? "contract" : "contracts"}
                </span>
                <span>EVE time · UTC</span>
              </div>
            }
            onSelectRow={(rowKey) => update((next) => next.set("contract", rowKey))}
            selectedRowKey={selectedId === null ? null : String(selectedId)}
          >
            {groups.map((group) => (
              <OperationalTableGroup
                defaultExpanded={!group.collapsed}
                groupKey={group.key}
                itemCount={group.rows.length}
                key={group.key}
                label={group.label}
                labelCase="normal"
                summary={group.summary ? <span title={group.summaryTitle}>{group.summary}</span> : undefined}
              >
                {group.rows.map((row) => (
                  <OperationalTableRow
                    accent={row.derived === "overdue" ? "blocking" : row.derived === "expired" ? "warning" : undefined}
                    cells={{
                      character: <CharacterCell character={rowCharacter(row, characters)} />,
                      contract: <ContractCell row={row} />,
                      status: <StatusCell row={row} />,
                      price: <PriceCell row={row} />,
                      value: <ValueCell row={row} />,
                      margin: <MarginCell row={row} />,
                      route: <RouteCell row={row} />,
                      counterparty: <CounterpartyCell row={row} />,
                      time: <TimeCell nowMs={nowMs} row={row} />,
                    }}
                    key={row.contractId}
                    rowKey={String(row.contractId)}
                  />
                ))}
              </OperationalTableGroup>
            ))}
          </OperationalTable>
        )}
      </div>
      {selected ? (
        <ContractInspector
          detail={detail.data}
          detailError={detail.errorMessage}
          nowMs={nowMs}
          onClose={() => update((next) => next.delete("contract"))}
          row={selected}
        />
      ) : null}
    </>
  );
}
