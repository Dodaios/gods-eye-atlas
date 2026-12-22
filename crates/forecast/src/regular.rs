use crate::{ForecastError, insufficient, invalid};
use atlas_domain::{Point, Timestamp};
use chrono::{DateTime, Duration};

/// Longest run of missing steps that is bridged by a straight line.
const MAX_GAP: i64 = 3;
/// Larger magnitudes are not measurements, and their squares would overflow.
const MAX_MAGNITUDE: f64 = 1e100;

/// The newest contiguous stretch of a series on an even time grid that ends at the newest observation.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Regular {
    pub start: Timestamp,
    pub step_secs: i64,
    pub values: Vec<f64>,
    /// Marks the slots without a measurement of their own. Their value also depends on the *next*
    /// observation, so evaluation neither starts at them nor scores them.
    pub filled: Vec<bool>,
}

impl Regular {
    /// Number of slots that hold a measurement.
    pub fn observed(&self) -> usize {
        self.filled.iter().filter(|f| !**f).count()
    }

    pub fn filled_share(&self) -> f64 {
        1.0 - self.observed() as f64 / self.values.len() as f64
    }

    /// Time of slot `i`, which may lie after the end of the series.
    pub fn time(&self, i: usize) -> Timestamp {
        time(self.start.timestamp().saturating_add(self.step_secs.saturating_mul(i as i64)))
    }

    /// Steps per day, if a whole number of steps is within 1 % of a day.
    pub(crate) fn daily_period(&self) -> Option<usize> {
        const DAY: i64 = 86_400;
        let period = (DAY + self.step_secs / 2) / self.step_secs;
        ((2..=1440).contains(&period) && (period * self.step_secs - DAY).abs() <= DAY / 100).then_some(period as usize)
    }
}

fn time(secs: i64) -> Timestamp {
    DateTime::from_timestamp(secs, 0).unwrap_or(if secs < 0 { Timestamp::MIN_UTC } else { Timestamp::MAX_UTC })
}

/// Usable measurements as (seconds, value) in time order. Repeated times are averaged, so the result
/// does not depend on the input order. Points with an issue time are forecasts, not measurements.
pub(crate) fn observations(points: &[Point]) -> Vec<(i64, f64)> {
    let usable = |p: &&Point| p.issued.is_none() && p.value.abs() <= MAX_MAGNITUDE;
    let mut obs: Vec<(i64, f64)> = points.iter().filter(usable).map(|p| (p.at.timestamp(), p.value)).collect();
    obs.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    obs.chunk_by(|a, b| a.0 == b.0).map(|same| (same[0].0, same.iter().map(|o| o.1).sum::<f64>() / same.len() as f64)).collect()
}

/// The median, unless arrival times jitter: then the mean of all similar spacings is closer to the real
/// rhythm, and even one second of error per step would add up to lost slots and a missed daily pattern.
fn typical_spacing(sorted: &[i64]) -> i64 {
    let median = sorted[(sorted.len() - 1) / 2];
    let (sum, n) = sorted.iter().filter(|s| (**s - median).abs() <= median / 4).fold((0, 0), |(sum, n), s| (sum + s, n + 1));
    let mean = (sum + n / 2) / n;
    let prevails = sorted.iter().filter(|s| **s == median).count() * 2 > sorted.len();
    if prevails && (mean - median).abs() * 100 <= median { median } else { mean }
}

/// Samples the measurements on an even grid (the nearest one within half a step; nothing is averaged).
/// Without `step` the median spacing is used. Resolution is one second.
pub fn regularize(points: &[Point], step: Option<Duration>) -> Result<Regular, ForecastError> {
    let obs = observations(points);
    let Some(&(last, _)) = obs.last() else { return insufficient("the series has no usable measurements") };
    let step = match step.map(|s| s.num_seconds()) {
        Some(s) if s > 0 => s,
        Some(_) => return invalid("the step must be at least one second"),
        None if obs.len() < 2 => return insufficient("one measurement does not show how often values arrive"),
        None => {
            let mut spacing: Vec<i64> = obs.windows(2).map(|w| w[1].0 - w[0].0).collect();
            spacing.sort_unstable();
            typical_spacing(&spacing)
        }
    };
    // (steps before the newest observation, distance from that slot in seconds, value)
    let mut slots: Vec<(i64, i64, f64)> = Vec::with_capacity(obs.len());
    for &(t, value) in obs.iter().rev() {
        let age = last - t;
        let k = age / step + i64::from(age % step > step / 2);
        let slot = (k, (age - k * step).abs(), value);
        match slots.last_mut() {
            Some(s) if s.0 == k => {
                if slot.1 < s.1 {
                    *s = slot;
                }
            }
            Some(s) if k - s.0 > MAX_GAP + 1 => break,
            _ => slots.push(slot),
        }
    }
    let end = slots[slots.len() - 1].0;
    let (mut values, mut filled) = (vec![0.0; end as usize + 1], vec![true; end as usize + 1]);
    for (i, &(k, _, value)) in slots.iter().enumerate() {
        values[(end - k) as usize] = value;
        filled[(end - k) as usize] = false;
        if let Some(&(older, _, before)) = slots.get(i + 1) {
            for missing in k + 1..older {
                values[(end - missing) as usize] = value + (before - value) * ((missing - k) as f64 / (older - k) as f64);
            }
        }
    }
    Ok(Regular { start: time(last - end * step), step_secs: step, values, filled })
}
