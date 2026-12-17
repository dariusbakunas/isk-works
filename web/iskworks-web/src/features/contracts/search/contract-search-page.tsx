import { useMemo } from "react";
import { useSearchParams } from "react-router";

import { getContractRegions } from "../../../api/contract-search";
import { listMarketRegions } from "../../../api/industry/market";
import { PageHeader } from "../../../components/primitives";
import { useLoad } from "../../../hooks/use-load";
import { ContractsTabs } from "../contracts-tabs";
import { useNow } from "../use-contracts";
import { QueryBar } from "./query-bar";
import { isKnownSpace, type RegionOption } from "./search-format";
import { DEFAULT_SEARCH, readSearchState, writeSearchState, type SearchState } from "./url-state";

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

// Contracts › Search: other players' public contracts in the regions you
// search, valued against ESI's average prices.
export function ContractSearchPage() {
  const nowMs = useNow();
  const [params, setParams] = useSearchParams();
  const state = useMemo(() => readSearchState(params), [params]);
  const regions = useRegionOptions();

  function apply(next: SearchState) {
    setParams(writeSearchState(next));
  }

  return (
    <>
      <PageHeader eyebrow="Trade" title="Contracts">
        Search other players' public contracts by item, group, price and distance, and see how each compares to market value.
      </PageHeader>
      <ContractsTabs />
      <QueryBar nowMs={nowMs} onChange={apply} onClear={() => apply(DEFAULT_SEARCH)} regions={regions.options} state={state} />
    </>
  );
}
