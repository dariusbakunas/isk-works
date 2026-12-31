/** Where an agent connects: the API's own address when the build sets one,
 * otherwise this site, which serves the API under `/api`. */
export function mcpEndpoint(apiBaseUrl: string | undefined, pageOrigin: string): string {
  const base = (apiBaseUrl || pageOrigin).replace(/\/$/, "");
  return `${base}/api/mcp`;
}

/** The command that adds ISK Works to Claude Code in every project (`--scope
 * user`; the default covers only the folder it runs in). It contains the token. */
export function claudeCodeCommand(endpoint: string, token: string): string {
  return `claude mcp add --transport http --scope user isk-works ${endpoint} --header "Authorization: Bearer ${token}"`;
}
