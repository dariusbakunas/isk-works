import { AlertTriangle, Clock3, RefreshCw, X } from "lucide-react";
import { useMemo, type ReactNode } from "react";
import { useSearchParams } from "react-router";

import { getContractRegions, getPublicContract, type RegionCoverage, type SearchSort } from "../../../api/contract-search";
import { listMarketRegions } from "../../../api/industry/market";
import { ApiError } from "../../../api/workspace";
import { InlineAlert, PageHeader } from "../../../components/primitives";
import { useLoad } from "../../../hooks/use-load";
import { ContractsTabs } from "../contracts-tabs";
import { useNow } from "../use-contracts";
import { PublicContractInspector } from "./public-contract-inspector";
import { QueryBar } from "./query-bar";
import { ResultsTable } from "./results-table";
import { count, indexStatus, isKnownSpace, resultCount, sortLabel, sortsFor, type RegionOption } from "./search-format";
import { useContractSearch } from "./use-contract-search";
import { DEFAULT_SEARCH, defaultSort, readSearchState, searchQuery, writeSearchState, type SearchState } from "./url-state";

/** Every known-space region, with the index state of those someone searched. */
function useRegionOptions() {
  const all = useLoad(() => listMarketRegions(), "market-regions");
  const covered = useLoad((signal) => getContractRegions(signal), "contract-regions");
  const options = useMemo<RegionOption[]>(() => {
    const coverage = new Map((covered.data ?? []).map((region) => [region.regionId, region]));
    const regions = (all.data ?? []).filter((region) => isKnownSpace(region.regionId));
    const named = regions.map((region) => ({ ...region, coverage: coverage.get(region.regionId) ?? null }));
    // A covered region the SDE list doesn't have still shows.
    for (const region of coverage.values()) {
      if (!named.some((option) => option.regionId === region.regionId)) {
        named.push({ regionId: region.regionId, regionName: region.regionName ?? `Region ${region.regionId}`, coverage: region });
      }
    }
    return named;
  }, [all.data, covered.data]);
  return { options, reload: covered.reload };
}

interface Chip {
  label: string;
  remove: Partial<SearchState>;
}

/** The filters that narrow a search, each removable on its own. */
function activeFilters(state: SearchState, regionName: (regionId: number) => string): Chip[] {
  const courier = state.contractType === "courier";
  const priceLabel = courier ? "Reward" : "Price";
  const chips: Chip[] = [];
  if (state.item && !courier) {
    chips.push({ label: `${state.item.name} · ${state.match === "exact" ? "Exact" : "Contains"}`, remove: { item: null, blueprint: "any", minMe: "", minTe: "", minRuns: "" } });
  }
  if (state.near) chips.push({ label: `${state.near.name} · within ${state.maxJumps} jumps`, remove: { near: null } });
  if (state.minPrice || state.maxPrice) {
    chips.push({ label: `${priceLabel} ${state.minPrice || "any"} – ${state.maxPrice || "any"}`, remove: { minPrice: "", maxPrice: "" } });
  }
  if (state.location) chips.push({ label: state.location.name, remove: { location: null } });
  if (state.regionIds.join() !== DEFAULT_SEARCH.regionIds.join()) {
    chips.push({ label: state.regionIds.map(regionName).join(", "), remove: { regionIds: DEFAULT_SEARCH.regionIds } });
  }
  if (!courier && !state.showSwaps) chips.push({ label: "Hide swaps", remove: { showSwaps: true } });
  if (state.contractType !== "item_exchange") chips.push({ label: courier ? "Courier" : "Auction", remove: { contractType: "item_exchange", sort: null } });
  if (state.item?.blueprint && !courier) {
    if (state.blueprint !== "any") chips.push({ label: state.blueprint.toUpperCase(), remove: { blueprint: "any" } });
    if (state.minMe) chips.push({ label: `ME ≥ ${state.minMe}`, remove: { minMe: "" } });
    if (state.minTe) chips.push({ label: `TE ≥ ${state.minTe}`, remove: { minTe: "" } });
    if (state.minRuns && state.blueprint !== "bpo") chips.push({ label: `Runs ≥ ${state.minRuns}`, remove: { minRuns: "" } });
  }
  return chips;
}

