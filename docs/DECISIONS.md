# Decisions

Each entry: what was decided, why, and what it costs. Dates are December 2026.

## Foundation

**Own application instead of extending GeoLibre.** GeoLibre (MIT, about 245,000 lines and 101 direct
dependencies at commit `11974a5`) is a GIS editor. This project needs revisions, permissions, missions
and four modes at its core. Adapting would have meant more foreign code to maintain than new code.
*Cost:* no GIS editing tools.

**rusqlite with bundled SQLite instead of SQLx.** FTS5, R-Tree and the online backup API are needed,
and one file has to work the same on every system. *Cost:* queries are checked by tests, not by the
compiler; blocking calls run on their own threads.

**Connectors cannot open connections themselves.** They get a guarded client, so the allow-list, the offline
switch, limits and the neutral user agent are enforced in one place. Language models have a second client,
because answers arrive piece by piece; it knows only the address of its provider and the same switch.

**Rights belong to data, not to pages.** An independent review showed that checks on reading are not
enough: calculations, missions and exports repeated what a person could not read. Since then every
derived thing names its sources, and everybody the data passes has to be permitted.

**Records are never overwritten.** Corrections by a provider are information. *Cost:* the database
grows with every correction; `retention_days` limits it per source.

## Libraries

| Choice | Reason |
|---|---|
| MapLibre GL 6 | WebGL 2, globe, open licence. Labels use the fonts of the page, so no font server is needed. |
| Natural Earth in PMTiles | Public domain, works offline, 7.8 MB for the whole Earth down to zoom 6. No tile server is used, so none is burdened. *Cost:* no streets. |
| `rmcp` | The official Rust SDK for MCP; speaks the 2026-07-28 protocol and the older one. |
| schemars and an own endpoint table | Routes, rights and OpenAPI come from the same table and cannot disagree. |
| React Flow, dagre, d3-force | Boards and graph with free licences. |
| Own small GRIB2 reader | Only one packing is needed; the usual library brings a C dependency on every system. |
| Argon2id, SHA-256 of random secrets | Established methods; nothing was invented. |
| Biome, Vitest, Playwright | One tool each for style, units and browsers. |

`chrono` is no longer developed (RUSTSEC-2026-0543 and -0555). It has no known flaw. Replacing it
touches every crate and is planned; until then `deny.toml` names the exception.

## Behaviour

**Forecasts are plain statistics.** Eight models compete on older data; the best one is shown only if
it also beats "no change" on newer data. A language model never produces numbers. *Cost:* rain and
snow upstream are unknown to it, and the page says so.

**"Verified" is earned.** It means that at least one number was recalculated from stored data and none
differed. The words of a language model are never called verified, only whether their numbers occur in
the sources.

**No cause is ever claimed.** Boards offer "near in time" and "near in place" but no "causes".

**Local models first.** External services are off until an administrator allows them, those that cost money
need a second consent, and missions never use one that costs money. There is no automatic change from one model to another.

**Dense layers are summed up.** More than 5,000 entries are shown as totals per cell, finer the closer
one looks.

**Background work steps back.** Missions wait when memory is short and run one after another when the
processor is busy. What a person asks for is never held back. In a container the memory that only caches
files counts as free.

**Data from before a change of the rights is closed, not open.** If nobody can say any more which sources
something repeats, it gets the source `?`, and only the operator sees it.

**Aircraft are shown, but nobody can be followed.** At first there were only the boards of one airport. The
owner of the project then asked for everything that flies. Positions are held in memory, without registration, trail or
history, and only airliners have a flight number (see [SECURITY.md](../SECURITY.md)). *Cost:* no playback of
air traffic, and an aircraft cannot be looked up.

**Every layer is on, and the distance decides what is drawn.** A layer states from which zoom it makes sense
and which values matter from afar. The page asks only for what the distance shows. *Cost:* somebody who
wants all fires of the Earth at once has to use the interface for programs. The list is in
[ZOOM.md](ZOOM.md).

**Networks with thousands of stations keep the present only.** Keeping every value of 5,000 airports, 8,000
sensors and 14,000 fires would add gigabytes in a month. Earthquakes, water levels, warnings and forecasts keep
their versions. *Cost:* the time line shows no past for the former, and says so.

**Cameras are looked at, not collected.** The list of an authority is stored, a picture never. A source without
a general permission is off until somebody has read its conditions; New York is the first one.

**Streets come through the installation's own server.** The page would otherwise contact a map service directly
and tell it every visitor's address. Pieces are kept up to 600 MB, so a place seen once is there offline.
OpenFreeMap was chosen because it needs no key and has no limits; the public tiles of OpenStreetMap do not allow
such use. *Cost:* no streets in places never looked at while offline, and none on the public website.

## Names

"God's Eye Atlas" is a working title. A search in December 2026 found an unrelated and widely known
open source project called *God's Eye View* (`bilawalsidhu/gods-eye-view`, a globe with live public
data) and a Python package `gods-eye-geospatial-mcp`. **A different name is recommended before a public
release**, because people would confuse them. No domain was registered and none is used anywhere in the
code; the identifier of the desktop app is `local.gods-eye-atlas`. Domains such as `.org` or `.earth`
cost roughly 15 to 30 USD a year (registrar pages, December 2026). A lawyer has not looked at
trademarks.
