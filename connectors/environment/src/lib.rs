//! Fires seen by satellites (NASA FIRMS), air quality (Sensor.Community) and river gauges in the United States (USGS).
//!
//! Three independent sources: [`ActiveFires`], [`AirQuality`] and [`UsRiverGauges`]. The last one is
//! only asked for the part of the map being looked at.

mod air;
mod fires;
mod rivers;

pub use air::{AirQuality, parse_air};
pub use fires::{ActiveFires, Anchors, parse_fires};
pub use rivers::{Names, UsRiverGauges, parse_gauges, parse_names};

pub const FIRE_ID: &str = "active-fires";
pub const AIR_ID: &str = "air-quality";
pub const RIVER_ID: &str = "us-river-gauges";

fn round(value: f64, digits: i32) -> f64 {
    let factor = 10f64.powi(digits);
    (value * factor).round() / factor
}
