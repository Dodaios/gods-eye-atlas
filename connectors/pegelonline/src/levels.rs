use crate::*;
use atlas_connector::{Batch, Connector, FetchContext, FetchOutcome, Fetched, async_trait};
use serde::Deserialize;

pub struct WaterLevels {
    descriptor: SourceDescriptor,
    base: String,
    watch: Vec<String>,
}

impl Default for WaterLevels {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST, DEFAULT_WATCH)
    }
}

impl WaterLevels {
    pub fn with_base_url(base: &str, host: &str, watch: &[&str]) -> Self {
        WaterLevels { descriptor: descriptor(host), base: base.to_owned(), watch: watch.iter().map(|s| (*s).to_owned()).collect() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: LEVELS_ID.into(),
        name: "PEGELONLINE Water Levels".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Wasserstraßen- und Schifffahrtsverwaltung des Bundes".into(),
        provider_url: "https://www.pegelonline.wsv.de".into(),
        description: "Current water levels at gauges on German federal waterways, updated every 15 minutes.".into(),
        documentation_url: "https://www.pegelonline.wsv.de/webservice/dokuRestapi".into(),
        license: license(),
        coverage: germany(),
        kinds: vec![kinds::WATER_LEVEL.into()],
        update_interval_secs: 300,
        min_interval_secs: 60,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(None),
        freshness: Freshness { current_within_secs: 3600, stale_after_secs: 6 * 3600 },
        layers: vec![LayerSpec {
            id: "water-levels".into(),
            title: "Water levels".into(),
            kind: kinds::WATER_LEVEL.into(),
            group: "Hydrology".into(),
            style: LayerStyle { color: "#4cc3e8".into(), shape: "bar".into(), radius_by_value: vec![], color_by_value: vec![] },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(4.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "Values are unchecked raw measurements.".into(),
            "Levels are relative to each gauge's own zero point; values of different gauges cannot be compared directly.".into(),
        ],
    }
}

/// Reads `stations.json` with current `W` measurements.
pub fn parse_stations(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
    let stations: Vec<serde_json::Value> = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let total = stations.len();
    let mut batch = Batch::default();
    for raw in stations {
        let label = raw["shortname"].as_str().unwrap_or("station without name").to_owned();
        match serde_json::from_value::<Station>(raw).map_err(ConnectorError::schema).and_then(|s| station(s, retrieved_at)) {
            Ok(Some((record, series))) => {
                batch.data_timestamp = batch.data_timestamp.max(Some(record.event_time));
                batch.records.push(record);
                batch.series.push(series);
            }
            Ok(None) => {} // The gauge currently publishes no level.
            Err(e) => batch.rejected.push(format!("{label}: {e}")),
        }
    }
    if total > 0 && batch.records.is_empty() && !batch.rejected.is_empty() {
        return Err(ConnectorError::schema(format!("no station could be read: {}", batch.rejected[0])));
    }
    Ok(batch)
}

fn station(s: Station, retrieved_at: Timestamp) -> Result<Option<(Record, SeriesBatch)>, ConnectorError> {
    let Some(ts) = s.timeseries.iter().find(|t| t.shortname == "W") else { return Ok(None) };
    let Some((current, value)) = ts.current_measurement.as_ref().and_then(|c| c.value.map(|v| (c, v))) else { return Ok(None) };
    let at = time(&current.timestamp)?;
    let place = display_name(&s.shortname);
    let water = s.water.as_ref().map(|w| display_name(&w.longname));
    let title = match &water {
        Some(w) => format!("{place} ({w})"),
        None => place.clone(),
    };
    let mut r = Record::new(LEVELS_ID, &s.uuid, kinds::WATER_LEVEL, title, at, retrieved_at);
    r.geometry = match (s.longitude, s.latitude) {
        (Some(lon), Some(lat)) => Some(Geometry::point(lon, lat).map_err(ConnectorError::schema)?),
        _ => None,
    };
    r.published_at = Some(at);
    r.value = Some(value);
    r.unit = Some(ts.unit.clone());
    r.quality = Some("raw".into());
    r.url = Some(format!("https://www.pegelonline.wsv.de/gast/stammdaten?pegelnr={}", s.number.as_deref().unwrap_or(&s.uuid)));
    let known = |v: &Option<String>| v.clone().filter(|v| v != "unknown" && v != "commented" && v != "out-dated");
    let series = Series {
        id: format!("{LEVELS_ID}:{}:level", s.uuid),
        source_id: LEVELS_ID.into(),
        kind: SeriesKind::Observation,
        place: place.clone(),
        metric: "water_level".into(),
        title: None,
        unit: ts.unit.clone(),
        lon: s.longitude,
        lat: s.latitude,
        record_id: Some(r.id.clone()),
    };
    let r = r
        .with_attr("station", place)
        .with_attr("station_longname", display_name(&s.longname))
        .with_attr("station_shortname", s.shortname)
        .with_attr("station_number", s.number)
        .with_attr("water", water)
        .with_attr("river_km", s.km)
        .with_attr("agency", s.agency)
        .with_attr("series_id", series.id.clone())
        .with_attr("state_vs_mean_low_high", known(&current.state_mnw_mhw))
        .with_attr("state_vs_highest_navigable", known(&current.state_nsw_hsw));
    Ok(Some((r, SeriesBatch { series, points: vec![Point::observed(at, value)] })))
}

#[derive(Deserialize)]
struct Measurement {
    timestamp: String,
    value: Option<f64>,
}

/// Reads `measurements.json` of an observed series. Gaps (`null`) are dropped, zeros are kept.
pub fn parse_measurements(body: &[u8]) -> Result<Vec<Point>, ConnectorError> {
    let rows: Vec<Measurement> = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    rows.iter().filter_map(|m| m.value.map(|v| time(&m.timestamp).map(|t| Point::observed(t, v)))).collect()
}

#[async_trait]
impl Connector for WaterLevels {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let url = format!("{}/stations.json?timeseries=W&includeTimeseries=true&includeCurrentMeasurement=true", self.base);
        let mut batch = match ctx.http.get_if_changed(&url).await? {
            Fetched::NotModified => return Ok(FetchOutcome::NotModified),
            Fetched::Body(b) => parse_stations(&b, ctx.now).inspect_err(|_| ctx.http.forget(&url))?,
        };
        for name in &self.watch {
            let Some(sb) = batch.series.iter_mut().find(|s| s.series.place == display_name(name)) else {
                batch.rejected.push(format!("watched station {name} is not in the list"));
                continue;
            };
            let history = format!("{}/stations/{}/W/measurements.json?start=P31D", self.base, encode_segment(name));
            match ctx.http.get_if_changed(&history).await {
                Ok(Fetched::NotModified) => {}
                Ok(Fetched::Body(b)) => match parse_measurements(&b) {
                    Ok(points) => sb.points = points,
                    Err(e) => {
                        ctx.http.forget(&history);
                        batch.rejected.push(format!("{name} history: {e}"));
                    }
                },
                Err(ConnectorError::Offline) => return Err(ConnectorError::Offline),
                Err(e) => batch.rejected.push(format!("{name} history: {e}")),
            }
        }
        Ok(FetchOutcome::Updated(batch))
    }
}
