import { Check, LoaderCircle, ShoppingCart } from "lucide-react";
import { useState } from "react";

import { apiMessage } from "../../api/api-error";
import { addShoppingBuild, listedBuilds, type Added } from "../../api/shopping-list";
import { useLoad } from "../../hooks/use-load";
import { useToolWindows } from "../tool-windows/tool-windows-context";
import {
  SHOPPING_LIST_KIND,
  shoppingListChanged,
  shoppingListWindowState,
  useShoppingListChanges,
} from "./shopping-list-state";

type Phase =
  | { kind: "idle" | "saving" }
  | { kind: "added"; nothingMissing: boolean }
  | { kind: "failed"; message: string };

interface AddToShoppingListProps {
  /** Puts it on the list, and may say how many items that was. */
  add: () => Promise<Added | void>;
  /** How many times it is on the list already, where that is known. */
  listed?: number;
  className?: string;
}

/**
 * Adds something to the shopping list and says so in place. Each click adds it
 * once more. The list opens only from "View list". Renders nothing outside
 * the tool windows provider. Give it a `key` that changes with what it adds.
 */
export function AddToShoppingList({ add, listed = 0, className = "iw-button-secondary" }: AddToShoppingListProps) {
  const windows = useToolWindows();
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  if (!windows) return null;

  async function submit() {
    setPhase({ kind: "saving" });
    try {
      const added = await add();
      setPhase({ kind: "added", nothingMissing: added?.missing === 0 });
      shoppingListChanged();
    } catch (reason) {
      setPhase({ kind: "failed", message: apiMessage(reason) });
    }
  }

  const saving = phase.kind === "saving";
  const status = phase.kind === "added"
    ? phase.nothingMissing ? "Nothing new to buy" : "Added"
    : phase.kind === "idle" && listed > 0 ? `${listed} on list` : null;
  return (
    <span className="inline-flex flex-wrap items-center gap-x-2 gap-y-1">
      <button className={`${className} gap-1.5 disabled:opacity-50`} disabled={saving} onClick={() => void submit()} type="button">
        {saving ? (
          <LoaderCircle aria-hidden="true" className="h-3.5 w-3.5 motion-safe:animate-spin" />
        ) : (
          <ShoppingCart aria-hidden="true" className="h-3.5 w-3.5 text-primary" />
        )}
        {saving ? "Adding…" : phase.kind === "failed" ? "Try again" : "Add to shopping list"}
      </button>
      {status ? (
        <span className="inline-flex items-center gap-1.5 text-xs" role="status">
          <Check aria-hidden="true" className="h-3.5 w-3.5 text-positive" />
          {status}
          <span aria-hidden="true" className="text-muted">·</span>
          <button
            className="text-primary hover:underline focus-visible:outline focus-visible:outline-2 focus-visible:outline-primary"
            onClick={() => windows.open(SHOPPING_LIST_KIND, shoppingListWindowState())}
            type="button"
          >
            View list
          </button>
        </span>
      ) : null}
      {phase.kind === "failed" ? (
        <span className="text-xs text-danger" role="alert">Couldn't add to shopping list. {phase.message}</span>
      ) : null}
    </span>
  );
}

function ListedBuildButton({ buildId, save }: { buildId: string; save: () => Promise<string | null> }) {
  const { data, reload } = useLoad(listedBuilds, "listed-builds");
  useShoppingListChanges(reload);
  return (
    <AddToShoppingList
      add={async () => {
        const savedId = await save();
        if (!savedId) throw new Error("The Build couldn't be saved.");
        return addShoppingBuild(savedId);
      }}
      listed={data?.find((build) => build.buildId === buildId)?.quantity}
    />
  );
}

/** Adds what one more of a root Build is missing. `save` stores unsaved edits
 * first and resolves to the Build's id, or `null` when that failed: the
 * server works from the saved plan. */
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
