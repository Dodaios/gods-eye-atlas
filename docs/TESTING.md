# Testing

## Run the tests

```bash
cargo test --workspace
```

```bash
pnpm install && pnpm --dir apps/web test
```

Browser tests need the lab and both builds of the web interface:

```bash
cargo build -p atlas-lab && pnpm --dir apps/web build && pnpm --dir apps/web build:public
```

```bash
pnpm --dir tests e2e --project chromium
```

Without `--project` they also run in Firefox and WebKit. On a computer without a screen put `xvfb-run -a` in
front, because Firefox draws maps only with a window.

| Command | What it proves |
|---|---|
| `cargo test -p atlas-connector-noaa-gfs -p atlas-connector-sentinel2 -p atlas-connector-stations -p atlas-connector-environment -p atlas-connector-warnings -p atlas-connector-cameras -- --ignored` | the live services still answer as expected; needs the internet |
| `cargo test -p atlas-ai -- --ignored` | a real local model answers with evidence; needs Ollama |
| `node tests/mcp.mjs` | the MCP server works with the official TypeScript clients, old and new |
| `tests/offline.sh` | `--offline` contacts nobody but model servers on the same computer; Linux with `strace` |
| `deploy/check-image.sh` | the server image starts, refuses strangers, survives a restart and restores a backup |
| `node apps/desktop/smoke.mjs` | the installed desktop app works in its real window; Linux |
| `node scripts/check-public-bundle.mjs apps/web/dist-public` | nothing private is in the public website |
| `cargo run --release -p atlas-lab --bin atlas-bench` | the numbers in [PERFORMANCE.md](PERFORMANCE.md) |

## The lab

`cargo run -p atlas-lab` starts an installation with invented data in the format of the real providers.
Nothing is contacted. Every source is marked as simulated. `--shared` asks for a sign-in, `--at <time>`
stops the clock. `POST /fault/usgs/down` on the second address it prints breaks a provider.

## What is tested where

- **Rights**: `crates/api/tests/rights.rs` tries to reach protected data through calculations, exports,
  missions, the journal, summaries and searches.
- **Repairs of the review**: `crates/core/tests/review.rs`.
- **Time**: change of the clocks, midnight in Oslo, forecasts without knowledge of the future, state at an
  earlier time.
- **Damage**: truncated, wrong and hostile answers; provider down and back; restart in the middle.
- **Forecasts**: property tests, coverage of the ranges, no look-ahead.
- **Real answers**: excerpts from USGS, PEGELONLINE, Avinor, DWD, NASA, NOAA and Sentinel-2.
- **From closer by**: `crates/core/tests/near.rs` searches every file of an installation for traces of aircraft and
  cameras, counts how often a provider is asked, and compares [ZOOM.md](ZOOM.md) with the program.
- **Browser**: map, zoom levels, aircraft, cameras, streets, boards, undo, feed, forecasts, import, keys, missions, accounts, public site, seven
  screen sizes in English or German, accessibility rules (WCAG 2.2 AA as far as axe can check), keyboard.

`docs/acceptance.json` lists what was proven, how, and what was not.
