//! Global weather fields of the NOAA Global Forecast System from AWS Open Data.
//!
//! Bucket: <https://registry.opendata.aws/noaa-gfs-bdp-pds/>. One forecast step is a 40 MB GRIB2
//! file; its `.idx` gives the byte range of each field, so a refresh only downloads the few
//! messages it shows (about 340 KB per step).

mod index;
mod message;
mod packing;

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, async_trait};
use chrono::DurationRound;
use futures_util::{StreamExt, TryStreamExt, stream};
use message::{Field, HEIGHT, PRECIPITATION, PRESSURE, TEMPERATURE, WIDTH, WIND_U, WIND_V};
use std::collections::BTreeSet;
use std::sync::Mutex;

pub const ID: &str = "noaa-gfs";
const BASE: &str = "https://noaa-gfs-bdp-pds.s3.amazonaws.com";
const HOST: &str = "noaa-gfs-bdp-pds.s3.amazonaws.com";

/// Forecast times to keep, in hours after the model time nearest to now.
pub const HOURS_AHEAD: [i64; 4] = [0, 6, 12, 24];
/// The 1° files come in steps of three hours.
const STEP_HOURS: i64 = 3;
const RUN_EVERY_HOURS: i64 = 6;
/// The first steps of a run appear about three and a half hours after its nominal time.
const EARLIEST_AFTER_HOURS: i64 = 3;
/// How many runs to try before giving up; the fifth is about a day old.
const RUNS_TO_TRY: i64 = 5;
const PARALLEL_REQUESTS: usize = 6;

const FIELDS: [Field; 5] = [TEMPERATURE, WIND_U, WIND_V, PRESSURE, PRECIPITATION];

/// What the last successful refresh handed over.
struct Delivered {
    run: Timestamp,
    valid: BTreeSet<Timestamp>,
}

pub struct NoaaGfs {
    descriptor: SourceDescriptor,
    base: String,
    delivered: Mutex<Option<Delivered>>,
}

impl Default for NoaaGfs {
    fn default() -> Self {
        Self::with_base_url(BASE, HOST)
    }
}

