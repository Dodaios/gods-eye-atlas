//! Measurements of airport weather stations, ocean buoys and the aurora forecast (NOAA).
//!
//! Three independent sources share this crate because they share their provider: [`AirportWeather`],
//! [`OceanBuoys`] and [`Aurora`].

mod airports;
mod aurora;
mod buoys;
mod words;

pub use airports::{AirportWeather, parse_metars};
pub use aurora::{Aurora, parse_aurora};
pub use buoys::{OceanBuoys, parse_buoys};

use atlas_connector::domain::*;
use atlas_connector::{Batch, ConnectorError, FetchContext, FetchOutcome, Fetched};

pub const AIRPORT_ID: &str = "airport-weather";
pub const BUOY_ID: &str = "ocean-buoys";
pub const AURORA_ID: &str = "aurora";

/// Works of the U.S. government; NOAA only asks not to be named as if it endorsed the use.
fn public_domain(attribution: &str, url: &str) -> License {
    License {
        name: "U.S. public domain".into(),
        url: Some("https://www.weather.gov/disclaimer".into()),
        attribution: attribution.into(),
        attribution_url: Some(url.into()),
    }
}

fn round(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (value * factor).round() / factor
}

/// Clocks of stations may be a little ahead, but nothing is measured an hour from now.
fn not_from_the_future(at: Timestamp, now: Timestamp) -> Result<Timestamp, String> {
    if at > now + Duration::hours(1) { Err(format!("its time {at} is in the future")) } else { Ok(at) }
}

/// Refuses what would otherwise look like "no station reports anything".
fn some_records(mut batch: Batch, newest: Option<Timestamp>) -> Result<Batch, ConnectorError> {
    if batch.records.is_empty() {
        return Err(ConnectorError::schema(match (newest, batch.rejected.first()) {
            (Some(t), _) => format!("the newest report is from {t}"),
            (None, Some(reason)) => format!("no station could be read; first: {reason}"),
            (None, None) => "the file lists no station".to_owned(),
        }));
    }
    batch.data_timestamp = newest;
    Ok(batch)
}

async fn fetch_file(
    ctx: &FetchContext,
    url: &str,
    parse: fn(&[u8], Timestamp) -> Result<Batch, ConnectorError>,
) -> Result<FetchOutcome, ConnectorError> {
    match ctx.http.get_if_changed(url).await? {
        Fetched::NotModified => Ok(FetchOutcome::NotModified),
        Fetched::Body(b) => parse(&b, ctx.now).map(FetchOutcome::Updated).inspect_err(|_| ctx.http.forget(url)),
    }
}
