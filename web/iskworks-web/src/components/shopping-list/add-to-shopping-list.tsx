import { Check, LoaderCircle, ShoppingCart } from "lucide-react";
import { useEffect, useState } from "react";

import { apiMessage } from "../../api/api-error";
import { addShoppingBuild, listedBuildIds } from "../../api/shopping-list";
import { useLoad } from "../../hooks/use-load";
import { useToolWindows } from "../tool-windows/tool-windows-context";
import {
  SHOPPING_LIST_KIND,
  shoppingListChanged,
  shoppingListWindowState,
  useShoppingListChanges,
} from "./shopping-list-state";

type Phase = { kind: "idle" | "saving" | "added" } | { kind: "failed"; message: string };

interface AddToShoppingListProps {
  /** Puts it on the list. */
  add: () => Promise<unknown>;
  /** Whether it is on the list already; leave out where that isn't known. */
  listed?: boolean;
  className?: string;
}

/**
 * Adds something to the shopping list and says so in place. The list opens
 * only from "View list". Renders nothing outside the tool windows provider.
 * Give it a `key` that changes with what it adds.
 */
export function AddToShoppingList({ add, listed, className = "iw-button-secondary" }: AddToShoppingListProps) {
  const windows = useToolWindows();
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  // Taken off the list: it can be added again.
  useEffect(() => {
    if (listed === false) setPhase({ kind: "idle" });
  }, [listed]);
  if (!windows) return null;

  async function submit() {
    setPhase({ kind: "saving" });
    try {
      await add();
      setPhase({ kind: "added" });
      shoppingListChanged();
    } catch (reason) {
      setPhase({ kind: "failed", message: apiMessage(reason) });
    }
  }

  const added = phase.kind === "added";
  if (added || (listed && phase.kind === "idle")) {
    return (
      <span className="inline-flex items-center gap-1.5 text-xs" role="status">
        <Check aria-hidden="true" className="h-3.5 w-3.5 text-positive" />
        {added ? "Added" : "On shopping list"}
        <span aria-hidden="true" className="text-muted">·</span>
        <button
          className="text-primary hover:underline focus-visible:outline focus-visible:outline-2 focus-visible:outline-primary"
          onClick={() => windows.open(SHOPPING_LIST_KIND, shoppingListWindowState())}
          type="button"
        >
          {added ? "View list" : "View"}
        </button>
      </span>
    );
  }

  const saving = phase.kind === "saving";
  return (
    <>
      <button className={`${className} gap-1.5 disabled:opacity-50`} disabled={saving} onClick={() => void submit()} type="button">
        {saving ? (
          <LoaderCircle aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />
        ) : (
          <ShoppingCart aria-hidden="true" className="h-3.5 w-3.5 text-primary" />
        )}
        {saving ? "Adding…" : phase.kind === "failed" ? "Try again" : "Add to shopping list"}
      </button>
      {phase.kind === "failed" ? (
        <span className="text-xs text-danger" role="alert">Couldn't add to shopping list. {phase.message}</span>
      ) : null}
    </>
  );
}

function ListedBuildButton({ buildId, save }: { buildId: string; save: () => Promise<string | null> }) {
  const { data, reload } = useLoad(listedBuildIds, "listed-builds");
  useShoppingListChanges(reload);
  return (
    <AddToShoppingList
      add={async () => {
        const savedId = await save();
        if (!savedId) throw new Error("The Build couldn't be saved.");
        await addShoppingBuild(savedId);
      }}
      listed={data?.includes(buildId)}
    />
  );
}

/** Adds a root Build. `save` stores unsaved edits first and resolves to the
 * Build's id, or `null` when that failed: the list reads the saved plan. */
export function AddBuildToShoppingList(props: { buildId: string; save: () => Promise<string | null> }) {
  return useToolWindows() ? <ListedBuildButton {...props} /> : null;
}

/** Opens the shopping list window. */
export function OpenShoppingListButton() {
  const windows = useToolWindows();
  if (!windows) return null;
  return (
    <button
      className="iw-button-secondary gap-1.5"
      onClick={() => windows.open(SHOPPING_LIST_KIND, shoppingListWindowState())}
      type="button"
    >
      <ShoppingCart aria-hidden="true" className="h-3.5 w-3.5 text-primary" />
      Open shopping list
    </button>
  );
}
