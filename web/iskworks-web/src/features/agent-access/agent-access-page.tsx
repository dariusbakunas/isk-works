import { useState, type FormEvent } from "react";
import { Link } from "react-router";

import {
  createAccessToken,
  listAccessTokens,
  revokeAccessToken,
  type AccessToken,
  type AccessTokenExpiryDays,
  type CreatedAccessToken,
} from "../../api/access-tokens";
import { apiMessage } from "../../api/api-error";
import { ApiError } from "../../api/workspace";
import { HELP_PATH } from "../../components/community-links";
import { OperationalTable, OperationalTableRow, type OperationalColumn } from "../../components/operational-table";
import { ConfirmDialog, InlineAlert, PageHeader, Panel, TextField } from "../../components/primitives";
import { useAsyncAction } from "../../hooks/use-async-action";
import { useLoad } from "../../hooks/use-load";
import { formatDate } from "../../lib/formatting";
import { Private } from "../../observability/private";
import { claudeCodeCommand, mcpEndpoint } from "./setup-snippet";

const EXPIRY_DAYS: AccessTokenExpiryDays[] = [30, 90, 365];

const COLUMNS: OperationalColumn[] = [
  { key: "name", label: "Name", width: "minmax(130px,1fr)", sticky: true },
  { key: "token", label: "Token", width: "110px" },
  { key: "created", label: "Created", width: "120px", hideBelow: "desktop" },
  { key: "lastUsed", label: "Last used", width: "170px", hideBelow: "tablet" },
  { key: "expires", label: "Expires", width: "170px", hideBelow: "tablet" },
  { key: "actions", label: "", width: "90px", align: "right" },
];

const DAY = new Intl.DateTimeFormat("en-US", { dateStyle: "medium" });
const formatDay = (value: string) => DAY.format(new Date(value));

const hintLabel = (token: AccessToken) => `iskw_…${token.tokenHint}`;

/**
 * Create, see and revoke the access tokens a user gives their own AI agent.
 *
 * A new token exists only in this component's state: it must never reach a
 * URL, storage, an event, or an attribute (replay masks text, not attributes).
 */
export function AgentAccessPage() {
  const list = useLoad(listAccessTokens, "access-tokens");
  const [created, setCreated] = useState<CreatedAccessToken | null>(null);
  const [revoking, setRevoking] = useState<AccessToken | null>(null);
  const revoke = useAsyncAction();

  function confirmRevoke() {
    const token = revoking;
    setRevoking(null);
    if (!token) return;
    void revoke.run(async () => {
      try {
        await revokeAccessToken(token.id);
      } catch (error) {
        // Already gone, revoked in another tab: the reload shows that.
        if (!(error instanceof ApiError && error.status === 404)) throw error;
      }
      setCreated((current) => (current?.id === token.id ? null : current));
      list.reload();
    });
  }

  return (
    <div className="grid max-w-5xl gap-3">
      <PageHeader eyebrow="Account" title="Agent access">
        Connect your own AI agent to ISK Works and ask it about your builds, stock, jobs, planets and orders. An access
        token lets it read your workspace. It can't change anything.{" "}
        <Link className="text-primary underline" to={`${HELP_PATH}/connect-your-agent`}>
          How to connect an agent
        </Link>
      </PageHeader>
      <InlineAlert title="What your agent shares" tone="warning">
        Your agent sends what it reads to its AI provider. That includes wallet balances, character names, whom
        you trade with, your trades and wallet history, stock, orders and your notes on tickets.
      </InlineAlert>

      {list.data && !list.data.mcpEnabled ? (
        <InlineAlert title="Agent access is off" tone="info">
          The operator of this instance has turned agent access off.
        </InlineAlert>
      ) : null}
      {list.data?.mcpEnabled ? (
        <CreateTokenForm
          onCreated={(token) => {
            setCreated(token);
            list.reload();
          }}
        />
      ) : null}
      {created ? <NewTokenPanel key={created.id} onDone={() => setCreated(null)} token={created.token} /> : null}

      {revoke.error ? <InlineAlert title="Token not revoked">{revoke.error}</InlineAlert> : null}
      {list.loading ? <Panel>Loading tokens...</Panel> : null}
      {list.errorMessage ? (
        <div className="grid justify-items-start gap-2">
          <InlineAlert title="Tokens unavailable">{list.errorMessage}</InlineAlert>
          <button className="iw-button-secondary" onClick={list.retry} type="button">
            Retry
          </button>
        </div>
      ) : null}
      {list.data ? <TokenTable busy={revoke.busy} onRevoke={setRevoking} tokens={list.data.tokens} /> : null}
      <p className="iw-muted">Signing out doesn't revoke tokens. Revoke one here when you stop using it.</p>

      <ConfirmDialog
        confirmLabel="Revoke token"
        onCancel={() => setRevoking(null)}
        onConfirm={confirmRevoke}
        open={revoking !== null}
        title="Revoke this token?"
      >
        <Private>{revoking?.name}</Private> ({revoking ? hintLabel(revoking) : null}): any agent using this token loses
        access on its next request.
      </ConfirmDialog>
    </div>
  );
}

