import { useCallback, useEffect, useState } from "react";

import { getContract, getContracts, refreshContracts, type ContractDetail, type ContractsRefreshOutcome } from "../../api/contracts";
import { apiMessage } from "../../api/api-error";
import { useLoad, type Loaded } from "../../hooks/use-load";

export interface ContractsState extends Loaded<Awaited<ReturnType<typeof getContracts>>> {
  /** Syncs every character's due contracts, then re-reads the page. */
  refresh: () => Promise<void>;
  syncing: boolean;
  /** What the last refresh did, per character. */
  lastRefresh: ContractsRefreshOutcome[] | null;
  refreshError: string | null;
}

export function useContracts(): ContractsState {
  const loaded = useLoad((signal) => getContracts(signal), "contracts");
  const [syncing, setSyncing] = useState(false);
  const [lastRefresh, setLastRefresh] = useState<ContractsRefreshOutcome[] | null>(null);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const { reload } = loaded;
  const refresh = useCallback(async () => {
    setSyncing(true);
    setRefreshError(null);
    try {
      setLastRefresh(await refreshContracts());
    } catch (reason) {
      setRefreshError(apiMessage(reason instanceof Error ? reason : new Error("Refresh failed.")));
    } finally {
      setSyncing(false);
      reload();
    }
  }, [reload]);
  return { ...loaded, refresh, syncing, lastRefresh, refreshError };
}

/** One contract's items, bids and route; waits while nothing is selected.
 * `data` is only the selected contract's, never the previous one's. */
export function useContractDetail(contractId: number | null): Loaded<ContractDetail> {
  const loaded = useLoad(contractId === null ? null : (signal) => getContract(contractId, signal), String(contractId));
  const data = loaded.data?.contractId === contractId ? loaded.data : null;
  return { ...loaded, data, loading: loaded.loading || (contractId !== null && data === null && loaded.error === null) };
}

/** A clock that ticks every `intervalMs`, for countdowns. */
export function useNow(intervalMs = 30_000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), intervalMs);
    return () => window.clearInterval(timer);
  }, [intervalMs]);
  return now;
}
