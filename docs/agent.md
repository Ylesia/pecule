# AI agents

An AI agent, such as Claude Code, can **read** the budget, the subscriptions, the wealth, the simulators and a part of the administration, and **propose** additions and changes. It talks to a separate server, with MCP, the usual protocol between AI models and applications. This access is optional and off.

An agent never writes in the data of the household. What it proposes waits until an administrator approves it. This rule does not depend on the code of Pécule alone: the server of the agents has its own PostgreSQL account, which can only read the tables it needs, write its log and add proposals.

> **Good to know.** Pécule sends nothing to an AI. But **the agent sends what it reads to its model**: with a model hosted at home, the figures stay at home; with an online model, they go to its provider.

## Switch it on

1. In `.env`:

   ```
   COMPOSE_PROFILES=agent
   AGENT_DB_PASSWORD=<result of: openssl rand -hex 32>
   AGENT_ALLOWED_HOSTS=pecule.example.com
   ```

   `AGENT_ALLOWED_HOSTS` holds the names or addresses that the agents type to reach the server, without `https://` nor port, separated by commas.

2. Start again. In prod, add `-f compose.prod.yaml` after `docker compose`, here and below:

   ```
   docker compose up -d
   ```

   The `web` container prepares the account in the database, then the `mcp` container starts.

3. In dev, the address is `http://localhost:8001/mcp`; `PECULE_MCP_PORT` changes the port. In prod, the server answers on `127.0.0.1:8001` only: let the HTTPS proxy send `https://pecule.example.com/mcp` there, and keep the `Host` header. Never use it over plain HTTP outside your machine: the token would travel in clear.

## Give a token to an agent

1. Open **Admin**, then **Agent tokens**, then **Add**. Use one token per agent, with a name that you will recognise. Two boxes say whether it can read the administration and whether it can propose changes; an end date is optional.
2. Copy the token: it is shown once. Pécule keeps only its fingerprint.
3. Give it to the agent. For Claude Code:

   ```
   claude mcp add --transport http pecule https://pecule.example.com/mcp --header "Authorization: Bearer <token>"
   ```

A token that is switched off, expired or deleted stops working at the next call.

## What an agent can do

| Tool | What it gives |
|---|---|
| `household` | members, date of the day, modules in use, rights of the token |
| `budget_month`, `budget_year` | entries, totals, savings rate, averages |
| `subscriptions` | list, cost per month and per year, what is due within 30 days |
| `wealth`, `wealth_history`, `asset` | total, accounts, holdings, allocation, curves |
| `scenarios`, `scenario` | saved scenarios of the simulators and their results |
| `administration` | members, categories, recurring entries, assets, tax parameters, accounts |
| `forms` | what can be proposed, field by field |
| `propose` | sends a proposal |
| `my_proposals` | what became of them |

The figures are those of the pages: the same functions calculate them. A module that is switched off does not exist for the agents either.

## Approve what they propose

Open **Admin**, then **Agent proposals**. The number of waiting proposals is next to the menu. A proposal shows the present value and the proposed value of each field. You can approve it, change it first, or delete it. Everything is checked again at that moment; if a value has changed since the proposal, the page says so and asks for a confirmation. An agent can never propose a deletion, and at most 100 proposals of a token wait at the same time.

**Agent calls** lists what was asked over the last 90 days: agent, tool, parameters, duration. The answers are not kept.

## Switch it off

```
docker compose --profile agent rm -sf mcp
```

Then remove `COMPOSE_PROFILES` and `AGENT_DB_PASSWORD` from `.env`, and run `docker compose up -d`. Remove the container first: without the profile, Compose does not see it any more.

## When it does not work

- `docker compose logs mcp` says what is missing. The server refuses to start with a database account that can do more than it should.
- **401**: the token is wrong, switched off or expired. **403**: the address is not in `AGENT_ALLOWED_HOSTS`, or the request comes from a web page. **503**: the database does not answer.
- After a restoration of the database on another server, `role "pecule_agent" does not exist` is harmless: the data is complete. `docker compose exec web /usr/local/bin/pecule migrate` creates the account and its rights again.
