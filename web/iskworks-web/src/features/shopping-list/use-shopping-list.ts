import { useEffect, useState } from "react";

import { apiMessage } from "../../api/api-error";
import { getShoppingList } from "../../api/shopping-list";
import { shoppingListChanged, useShoppingListChanges } from "../../components/shopping-list/shopping-list-state";
import { useLoad } from "../../hooks/use-load";

interface FailedChange {
  message: string;
  retry: () => void;
}

/** The list, read again after every change and when the app regains focus. */
export function useShoppingList() {
  const { data, error, loading, refreshing, reload, retry } = useLoad(getShoppingList, "shopping-list");
  const [saving, setSaving] = useState(0);
  const [failed, setFailed] = useState<FailedChange | null>(null);

  useShoppingListChanges(reload);
  useEffect(() => {
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, [reload]);

  /** Makes a change on the server, then has everyone read the list again. */
  function change(action: () => Promise<unknown>) {
    setFailed(null);
    setSaving((count) => count + 1);
    void action()
      .then(shoppingListChanged)
      .catch((reason: unknown) => setFailed({ message: apiMessage(reason), retry: () => change(action) }))
      .finally(() => setSaving((count) => count - 1));
  }

  return {
    data,
    loading: loading && !data,
    loadFailed: error !== null,
    updating: saving > 0 || refreshing || (loading && data !== null),
    retry,
    change,
    failed,
    dismissFailed: () => setFailed(null),
  };
}