impl NoaaGfs {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        NoaaGfs { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned(), delivered: Mutex::new(None) }
    }

    fn file(&self, run: Timestamp, step: i64) -> String {
        format!("{}/gfs.{}/{}/atmos/gfs.t{}z.pgrb2.1p00.f{step:03}", self.base, run.format("%Y%m%d"), run.format("%H"), run.format("%H"))
    }

    /// The indexes of all `steps`, or `None` while the run is still incomplete.
    async fn indexes(&self, http: &Fetcher, run: Timestamp, steps: &[i64]) -> Result<Option<Vec<Vec<index::Entry>>>, ConnectorError> {
        let mut out = Vec::new();
        // The last step appears last, so an incomplete run costs a single request.
        for &step in steps.iter().rev() {
            match http.get(&format!("{}.idx", self.file(run, step))).await {
                Ok(body) => out.push(index::parse(&body, run)?),
                Err(ConnectorError::Http { status: 404, .. }) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        out.reverse();
        Ok(Some(out))
    }

    async fn download(
        &self,
        http: &Fetcher,
        run: Timestamp,
        steps: &[i64],
        indexes: &[Vec<index::Entry>],
    ) -> Result<Batch, ConnectorError> {
        let jobs = steps.iter().zip(indexes).flat_map(|(&step, index)| FIELDS.iter().map(move |field| (step, index, field)));
        let jobs: Vec<_> = jobs.map(|(step, index, field)| self.field(http, run, step, index, field)).collect();
        let decoded: Vec<Result<Vec<f32>, String>> = stream::iter(jobs).buffered(PARALLEL_REQUESTS).try_collect().await?;

        let mut batch = Batch { data_timestamp: Some(run), ..Default::default() };
        for (&step, fields) in steps.iter().zip(decoded.chunks_exact(FIELDS.len())) {
            batch.rejected.extend(fields.iter().filter_map(|f| f.as_ref().err()).map(|e| format!("hour {step}: {e}")));
            batch.grids.extend(grids(run, step, fields));
        }
        if batch.grids.is_empty() {
            return Err(ConnectorError::schema(format!("no field could be read: {}", batch.rejected.first().map_or("", |s| s))));
        }
        Ok(batch)
    }

    /// The inner error is a field that cannot be used; the outer one ends the refresh.
    async fn field(
        &self,
        http: &Fetcher,
        run: Timestamp,
        step: i64,
        index: &[index::Entry],
        field: &Field,
    ) -> Result<Result<Vec<f32>, String>, ConnectorError> {
        let result = match index::byte_range(index, field.parameter, field.level, step) {
            Ok((from, to)) => http.get_range(&self.file(run, step), from, to).await.and_then(|b| message::decode(&b, field, run, step)),
            Err(e) => Err(e),
        };
        match result {
            Err(e @ ConnectorError::Schema(_)) => Ok(Err(e.to_string())),
            other => other.map(Ok),
        }
    }
}

/// Builds the published metrics of one step from the fields in the order of [`FIELDS`].
fn grids(run: Timestamp, step: i64, fields: &[Result<Vec<f32>, String>]) -> Vec<Grid> {
    let [temperature, u, v, pressure, precipitation] = fields else { unreachable!("one result per field") };
    let grid = |metric: &str, label: &str, unit: &str, values: Vec<f32>| Grid {
        source_id: ID.into(),
        metric: metric.into(),
        label: label.into(),
        unit: unit.into(),
        issued: run,
        valid_at: run + Duration::hours(step),
        width: WIDTH as u32,
        height: HEIGHT as u32,
        bbox: BBox::WORLD,
        values,
    };
    let scaled = |values: &[f32], f: fn(f32) -> f32| values.iter().map(|&x| f(x)).collect::<Vec<f32>>();
    let mut out = Vec::new();
    if let Ok(t) = temperature {
        out.push(grid("temperature_2m", "Temperature 2 m above ground", "°C", scaled(t, |k| k - 273.15)));
    }
    if let (Ok(u), Ok(v)) = (u, v) {
        let speed = u.iter().zip(v).map(|(u, v)| u.hypot(*v)).collect();
        out.push(grid("wind_speed_10m", "Wind speed 10 m above ground", "m/s", speed));
        out.push(grid("wind_u_10m", "Wind towards the east, 10 m above ground", "m/s", u.clone()));
        out.push(grid("wind_v_10m", "Wind towards the north, 10 m above ground", "m/s", v.clone()));
    }
    if let Ok(p) = pressure {
        out.push(grid("pressure_msl", "Air pressure at mean sea level", "hPa", scaled(p, |pa| pa / 100.0)));
    }
    if let Ok(r) = precipitation {
        // One kilogram of water per square metre is one millimetre.
        out.push(grid("precipitation_rate", "Precipitation rate", "mm/h", scaled(r, |per_second| per_second * 3600.0)));
    }
    out
}

/// The forecast times to show at `now`.
fn wanted(now: Timestamp) -> Result<Vec<Timestamp>, ConnectorError> {
    let nearest = now.duration_round(Duration::hours(STEP_HOURS)).map_err(ConnectorError::schema)?;
    Ok(HOURS_AHEAD.iter().map(|h| nearest + Duration::hours(*h)).collect())
}

/// Runs that may be published at `now`, newest first.
fn candidate_runs(now: Timestamp) -> Result<Vec<Timestamp>, ConnectorError> {
    let newest =
        (now - Duration::hours(EARLIEST_AFTER_HOURS)).duration_trunc(Duration::hours(RUN_EVERY_HOURS)).map_err(ConnectorError::schema)?;
    Ok((0..RUNS_TO_TRY).map(|i| newest - Duration::hours(i * RUN_EVERY_HOURS)).collect())
}

#[async_trait]
impl Connector for NoaaGfs {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    /// Returns only the grids that are new since the last refresh: all steps of a new run, or the
    /// steps that came into view as time moved on.
    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let wanted = wanted(ctx.now)?;
        for run in candidate_runs(ctx.now)? {
            let known = match &*self.delivered.lock().expect("delivery lock") {
                Some(d) if d.run == run => d.valid.clone(),
                // Older forecasts must not replace what a newer run already delivered.
                Some(d) if d.run > run => return Ok(FetchOutcome::NotModified),
                _ => BTreeSet::new(),
            };
            let steps: Vec<i64> = wanted.iter().filter(|t| !known.contains(t)).map(|t| (*t - run).num_hours()).collect();
            if steps.is_empty() {
                return Ok(FetchOutcome::NotModified);
            }
            let Some(indexes) = self.indexes(&ctx.http, run, &steps).await? else { continue };
            let batch = self.download(&ctx.http, run, &steps, &indexes).await?;
            let valid = known.into_iter().chain(wanted).collect();
            *self.delivered.lock().expect("delivery lock") = Some(Delivered { run, valid });
            return Ok(FetchOutcome::Updated(batch));
        }
        Err(ConnectorError::schema(format!("none of the last {RUNS_TO_TRY} model runs is available")))
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "NOAA GFS Weather Model".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "NOAA/NCEP".into(),
        provider_url: "https://www.nco.ncep.noaa.gov/pmb/products/gfs/".into(),
        description: "Global forecast of temperature, wind, air pressure and precipitation, computed four times a day.".into(),
        documentation_url: "https://registry.opendata.aws/noaa-gfs-bdp-pds/".into(),
        license: License {
            name: "U.S. Government work, public domain (NOAA Open Data Dissemination)".into(),
            url: Some("https://www.noaa.gov/information-technology/open-data-dissemination".into()),
            attribution: "NOAA/NCEP Global Forecast System via AWS Open Data".into(),
            attribution_url: Some("https://registry.opendata.aws/noaa-gfs-bdp-pds/".into()),
        },
        coverage: Coverage { description: "Worldwide on a 1° grid (about 110 km)".into(), bbox: BBox::WORLD },
        kinds: vec!["weather_grid".into()],
        update_interval_secs: 1800,
        min_interval_secs: 600,
        auth: Auth::None,
        hosts: vec![host.into()],
        // A day adds about 12 MB of grids, and past forecasts lose their use quickly.
        policy: DataPolicy::open(Some(7)),
        // Measured on the start of the model run, which is already three to four hours old when it appears.
        freshness: Freshness { current_within_secs: 11 * 3600, stale_after_secs: 24 * 3600 },
        layers: vec![],
        lifecycle: Lifecycle::Ready,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "Model output, not measurements; at 1° resolution, coasts, mountains and local showers are smoothed.".into(),
            "Precipitation is the rate at the stated moment, not a sum over the hours between two steps.".into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 22, h, m, 0).unwrap()
    }

    #[test]
    fn forecast_times_start_at_the_model_time_nearest_to_now() {
        assert_eq!(wanted(at(10, 29)).unwrap()[0], at(9, 0));
        assert_eq!(wanted(at(10, 31)).unwrap()[..2], [at(12, 0), at(18, 0)]);
    }

    #[test]
    fn a_run_is_first_looked_for_three_hours_after_its_nominal_time() {
        assert_eq!(candidate_runs(at(8, 59)).unwrap()[..2], [at(0, 0), at(0, 0) - Duration::hours(6)]);
        assert_eq!(candidate_runs(at(9, 0)).unwrap()[0], at(6, 0));
    }
}
