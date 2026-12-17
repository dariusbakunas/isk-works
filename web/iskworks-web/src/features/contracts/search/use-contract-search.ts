import { useState } from "react";

import { apiMessage } from "../../../api/api-error";
import { contractSearchParams, searchContracts, type ContractSearchPage, type ContractSearchQuery, type PublicContractRow } from "../../../api/contract-search";
import { useLoad } from "../../../hooks/use-load";

interface MorePages {
  key: string;
  rows: PublicContractRow[];
  nextCursor: string | null;
}

export interface ContractSearch {
  /** The first page (sort, region coverage); `null` until it loads. */
  page: ContractSearchPage | null;
  /** Every row loaded so far, first page first. */
  rows: PublicContractRow[];
  hasMore: boolean;
  loading: boolean;
  errorMessage: string | null;
  appending: boolean;
  appendError: string | null;
  loadMore: () => void;
  retry: () => void;
  reload: () => void;
}

/** The first page loads whenever the query changes; "Load more" appends the
 * next one from its cursor. Cursors stay in memory, not the URL. */
export function useContractSearch(query: ContractSearchQuery): ContractSearch {
  const key = contractSearchParams(query).toString();
  const first = useLoad((signal) => searchContracts(query, null, signal), `contract-search:${key}`);
  const [more, setMore] = useState<MorePages | null>(null);
  const [appending, setAppending] = useState<string | null>(null);
  const [appendError, setAppendError] = useState<{ key: string; message: string } | null>(null);

  const current = first.loading ? null : first.data;
  const extra = more?.key === key ? more : null;
  const nextCursor = extra ? extra.nextCursor : current?.nextCursor ?? null;

  async function loadMore() {
    if (!nextCursor || appending === key) return;
    setAppending(key);
    setAppendError(null);
    try {
      const page = await searchContracts(query, nextCursor);
      setMore((before) => ({
        key,
        rows: [...(before?.key === key ? before.rows : []), ...page.rows],
        nextCursor: page.nextCursor,
      }));
    } catch (error) {
      setAppendError({ key, message: apiMessage(error) });
    } finally {
      setAppending((value) => (value === key ? null : value));
    }
  }

  return {
    page: current,
    rows: current ? [...current.rows, ...(extra?.rows ?? [])] : [],
    hasMore: nextCursor !== null,
    loading: first.loading,
    errorMessage: first.errorMessage,
    appending: appending === key,
    appendError: appendError?.key === key ? appendError.message : null,
    loadMore: () => void loadMore(),
    retry: first.retry,
    reload: () => {
      setMore(null);
      first.reload();
    },
  };
}