function CreateTokenForm({ onCreated }: { onCreated: (token: CreatedAccessToken) => void }) {
  const [name, setName] = useState("");
  const [expiresInDays, setExpiresInDays] = useState<AccessTokenExpiryDays>(90);
  const [nameError, setNameError] = useState("");
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);

  async function submit(event: FormEvent) {
    event.preventDefault();
    setNameError("");
    setError("");
    setSaving(true);
    try {
      const token = await createAccessToken({ name: name.trim(), expiresInDays });
      setName("");
      onCreated(token);
    } catch (caught) {
      const fieldError = caught instanceof ApiError ? caught.body.fields?.name : undefined;
      if (fieldError) setNameError(fieldError);
      else setError(apiMessage(caught));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Panel>
      <form
        className="grid gap-x-3 sm:grid-cols-[minmax(0,1fr)_140px_auto] sm:items-start"
        noValidate
        onSubmit={(event) => void submit(event)}
      >
        <TextField error={nameError} id="access-token-name" label="Name" onChange={setName} value={name} />
        <label className="block">
          <span className="mb-1 block text-sm font-semibold">Expires after</span>
          <select
            className="iw-input"
            onChange={(event) => setExpiresInDays(Number(event.target.value) as AccessTokenExpiryDays)}
            value={expiresInDays}
          >
            {EXPIRY_DAYS.map((days) => (
              <option key={days} value={days}>
                {days} days
              </option>
            ))}
          </select>
        </label>
        <button className="iw-button-primary mt-3 justify-self-start sm:mt-6" disabled={saving} type="submit">
          {saving ? "Creating..." : "Create token"}
        </button>
      </form>
      {error ? <InlineAlert title="Token not created">{error}</InlineAlert> : null}
    </Panel>
  );
}

function NewTokenPanel({ token, onDone }: { token: string; onDone: () => void }) {
  const command = claudeCodeCommand(mcpEndpoint(import.meta.env.VITE_API_BASE_URL, window.location.origin), token);
  return (
    <Panel className="grid gap-3">
      <div role="status">
        <h2 className="text-sm font-semibold">Token created</h2>
        <p className="iw-muted mt-1">Copy it now. You won't see this again. Treat it like a password.</p>
      </div>
      <Secret copyLabel="Copy token" label="Token" value={token} />
      <Secret copyLabel="Copy command" label="Set up Claude Code: run this in a terminal" value={command} />
      <button className="iw-button-secondary justify-self-start" onClick={onDone} type="button">
        Done
      </button>
    </Panel>
  );
}

function Secret({ label, value, copyLabel }: { label: string; value: string; copyLabel: string }) {
  const [copy, setCopy] = useState<"idle" | "copied" | "failed">("idle");

  async function copyValue() {
    try {
      await navigator.clipboard.writeText(value);
      setCopy("copied");
    } catch {
      setCopy("failed");
    }
  }

  return (
    <div className="grid gap-1">
      <span className="text-xs text-muted">{label}</span>
      <div className="flex flex-wrap items-start gap-2">
        <Private
          as="code"
          className="min-w-0 flex-1 basis-64 select-all break-all rounded border border-border bg-panel-strong px-3 py-2 font-mono text-xs"
          hard
        >
          {value}
        </Private>
        <button className="iw-button-secondary" onClick={() => void copyValue()} type="button">
          {copy === "copied" ? "Copied" : copyLabel}
        </button>
      </div>
      {copy === "failed" ? (
        <p className="text-xs text-danger" role="status">
          Couldn't copy. Select the text and copy it yourself.
        </p>
      ) : null}
    </div>
  );
}

function TokenTable({
  tokens,
  busy,
  onRevoke,
}: {
  tokens: AccessToken[];
  busy: boolean;
  onRevoke: (token: AccessToken) => void;
}) {
  if (tokens.length === 0) return <p className="text-sm">No tokens yet.</p>;
  const now = Date.now();
  return (
    <OperationalTable ariaLabel="Access tokens" columns={COLUMNS} onSelectRow={() => undefined} selectedRowKey={null}>
      <tbody>
        {tokens.map((token) => {
          const expired = Date.parse(token.expiresAt) <= now;
          const tone = expired ? "text-muted" : "";
          return (
            <OperationalTableRow
              cells={{
                name: (
                  // The table grows to its content, so a long name wraps
                  // instead of pushing Revoke out of view.
                  <span className={`block max-w-[130px] break-words sm:max-w-[240px] ${tone}`}>
                    <Private>{token.name}</Private>
                    {expired ? <span className="sm:hidden"> (expired)</span> : null}
                  </span>
                ),
                token: <span className={`font-mono text-xs ${tone}`}>{hintLabel(token)}</span>,
                created: <span className="text-muted">{formatDay(token.createdAt)}</span>,
                lastUsed: <span className="text-muted">{token.lastUsedAt ? formatDate(token.lastUsedAt) : "Never"}</span>,
                expires: (
                  <span className={tone}>
                    {expired ? "Expired " : ""}
                    {formatDay(token.expiresAt)}
                  </span>
                ),
                actions: (
                  <button
                    aria-label={`Revoke ${hintLabel(token)}`}
                    className="iw-button-secondary px-2 py-1 text-xs"
                    disabled={busy}
                    onClick={() => onRevoke(token)}
                    type="button"
                  >
                    Revoke
                  </button>
                ),
              }}
              interactive={false}
              key={token.id}
              rowKey={token.id}
            />
          );
        })}
      </tbody>
    </OperationalTable>
  );
}
