# Interfaces for programs

## REST

Everything the web interface does goes through `/api/v1`. The description is OpenAPI 3.1:
`/api/v1/openapi.json`, or without a server:

```bash
atlas openapi > openapi.json
```

*Settings → For developers* shows examples with your own address. Create a key under *Settings → API keys*,
or:

```bash
atlas keys create "my script" --scope data:read --source usgs-earthquakes --expires-in-days 90
```

```bash
curl -H "Authorization: Bearer $ATLAS_KEY" "http://127.0.0.1:8787/api/v1/records?kinds=earthquake&min_value=6"
```

- A key sees only the sources it names. An empty list grants none.
- Scopes: `data:read`, `boards:read`, `boards:write`, `missions:read`, `missions:write`, `tools:call`,
  `ai:use`, `export`, `admin`.
- Errors are `application/problem+json`. 401: who are you? 403: not permitted. 429: wait for
  `Retry-After`.
- Unknown parameters and fields are refused, so a typing mistake does not go unnoticed. The exceptions are
  boards, settings and models, where the server ignores them.
- `GET /api/v1/activity/stream` sends new journal entries as server-sent events.
- `POST /api/v1/layers/{id}/look` with a `bbox` has the provider of a layer asked about a place, for layers with
  `on_demand`. Aircraft are shown to people who are signed in; a program with a key does not get them.
- Revoking a key works from the next request on and ends open streams.

There is no separate SDK. Clients can be generated from the description; the web interface itself uses
`openapi-typescript` and `openapi-fetch`.

## MCP

Assistants such as Claude Code, Codex or Claude Desktop can use 24 read-only tools: earthquakes, water
levels and forecasts, weather, flights at Oslo, satellite scenes, search, comparisons, history and more.

**On the same computer** (the desktop app or `atlas serve` keeps the data fresh):

```bash
claude mcp add gods-eye-atlas -- /path/to/atlas-mcp
```

```json
{ "mcpServers": { "gods-eye-atlas": { "command": "/path/to/atlas-mcp" } } }
```

Without an option the client counts as a third party: it gets only what sources allow for external AI.
`--trusted-local-model` is for models on your own machines, `--share-boards` includes your boards.

**From a shared server**, with a key that has `tools:call` and `data:read`:

```bash
claude mcp add --transport http gods-eye-atlas https://atlas.example.org/mcp --header "Authorization: Bearer $ATLAS_KEY"
```

No tool can write, open an address, run code or read files. Both protocol versions in use are supported
(2026-07-28 and the older `initialize`); `tests/mcp.mjs` checks this with the official TypeScript clients.
