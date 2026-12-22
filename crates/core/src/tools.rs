//! The read-only tools that models, MCP clients and scripts share.
//!
//! A tool can look things up and calculate. None can write, reach a network address, run a query
//! language or touch the file system, so a manipulated text in some source has nothing to misuse.

use crate::{Atlas, AtlasError, RecordFilter, RecordView, Result, Viewer, places};
use async_trait::async_trait;
use atlas_ai::{SourceRef, ToolError, ToolHost, ToolOutput, ToolSpec};
use atlas_domain::*;
use atlas_storage::PointQuery;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ToolInfo {
    pub name: String,
    pub title: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ToolResult {
    pub data: Value,
    #[schemars(with = "Vec<Value>")]
    pub sources: Vec<SourceRef>,
    /// More was found than is returned.
    pub truncated: bool,
}

type Handler = Box<dyn Fn(&Atlas, &Viewer, Value) -> Result<ToolResult> + Send + Sync>;

struct Tool {
    info: ToolInfo,
    schema: jsonschema::Validator,
    run: Handler,
}

pub(crate) struct Registry(Vec<Tool>);

fn schema_of<T: JsonSchema>() -> Value {
    let mut generator = schemars::generate::SchemaSettings::draft2020_12().with(|s| s.inline_subschemas = true).into_generator();
    let mut v = generator.root_schema_for::<T>().to_value();
    if let Some(o) = v.as_object_mut() {
        o.remove("title");
        o.remove("$schema");
        // Unknown arguments are mistakes a caller should hear about.
        o.insert("additionalProperties".into(), false.into());
        o.entry("properties").or_insert_with(|| json!({}));
    }
    v
}

impl Registry {
    fn add<A: JsonSchema + DeserializeOwned + 'static>(
        &mut self,
        name: &str,
        title: &str,
        description: &str,
        run: fn(&Atlas, &Viewer, A) -> Result<ToolResult>,
    ) {
        let input_schema = schema_of::<A>();
        self.0.push(Tool {
            schema: jsonschema::validator_for(&input_schema).expect("generated schemas are valid"),
            info: ToolInfo { name: name.into(), title: title.into(), description: description.into(), input_schema },
            run: Box::new(move |atlas, viewer, args| {
                let args = serde_json::from_value(args).map_err(|e| AtlasError::Invalid(e.to_string()))?;
                run(atlas, viewer, args)
            }),
        });
    }

    #[rustfmt::skip]
    pub fn new() -> Self {
        let mut r = Registry(vec![]);
        r.add("list_data_sources", "Data sources", "Lists the connected public data sources with provider, licence, coverage and current state.", list_sources);
        r.add("get_source_status", "Source status", "State, age of the newest data, last error and next refresh of one data source.", source_status);
        r.add("list_map_layers", "Map layers", "Lists the layers of the world map and the source behind each.", list_layers);
        r.add("find_place", "Find a place", "Finds coordinates of a city or airport by name, for example `Oslo` or `Paris, France`. Works offline.", find_place);
        r.add("get_weather", "Weather now", "Model weather (NOAA GFS) nearest to the present time at a place: temperature, wind, pressure, precipitation.", weather_now);
        r.add("get_weather_forecast", "Weather forecast", "Model weather (NOAA GFS) at a place for the stored forecast times of the coming day.", weather_forecast);
        r.add("get_earthquakes", "Earthquakes", "Recent earthquakes with magnitude, depth, place and time, optionally near a place.", earthquakes);
        r.add("get_water_level", "Water level", "Newest measured water level at a German gauging station such as `Kaub`, with recent values.", water_level);
        r.add("get_water_forecast", "Water level forecast", "Official water level forecast for a German gauging station, and a separate local statistical forecast.", water_forecast);
        r.add("get_flight_status", "Flight status", "Published status of a flight by flight number at Oslo Airport. Contains no information about passengers.", flight_status);
        r.add("get_air_quality", "Air quality", "Air quality measurements near a place, if such a source is connected.", air_quality);
        r.add("get_public_alerts", "Public alerts", "Official public warnings near a place, if such a source is connected.", public_alerts);
        r.add("get_environmental_events", "Environmental events", "Natural events such as storms, wildfires and volcanoes, if such a source is connected.", environmental_events);
        r.add("list_satellite_scenes", "Satellite scenes", "Lists available satellite images with date, cloud cover and preview address.", satellite_scenes);
        r.add("compare_measurements", "Compare two records", "Calculates the difference between the same field of two stored records, for example `depth_km` of two earthquakes.", compare);
        r.add("compare_airport_with_weather", "Airport and weather", "Delays and cancellations at Oslo airport as totals beside the model weather there, with what stands out. A coincidence, never a cause.", airport_weather);
        r.add("list_time_series", "Time series", "Stored time series (measurements and official forecasts): an overview, or with a place their ids.", list_series);
        r.add("analyze_time_series", "Analyse a time series", "Range, latest value and an assessment of the most recent change of one stored time series.", analyze_series);
        r.add("get_historical_events", "State at an earlier time", "Records as they were known at an earlier time. Says so if only the order of events can be shown.", historical);
        r.add("search_records", "Search", "Full-text and filtered search over all stored records.", search);
        r.add("get_event_details", "Record details", "All published fields of one record, including its revisions.", details);
        r.add("get_event_sources", "Origin of a record", "Provider, licence, retrieval time and original page of one record.", event_sources);
        r.add("get_research_board", "Research board", "Cards and connections of a research board, or the list of boards.", research_board);
        r.add("list_available_tools", "Tools", "Lists all tools with a short description.", list_tools);
        r
    }
}

