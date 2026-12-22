use crate::*;
use atlas_connector::{Batch, Connector, FetchContext, FetchOutcome, Fetched, async_trait};
use serde::Deserialize;

pub struct WaterForecasts {
    descriptor: SourceDescriptor,
    base: String,
    watch: Vec<String>,
}

impl Default for WaterForecasts {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST, DEFAULT_WATCH)
    }
}

impl WaterForecasts {
    pub fn with_base_url(base: &str, host: &str, watch: &[&str]) -> Self {
        WaterForecasts { descriptor: descriptor(host), base: base.to_owned(), watch: watch.iter().map(|s| (*s).to_owned()).collect() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: FORECAST_ID.into(),
        name: "PEGELONLINE Water-Level Forecasts".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Bundesanstalt für Gewässerkunde / WSV".into(),
        provider_url: "https://www.pegelonline.wsv.de".into(),
        description: "Official water-level forecasts for selected gauges, with their initialisation time.".into(),
        documentation_url: "https://www.pegelonline.wsv.de/webservice/dokuRestapi".into(),
        license: license(),
        coverage: germany(),
        kinds: vec![kinds::WATER_FORECAST.into()],
        update_interval_secs: 1800,
        min_interval_secs: 300,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(None),
        freshness: Freshness { current_within_secs: 30 * 3600, stale_after_secs: 60 * 3600 },
        layers: vec![LayerSpec {
            id: "water-forecasts".into(),
            title: "Water-level forecasts".into(),
            kind: kinds::WATER_FORECAST.into(),
            group: "Hydrology".into(),
            style: LayerStyle { color: "#8fd6c4".into(), shape: "triangle".into(), radius_by_value: vec![], color_by_value: vec![] },
            visible_by_default: false,
            window_hours: None,
            zoom: ZoomRule::from(5.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "Only some gauges have a published forecast.".into(),
            "In the short-range forecast the provider calls the later values estimates.".into(),
            "A range (P10 to P90) is published only with the outlook for 14 days.".into(),
        ],
    }
}

/// The provider publishes two forecasts for some gauges: every two hours for two to four days, and
/// one value a day for two weeks with the range in which it may lie.
const KINDS: [Kind; 2] = [
    Kind { code: "WV", suffix: "level", title: "Short-range forecast" },
    Kind { code: "14TWVH", suffix: "level-14-days", title: "Outlook for 14 days" },
];

struct Kind {
    /// Name of the time series at the provider.
    code: &'static str,
    suffix: &'static str,
    title: &'static str,
}

#[derive(Deserialize)]
struct Row {
    initialized: Option<String>,
    timestamp: String,
    /// The median, where percentiles are given as well.
    value: Option<f64>,
    percentile10: Option<f64>,
    percentile90: Option<f64>,
    r#type: Option<String>,
}

/// Forecast points plus the time from which the provider calls its values an estimate.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    pub points: Vec<Point>,
    pub estimate_from: Option<Timestamp>,
}

/// Reads `measurements.json` of a `WV` or `14TWVH` series.
pub fn parse_forecast(body: &[u8]) -> Result<Forecast, ConnectorError> {
    let rows: Vec<Row> = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    let mut out = Forecast { points: Vec::with_capacity(rows.len()), estimate_from: None };
    for r in rows {
        let Some(value) = r.value else { continue };
        let at = time(&r.timestamp)?;
        // A forecast whose initialisation time is unknown cannot be judged later, so it is refused.
        let issued = time(r.initialized.as_deref().ok_or_else(|| ConnectorError::schema("forecast row without `initialized`"))?)?;
        if r.r#type.as_deref() == Some("estimate") && out.estimate_from.is_none_or(|t| at < t) {
            out.estimate_from = Some(at);
        }
        // A range that does not contain its own middle would be misread.
        let (p10, p90) = (r.percentile10.filter(|p| *p <= value), r.percentile90.filter(|p| *p >= value));
        let both = p10.is_some() && p90.is_some();
        out.points.push(Point { at, issued: Some(issued), value, p10: p10.filter(|_| both), p90: p90.filter(|_| both) });
    }
    Ok(out)
}

#[async_trait]
impl Connector for WaterForecasts {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let mut batch = Batch::default();
        let mut changed = false;
        let mut last_error = None;
        for name in &self.watch {
            let seg = encode_segment(name);
            let (mut found, mut unpublished) = (Vec::new(), 0);
            let measurements = |k: &Kind| format!("{}/stations/{seg}/{}/measurements.json", self.base, k.code);
            for kind in &KINDS {
                let url = measurements(kind);
                let forecast = match ctx.http.get_if_changed(&url).await {
                    Ok(Fetched::NotModified) => {
                        last_error = None;
                        continue;
                    }
                    Ok(Fetched::Body(b)) => parse_forecast(&b).inspect_err(|_| ctx.http.forget(&url)),
                    Err(e) => Err(e),
                };
                match forecast {
                    Ok(f) if f.points.is_empty() => batch.rejected.push(format!("{name}: empty {}", kind.code)),
                    Ok(f) => found.push((kind, f)),
                    // Not every gauge has a forecast.
                    Err(ConnectorError::Http { status: 404, .. }) => unpublished += 1,
                    Err(ConnectorError::Offline) => return Err(ConnectorError::Offline),
                    Err(e) => {
                        batch.rejected.push(format!("{name}: {e}"));
                        last_error = Some(e);
                    }
                }
            }
            if unpublished == KINDS.len() {
                batch.rejected.push(format!("{name}: no forecast published"));
            }
            if !found.is_empty() {
                let address = format!("{}/stations/{seg}.json?includeTimeseries=true&includeForecastTimeseries=true", self.base);
                let body = ctx.http.get(&address).await;
                let station = body.and_then(|b| serde_json::from_slice::<Station>(&b).map_err(ConnectorError::schema));
                if let Err(e) = station.and_then(|s| push(&mut batch, &s, found, ctx.now)) {
                    // Otherwise the next request would hear "not modified", and the forecast be lost.
                    KINDS.iter().for_each(|k| ctx.http.forget(&measurements(k)));
                    batch.rejected.push(format!("{name}: {e}"));
                    last_error = Some(e);
                    continue;
                }
                changed = true;
            }
        }
        match last_error {
            Some(e) if !changed => Err(e),
            _ if !changed && batch.rejected.is_empty() => Ok(FetchOutcome::NotModified),
            _ => Ok(FetchOutcome::Updated(batch)),
        }
    }
}

