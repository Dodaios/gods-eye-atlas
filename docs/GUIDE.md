# Using the Atlas

## Start

**Desktop.** Install the package and start *God's Eye Atlas*. There is no account.

**From source or the server archive.** Start `atlas serve` and open <http://127.0.0.1:8787>.

The first screen is the world map. Sources that need no key fill it within a minute. Every layer says
how its source is doing:

| Word | Meaning |
|---|---|
| Live, Current | on time |
| Delayed, Out of date | the newest data is older than usual, or too old for the present |
| Unavailable | the source does not answer; what is stored stays visible |
| Offline | you switched the network off |
| Simulated | invented data |

An empty map says why: nothing reported, outside the area of the source, waiting for the first data, or
nothing stored for that time.

## World map

- *What you see* on the left names your distance and lists what every other one has to show. The whole list is
  in [ZOOM.md](ZOOM.md).
- *Layers* switch data on and off. *Density* shows where much happens. A layer that begins closer by says so.
- *Satellite picture* replaces the drawn map with what a weather satellite saw yesterday.
- *In view* on the right lists what the map shows. It works without a mouse and without a map.
- Click a mark to see its values, where they come from, their licence and earlier versions.
- The line below the map goes back in time and plays the past. *As it was known at this time* means that
  later corrections are left out.
- Satellite scenes lie on the map where they were taken. *See it on the map* flies there.
- *Find a place* works without the internet.

### Cameras

Go close to a city with cameras (New York, London, Los Angeles, Singapore, all of Finland) and click one. The
picture is what its authority shows at this moment; it is renewed while you look and stored nowhere. New York is off at
first: the city publishes its cameras but reserves all rights. *Read the conditions* at the layer shows them,
and you decide for your own use.

### Aircraft

From afar all aircraft come from one report about the whole Earth, renewed every quarter of an hour. From
zoom 6 the exact positions around the middle of the map are asked for about once a minute. Airliners have their
flight number. Nothing about aircraft is stored, so there is no past and no trail.

## Research board

1. Choose an entry on the map and *Add to a board*.
2. On the board, *Add* a question, a note or a hypothesis.
3. Choose two cards (Shift and click) to *Connect* or *Compare* them.

**Example.** Add two earthquakes, choose both, press *Compare* and take *Depth*. The Atlas writes a card
with the difference and links it to both earthquakes. If the provider corrects one of them later, its
card says so.

The colour of a card tells where it comes from: dark for sources, blue for calculations, paper for
people, violet for models. *Undo* works for every change of cards and connections, until you leave the page. *Map* shows
the places of the cards beside the board. *Export* writes a report with all sources.

The *Knowledge graph* joins all boards. The same version of an entry appears once.

## Forecasts

The page shows what was measured, what the provider forecasts and what the Atlas calculates itself, with
the error each of them had so far. *As known on* repeats a forecast with the knowledge of an earlier day.

## Missions

A mission watches a question for days: a water level, an area, or both. It runs while the program runs
and continues after a restart. Without a model it calculates, compares and reports. With a local model it
also explains, and the explanation is marked as unchecked. A mission can never spend money.

When a measurement leaves the range that was predicted, the mission writes an open question on its board:
what was known, what it looked at, and what nobody has checked.

Missions step back when the computer is busy: one after another above 85 % load, and none while less than
500 MB of memory are free, for at most an hour. Both limits are under *Settings → Background work*.

## Models

Install [Ollama](https://ollama.com) and a model that can use tools:

```bash
ollama pull qwen3:4b-instruct
```

Then ask under *Agents*. The model looks things up with read-only tools and names its sources; the Atlas
checks that each number occurs in them. On a computer without a graphics card an answer takes several
minutes.

## Weather and delays

The entry *Oslo Gardermoen* shows how many flights are late beside the weather there. After a day the Atlas
also knows what is usual. If something stands out, *Note as a hypothesis* puts both on a board, as an
assumption. The Atlas never says that one is the reason for the other.

## Your own data

*Integrations → File import* reads GeoJSON, JSON and CSV. The Atlas suggests how to read the file, you
check the preview and approve it. Imported data is private until you decide otherwise. For web services
see [CONNECTORS.md](CONNECTORS.md).

*Integrations → Data catalogue* searches a public data portal that runs CKAN, as many cities and states do.
Pick a file, and the Atlas suggests its description. Remove from it what you do not want to keep.

## Without the internet

*Settings → Work offline* stops all contact. `atlas serve --offline` does the same and cannot be switched
back in the interface. Map, places, boards and stored data keep working.

## Backup

*Settings → Make a backup*, or `atlas backup`. To restore, stop the program and run
`atlas restore <file>`. Restoring ends all sessions, ends API keys that nothing confirms, and pauses
missions.