function Banner({ tone, icon, children, trailing }: { tone: "info" | "warning"; icon: ReactNode; children: ReactNode; trailing?: ReactNode }) {
  const classes = tone === "info" ? "border-primary/60 bg-primary/10 text-primary" : "border-warning/60 bg-warning/10 text-warning";
  return (
    <div className={`mb-2 flex flex-wrap items-center gap-2 rounded-[2px] border px-3 py-1.5 text-xs ${classes}`} role="status">
      {icon}
      <span className="text-foreground/90">{children}</span>
      {trailing ? <span className="ml-auto font-mono">{trailing}</span> : null}
    </div>
  );
}

/** First fills and partially read regions, above the results. */
function IndexBanners({ regions, name }: { regions: RegionCoverage[]; name: (region: RegionCoverage) => string }) {
  return (
    <>
      {regions
        .filter((region) => region.listedAt === null)
        .map((region) => (
          <Banner icon={<Clock3 aria-hidden="true" className="h-3.5 w-3.5" />} key={region.regionId} tone="info" trailing={region.itemsPending ? `${count(region.itemsPending)} pending` : null}>
            Indexing {name(region)}: the first fill takes about an hour. Results appear as contracts are read.
          </Banner>
        ))}
      {regions
        .filter((region) => region.listedAt !== null && region.itemsPending > 0)
        .map((region) => (
          <Banner icon={<AlertTriangle aria-hidden="true" className="h-3.5 w-3.5" />} key={region.regionId} tone="warning">
            <span className="font-mono">{count(region.itemsPending)}</span> contracts in {name(region)} are still being read; they'll show up within minutes.
          </Banner>
        ))}
    </>
  );
}

