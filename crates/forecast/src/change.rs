use crate::{ForecastError, insufficient, invalid, regularize};
use atlas_domain::{Point, Timestamp};
use chrono::Duration;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MIN_HISTORY: usize = 24;
const UNUSUAL_Z: f64 = 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeClass {
    /// Smaller than half the typical spread of changes over the same time.
    Steady,
    Rising,
    Falling,
    UnusualRise,
    UnusualFall,
}

/// The most recent change compared with earlier changes over the same length of time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    pub at: Timestamp,
    pub latest: f64,
    /// The window in whole steps of the series.
    pub window_secs: i64,
    pub change: f64,
    pub rate_per_hour: f64,
    /// Median of the earlier changes.
    pub typical_change: f64,
    /// Distance from the typical change in robust standard deviations (median absolute deviation).
    /// `null` when all earlier changes were equal.
    pub z_score: Option<f64>,
    pub class: ChangeClass,
    /// Number of earlier changes compared with; they overlap each other but not the recent window.
    pub compared_with: usize,
    pub sentence: String,
}

fn median(mut x: Vec<f64>) -> f64 {
    x.sort_unstable_by(f64::total_cmp);
    let mid = x.len() / 2;
    if x.len() % 2 == 1 { x[mid] } else { x[mid - 1] / 2.0 + x[mid] / 2.0 }
}

/// Up to two decimals; scientific notation where that would hide the value.
fn number(v: f64) -> String {
    let v = v + 0.0; // turns -0 into 0
    if v != 0.0 && !(0.01..1e6).contains(&v.abs()) {
        return format!("{v:.2e}");
    }
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Judges the change over the last `window` (for example 24 hours) against the history of the series.
pub fn detect_change(points: &[Point], window: Duration, unit: &str) -> Result<Change, ForecastError> {
    let s = regularize(points, None)?;
    if window <= Duration::zero() {
        return invalid("the window must be positive");
    }
    let steps = ((window.num_seconds() + s.step_secs / 2) / s.step_secs).max(1) as usize;
    let last = s.values.len() - 1;
    let history = last.saturating_sub(2 * steps) + usize::from(last >= 2 * steps);
    if history < MIN_HISTORY.max(steps) {
        let needed = 2 * steps + MIN_HISTORY.max(steps);
        return insufficient(format!("judging a change over {steps} steps needs {needed} regular values, {} are available", last + 1));
    }
    let change_at = |i: usize| s.values[i] - s.values[i - steps];
    let change = change_at(last);
    let past: Vec<f64> = (steps..=last - steps).map(change_at).collect();
    let typical_change = median(past.clone());
    let deviations: Vec<f64> = past.iter().map(|c| (c - typical_change).abs()).collect();
    let mean_deviation = deviations.iter().sum::<f64>() / deviations.len() as f64;
    // Differences this small come from floating-point rounding, not from the measurements.
    let rounding = 1e-9 * s.values.iter().fold(0.0, |m: f64, v| m.max(v.abs()));
    // Rain gauges and the like are unchanged most of the time: the median deviation is then zero
    // although larger changes do occur, and the mean deviation has to stand in.
    let spread = [1.4826 * median(deviations), 1.2533 * mean_deviation].into_iter().find(|s| *s > rounding);
    let z_score = spread.map(|s| (change - typical_change) / s);

    let differs = z_score.map_or((change - typical_change).abs() > rounding, |z| z.abs() >= UNUSUAL_Z);
    let unusual = differs && (change > 0.0) == (change > typical_change);
    let class = match (change > 0.0, unusual) {
        _ if change.abs() <= rounding || (!unusual && change.abs() < 0.5 * spread.unwrap_or(0.0)) => ChangeClass::Steady,
        (true, true) => ChangeClass::UnusualRise,
        (true, false) => ChangeClass::Rising,
        (false, true) => ChangeClass::UnusualFall,
        (false, false) => ChangeClass::Falling,
    };
    let window_secs = steps as i64 * s.step_secs;
    let hours = window_secs as f64 / 3600.0;
    let unit = if unit.is_empty() { String::new() } else { format!(" {unit}") };
    let difference = match change {
        c if c.abs() <= rounding => "the same as".to_owned(),
        c if c > 0.0 => format!("{}{unit} higher than", number(c)),
        c => format!("{}{unit} lower than", number(-c)),
    };
    let verdict = match class {
        ChangeClass::UnusualRise => "an unusually strong rise for this series".to_owned(),
        ChangeClass::UnusualFall => "an unusually strong fall for this series".to_owned(),
        _ if differs => format!("a change of {}{unit} would be typical", number(typical_change)),
        ChangeClass::Steady => "little change for this series".to_owned(),
        _ => "within the usual range of changes".to_owned(),
    };
    let sentence = format!("The latest value, {}{unit}, is {difference} {} h before: {verdict}.", number(s.values[last]), number(hours));
    Ok(Change {
        at: s.time(last),
        latest: s.values[last],
        window_secs,
        change,
        rate_per_hour: change / hours,
        typical_change,
        z_score,
        class,
        compared_with: past.len(),
        sentence,
    })
}
