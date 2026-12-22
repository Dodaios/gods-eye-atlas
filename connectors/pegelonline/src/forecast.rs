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
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        known_limitations: vec![
            "Only some gauges have a published forecast.".into(),
            "The provider labels later values as estimates.".into(),
        ],
    }
}

#[derive(Deserialize)]
struct Row {
    initialized: Option<String>,
    timestamp: String,
    value: Option<f64>,
    r#type: Option<String>,
}

/// Forecast points plus the time from which the provider calls its values an estimate.
#[derive(Debug, Clone, PartialEq)]
pub struct Forecast {
    pub points: Vec<Point>,
    pub estimate_from: Option<Timestamp>,
}

/// Reads `measurements.json` of a `WV` series.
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
        out.points.push(Point { at, issued: Some(issued), value, p10: None, p90: None });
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
            let url = format!("{}/stations/{seg}/WV/measurements.json", self.base);
            let forecast = match ctx.http.get_if_changed(&url).await {
                Ok(Fetched::NotModified) => {
                    last_error = None;
                    continue;
                }
                Ok(Fetched::Body(b)) => parse_forecast(&b).inspect_err(|_| ctx.http.forget(&url)),
                Err(e) => Err(e),
            };
            match forecast {
                Ok(f) if f.points.is_empty() => batch.rejected.push(format!("{name}: empty forecast")),
                Ok(f) => {
                    let body = ctx.http.get(&format!("{}/stations/{seg}.json?includeTimeseries=true", self.base)).await?;
                    let station: Station = serde_json::from_slice(&body).map_err(ConnectorError::schema)?;
                    push(&mut batch, station, f, ctx.now)?;
                    changed = true;
                }
                // Not every gauge has a forecast.
                Err(ConnectorError::Http { status: 404, .. }) => batch.rejected.push(format!("{name}: no forecast published")),
                Err(ConnectorError::Offline) => return Err(ConnectorError::Offline),
                Err(e) => {
                    batch.rejected.push(format!("{name}: {e}"));
                    last_error = Some(e);
                }
            }
        }
        match last_error {
            Some(e) if !changed => Err(e),
            _ if !changed && batch.rejected.is_empty() => Ok(FetchOutcome::NotModified),
            _ => Ok(FetchOutcome::Updated(batch)),
        }
    }
}

fn push(batch: &mut Batch, s: Station, f: Forecast, retrieved_at: Timestamp) -> Result<(), ConnectorError> {
    let place = display_name(&s.shortname);
    let unit = s.timeseries.iter().find(|t| t.shortname == "WV").map_or_else(|| "cm".to_owned(), |t| t.unit.clone());
    let last = f.points.iter().map(|p| p.at).max().expect("not empty");
    let first = f.points.iter().map(|p| p.at).min().expect("not empty");
    let issued = f.points.iter().filter_map(|p| p.issued).max().expect("checked while parsing");
    let mut r = Record::new(FORECAST_ID, &s.uuid, kinds::WATER_FORECAST, format!("Forecast {place}"), issued, retrieved_at);
    if let (Some(lon), Some(lat)) = (s.longitude, s.latitude) {
        r.geometry = Some(Geometry::point(lon, lat).map_err(ConnectorError::schema)?);
    }
    r.published_at = Some(issued);
    r.valid_from = Some(first);
    r.valid_to = Some(last);
    // The headline is the end of the horizon; the full curve is in the series.
    r.value = f.points.iter().find(|p| p.at == last).map(|p| p.value);
    r.unit = Some(unit.clone());
    let series = Series {
        id: format!("{FORECAST_ID}:{}:level", s.uuid),
        source_id: FORECAST_ID.into(),
        kind: SeriesKind::OfficialForecast,
        place: place.clone(),
        metric: "water_level".into(),
        unit,
        lon: s.longitude,
        lat: s.latitude,
        record_id: Some(r.id.clone()),
    };
    batch.records.push(
        r.with_attr("station", place)
            .with_attr("water", s.water.map(|w| display_name(&w.longname)))
            .with_attr("initialized", issued.to_rfc3339())
            .with_attr("estimate_from", f.estimate_from.map(|t| t.to_rfc3339()))
            .with_attr("observed_series_id", format!("{LEVELS_ID}:{}:level", s.uuid))
            .with_attr("series_id", series.id.clone()),
    );
    batch.data_timestamp = batch.data_timestamp.max(Some(issued));
    batch.series.push(SeriesBatch { series, points: f.points });
    Ok(())
}
