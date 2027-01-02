# Connect your AI agent

If you use an AI agent such as Claude, it can read your ISK Works workspace and answer questions about it. It connects over MCP, a standard way to give agents tools.

> Your agent sends what it reads to its AI provider. That includes wallet balances, character names, whom you trade with, your trades and wallet history, stock, orders and your notes on tickets.

## What it can and can't do

It can read your characters, skills, industry jobs, open market orders, trades, wallet history, stock, blueprints, build plans, Board tickets, planets and saved PI plans, opportunities, and item details and prices.

It **can't change anything**: there are no tools that write. It also can't see your contracts or fittings, messages on ISK transfers, or any corporation wallet.

## 1. Create a token

Open **[Agent access](/settings/agent-access)** from the menu on your character's name. Name the token after the agent that will use it, choose how long it lasts, and create it. The token is shown once, so copy it before you close it.

Treat it like a password: anyone who has it can read your workspace. Use a separate token for each agent, so you can revoke one without breaking the others.

## 2. Set up your agent

The address to connect to is this site's address followed by `/api/mcp`.

### Claude on the web

1. In Claude, open **[Connectors](https://claude.ai/customize/connectors)**, choose **Add**, then **Add custom connector**.
2. Enter the address, `https://SITE/api/mcp`, and continue.
3. Under **Sign-in method**, choose **API key** and paste your token. Under **Send as**, choose **Authorization: Bearer**. Don't type "Bearer" yourself.
4. Choose **Add**. In a chat, press **+**, then **Connectors**, and check that ISK Works is on.

Claude connects from its own servers, so your ISK Works site must be reachable from the internet.

> On a Team or Enterprise plan, a connector is added for the whole organization. Everyone who uses it would read **your** workspace with your token.

To change the token later, remove the connector and add it again.

### Claude Code

The page gives you a ready command to run in a terminal. It looks like this:

```
claude mcp add --transport http --scope user isk-works https://SITE/api/mcp --header "Authorization: Bearer TOKEN"
```

Claude Code keeps the token in `~/.claude.json`, and the command may stay in your shell history.

### Codex

Add this to `~/.codex/config.toml`, and set the environment variable `ISK_WORKS_TOKEN` to your token:

```
[mcp_servers.isk-works]
url = "https://SITE/api/mcp"
bearer_token_env_var = "ISK_WORKS_TOKEN"
```

### Other agents

Any agent that supports remote MCP servers over HTTP works, if it lets you set a header. The header is `Authorization`, and its value is `Bearer`, a space, and your token. Agents that only offer a sign-in button can't connect.

## 3. Ask something

- "I have 2B ISK and three free slots, what should I build this week?"
- "Why is this build's margin so thin?"
- "Which of my market orders have been outbid?"
- "What am I short of for my active epics?"
- "Which tickets can I start right now?"
- "Do my planets need anything today?"
- "Which of my blueprints still need research?"
- "Where did my ISK go this month?"
- "Who are my best customers?"

Prices and character data are as fresh as they are in ISK Works. An agent can also misread numbers, so check them here before you commit ISK.

## If it doesn't work

- **401, or "access token is required"**: the token is wrong, expired or revoked. Create a new one.
- **404**: check the address. If it's right, the operator of this instance may have turned agent access off. The Agent access page says so.
- **"Try again"**: agents are limited to 60 requests a minute, two at a time. Pricing a build or ranking opportunities is limited to 10 a minute. The limits are per account, so more tokens don't raise them.

## Disconnect

Revoke the token on **[Agent access](/settings/agent-access)**. It stops working at once. Signing out of ISK Works does not revoke tokens. Then remove the server from your agent. In Claude on the web, open the connector's menu and choose **Remove**. In Claude Code:

```
claude mcp remove --scope user isk-works
```