impl Atlas {
    pub fn tools(&self) -> Vec<ToolInfo> {
        self.0.tools.0.iter().map(|t| t.info.clone()).collect()
    }

    /// Validates the arguments, then runs the tool with the viewer's rights.
    pub fn call_tool(&self, viewer: &Viewer, name: &str, args: Value) -> Result<ToolResult> {
        let t = self.0.tools.0.iter().find(|t| t.info.name == name).ok_or_else(|| AtlasError::NotFound(format!("tool {name}")))?;
        let args = if args.is_null() { json!({}) } else { args };
        let problems: Vec<_> = t.schema.iter_errors(&args).take(3).map(|e| format!("{}: {e}", e.instance_path())).collect();
        if !problems.is_empty() {
            return Err(AtlasError::Invalid(problems.join("; ")));
        }
        (t.run)(self, viewer, args)
    }

    /// Runs a tool for someone outside and notes it in the journal.
    pub fn call_tool_as(&self, actor: &str, viewer: &Viewer, name: &str, args: Value) -> Result<ToolResult> {
        let started = std::time::Instant::now();
        let result = self.call_tool(viewer, name, args);
        let known = self.0.tools.0.iter().any(|t| t.info.name == name);
        let mut a =
            Activity::new(Stream::Agent, actor, "tool", format!("Called {}", if known { name } else { "an unknown tool" }), self.now());
        a.duration_ms = Some(started.elapsed().as_millis() as u64);
        if let Err(e) = &result {
            a.outcome = Outcome::Failed;
            a.error = Some(e.to_string());
        }
        self.log(vec![a]);
        result
    }

    /// The tools as a model sees them, with the rights of `viewer`.
    pub(crate) fn tool_host(&self, viewer: Viewer) -> impl ToolHost + use<> {
        Host { atlas: self.clone(), viewer }
    }
}

struct Host {
    atlas: Atlas,
    viewer: Viewer,
}

#[async_trait]
impl ToolHost for Host {
    fn tools(&self) -> Vec<ToolSpec> {
        // A small model chooses better from a short list; these add nothing to an answer.
        const LEFT_OUT: [&str; 4] = ["list_available_tools", "list_map_layers", "get_source_status", "get_event_sources"];
        let specs = self.atlas.tools().into_iter().filter(|t| !LEFT_OUT.contains(&t.name.as_str()));
        specs.map(|t| ToolSpec { name: t.name, description: t.description, input_schema: t.input_schema, output_schema: None }).collect()
    }

    async fn call(&self, name: &str, args: Value) -> Result<ToolOutput, ToolError> {
        let (name, viewer) = (name.to_owned(), self.viewer.clone());
        let r = self.atlas.blocking(move |a| a.call_tool(&viewer, &name, args)).await;
        r.map(|r| ToolOutput { data: r.data, sources: r.sources, truncated: r.truncated }).map_err(|e| match e {
            AtlasError::Forbidden(m) => ToolError::Denied(m),
            AtlasError::Invalid(m) => ToolError::InvalidArguments(m),
            other => ToolError::Failed(other.to_string()),
        })
    }
}

// --- arguments

#[derive(Deserialize, JsonSchema)]
struct Nothing {}

#[derive(Deserialize, JsonSchema)]
struct SourceArg {
    source_id: String,
}

#[derive(Deserialize, JsonSchema)]
struct RecordArg {
    record_id: String,
}

#[derive(Deserialize, JsonSchema)]
struct PlaceArg {
    /// Name of a city or airport.
    name: String,
    #[schemars(range(min = 1, max = 20))]
    limit: Option<usize>,
}

