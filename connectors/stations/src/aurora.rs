//! Where the aurora may be seen within the next hour or so, from the OVATION model.
//!
//! File: <https://services.swpc.noaa.gov/json/ovation_aurora_latest.json>, shown at
//! <https://www.swpc.noaa.gov/products/aurora-30-minute-forecast>. It lists
//! `[longitude, latitude, percent]` for every whole degree, from 0° to 359° and south to north.

use crate::{AURORA_ID as ID, fetch_file, public_domain};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;

const BASE: &str = "https://services.swpc.noaa.gov";
const HOST: &str = "services.swpc.noaa.gov";
const FILE: &str = "/json/ovation_aurora_latest.json";
const COLUMNS: usize = 360;
const HEIGHT: usize = 181;
/// 180° is stored at both edges, so the raster has no seam.
const WIDTH: usize = COLUMNS + 1;
/// The model describes the regions around the poles and ends about 40° from the equator.
const NEVER_WITHIN: i32 = 20;

pub struct Aurora {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for Aurora {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl Aurora {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        Aurora { descriptor: descriptor(host), url: format!("{}{FILE}", base.trim_end_matches('/')) }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "Aurora forecast".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "NOAA Space Weather Prediction Center".into(),
        provider_url: "https://www.swpc.noaa.gov".into(),
        description: "Probability of aurora on a 1° grid, 30 to 90 minutes ahead, computed from the solar wind.".into(),
        documentation_url: "https://www.swpc.noaa.gov/products/aurora-30-minute-forecast".into(),
        license: public_domain("Aurora forecast: NOAA Space Weather Prediction Center", "https://www.swpc.noaa.gov"),
        coverage: Coverage { description: "Worldwide on a 1° grid; the model describes the polar regions".into(), bbox: BBox::WORLD },
        kinds: vec!["aurora_grid".into()],
        update_interval_secs: 600,
        min_interval_secs: 300,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(3)),
        freshness: Freshness { current_within_secs: 2700, stale_after_secs: 3 * 3600 },
        layers: vec![],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Latest,
        on_demand: None,
        known_limitations: vec![
            "The model knows neither clouds nor daylight, which both hide the aurora.".into(),
            "The file has 1 or 2 % along the equator, where the halves of the model meet; this is an error and shown as zero.".into(),
        ],
    }
}

#[derive(Deserialize)]
struct Answer {
    #[serde(rename = "Observation Time")]
    observed: DateTime<Utc>,
    #[serde(rename = "Forecast Time")]
    forecast: DateTime<Utc>,
    #[serde(rename = "Data Format")]
    format: String,
    coordinates: Vec<(i32, i32, f32)>,
}

pub fn parse_aurora(body: &[u8], _now: Timestamp) -> Result<Batch, ConnectorError> {
    let a: Answer = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
    if a.format != "[Longitude, Latitude, Aurora]" {
        return Err(ConnectorError::schema(format!("unknown order of numbers `{}`", a.format)));
    }
    let mut values = vec![f32::NAN; WIDTH * HEIGHT];
    for (lon, lat, percent) in a.coordinates {
        if !(0..COLUMNS as i32).contains(&lon) || !(-90..=90).contains(&lat) || !(0.0..=100.0).contains(&percent) {
            return Err(ConnectorError::schema(format!("impossible entry [{lon}, {lat}, {percent}]")));
        }
        let percent = if lat.abs() <= NEVER_WITHIN { 0.0 } else { percent };
        // The platform goes from north to south and starts at 180° W.
        let (row, column) = ((90 - lat) as usize * WIDTH, (lon as usize + COLUMNS / 2) % COLUMNS);
        values[row + column] = percent;
        if column == 0 {
            values[row + COLUMNS] = percent;
        }
    }
    if values.iter().any(|v| v.is_nan()) {
        return Err(ConnectorError::schema("the grid has gaps"));
    }
    let grid = Grid {
        source_id: ID.into(),
        metric: "aurora_probability".into(),
        label: "Aurora probability".into(),
        unit: "%".into(),
        issued: a.observed,
        valid_at: a.forecast,
        width: WIDTH as u32,
        height: HEIGHT as u32,
        bbox: BBox::WORLD,
        values,
    };
    Ok(Batch { grids: vec![grid], data_timestamp: Some(a.observed), ..Default::default() })
}

#[async_trait]
impl Connector for Aurora {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        fetch_file(ctx, &self.url, parse_aurora).await
    }
}
