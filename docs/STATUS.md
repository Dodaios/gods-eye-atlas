# Status

As of 23 December 2026, version 0.1.0 in preparation. Nothing was released, and nothing was put on the internet.

Every requirement with its proof is in [acceptance.json](acceptance.json). The words there:
**PASS** proven, **SIMULATED** proven with invented data or a fast clock only, **NOT_TESTED** built but not
tried, **BLOCKED** something outside prevents it, **FAIL** does not work.

<!-- matrix: written by scripts/status.mjs -->
80 requirements: 64 PASS, 8 SIMULATED, 4 NOT_TESTED, 3 BLOCKED, 1 NOT_APPLICABLE.

<details><summary>All of them</summary>

| | Requirement | What happens | Status | What remains |
|---|---|---|---|---|
| DONE-01 | The desktop app can be installed on a supported system | The .deb is installed in a fresh Ubuntu 24.04 container and passes 11 checks in its real window | **PASS** | AppImage and rpm were not started; no Windows or macOS build exists |
| DONE-02 | It starts without an account | The map is the first screen | **PASS** | – |
| DONE-03 | A complete world map is visible | Whole Earth, flat or as a globe; streets and buildings for the places people look at | **PASS** | Streets need the internet once for each place; the public website has none |
| DONE-04 | The map works offline | No connection is attempted | **PASS** | – |
| DONE-05 | Five pilot products run on real sources | USGS 2,662 earthquakes, PEGELONLINE 739 gauges and 4 forecasts, Avinor 671 flights, DWD 38 places | **PASS** | The formats of the providers can change; damaged answers are reported and change nothing |
| DONE-06 | Data quality is checked | Values are compared with raw answers in tests; nothing was rejected live | **PASS** | No independent source was compared |
| DONE-07 | The age of data is shown correctly | Eight states, each explained | **PASS** | – |
| DONE-08 | Flight status is checked against the provider | Number, time, gate and status are those of the raw XML answer | **PASS** | The public website of the airport was not compared by eye |
| DONE-09 | The research board works | Cards, connections, comparison, undo, groups, export | **PASS** | – |
| DONE-10 | Map, feed, graph and time line show the same thing | A selection is shared by all views | **PASS** | – |
| DONE-11 | Connections can be traced | Every card names its sources, versions and reason | **PASS** | – |
| DONE-12 | Corrections are kept as versions | Old versions stay readable; `as_of` shows what was known | **PASS** | With as_of, filters by text and area look at the present text and position |
| DONE-13 | The REST interface works | 67 paths, described in OpenAPI 3.1 | **PASS** | – |
| DONE-14 | Keys can be created, rotated and revoked | Effective with the next request; missions move to the new key | **PASS** | – |
| DONE-15 | MCP is tested with an independent client | 24 tools over standard input and HTTP, two protocol versions, real data | **PASS** | Not tried in Claude Desktop or Codex themselves |
| DONE-16 | Own tools can be connected | Sources by manifest become layers, records and tool results | **PASS** | Tools of other MCP servers cannot be called by the Atlas |
| DONE-17 | Two organisational integrations are verified | Municipality with road closures, weather service with other units | **SIMULATED** | No real organisation took part |
| DONE-18 | Ollama is tested with a real model | qwen3:4b-instruct answers with checked sources | **PASS** | Three to four minutes without a graphics card; small models make mistakes |
| DONE-19 | The agent uses real tools | Two tool calls, both cited, every number found in the sources | **PASS** | – |
| DONE-20 | External research works | Works with an imitated Wikipedia; the real one answered 429 because the address of the test machine is shared | **BLOCKED** | Has to be tried from an ordinary connection |
| DONE-21 | Several roles share a mission | Twelve roles, each with its own step | **PASS** | Roles work one after another; two missions run side by side |
| DONE-22 | Missions survive a restart | Continued after a crash in a test, and after six real restarts with new versions, two of which changed the database | **PASS** | – |
| DONE-23 | Pause and stop are reliable | A cancelled mission never runs again; the database refuses it | **PASS** | – |
| DONE-24 | Offline prevents contact | Not one attempt outside the computer, also while a model on it answers | **PASS** | – |
| DONE-25 | Forecasts show source, time and uncertainty | Issue time, target time, P10 to P90, measured error | **PASS** | – |
| DONE-26 | The public website has no private functions | Neither code nor words of them are in the bundle | **PASS** | It was never put on the internet |
| DONE-27 | Self-hosting is tested | Image runs without root and read-only, refuses strangers, keeps its data over a restart; 18 checks | **PASS** | HTTPS was tried with Caddy on localhost only; the ARM image was never built |
| DONE-28 | Backup and restore are verified | Also over a damaged database; old access stays ended | **PASS** | – |
| DONE-29 | The CI configuration is valid | Four workflows | **PASS** | – |
| DONE-30 | CI was run | CI | **NOT_TESTED** | It starts with a pull request or a push to main |
| DONE-31 | Tested in real browsers | 41 tests in Chromium, the 9 most important also in Firefox and WebKit | **PASS** | Not Safari itself |
| DONE-32 | Tested as a desktop app on supported systems | Linux only | **NOT_TESTED** | Windows and macOS packages are prepared and were never built |
| DONE-33 | Performance is measured | See PERFORMANCE.md | **PASS** | No graphics card |
| DONE-34 | Failures are tested | Provider down, damaged answers, restart, full disk (by accident, the real installation survived) | **PASS** | – |
| DONE-35 | No serious defect is known | All findings of high or medium severity are repaired; the low ones that remain are listed in STATUS.md | **PASS** | – |
| DONE-36 | Licences of dependencies are documented | 653 packages named with their texts | **PASS** | – |
| DONE-37 | Nothing has to be paid | No paid service is needed or used | **PASS** | – |
| DONE-38 | Installation instructions are verified | The commands of the README on a fresh copy from GitHub: after 25 seconds all seven built-in sources had delivered | **PASS** | On a computer that already had Rust, Node and pnpm |
| DONE-39 | Ready for contributors | Guides, templates, rules for agents | **PASS** | – |
| DONE-40 | An independent review took place | Another AI agent with its own tests, five rounds: 22, 16, 9 and 1 findings, then PASS. For the additions of 23 December one round with 10 findings, all repaired | **PASS** | Not a person, not a security company; the last repairs were not reviewed again |
| DONE-41 | Limits are documented | STATUS.md | **PASS** | – |
| USE-01 | Global overview | 553 real earthquakes of 7 days, weather, 74 NASA events, water levels, airport | **PASS** | – |
| USE-02 | Status of a flight by number and date | Published status, provider and limits | **PASS** | Oslo only |
| USE-03 | Flood analysis on the Rhine | Measurements, two official forecasts, own calculation, model weather | **PASS** | No official flood warnings are connected |
| USE-04 | A mission watches for 72 hours | 72 hours simulated completely; a real one ran for two hours in nine rounds | **SIMULATED** | Three real days on a computer that stays on |
| USE-05 | Compare two natural events on a board | M 7.1 near Hokkaido and M 6.4 near Fiji: 79.7 km against 571 km deep | **PASS** | – |
| USE-06 | Work offline | Map, search, boards, history; qwen3 answered correctly with the network switched off, and the only connection went to Ollama on the same computer | **PASS** | – |
| USE-07 | Own key for a program | Only its sources, effective revocation | **PASS** | – |
| USE-08 | An assistant uses MCP | See DONE-15 | **PASS** | – |
| USE-09 | A municipality controls its fields | Totals per district leave, single closures do not | **SIMULATED** | Invented data, as asked |
| USE-10 | Compare two satellite pictures | Lake Mead: 0.1 km² gained, 0.2 km² lost in the 21 % that both show clearly | **PASS** | Automatic classification of the provider |
| USE-11 | Weather and transport | Delays beside model weather, noted as a hypothesis | **PASS** | What is usual is known after a day of recording |
| USE-12 | Forecast against measurement | Error per lead time for official and own forecasts | **PASS** | Few real comparisons so far |
| USE-13 | Return to an earlier state | Only what was known then; otherwise it says so | **PASS** | – |
| USE-14 | Own regional weather tool | By manifest, with conversion of units | **SIMULATED** | Invented service |
| USE-15 | A source fails | Stored data stays, with its age and the reason | **PASS** | – |
| USE-16 | Two sources disagree | Both are shown, compared and named; none is called right | **SIMULATED** | A second real source for the same events is not connected |
| USE-17 | Look up facts outside | A mission asks when it starts and when something is unexpected, and puts what it finds on the board | **BLOCKED** | See DONE-20 |
| USE-18 | Withdraw a dataset | Gone from tools, exports, boards and the public files | **PASS** | – |
| USE-19 | A provider corrects a value | New version; cards say that they are outdated | **PASS** | – |
| USE-20 | Restart during a mission | Finished steps are not repeated | **PASS** | – |
| USE-21 | Notice something unexpected | Open question with what was known and what nobody checked | **SIMULATED** | With real data it happened once, at Kaub, under an earlier rule that was too sensitive (one centimetre) |
| USE-22 | Connect a data catalogue | Search, pick a file, drop a column, approve | **SIMULATED** | CKAN only; no real portal was reachable from the test machine |
| USE-23 | Many events at once | Groups on the map, totals above 5,000 | **PASS** | – |
| USE-24 | Little memory or a busy processor | Missions wait or run one by one; the interface goes on | **PASS** | The limits were set, the computer was not really short of memory |
| PERF-01 | Cold start under 3 s | 1.3 s in the browser with 100,000 events; server 0.15 s | **PASS** | – |
| PERF-02 | Text search p95 under 200 ms with 100,000 records | 9.7 ms | **PASS** | – |
| PERF-03 | About 60 pictures per second | 20 to 30, drawn by the processor | **NOT_TESTED** | Needs a computer with a graphics card |
| PERF-04 | No growth of memory after changing workspaces | About 15 MB from the second to the eighth round through all nine pages, the same number of page elements | **PASS** | – |
| REL-01 | Installers for Windows and macOS | Prepared in release.yml | **NOT_TESTED** | No signing certificates |
| REL-02 | A public release exists | None | **NOT_APPLICABLE** | Needs the decision of the owner, also about the name |
| REL-03 | Domain names are checked | Five names could not be looked up from the test machine; another well-known project has nearly the same name | **BLOCKED** | See DECISIONS.md, Names |
| NEAR-01 | The map begins with everything that may be shown | All 22 layers are on; 24 sources, 23 of them delivered real data on 22 or 23 December 2026 | **PASS** | Three sources wait until somebody has read their conditions |
| NEAR-02 | The closer one looks, the more there is, with a list of it | A layer has a distance from which it is shown and values that matter from afar; the list is on the map and in ZOOM.md | **PASS** | – |
| NEAR-03 | All aircraft in the air, worldwide | Built after the description of OpenSky; shown with invented data | **SIMULATED** | OpenSky refuses the data centre this was built in, so it has to be tried from an ordinary connection. Its terms ask for a licence for live products |
| NEAR-04 | Aircraft around a place with their flight number | 266 real aircraft around New York on 22 December 2026 | **PASS** | 500 questions a day for each internet address, shared by everybody behind it |
| NEAR-05 | Nobody can be followed | No name, no trail, no history, no search, no board, no export, no tool, no key of a program; the number behind a mark changes every hour; nothing in the files of the installation | **PASS** | Where a provider does not mark military and private aircraft they are shown, without a name |
| NEAR-06 | Official cameras in New York and elsewhere | New York 973, California 3,454, Finland 811, London 800, Singapore 8; a real picture of 7 Av at 42 St opened from the map | **PASS** | New York and London are off until somebody has read the conditions. One picture for each source was opened |
| NEAR-07 | Pictures of cameras are stored nowhere | Passed on, kept 15 seconds in memory, `no-store` | **PASS** | – |
| NEAR-08 | Streets down to the house, also offline once seen | Pieces come through the own server and stay for 30 days; without the internet the outlines remain | **PASS** | – |

