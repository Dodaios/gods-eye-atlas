# Connecting sources

First ask whether you may. A source needs terms that allow your use, a wording for the attribution and a
sensible interval. That it can be reached is not a permission.

## With a description

Most sources need no code. A manifest says where the data is and what its parts mean. This one is
complete:

```json
{
  "id": "my-weather-stations",
  "name": "My weather stations",
  "provider": "Example service",
  "license": { "name": "CC BY 4.0", "attribution": "Example service" },
  "format": "json",
  "request": { "url": "https://data.example.org/stations.json", "interval_secs": 900 },
  "mapping": {
    "items": "/stations",
    "key": "/id",
    "title": "/name",
    "longitude": "/lon",
    "latitude": "/lat",
    "time": { "from": "/observed_at" },
    "value": { "from": "/temperature_f", "unit": "°C", "scale": 0.5556, "offset": -17.78 }
  },
  "kind": "weather",
  "layer": { "title": "My stations", "style": { "color": "#8fb8de", "shape": "circle" } }
}
```

Paste it under *Integrations → Web service*, look at the preview, save and approve it. The preview asks the
address once and stores nothing. Regular fetching starts with the approval, and any change of the manifest
needs a new one. *Switch off* ends access at once.

| Field | Meaning |
|---|---|
| `mapping.*` | JSON pointers such as `/properties/name`; for CSV `/` and the column name; `{"const": "…"}` for a fixed value |
| `value.scale`, `value.offset` | conversion into `unit`, so that services with different units become comparable |
| `time.timezone`, `time.format` | for times without a zone, or written like `31.12.2026 14:00` |
| `decimal` | `"comma"` or `"point"`, if numbers are written as text |
| `mapping.series` | keeps the values as a time series; with `issued`, `p10`, `p90` as a forecast |
| `aggregate` | stores only totals per group and discards single entries before anything is saved |
| `complete` | the document lists everything; what a newer one no longer has disappears from the map |
| `request.auth` | names the credential. Its value is never part of the manifest: the desktop app asks for it, a server takes it from its [environment](SELF_HOSTING.md#keys-of-sources-and-services) |
| `policy` | what may be done with the data. Without it, nobody but administrators sees it |

Examples to copy: `data/examples/nasa-eonet.manifest.json` (a real service),
`road-closures.manifest.json` (a municipality that shares only totals per district) and
`places.manifest.json` (a file).

A manifest without the name of a licence is refused. Files from a data catalogue start with what the
catalogue says about them; check it on the page of the publisher.

## With code

A connector implements one trait:

```rust
#[async_trait]
pub trait Connector: Send + Sync {
    fn descriptor(&self) -> &SourceDescriptor;
    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError>;
}
```

`ctx.http` reaches only the hosts the descriptor declares. Return a `Batch`; storing, revisions, retries
between refreshes, backoff and the journal are done for you. Start from `connectors/usgs-earthquakes`,
the shortest one. `examples/standalone-connector` shows how to use a connector alone:

```bash
cargo run -p standalone-connector
```

The descriptor also decides how the source behaves on the map and in the database:

| Field | Meaning |
|---|---|
| `layers[].zoom` | From which zoom the layer is shown (`from`), which values matter from afar (`min_value`, pairs of zoom and value), and which layer replaces it from closer by (`replaced_by`). Add a row to [ZOOM.md](ZOOM.md); a test compares |
| `keeps` | `Versions` for values that are corrected and worth comparing, `Latest` for thousands of stations, `Nothing` for what moves: then the batch has `moving` instead of `records`, and nothing reaches the database |
| `on_demand` | For providers that answer only for a small area: size of a cell, how long an answer counts, and how many questions a day. Then `fetch_area` is called instead of `fetch`, only while somebody looks |
| `lifecycle` | `RequiresReview` keeps the source off until a person has read the conditions, which the page shows from `license` and `known_limitations` |

Rules that reviews look for:

- A damaged answer is an error, never an empty result. One bad entry is reported in `rejected`, the others
  are kept.
- Zero, missing and "not published" are three different things.
- Times are converted to UTC; tests cover the change of the clocks and midnight.
- Tests use a small real excerpt with its source, and need no network.
- Nothing about individual people, and nothing that leads to them, such as registrations or exact positions of homes.