/// A place by name or by coordinates.
#[derive(Deserialize, JsonSchema)]
struct WhereArg {
    /// Name of a city or airport.
    place: Option<String>,
    #[schemars(range(min = -180, max = 180))]
    longitude: Option<f64>,
    #[schemars(range(min = -90, max = 90))]
    latitude: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
struct NearArg {
    /// Name of a city or airport; without a place the whole world is searched.
    place: Option<String>,
    #[schemars(range(min = -180, max = 180))]
    longitude: Option<f64>,
    #[schemars(range(min = -90, max = 90))]
    latitude: Option<f64>,
    /// Default 500.
    #[schemars(range(min = 1, max = 5000))]
    radius_km: Option<f64>,
    #[schemars(range(min = 1, max = 50))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct QuakeArg {
    /// How far to look back; default 168 (one week).
    #[schemars(range(min = 1, max = 8760))]
    hours: Option<u32>,
    #[schemars(range(min = -2, max = 10))]
    min_magnitude: Option<f64>,
    /// Name of a city; without a place the whole world is searched.
    place: Option<String>,
    #[schemars(range(min = -180, max = 180))]
    longitude: Option<f64>,
    #[schemars(range(min = -90, max = 90))]
    latitude: Option<f64>,
    /// Default 500.
    #[schemars(range(min = 1, max = 5000))]
    radius_km: Option<f64>,
    /// Default `newest`.
    order: Option<Order>,
    #[schemars(range(min = 1, max = 50))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Order {
    Newest,
    Strongest,
}

#[derive(Deserialize, JsonSchema)]
struct StationArg {
    /// Name of the station, for example `Kaub`.
    station: String,
    /// Hours of past values, or of forecast; default 24.
    #[schemars(range(min = 1, max = 336))]
    hours: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
struct FlightArg {
    /// For example `SK1467`.
    flight_number: String,
    /// Operating date in Oslo as YYYY-MM-DD; default is every stored date.
    date: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SceneArg {
    place: Option<String>,
    #[schemars(range(min = 0, max = 100))]
    max_cloud_cover: Option<f64>,
    #[schemars(range(min = 1, max = 50))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct CompareArg {
    first_record_id: String,
    second_record_id: String,
    /// `value` or an attribute with a number, such as `depth_km`. Default `value`.
    field: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SeriesArg {
    series_id: String,
    /// Default 168.
    #[schemars(range(min = 1, max = 1440))]
    hours: Option<u32>,
}

#[derive(Deserialize, JsonSchema)]
struct HistoryArg {
    /// The earlier time, for example 2026-12-20T06:00:00Z.
    as_of: Timestamp,
    /// Record kinds such as `earthquake` or `water_level`.
    #[serde(default)]
    kinds: Vec<String>,
    /// Only events of this many hours before `as_of`.
    #[schemars(range(min = 1, max = 8760))]
    hours: Option<u32>,
    #[schemars(range(min = 1, max = 50))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct SearchArg {
    text: Option<String>,
    #[serde(default)]
    kinds: Vec<String>,
    from: Option<Timestamp>,
    to: Option<Timestamp>,
    min_value: Option<f64>,
    #[schemars(range(min = 1, max = 50))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
struct PlaceFilterArg {
    /// Part of the name of a place, for example `Kaub`.
    place: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct BoardArg {
    /// Without an id the boards are listed.
    board_id: Option<String>,
}

// --- helpers

fn result(data: Value, sources: Vec<SourceRef>, truncated: bool) -> Result<ToolResult> {
    Ok(ToolResult { data, sources, truncated })
}

fn source_ref(a: &Atlas, r: &RecordView) -> SourceRef {
    let d = a.descriptor(&r.record.source_id).ok();
    SourceRef {
        source_id: r.record.source_id.clone(),
        title: r.record.title.clone(),
        url: r.record.url.clone().or_else(|| d.as_ref().map(|d| d.provider_url.clone())),
        attribution: a.attribution([r.record.source_id.clone()]).pop().map(|a| a.text),
        observed_at: Some(r.record.event_time),
        retrieved_at: Some(r.record.retrieved_at),
    }
}

/// A source as such, where a result repeats something of it without naming a record.
fn whole_source(a: &Atlas, id: &str) -> Option<SourceRef> {
    let d = a.descriptor(id).ok()?;
    let attribution = a.attribution([id.to_owned()]).pop().map(|a| a.text);
    Some(SourceRef {
        source_id: id.to_owned(),
        title: d.name,
        url: Some(d.provider_url),
        attribution,
        observed_at: None,
        retrieved_at: None,
    })
}

fn position(place: &Option<String>, lon: Option<f64>, lat: Option<f64>) -> Result<Option<(String, [f64; 2])>> {
    match (place, lon, lat) {
        (_, Some(x), Some(y)) => Ok(Some((format!("{y:.3}, {x:.3}"), [x, y]))),
        (Some(p), ..) => {
            let hit = places::find(p, 1).pop().ok_or_else(|| AtlasError::NotFound(format!("the place “{p}”")))?;
            Ok(Some((format!("{}, {}", hit.name, hit.country), [hit.lon, hit.lat])))
        }
        (None, None, None) => Ok(None),
        _ => Err(AtlasError::Invalid("longitude and latitude belong together".into())),
    }
}

fn around([lon, lat]: [f64; 2], km: f64) -> BBox {
    let dy = km / 111.0;
    let dx = (dy / lat.to_radians().cos().max(0.02)).min(180.0);
    let wrap = |x: f64| if dx >= 180.0 { x.clamp(-180.0, 180.0) } else { normalize_longitude(x) };
    BBox { west: wrap(lon - dx), south: (lat - dy).max(-90.0), east: wrap(lon + dx), north: (lat + dy).min(90.0) }
}

fn compact(r: &RecordView) -> Value {
    let x = &r.record;
    let mut v = json!({"id": x.id, "title": x.title, "time": x.event_time});
    for (key, value) in [
        ("value", json!(x.value)),
        ("unit", json!(x.unit)),
        ("quality", json!(x.quality)),
        ("valid_from", json!(x.valid_from)),
        ("valid_to", json!(x.valid_to)),
    ] {
        if !value.is_null() {
            v[key] = value;
        }
    }
    if r.simulated {
        v["simulated"] = json!(true);
    }
    if let Some(g) = &x.geometry {
        let [lon, lat] = g.center();
        v["longitude"] = json!(lon);
        v["latitude"] = json!(lat);
    }
    v
}

/// A record and its distance from the place asked about, in kilometres.
type Nearby = (RecordView, Option<f64>);

/// Records of one kind near a place, nearest filter applied exactly after the box search.
fn near(a: &Atlas, v: &Viewer, f: RecordFilter, at: Option<[f64; 2]>, km: f64, limit: usize) -> Result<(Vec<Nearby>, bool)> {
    let list = a.records(v, &RecordFilter { bbox: at.map(|p| around(p, km)).or(f.bbox), limit: Some(1000), ..f })?;
    let more = list.next.is_some();
    let mut hits: Vec<_> = list
        .items
        .into_iter()
        .map(|r| {
            let d = at.and_then(|p| Some((haversine_km(p, r.record.geometry.as_ref()?.center()) * 10.0).round() / 10.0));
            (r, d)
        })
        .filter(|(_, d)| at.is_none() || d.is_some_and(|d| d <= km))
        .collect();
    let truncated = more || hits.len() > limit;
    hits.truncate(limit);
    Ok((hits, truncated))
}

/// The answer for a subject nobody reports on here. "No source" must never read like "no events".
fn kind_near(a: &Atlas, v: &Viewer, kinds: &[&str], what: &str, q: NearArg) -> Result<ToolResult> {
    let connected = a.sources(v)?.into_iter().any(|s| s.status.enabled && s.descriptor.kinds.iter().any(|k| kinds.contains(&k.as_str())));
    if !connected {
        return result(
            json!({"available": false, "reason": format!("No source of {what} is connected and enabled. This says nothing about whether there are any.")}),
            vec![],
            false,
        );
    }
    let at = position(&q.place, q.longitude, q.latitude)?;
    let f = RecordFilter { kinds: kinds.iter().map(|k| (*k).to_owned()).collect(), valid_at: Some(a.now()), ..Default::default() };
    let (hits, truncated) = near(a, v, f, at.as_ref().map(|p| p.1), q.radius_km.unwrap_or(500.0), q.limit.unwrap_or(20))?;
    let sources = hits.iter().map(|(r, _)| source_ref(a, r)).collect();
    let rows: Vec<_> = hits.iter().map(|(r, d)| with_distance(compact(r), *d)).collect();
    result(json!({"available": true, "near": at.map(|p| p.0), "count": rows.len(), "records": rows}), sources, truncated)
}

fn with_distance(mut v: Value, d: Option<f64>) -> Value {
    if let Some(d) = d {
        v["distance_km"] = json!(d);
    }
    v
}

// --- tools

fn list_sources(a: &Atlas, v: &Viewer, _: Nothing) -> Result<ToolResult> {
    let rows: Vec<_> = a
        .sources(v)?
        .into_iter()
        .map(|s| {
            json!({"id": s.descriptor.id, "name": s.descriptor.name, "provider": s.descriptor.provider, "licence": s.descriptor.license.name,
                "coverage": s.descriptor.coverage.description, "kinds": s.descriptor.kinds, "state": s.status.state, "records": s.status.record_count})
        })
        .collect();
    result(json!({ "sources": rows }), vec![], false)
}

fn source_status(a: &Atlas, v: &Viewer, q: SourceArg) -> Result<ToolResult> {
    let d = a.check(v, &q.source_id)?;
    let s = a.status(&d)?;
    result(json!({"name": d.name, "status": s, "known_limitations": d.known_limitations}), vec![], false)
}

fn list_layers(a: &Atlas, v: &Viewer, _: Nothing) -> Result<ToolResult> {
    let rows: Vec<_> = a
        .layers(v)?
        .into_iter()
        .map(|l| json!({"id": l.spec.id, "title": l.spec.title, "kind": l.spec.kind, "source_id": l.source_id, "state": l.state}))
        .collect();
    result(json!({ "layers": rows }), vec![], false)
}

fn find_place(_: &Atlas, _: &Viewer, q: PlaceArg) -> Result<ToolResult> {
    let hits = places::find(&q.name, q.limit.unwrap_or(5));
    result(json!({ "places": hits }), vec![], false)
}

fn weather_source(a: &Atlas, values: &[crate::WeatherValue]) -> Vec<SourceRef> {
    let first = values.first();
    let d = first.and_then(|w| a.descriptor(&w.source_id).ok());
    d.zip(first)
        .map(|(d, w)| SourceRef {
            source_id: d.id,
            title: format!("{} run of {}", d.name, w.issued.format("%Y-%m-%d %H:%M UTC")),
            url: Some(d.provider_url),
            attribution: Some(d.license.attribution),
            observed_at: Some(w.issued),
            retrieved_at: None,
        })
        .into_iter()
        .collect()
}

fn no_weather() -> Result<ToolResult> {
    result(json!({"available": false, "reason": "No weather model data is stored for this time."}), vec![], false)
}

fn weather_now(a: &Atlas, v: &Viewer, q: WhereArg) -> Result<ToolResult> {
    let (name, at) =
        position(&q.place, q.longitude, q.latitude)?.ok_or_else(|| AtlasError::Invalid("name a place or give coordinates".into()))?;
    let w = a.weather_at(v, at, None)?;
    if w.is_empty() {
        return no_weather();
    }
    let values: Vec<_> = w.iter().map(|w| json!({"what": w.label, "value": w.value, "unit": w.unit})).collect();
    let data = json!({"available": true, "place": name, "valid_at": w[0].valid_at, "model_run": w[0].issued, "values": values,
        "note": "Values of a weather model with a grid of about 100 km, not measurements at the place."});
    result(data, weather_source(a, &w), false)
}

fn weather_forecast(a: &Atlas, v: &Viewer, q: WhereArg) -> Result<ToolResult> {
    let (name, at) =
        position(&q.place, q.longitude, q.latitude)?.ok_or_else(|| AtlasError::Invalid("name a place or give coordinates".into()))?;
    let times: BTreeSet<_> = a.grids(v)?.into_iter().map(|g| g.valid_at).collect();
    let (mut rows, mut sources) = (Vec::new(), Vec::new());
    for t in times {
        let w = a.weather_at(v, at, Some(t))?;
        let exact: Vec<_> = w.into_iter().filter(|w| w.valid_at == t).collect();
        if sources.is_empty() {
            sources = weather_source(a, &exact);
        }
        rows.push(json!({"valid_at": t, "values": exact.iter().map(|w| json!({"what": w.label, "value": w.value, "unit": w.unit})).collect::<Vec<_>>()}));
    }
    if rows.is_empty() {
        return no_weather();
    }
    result(
        json!({"available": true, "place": name, "times": rows, "note": "Values of a weather model with a grid of about 100 km."}),
        sources,
        false,
    )
}

fn earthquakes(a: &Atlas, v: &Viewer, q: QuakeArg) -> Result<ToolResult> {
    let at = position(&q.place, q.longitude, q.latitude)?;
    let hours = q.hours.unwrap_or(168);
    let from = a.now() - Duration::hours(i64::from(hours));
    let f = RecordFilter { kinds: vec![kinds::EARTHQUAKE.into()], from: Some(from), min_value: q.min_magnitude, ..Default::default() };
    let limit = q.limit.unwrap_or(10);
    let strongest = q.order == Some(Order::Strongest);
    let (mut hits, mut truncated) =
        near(a, v, f, at.as_ref().map(|p| p.1), q.radius_km.unwrap_or(500.0), if strongest { 1000 } else { limit })?;
    let found = hits.len();
    if strongest {
        hits.sort_by(|a, b| b.0.record.value.unwrap_or(f64::MIN).total_cmp(&a.0.record.value.unwrap_or(f64::MIN)));
        truncated |= hits.len() > limit;
        hits.truncate(limit);
    }
    let sources = hits.iter().map(|(r, _)| source_ref(a, r)).collect();
    let rows: Vec<_> = hits
        .iter()
        .map(|(r, d)| {
            let mut row = with_distance(compact(r), *d);
            row["magnitude"] = row["value"].take();
            row.as_object_mut().map(|o| (o.remove("value"), o.remove("unit")));
            for k in ["depth_km", "magnitude_type", "place"] {
                row[k] = r.record.attributes.get(k).cloned().unwrap_or(Value::Null);
            }
            row
        })
        .collect();
    result(json!({"since": from, "near": at.map(|p| p.0), "found": found, "earthquakes": rows}), sources, truncated)
}

fn station(a: &Atlas, v: &Viewer, kind: SeriesKind, name: &str) -> Result<Series> {
    let all: Vec<_> = a.list_series(v)?.into_iter().filter(|s| s.metric == "water_level" && s.kind == kind).collect();
    let wanted = name.trim().to_lowercase();
    let hit =
        all.iter().find(|s| s.place.to_lowercase() == wanted).or_else(|| all.iter().find(|s| s.place.to_lowercase().starts_with(&wanted)));
    let known = || all.iter().map(|s| s.place.as_str()).take(40).collect::<Vec<_>>().join(", ");
    hit.cloned().ok_or_else(|| AtlasError::NotFound(format!("a stored series for “{name}” (available: {})", known())))
}

fn series_source(a: &Atlas, s: &Series, at: Option<Timestamp>) -> Vec<SourceRef> {
    let d = a.descriptor(&s.source_id).ok();
    d.map(|d| SourceRef {
        source_id: d.id,
        title: format!("{} · {}", d.name, s.place),
        url: Some(d.provider_url),
        attribution: Some(d.license.attribution),
        observed_at: at,
        retrieved_at: None,
    })
    .into_iter()
    .collect()
}

/// At most `n` values, always with the first and the last.
fn thin(points: &[Point], n: usize) -> Vec<Point> {
    let step = points.len().div_ceil(n).max(1);
    let mut out: Vec<_> = points.iter().rev().step_by(step).copied().collect();
    out.reverse();
    if let (Some(first), Some(o)) = (points.first(), out.first())
        && first.at != o.at
    {
        out.insert(0, *first);
    }
    out
}

/// Two decimals: more would be noise of a calculation, and every digit costs a model time.
fn tidy(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn water_level(a: &Atlas, v: &Viewer, q: StationArg) -> Result<ToolResult> {
    // Every gauge has a record; only watched ones also have a stored series.
    match station(a, v, SeriesKind::Observation, &q.station) {
        Ok(s) => {
            let from = a.now() - Duration::hours(i64::from(q.hours.unwrap_or(24)));
            let p = a.series(v, &s.id, &PointQuery { from: Some(from), ..Default::default() })?.points;
            let last = p.last().copied();
            let data = json!({"station": s.place, "unit": s.unit, "series_id": s.id, "latest": last.map(|p| json!({"time": p.at, "value": p.value})),
                "values": thin(&p, 12).iter().map(|p| json!([p.at, tidy(p.value)])).collect::<Vec<_>>(),
                "note": "Height above the station's own zero point, not the depth of the river."});
            result(data, series_source(a, &s, last.map(|p| p.at)), false)
        }
        Err(not_found) => {
            let f = RecordFilter {
                kinds: vec![kinds::WATER_LEVEL.into()],
                text: Some(q.station.clone()),
                limit: Some(5),
                ..Default::default()
            };
            let list = a.records(v, &f)?;
            if list.items.is_empty() {
                return Err(not_found);
            }
            let sources = list.items.iter().map(|r| source_ref(a, r)).collect();
            result(
                json!({"stations": list.items.iter().map(compact).collect::<Vec<_>>(), "note": "No history is stored for these stations."}),
                sources,
                false,
            )
        }
    }
}

/// A predicted value as one line. A small model keeps apart what stands in one line; from nested
/// objects it takes the number of another day.
fn predicted(p: &Point, unit: &str) -> String {
    let range = p.p10.zip(p.p90).map(|(lo, hi)| format!(", 80 % range {} to {} {unit}", tidy(lo), tidy(hi))).unwrap_or_default();
    format!("{}: {} {unit}{range}", p.at.format("%Y-%m-%d %H:%M UTC"), tidy(p.value))
}

fn water_forecast(a: &Atlas, v: &Viewer, q: StationArg) -> Result<ToolResult> {
    let s = station(a, v, SeriesKind::Observation, &q.station)?;
    let f = a.forecast(v, &s.id, q.hours.unwrap_or(24), None)?;
    let lines = |points: &[Point], n: usize| thin(points, n).iter().map(|p| predicted(p, &s.unit)).collect::<Vec<_>>();
    let mut sources = series_source(a, &s, f.observed.points.last().map(|p| p.at));
    let mut official = serde_json::Map::new();
    for o in &f.official {
        let issued = o.points.first().and_then(|p| p.issued);
        sources.extend(series_source(a, &o.series, issued));
        let mut title = o.series.title.clone().unwrap_or_else(|| "Forecast".into());
        if official.contains_key(&title) {
            title = format!("{title} ({})", o.series.source_id); // Two providers may use the same words.
        }
        official.insert(
            title,
            json!({"issued": issued, "last_day": o.points.last().map(|p| predicted(p, &s.unit)), "values": lines(&o.points, 8)}),
        );
    }
    let mut data = json!({"station": s.place, "latest_measured": f.observed.points.last().map(|p| format!("{}: {} {}", p.at.format("%Y-%m-%d %H:%M UTC"), tidy(p.value), s.unit))});
    // Two predictions of the same thing invite a mix-up, so the own one is given only where it is
    // the only one.
    match &f.local {
        _ if !official.is_empty() => {
            data["official"] = official.into();
            data["note"] = json!("Published by the provider. A separate statistical forecast is shown on the page Forecasts.");
        }
        Some(l) => {
            data["statistical"] = json!({"method": l.model.description, "issued": l.issued, "mean_absolute_error": tidy(l.performance.overall.mae), "values": lines(&l.points, 8)});
            data["note"] = json!(
                "There is no official forecast for this station. This one only continues past values and knows nothing about rain or snow."
            );
        }
        None => data["unavailable"] = json!(f.local_unavailable),
    }
    result(data, sources, false)
}

fn airport_weather(a: &Atlas, v: &Viewer, _: Nothing) -> Result<ToolResult> {
    let f = RecordFilter { kinds: vec!["airport_activity".into()], limit: Some(1), ..Default::default() };
    let Some(r) = a.records(v, &f)?.items.into_iter().next() else {
        return result(json!({"available": false, "note": "No airport is connected."}), vec![], false);
    };
    let w = a.weather_beside(v, &r.record.id)?;
    let mut sources = vec![source_ref(a, &r)];
    sources.extend(weather_source(a, &w.weather));
    let mut data = serde_json::to_value(w).map_err(|e| AtlasError::Internal(e.to_string()))?;
    data["note"] = json!("Same place and time only. Whether the weather is the reason was not examined. The weather comes from a model.");
    result(data, sources, false)
}

fn flight_status(a: &Atlas, v: &Viewer, q: FlightArg) -> Result<ToolResult> {
    let number: String = q.flight_number.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    if number.len() < 3 {
        return Err(AtlasError::Invalid("a flight number has at least three characters".into()));
    }
    let f = RecordFilter { kinds: vec![kinds::FLIGHT.into()], text: Some(number.clone()), limit: Some(100), ..Default::default() };
    let hits: Vec<_> = a
        .records(v, &f)?
        .items
        .into_iter()
        .filter(|r| r.record.attributes.get("flight_number").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(&number)))
        .filter(|r| q.date.is_none() || r.record.attributes.get("operating_date").and_then(Value::as_str) == q.date.as_deref())
        .take(10)
        .collect();
    let rows: Vec<_> = hits.iter().map(|r| json!({"title": r.record.title, "id": r.record.id, "fields": r.record.attributes})).collect();
    let note = "Only flights at Oslo Airport within the stored period are known. No status means the airport has published none.";
    result(json!({"flight_number": number, "flights": rows, "note": note}), hits.iter().map(|r| source_ref(a, r)).collect(), false)
}

fn air_quality(a: &Atlas, v: &Viewer, q: NearArg) -> Result<ToolResult> {
    kind_near(a, v, &["air_quality"], "air quality measurements", q)
}

fn public_alerts(a: &Atlas, v: &Viewer, q: NearArg) -> Result<ToolResult> {
    kind_near(a, v, &["public_alert"], "official public warnings", q)
}

fn environmental_events(a: &Atlas, v: &Viewer, q: NearArg) -> Result<ToolResult> {
    kind_near(a, v, &[kinds::NATURAL_EVENT], "environmental events", q)
}

fn satellite_scenes(a: &Atlas, v: &Viewer, q: SceneArg) -> Result<ToolResult> {
    let at = position(&q.place, None, None)?;
    let f = RecordFilter { kinds: vec![kinds::SATELLITE_SCENE.into()], ..Default::default() };
    let (hits, truncated) = near(a, v, f, at.as_ref().map(|p| p.1), 120.0, 1000)?;
    let clear = |r: &RecordView| {
        q.max_cloud_cover.is_none_or(|m| r.record.attributes.get("cloud_cover").and_then(Value::as_f64).is_some_and(|c| c <= m))
    };
    let hits: Vec<_> = hits.into_iter().map(|h| h.0).filter(clear).collect();
    let limit = q.limit.unwrap_or(10);
    let rows: Vec<_> = hits
        .iter()
        .take(limit)
        .map(|r| {
            let mut row = compact(r);
            for k in ["platform", "tile", "cloud_cover", "thumbnail_url"] {
                row[k] = r.record.attributes.get(k).cloned().unwrap_or(Value::Null);
            }
            row
        })
        .collect();
    let sources = hits.iter().take(limit).map(|r| source_ref(a, r)).collect();
    result(
        json!({"near": at.map(|p| p.0), "scenes": rows, "note": "Only scenes over the configured study areas are stored."}),
        sources,
        truncated || hits.len() > limit,
    )
}

fn compare(a: &Atlas, v: &Viewer, q: CompareArg) -> Result<ToolResult> {
    let c = a.compare_records(v, &q.first_record_id, &q.second_record_id, q.field.as_deref().unwrap_or("value"))?;
    let sources =
        [&q.first_record_id, &q.second_record_id].into_iter().map(|id| Ok(source_ref(a, &a.record(v, id)?))).collect::<Result<_>>()?;
    result(serde_json::to_value(c).map_err(|e| AtlasError::Internal(e.to_string()))?, sources, false)
}

/// Each source once, however many series it has.
fn one_each(mut all: Vec<SourceRef>) -> Vec<SourceRef> {
    let mut seen = BTreeSet::new();
    all.retain(|s| seen.insert(s.source_id.clone()));
    all
}

fn list_series(a: &Atlas, v: &Viewer, q: PlaceFilterArg) -> Result<ToolResult> {
    let all = a.list_series(v)?;
    if let Some(place) = q.place {
        let wanted = place.trim().to_lowercase();
        let hits: Vec<_> = all.iter().filter(|s| s.place.to_lowercase().contains(&wanted)).collect();
        let rows: Vec<_> = hits
            .iter()
            .take(30)
            .map(|s| json!({"id": s.id, "place": s.place, "metric": s.metric, "unit": s.unit, "kind": s.kind}))
            .collect();
        let sources = hits.iter().take(30).flat_map(|s| series_source(a, s, None)).collect();
        return result(json!({ "series": rows }), one_each(sources), hits.len() > 30);
    }
    // Ids are long, so the overview has only names.
    let mut groups = BTreeMap::<(String, String), Vec<&str>>::new();
    for s in all.iter().take(200) {
        let kind = json!(s.kind).as_str().unwrap_or_default().to_owned();
        groups.entry((format!("{} ({})", s.metric, s.unit), kind)).or_default().push(&s.place);
    }
    let rows: Vec<_> =
        groups.into_iter().map(|((metric, kind), places)| json!({"metric": metric, "kind": kind, "places": places})).collect();
    result(
        json!({"available": rows, "note": "Name a place to get the ids of its series."}),
        one_each(all.iter().take(200).flat_map(|s| series_source(a, s, None)).collect()),
        all.len() > 200,
    )
}

fn analyze_series(a: &Atlas, v: &Viewer, q: SeriesArg) -> Result<ToolResult> {
    let from = a.now() - Duration::hours(i64::from(q.hours.unwrap_or(168)));
    let s = a.series(v, &q.series_id, &PointQuery { from: Some(from), latest_issue: true, ..Default::default() })?;
    if s.points.is_empty() {
        return result(json!({"place": s.series.place, "count": 0, "note": "No values are stored for this period."}), vec![], false);
    }
    let by = |cmp: fn(&f64, &f64) -> bool| s.points.iter().copied().reduce(|a, b| if cmp(&b.value, &a.value) { b } else { a });
    let (lowest, highest) = (by(|a, b| a < b), by(|a, b| a > b));
    let mean = s.points.iter().map(|p| p.value).sum::<f64>() / s.points.len() as f64;
    let show = |p: Option<Point>| p.map(|p| json!({"time": p.at, "value": p.value}));
    let change = atlas_forecast::detect_change(&s.points, Duration::hours(24), &s.series.unit);
    let data = json!({
        "place": s.series.place, "metric": s.series.metric, "unit": s.series.unit, "from": from, "count": s.points.len(),
        "latest": show(s.points.last().copied()), "lowest": show(lowest), "highest": show(highest), "mean": (mean * 100.0).round() / 100.0,
        "change_over_24_hours": change.as_ref().ok().map(|c| json!({"change": c.change, "class": c.class, "typical_change": c.typical_change, "z_score": c.z_score, "text": c.sentence})),
        "change_unavailable": change.err().map(|e| e.to_string()),
    });
    result(data, series_source(a, &s.series, s.points.last().map(|p| p.at)), false)
}

fn historical(a: &Atlas, v: &Viewer, q: HistoryArg) -> Result<ToolResult> {
    if q.as_of > a.now() {
        return Err(AtlasError::Invalid("as_of lies in the future".into()));
    }
    let limit = q.limit.unwrap_or(20);
    let f = RecordFilter {
        kinds: q.kinds,
        as_of: Some(q.as_of),
        from: q.hours.map(|h| crate::read::hours_before(q.as_of, i64::from(h))).transpose()?,
        to: q.hours.map(|_| q.as_of),
        limit: Some(limit),
        ..Default::default()
    };
    let list = a.records(v, &f)?;
    let note = match list.time_basis {
        crate::TimeBasis::EventChronology => {
            "This installation was not recording yet. The events are in the order they happened, with values as known today."
        }
        _ => "Values as they were known at that time.",
    };
    let sources = list.items.iter().map(|r| source_ref(a, r)).collect();
    result(
        json!({"as_of": q.as_of, "basis": list.time_basis, "note": note, "not_connected_yet": list.without_history, "records": list.items.iter().map(compact).collect::<Vec<_>>()}),
        sources,
        list.next.is_some(),
    )
}

fn search(a: &Atlas, v: &Viewer, q: SearchArg) -> Result<ToolResult> {
    let f = RecordFilter {
        text: q.text,
        kinds: q.kinds,
        from: q.from,
        to: q.to,
        min_value: q.min_value,
        limit: Some(q.limit.unwrap_or(20)),
        ..Default::default()
    };
    let list = a.records(v, &f)?;
    let sources = list.items.iter().map(|r| source_ref(a, r)).collect();
    result(json!({"records": list.items.iter().map(compact).collect::<Vec<_>>()}), sources, list.next.is_some())
}

fn details(a: &Atlas, v: &Viewer, q: RecordArg) -> Result<ToolResult> {
    let r = a.record(v, &q.record_id)?;
    let revisions: Vec<_> = a
        .revisions(v, &q.record_id)?
        .iter()
        .map(|r| json!({"revision": r.revision, "known_from": r.known_from, "changed": r.changed}))
        .collect();
    let sources = vec![source_ref(a, &r)];
    result(json!({"record": r, "revisions": revisions}), sources, false)
}

fn event_sources(a: &Atlas, v: &Viewer, q: RecordArg) -> Result<ToolResult> {
    let r = a.record(v, &q.record_id)?;
    let d = a.descriptor(&r.record.source_id)?;
    let data = json!({"record_id": r.record.id, "source": d.name, "provider": d.provider, "provider_url": d.provider_url, "documentation": d.documentation_url,
        "licence": d.license, "original_page": r.record.url, "published_at": r.record.published_at, "retrieved_at": r.record.retrieved_at,
        "last_confirmed_at": r.verified_at, "revision": r.revision, "known_limitations": d.known_limitations});
    result(data, vec![source_ref(a, &r)], false)
}

fn research_board(a: &Atlas, v: &Viewer, q: BoardArg) -> Result<ToolResult> {
    if !v.boards {
        return Err(AtlasError::Forbidden("boards are not shared with this client".into()));
    }
    let Some(id) = q.board_id else {
        return result(json!({ "boards": a.boards()? }), vec![], false);
    };
    let b = a.board(v, &id)?;
    let cards: Vec<_> = b
        .nodes
        .iter()
        .map(|n| json!({"id": n.node.id, "type": n.node.node_type, "class": n.node.class, "title": n.node.title, "text": n.node.body, "record_id": n.node.record_id, "outdated": n.outdated}))
        .collect();
    let links: Vec<_> = b
        .edges
        .iter()
        .map(|e| json!({"from": e.from, "to": e.to, "relation": e.relation, "status": e.status, "reason": e.justification}))
        .collect();
    let used: BTreeSet<_> = b.nodes.iter().flat_map(|n| n.node.source_id.iter().chain(&n.node.derived_from)).collect();
    let sources = used.into_iter().filter_map(|id| whole_source(a, id)).collect();
    result(json!({"title": b.board.title, "description": b.board.description, "cards": cards, "connections": links}), sources, false)
}

fn list_tools(a: &Atlas, _: &Viewer, _: Nothing) -> Result<ToolResult> {
    result(
        json!({"tools": a.tools().iter().map(|t| json!({"name": t.name, "description": t.description})).collect::<Vec<_>>()}),
        vec![],
        false,
    )
}
