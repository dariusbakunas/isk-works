import { Check, Plus } from "lucide-react";
import { useId, useState } from "react";
import { Link } from "react-router";

import type { CharacterRosterEntry } from "../../../api/characters";
import type { Ticket } from "../../../api/industry";
import { createInventionTicket, type InventionOption, type InventionQuoteCommand } from "../../../api/invention";
import { apiMessage } from "../../../api/api-error";
import { InlineAlert } from "../../../components/primitives";

const MAX_ATTEMPTS = 10_000;

/** Turns the selected option into a Board ticket. The server quotes again
 * from `command` and freezes the option, so only inputs are sent. */
export function CreateInventionTicket({
  characters,
  command,
  defaultAssigneeId,
  option,
}: {
  characters: CharacterRosterEntry[];
  command: InventionQuoteCommand;
  defaultAssigneeId: string | null;
  option: InventionOption;
}) {
  const suggested = option.attempts?.confident ?? 1;
  const [attempts, setAttempts] = useState(String(suggested));
  const [assignee, setAssignee] = useState(defaultAssigneeId ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [created, setCreated] = useState<Ticket | null>(null);
  const hintId = useId();

  const count = Number(attempts);
  const validAttempts = Number.isInteger(count) && count >= 1 && count <= MAX_ATTEMPTS;
  const priced = option.complete;

  async function submit() {
    if (!priced || !validAttempts || busy || created) return;
    setBusy(true);
    setError("");
    try {
      setCreated(
        await createInventionTicket({
          quote: command,
          ...(option.decryptor ? { decryptorTypeId: option.decryptor.typeId } : {}),
          attempts: count,
          ...(assignee ? { assigneeCharacterId: assignee } : {}),
        }),
      );
    } catch (requestError) {
      setError(apiMessage(requestError));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form
      aria-label="Create invention ticket"
      className="space-y-2 border-t border-border py-3"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <h3 className="text-[0.625rem] font-semibold uppercase text-muted">Create ticket</h3>
      <div className="grid grid-cols-2 items-start gap-2">
        <div className="space-y-0.5">
          <label className="block space-y-0.5">
            <span className="block text-muted">Attempts</span>
            <input
              aria-describedby={hintId}
              className="iw-input font-mono"
              disabled={busy || created !== null}
              inputMode="numeric"
              max={MAX_ATTEMPTS}
              min={1}
              onChange={(event) => setAttempts(event.target.value)}
              step={1}
              type="number"
              value={attempts}
            />
          </label>
          {option.attempts ? (
            <span className="block text-[0.6875rem] text-muted" id={hintId}>
              Expected {option.attempts.expected.toLocaleString()} · 90% sure {option.attempts.confident.toLocaleString()}
            </span>
          ) : null}
        </div>
        <label className="block space-y-0.5">
          <span className="block text-muted">Assignee</span>
          <select
            className="iw-input"
            disabled={busy || created !== null}
            onChange={(event) => setAssignee(event.target.value)}
            value={assignee}
          >
            <option value="">Unassigned</option>
            {characters.map((character) => (
              <option key={character.connectionId} value={character.connectionId}>
                {character.characterName}
              </option>
            ))}
          </select>
        </label>
      </div>
      {!priced ? <p className="text-muted">This option has no price yet.</p> : null}
      {error ? <InlineAlert title="Ticket was not created">{error}</InlineAlert> : null}
      {created ? (
        <div className="flex flex-wrap items-center justify-between gap-2 border border-border px-2 py-1.5">
          <p className="flex items-center gap-1.5" role="status">
            <Check aria-hidden="true" className="h-3.5 w-3.5 text-positive" />
            Created{" "}
            <Link className="font-mono text-primary hover:underline" to={`/board?ticket=${created.id}`}>
              {created.displayId}
            </Link>
          </p>
          <button
            className="iw-button-secondary min-h-7"
            onClick={() => {
              setCreated(null);
              setAttempts(String(suggested));
            }}
            type="button"
          >
            Create another
          </button>
        </div>
      ) : (
        <button className="iw-button-primary min-h-7" disabled={!priced || !validAttempts || busy} type="submit">
          <Plus aria-hidden="true" className="mr-1 inline h-3.5 w-3.5" />
          {busy ? "Creating…" : "Create ticket"}
        </button>
      )}
    </form>
  );
}