</details>
<!-- /matrix -->

## Not proven

| What | Why | What it needs |
|---|---|---|
| Windows and macOS packages | no such computer was available | run `release.yml`, install, use `smoke.mjs` as a list of steps |
| AppImage and rpm | built by the workflow, never started | a computer with Fedora, for example |
| The GitHub workflows | they start with a pull request or a push to `main` | open a pull request |
| Aircraft worldwide (OpenSky) | it refuses connections from the data centre of the test machine | read the conditions, switch it on at home, and look at the map after a minute |
| 60 pictures per second | no graphics card | an ordinary computer |
| Looking things up in Wikipedia | it refused the shared address of the test machine (429) | try it from an ordinary connection |
| A real data catalogue | none could be reached from the test machine | a CKAN portal of a city |
| A real mission over 72 hours | the test machine does not stay on that long. The mission ran for two hours in nine rounds and through six restarts | three days on a computer that stays on. The same time was simulated completely |
| HTTPS with a real name | only tried on `localhost` | a server with a name |
| Server image for ARM | never built | `image.yml` |

## Known limits

- **Text and area filters in the past.** With *As it was known at this time*, records are shown as they were
  then, but a search looks at their present text and position.
- **A password under attack.** While somebody guesses the password of a name from many addresses, that person
  cannot sign in from a new address.
