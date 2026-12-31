import { requestJson } from "./workspace";

export interface AccessToken {
  id: string;
  /** Free-form user text: mask it from session replay wherever it renders. */
  name: string;
  /** The token's last four characters. */
  tokenHint: string;
  createdAt: string;
  expiresAt: string;
  lastUsedAt: string | null;
}

export interface AccessTokens {
  /** Whether the operator has the MCP endpoint turned on (`ISKWORKS_MCP_ENABLED`). */
  mcpEnabled: boolean;
  /** Newest first; expired ones stay listed for a while. */
  tokens: AccessToken[];
}

/** `token` is the secret itself. The API returns it this once; never store or log it. */
export interface CreatedAccessToken extends AccessToken {
  token: string;
}

export type AccessTokenExpiryDays = 30 | 90 | 365;

export function listAccessTokens(signal?: AbortSignal): Promise<AccessTokens> {
  return requestJson<AccessTokens>("/api/access-tokens", { signal });
}

export function createAccessToken(input: {
  name: string;
  expiresInDays: AccessTokenExpiryDays;
}): Promise<CreatedAccessToken> {
  return requestJson<CreatedAccessToken>("/api/access-tokens", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
}

export function revokeAccessToken(id: string): Promise<void> {
  return requestJson<void>(`/api/access-tokens/${encodeURIComponent(id)}`, { method: "DELETE" });
}
