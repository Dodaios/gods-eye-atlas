# Architecture

God's Eye Atlas is one application with several ways in. It is a modular monolith: a Rust workspace,
one SQLite file per installation, and a web interface that the desktop app and the server share.

```mermaid
flowchart LR
  subgraph out [Public providers]
    P[USGS, PEGELONLINE, Avinor, DWD, NOAA, Sentinel-2, own sources]
  end
  subgraph core [One installation]
    C[Connectors] --> S[(SQLite)]
    S --> K[atlas-core<br/>rights, research, missions, tools]
    K --> F[Forecasts]
    K --> AI[AI harness]
  end
  P -->|guarded fetcher| C
  K --> API[REST, events, OpenAPI] --> W[Web interface]
  K --> MCP[MCP server] --> A[Assistants]
  K --> CLI[Command line]
  K -->|atlas publish| J[Static files] --> PW[Public website]
```

## Parts

| Path | What it does | Knows about |
|---|---|---|
| `crates/domain` | Records, series, grids, provenance, data policy. No input or output. | – |
| `crates/connector` | The `Connector` trait and the only HTTP client for data: host allow-list, offline switch, retries, conditional requests, size limits. | domain |
| `connectors/*` | One crate per provider. `generic` connects a source from a manifest alone. | connector |
| `crates/storage` | SQLite: revisions, R-Tree, FTS5, series, boards, missions, keys, migrations, backup. | domain |
| `crates/forecast` | Eight transparent models, backtesting, change detection. No input or output. | domain |
| `crates/ai` | Providers, tool calling, budgets, evidence check. Its own HTTP client reaches only the address of the chosen provider and obeys the same offline switch. | connector, domain |
| `crates/core` | Everything the application can do, each function with the rights of a `Viewer`. | all above |
| `crates/api` | HTTP: who is calling, one table of endpoints, OpenAPI, event streams. | core |
| `apps/atlas` | Server and command line. | api, core, mcp |
| `apps/mcp` | MCP server over standard input or HTTP. | core |
| `apps/desktop` | Tauri window around the same server. Own lock file. | api, core, mcp |
| `apps/web` | React and MapLibre. Builds the private application and the public website. | – |
| `tests/lab` | An installation with invented data, for browser tests and measurements. | all |

Dependencies point downwards only. `examples/standalone-connector` uses a single connector without
database, server or interface.

## How data travels

1. The scheduler asks a source when it is due. A **connector** reads the answer through the guarded
   fetcher and returns a batch of records, series and grids. It never writes.
2. `atlas-core` checks the batch against what the source declared and stores it. A changed record
   becomes a new **revision**; the old one stays readable. A damaged answer changes nothing.
3. Every read names a **viewer**: who gets the data, and on whose behalf. Each source has a
   `DataPolicy`; what a viewer may not see is removed before anything leaves `atlas-core`.
4. Whatever repeats data in other words or numbers (cards, calculations, missions, journal entries,
   answers of models) carries the ids of the sources behind it and obeys the same policy.

## What is kept

A source states what it keeps. **Versions**: every change stays readable (earthquakes, levels, warnings).
**Latest**: a new value replaces the old one, for networks with thousands of stations. **Nothing**: positions
of aircraft live in `crates/core/src/sky.rs`, in memory, with a number that changes at every start; they never
reach the database, so no other function can hand them on.

Some sources answer only for a small part of the Earth. The page tells the server which part is being looked
at (`POST /layers/{id}/look`), and `crates/core/src/look.rs` asks for it once for everybody, within the number of
requests the provider allows a day. Streets and satellite pictures (`tiles.rs`) and pictures of cameras
(`imagery.rs`) go through the same guarded fetcher.

## Two kinds of time

Each record has the time of the event and the time from which this installation knew about it.
`as_of` shows what was known at a moment. Before a source was connected nobody can say that. If no source has
a history that far back, the answer is labelled `event_chronology`: events in their order, with today's
values. If only some have none, they are named in `without_history`.

## The four modes

| Mode | Who is let in | Network |
|---|---|---|
| Local, offline (`--offline`) | this computer | none, and it cannot be switched on from inside |
| Local, online | this computer; the desktop app also needs its token | declared hosts of the active sources, and what a person asks for |
| Self-hosted (`--public-url`) | accounts with roles, API keys with scopes | as above |
| Public website | everybody, read only | none: static files written by `atlas publish` |

The public website is a separate build. Vite aliases (`#reader`, `#workspaces`) replace the data
client and the list of workspaces, so code for boards, missions, keys and settings never enters the
bundle. `scripts/check-public-bundle.mjs` proves it for every build.

## Several programs, one installation

The desktop app, the server and an MCP server may open the same folder. The first one holds
`atlas.lock` and is the keeper: only it asks providers and runs missions. When it ends, another one
takes over. Decisions such as "offline" or a withdrawn integration are read from the database again
before they matter.

## Missions

A mission runs in rounds of small steps, one per role (coordination, data, time series, places, forecast,
images, follow-up question, reference search, verification, analysis, graph, report). A finished step is stored and never
repeated, so a crash costs at most one step. Limits for searches, pictures and model calls are reserved before they are
used; downloads and documents are counted afterwards, and nothing starts once they are used up. A mission has
the rights of whoever started it, looked up again in every round.

## The web interface

React with TanStack Query for server data and Zustand for what the interface remembers. MapLibre GL
draws an offline base map (Natural Earth in one PMTiles file) and the layers. React Flow draws boards
and the knowledge graph. API types are generated from the OpenAPI description, which itself comes
from the table of endpoints in `crates/api`.
