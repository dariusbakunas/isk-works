# MCP server

`POST /api/mcp` gives a user's own AI agent read-only tools over the Model
Context Protocol. The user creates an access token at `/settings/agent-access`
and gives it to the agent.

- Endpoint, auth, limits and the call wrapper: `apps/iskworks-api/src/mcp/`
- Tools, one file each: `apps/iskworks-api/src/mcp/tools/`
- Tokens: `crates/iskworks-core/src/access_token.rs`,
  `crates/iskworks-storage/src/access_tokens.rs` and
  `apps/iskworks-api/src/routes/access_tokens.rs`
- Page: `web/iskworks-web/src/features/agent-access/`
- User guide: `web/iskworks-web/src/features/help/content/connect-your-agent.md`

## Access tokens

- `iskw_` and 32 random bytes. Only the SHA-256 is stored, plus the last four
  characters for the list. The raw token is in the create response, once.
- They last 30, 90 or 365 days, with at most 10 unexpired per user.
- They work on `/api/mcp` only. That route ignores the session cookie, and every
  other route ignores tokens.
- Revoking deletes the row. Signing out leaves tokens alone; disabling a user
  deletes them.
- A token must never reach a log, an error, a URL, browser storage or session
  replay (see [session-replay-privacy.md](../security/session-replay-privacy.md)).

## No OAuth

Agents sign in with an access token only. An OAuth server was planned as the last
phase and shelved on 2027-01-01: the client it was meant for, Claude on the web,
accepts the token as an API key for a custom connector, confirmed against a
deployed instance. Only agents that offer nothing but a sign-in button are left
out. Reconsider it if users ask for one of those.

## A request

1. The origin check that every write passes.
2. `auth.rs` resolves the token and removes the header. Every bad token gets the
   same 401.
3. `limits.rs` counts the request.
4. `rmcp` handles the protocol: stateless, JSON responses, bodies up to 64 KB.
5. `call.rs` wraps every tool with the limits, timeout, metrics and log line, and
   sets `CURRENT_USER`, which picks the workspace.

| Limit, per user | Value |
|---|---|
| Requests | 60 a minute (429) |
| Heavy calls: `find_opportunities`, and `get_build_plan` for one build | 10 a minute |
| Calls at once | 2; a third waits up to 5 s |
| One call | 20 s |

They are kept in memory, so each API replica counts on its own.

`/.well-known/` answers 404 from the web image. Some clients look for an OAuth
server there after a 401, and the app's HTML would read as a broken one.

## Adding a tool

1. Add a file in `tools/` that calls the **service behind the matching page**, so
   the numbers agree, and maps the result to its own small types.
2. Add its router and its name in `tools/mod.rs`. Keep the order of `NAMES`:
   clients cache the list.
3. Declare it read-only. It must not change the user's data. The exceptions, such
   as registering demand for prices, are listed in `tests/isolation.rs`.
4. Give it a case in `tests/isolation.rs`. The test fails for a tool without one.
5. If it prices a whole plan or market, add it to `is_heavy` in `call.rs`.

Answers:

- ISK amounts are decimal strings. Prices come with their timestamps.
- Aim for 16 KB with default arguments. Say in the notes what was left out.
- `get_overview` counts ready jobs in `jobsReady` only. The Jobs page also counts
  them as running, because they hold a slot; `jobsRunning` plus `jobsReady` is
  the page's number.
- For a blocked Epic, `get_overview` lists up to five unmet requirements in
  `waitingFor`, with the reason and the ticket. A complete ticket doesn't meet a
  requirement until the Epic holds its output (`outputNotHeld`).
- A price over a day old needs a note (`is_old_price` in `response.rs`).
  `find_opportunities` uses the Opportunities page's own limit instead, and marks
  each affected product with `oldPrices`.
- A tool never does the writes its page does on load. `list_tickets` reads stored
  job links without linking new jobs, and `list_blueprints` doesn't attach
  invention costs to copies. The worker links jobs after each sync, so the links
  are at most one sync behind.
- `get_planets` and `lookup_item` only register demand for missing or old prices
  (`register_price_demand`). The worker fetches them.
- `list_blueprints` counts blueprints of the same type, kind, ME and TE as one
  entry, in the database. Its search looks at blueprint and product names only,
  while the page's also finds characters and locations.
- `get_planets` gives each colony's `syncedAt` and names the characters whose
  colonies missed a refresh (`is_source_stale`): extractors restarted since then
  still look stopped.
- `list_tickets` names the ticket that makes a missing component. A made
  component is linked by its frozen step, not by a fulfillment row, so
  `ticket_summaries` looks both up. The Board shows the same ticket.
- `get_finances` shows market trades and wallet changes side by side. The wallet
  journal already contains the trades, so they must never be added up, and neither
  net is profit. Trades and transfers between the user's own characters are left
  out of the totals and counted in the notes.
- `get_finances` names trading partners, which are public in EVE. It never reads
  the journal's `description` or `reason`: other players type those.
- "We can't see it" must never read as "there is none". `get_finances`,
  `get_planets` and `list_blueprints` name the characters whose permission or data
  is missing (`sync_notes` in `response.rs` for the first two).
- Tell the agent what to do next when it can fix the problem. Hide our own
  failures behind an error ID.
- Names typed by players are data. The server's instructions tell agents so.

## Operating it

`ISKWORKS_MCP_ENABLED` is on by default. `false` removes the route, and the page
says the operator has turned it off; tokens can still be revoked there. The
route also needs EVE sign-in to be configured.

Metrics are in [monitoring.md](../monitoring.md). Each call logs one line, `mcp
tool call`, with the tool, outcome, duration, answer size and token id. Arguments
and answers are never logged.