// Contracts › Search: other players' public contracts in the regions you
// search, valued against ESI's average prices.
export function ContractSearchPage() {
  const nowMs = useNow();
  const [params, setParams] = useSearchParams();
  const state = useMemo(() => readSearchState(params), [params]);
  const query = useMemo(() => searchQuery(state), [state]);
  const regions = useRegionOptions();
  const search = useContractSearch(query);
  const selectedId = params.has("contract") ? Number(params.get("contract")) || null : null;
  const detail = useLoad(selectedId === null ? null : (signal) => getPublicContract(selectedId, signal), `public-contract:${selectedId}`);
  const detailCurrent = detail.loading ? null : detail.data?.contractId === selectedId ? detail.data : null;
  // ESI no longer lists it: the API answers 404 once it's deleted.
  const detailGone = detail.error instanceof ApiError && detail.error.status === 404;
  // The detail is the fresher copy; the listed row shows while it loads.
  const selectedRow = detailCurrent ?? search.rows.find((row) => row.contractId === selectedId) ?? null;

  const courier = state.contractType === "courier";
  const sort = state.sort ?? search.page?.sort ?? defaultSort(state);
  const coverage = search.page?.regions ?? [];
  const regionName = (regionId: number) => regions.options.find((option) => option.regionId === regionId)?.regionName ?? `Region ${regionId}`;
  const coverageName = (region: RegionCoverage) => region.regionName ?? regionName(region.regionId);
  const firstFill = coverage.length > 0 && coverage.every((region) => region.listedAt === null);
  const headline = state.regionIds[0];
  const headlineStatus = indexStatus(coverage.find((region) => region.regionId === headline) ?? regions.options.find((option) => option.regionId === headline)?.coverage ?? null, nowMs);

  function apply(next: SearchState) {
    setParams(writeSearchState(next));
  }
  function select(contractId: number | null) {
    const next = new URLSearchParams(params);
    if (contractId === null) next.delete("contract");
    else next.set("contract", String(contractId));
    setParams(next, { replace: true });
  }
  function setSort(next: SearchSort) {
    apply({ ...state, sort: next });
  }
  function refresh() {
    search.reload();
    regions.reload();
  }

  const chips = activeFilters(state, regionName);
  let results: ReactNode;
  if (search.errorMessage) {
    results = (
      <InlineAlert title="Could not load public contracts">
        {search.errorMessage}{" "}
        <button className="underline" onClick={search.retry} type="button">
          Retry
        </button>
      </InlineAlert>
    );
  } else if (!search.loading && firstFill && search.rows.length === 0) {
    results = (
      <div className="iw-panel px-3 py-4 text-sm text-muted">
        No contracts have been read from {coverage.map(coverageName).join(", ")} yet.
      </div>
    );
  } else if (!search.loading && search.rows.length === 0) {
    results = (
      <div className="iw-panel grid place-items-center gap-3 px-3 py-8 text-center">
        <h2 className="text-sm font-semibold text-foreground">No contracts match.</h2>
        {chips.length ? (
          <div className="flex flex-wrap justify-center gap-1.5">
            {chips.map((chip) => (
              <button
                aria-label={`Remove ${chip.label}`}
                className="inline-flex items-center gap-1 rounded-[2px] border border-border px-2 py-1 text-xs text-muted hover:text-foreground"
                key={chip.label}
                onClick={() => apply({ ...state, ...chip.remove })}
                type="button"
              >
                {chip.label}
                <X aria-hidden="true" className="h-3 w-3" />
              </button>
            ))}
          </div>
        ) : null}
        <button className="iw-button-primary" onClick={() => apply(DEFAULT_SEARCH)} type="button">
          Clear filters
        </button>
      </div>
    );
  } else {
    results = (
      <div className="iw-panel min-w-0 p-0">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-2 py-1.5 text-xs">
          <span aria-live="polite" className="text-muted">
            {search.loading ? "Loading contracts…" : resultCount(search.rows.length, search.hasMore)}
          </span>
          <label className="flex items-center gap-1.5 text-muted">
            Sort
            <select aria-label="Sort results" className="iw-input w-auto py-0.5" onChange={(event) => setSort(event.target.value as SearchSort)} value={sort}>
              {sortsFor(courier).map((option) => (
                <option key={option} value={option}>
                  {sortLabel(option, courier)}
                </option>
              ))}
            </select>
          </label>
        </div>
        <ResultsTable
          appending={search.appending}
          courier={courier}
          footer={
            search.hasMore || search.appendError ? (
              <div className="flex flex-col items-center gap-1 border-t border-border p-2">
                {search.appendError ? <p className="text-xs text-danger" role="alert">{search.appendError}</p> : null}
                {search.hasMore ? (
                  <button className="iw-button-secondary" disabled={search.appending} onClick={search.loadMore} type="button">
                    {search.appending ? "Loading more…" : "Load more"}
                  </button>
                ) : null}
              </div>
            ) : null
          }
          loading={search.loading}
          nowMs={nowMs}
          onSelect={(contractId) => select(contractId)}
          onSort={setSort}
          rows={search.rows}
          selectedId={selectedId}
          sort={sort}
        />
      </div>
    );
  }

  return (
    <>
      <PageHeader eyebrow="Trade" title="Contracts">
        Search other players' public contracts by item, group, price and distance, and see how each compares to market value.
      </PageHeader>
      <ContractsTabs />
      <QueryBar nowMs={nowMs} onChange={apply} onClear={() => apply(DEFAULT_SEARCH)} regions={regions.options} state={state} />
      <div className="mb-2 flex items-center justify-end gap-1.5 text-xs text-muted">
        <span aria-live="polite">
          {regionName(headline)}
          {state.regionIds.length > 1 ? ` +${state.regionIds.length - 1}` : ""} · {headlineStatus.text}
        </span>
        <button aria-label="Refresh results" className="iw-icon-button" onClick={refresh} title="Refresh results and index status" type="button">
          <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${search.loading ? "animate-spin" : ""}`} />
        </button>
      </div>
      {!search.loading && !search.errorMessage ? <IndexBanners name={coverageName} regions={coverage} /> : null}
      {results}
      {selectedRow ? (
        <PublicContractInspector
          detail={detailCurrent}
          detailError={detailGone ? null : detail.errorMessage}
          gone={detailGone || detailCurrent?.goneAt != null}
          onClose={() => select(null)}
          row={selectedRow}
          scopeName={
            detailCurrent?.priceScope.locationId != null
              ? "lowest sell at your market location"
              : `lowest sell in ${regionName(detailCurrent?.priceScope.regionId ?? selectedRow.regionId)}`
          }
        />
      ) : null}
    </>
  );
}
