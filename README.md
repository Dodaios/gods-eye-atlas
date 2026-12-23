<p align="center"><img src="apps/web/public/logo.svg" width="72" alt=""></p>
<h1 align="center">God's Eye Atlas</h1>
<p align="center">What happens on Earth, on one map that belongs to you.</p>

![The whole Earth with temperature, strong earthquakes, fires and disaster alerts, and the list of what every distance shows](docs/images/world.webp)

The Atlas brings public data together: aircraft in the air, earthquakes, fires, weather, warnings, water levels, air
quality, official cameras, satellite pictures. The closer you look, the more there is, down to the street. It says where every value comes from, how old it is and what it is worth. It runs on your own
computer, without an account, without telemetry, and also without the internet.

> **Status:** first version in development, not released. It works and is tested on Linux. Windows and macOS
> packages are prepared but have never been built. See [what is proven and what is not](docs/STATUS.md). The name is a
> working title.

## What you can do with it

![Playing a week of earthquakes, a research board, and the forecasts for Kaub](docs/images/demo.webp)

**Look.** [More from closer by](docs/ZOOM.md): from the whole Earth to a camera at a crossing. Live layers, a time line that plays the past, weather fields, a globe. Damaged or missing sources
are named, and old data is never passed off as new.

![Los Angeles with official cameras, weather, a small fire and an earthquake](docs/images/city.webp)

**Research.** Put entries on a board, compare them, write down questions and doubts. Every calculation is
linked to its inputs and can be repeated.

![Research board comparing the depth of two earthquakes](docs/images/board.webp)

**Look ahead.** Official forecasts beside a calculation of its own, each with the error it had so far.

![Water level at Kaub with two official forecasts](docs/images/forecast.webp)

**Let it watch.** Missions follow a question for days, survive restarts and never spend money.

**Ask.** A language model on your own computer looks things up with read-only tools and names its sources.
Assistants such as Claude Code or Codex can use the same tools through MCP.

![Satellite picture of Lake Mead on the map](docs/images/satellite.webp)

## Start

There are no downloads yet. From source you need Rust 1.97 and Node 22 with pnpm 10:

```bash
git clone https://github.com/dodaios/gods-eye-atlas.git && cd gods-eye-atlas
```

```bash
pnpm install && pnpm --dir apps/web build
```

```bash
cargo run --release -p atlas -- serve
```

Then open <http://127.0.0.1:8787>. To look around without contacting anybody, use
`cargo run -p atlas-lab`, which shows invented data.

| I want to … | Read |
|---|---|
| use it | [Guide](docs/GUIDE.md) |
| run it for several people | [Self-hosting](docs/SELF_HOSTING.md) |
| connect a source | [Connecting sources](docs/CONNECTORS.md) |
| use it from a program or an assistant | [REST and MCP](docs/API_AND_MCP.md) |
| know what is visible from where | [Zoom levels](docs/ZOOM.md) |
| know where the data comes from | [Data sources](docs/DATA_SOURCES.md) |
| understand or change it | [Architecture](docs/ARCHITECTURE.md), [Decisions](docs/DECISIONS.md), [Testing](docs/TESTING.md), [Contributing](CONTRIBUTING.md), [Releasing](docs/RELEASING.md) |
| know its limits | [Status](docs/STATUS.md), [Performance and costs](docs/PERFORMANCE.md), [Security and privacy](SECURITY.md) |

## What it will not do

It shows events, places and measurements, never people. There is no recognition of faces or number plates and
no tracking of single vehicles, ships, aircraft or persons, and there will not be. Aircraft have no names and leave no
trail, pictures of cameras are stored nowhere ([details](SECURITY.md#what-it-is-not-for)). Two things that happen near
each other are shown as near each other, not as cause and effect.

It is not a warning system. For decisions about safety use the official services.

## Licence

[MIT](LICENSE). The data belongs to its providers and has its own terms, see
[Data sources](docs/DATA_SOURCES.md). The licences of all included software are listed in the program under
*Settings* and in [`third-party-licences.txt`](apps/web/public/third-party-licences.txt).