- **"What is usual" needs time.** Usual delays need a day of recording, usual changes of a level about a week.
- **Forecasts of its own know no weather.** They continue the past. In a flood the official forecast is
  better, and the page shows both.
- **Small models make mistakes.** The check finds invented numbers, not wrong conclusions.
- **Oslo only.** Other Avinor airports need a line of configuration in the code.
- **No official flood warnings** for the Rhine are connected. Storm and frost warnings of the German Weather Service are.
- **Aircraft worldwide were never seen live.** See NEAR-03 above.
- **Aircraft nearby** stop for the day after 450 questions, about six hours of watching one place.
- **Ships** are not shown: no worldwide source without a key was found.
- **Networks with thousands of stations** (airports, buoys, fires, air, cameras) keep the present only.
- **Streets** need the internet once for each place, and the public website has none.
- **Local installation without the desktop app**: every program of the same computer can use it.
- **Linux desktop app** needs glibc 2.39 (Ubuntu 24.04 or newer).
- **`chrono`** is no longer developed; no flaw is known.
- **The name** is easily confused with another project, see [DECISIONS.md](DECISIONS.md#names).

## What could come next

1. Decide on a name, then the first release with tested Windows and macOS packages.
2. More official cameras (British Columbia, Hong Kong, New South Wales, Norway) once their terms are read, and
   511NY with a free key.
3. A second earthquake source, to show where providers disagree.
4. Street maps of whole regions as optional downloads, for places without the internet.
5. Calling tools of other MCP servers, with the same approval as sources.
6. Replace `chrono`.