/// One entry on the map per gauge, and a series per forecast.
fn push(batch: &mut Batch, s: &Station, found: Vec<(&Kind, Forecast)>, retrieved_at: Timestamp) -> Result<(), ConnectorError> {
    let place = display_name(&s.shortname);
    let record_id = Record::new(FORECAST_ID, &s.uuid, kinds::WATER_FORECAST, "", retrieved_at, retrieved_at).id;
    for (kind, f) in found {
        let unit = s.timeseries.iter().find(|t| t.shortname == kind.code).map_or_else(|| "cm".to_owned(), |t| t.unit.clone());
        let issued = f.points.iter().filter_map(|p| p.issued).max().expect("checked while parsing");
        batch.data_timestamp = batch.data_timestamp.max(Some(issued));
        let series = Series {
            id: format!("{FORECAST_ID}:{}:{}", s.uuid, kind.suffix),
            source_id: FORECAST_ID.into(),
            kind: SeriesKind::OfficialForecast,
            place: place.clone(),
            metric: "water_level".into(),
            title: Some(kind.title.into()),
            unit: unit.clone(),
            lon: s.longitude,
            lat: s.latitude,
            record_id: Some(record_id.clone()),
        };
        if kind.code == KINDS[0].code {
            batch.records.push(entry(s, &place, unit, &f, &series.id, issued, retrieved_at)?);
        }
        batch.series.push(SeriesBatch { series, points: f.points });
    }
    Ok(())
}

fn entry(
    s: &Station,
    place: &str,
    unit: String,
    f: &Forecast,
    series_id: &str,
    issued: Timestamp,
    retrieved_at: Timestamp,
) -> Result<Record, ConnectorError> {
    let last = f.points.iter().max_by_key(|p| p.at).expect("not empty");
    let mut r = Record::new(FORECAST_ID, &s.uuid, kinds::WATER_FORECAST, format!("Forecast {place}"), issued, retrieved_at);
    if let (Some(lon), Some(lat)) = (s.longitude, s.latitude) {
        r.geometry = Some(Geometry::point(lon, lat).map_err(ConnectorError::schema)?);
    }
    r.published_at = Some(issued);
    r.valid_from = f.points.iter().map(|p| p.at).min();
    r.valid_to = Some(last.at);
    // The headline is the end of the horizon; the full curve is in the series.
    r.value = Some(last.value);
    r.unit = Some(unit);
    Ok(r.with_attr("station", place)
        .with_attr("water", s.water.as_ref().map(|w| display_name(&w.longname)))
        .with_attr("initialized", issued.to_rfc3339())
        .with_attr("estimate_from", f.estimate_from.map(|t| t.to_rfc3339()))
        .with_attr("observed_series_id", format!("{LEVELS_ID}:{}:level", s.uuid))
        .with_attr("series_id", series_id))
}
