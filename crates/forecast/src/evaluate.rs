use crate::regular::observations;
use atlas_domain::Point;
use chrono::Duration;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Lower edges of the lead-time groups in hours. Local and official forecasts share them, so their
/// results can be put side by side.
const LEAD_EDGES_H: [u32; 9] = [0, 1, 3, 6, 12, 24, 48, 96, 240];

/// Errors of forecasts against what was measured later, for lead times in
/// `lead_over_h < lead <= lead_up_to_h`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Metrics {
    pub lead_over_h: u32,
    pub lead_up_to_h: Option<u32>,
    /// Number of different issue times.
    pub origins: usize,
    /// Number of compared values.
    pub n: usize,
    /// Mean absolute error, in the unit of the series.
    pub mae: f64,
    pub rmse: f64,
    /// Mean of forecast minus measurement: positive when forecasts are too high.
    pub bias: f64,
    /// Share of measurements inside P10–P90 (80 % would be ideal); `null` without intervals.
    pub coverage: Option<f64>,
    /// Mean quantile loss over P10, the value itself (as the median) and P90.
    pub pinball: Option<f64>,
    /// 1 is perfect, 0 is no better than repeating the last value, negative is worse. `null` when
    /// there is no comparison or repeating the last value made no error at all.
    pub skill: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Scores {
    pub overall: Metrics,
    /// Only lead times that occurred.
    pub by_lead: Vec<Metrics>,
}

#[derive(Default)]
struct Sums {
    n: usize,
    origins: usize,
    last_origin: Option<i64>,
    abs: f64,
    square: f64,
    error: f64,
    banded: usize,
    covered: usize,
    pinball: f64,
    compared: usize,
    reference: f64,
}

impl Sums {
    fn finish(&self, over: u32, up_to: Option<u32>) -> Option<Metrics> {
        let n = (self.n > 0).then_some(self.n as f64)?;
        let banded = |sum: f64| (self.banded > 0).then(|| sum / self.banded as f64);
        Some(Metrics {
            lead_over_h: over,
            lead_up_to_h: up_to,
            origins: self.origins,
            n: self.n,
            mae: self.abs / n,
            rmse: (self.square / n).sqrt(),
            bias: self.error / n,
            coverage: banded(self.covered as f64),
            pinball: banded(self.pinball),
            skill: (self.compared == self.n).then(|| 1.0 - self.abs / self.reference).filter(|s| s.is_finite()),
        })
    }
}

/// One forecast value and the measurement that followed.
pub(crate) struct Pair {
    pub origin: i64,
    pub lead_secs: i64,
    pub forecast: f64,
    pub band: Option<(f64, f64)>,
    pub observed: f64,
    /// What repeating the last value would have said.
    pub reference: Option<f64>,
}

/// `pairs` must be grouped by origin.
pub(crate) fn score(pairs: impl IntoIterator<Item = Pair>) -> Option<Scores> {
    let mut all = Sums::default();
    let mut by_lead: [Sums; LEAD_EDGES_H.len()] = Default::default();
    for p in pairs {
        let group = LEAD_EDGES_H.iter().rposition(|h| p.lead_secs > i64::from(*h) * 3600).unwrap_or(0);
        let error = p.forecast - p.observed;
        for s in [&mut all, &mut by_lead[group]] {
            s.n += 1;
            s.origins += usize::from(s.last_origin != Some(p.origin));
            s.last_origin = Some(p.origin);
            s.abs += error.abs();
            s.square += error * error;
            s.error += error;
            if let Some((p10, p90)) = p.band {
                let loss = |q: f64, f: f64| if p.observed >= f { q * (p.observed - f) } else { (1.0 - q) * (f - p.observed) };
                s.banded += 1;
                s.covered += usize::from((p10..=p90).contains(&p.observed));
                s.pinball += (loss(0.1, p10) + loss(0.5, p.forecast) + loss(0.9, p90)) / 3.0;
            }
            if let Some(r) = p.reference {
                s.compared += 1;
                s.reference += (r - p.observed).abs();
            }
        }
    }
    let by_lead = by_lead.iter().enumerate().filter_map(|(i, s)| s.finish(LEAD_EDGES_H[i], LEAD_EDGES_H.get(i + 1).copied())).collect();
    Some(Scores { overall: all.finish(0, None)?, by_lead })
}

/// How an official forecast compares with the measurements that followed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Evaluation {
    /// `null` when nothing could be compared yet.
    pub scores: Option<Scores>,
    pub matched: usize,
    /// Forecast values without a measurement near their target time, including those still ahead.
    pub unmatched: usize,
    /// Ignored: without an issue time nobody can tell whether it was a prediction.
    pub without_issue_time: usize,
    /// Excluded: the target time was not after the issue time.
    pub not_ahead: usize,
}

/// Compares forecast values with the nearest measurement within `tolerance` of their target time.
/// A measurement taken at or before the issue time was already known and is never used.
pub fn evaluate_official(forecast: &[Point], observed: &[Point], tolerance: Duration) -> Evaluation {
    let obs = observations(observed);
    let mut out = Evaluation { scores: None, matched: 0, unmatched: 0, without_issue_time: 0, not_ahead: 0 };
    let mut ahead: Vec<(i64, i64, &Point)> = Vec::with_capacity(forecast.len());
    for p in forecast {
        match p.issued {
            None => out.without_issue_time += 1,
            Some(issued) if p.at <= issued => out.not_ahead += 1,
            Some(issued) => ahead.push((issued.timestamp(), p.at.timestamp(), p)),
        }
    }
    ahead.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.value.total_cmp(&b.2.value)));
    let mut pairs = Vec::with_capacity(ahead.len());
    for (issued, target, p) in ahead {
        let after = obs.partition_point(|o| o.0 < target);
        let near = obs[after.saturating_sub(1)..(after + 1).min(obs.len())].iter();
        let near = near.filter(|o| o.0 > issued && (o.0 - target).abs() <= tolerance.num_seconds());
        match near.min_by_key(|o| (o.0 - target).abs()).filter(|_| p.value.is_finite()) {
            None => out.unmatched += 1,
            Some(&(_, value)) => {
                let band = p.p10.zip(p.p90).filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi);
                let lead_secs = target - issued;
                pairs.push(Pair { origin: issued, lead_secs, forecast: p.value, band, observed: value, reference: None });
            }
        }
    }
    out.matched = pairs.len();
    out.scores = score(pairs);
    out
}

fn valid(forecasts: &[(f64, bool)]) -> impl Iterator<Item = (f64, f64)> {
    forecasts.iter().filter(|(p, _)| (0.0..=1.0).contains(p)).map(|(p, happened)| (*p, f64::from(u8::from(*happened))))
}

/// Mean squared error of (probability, did it happen) pairs, for example "level above 5 m": 0 is
/// perfect, always saying 50 % gives 0.25. Values outside 0–1 are not probabilities and are ignored.
pub fn brier_score(forecasts: &[(f64, bool)]) -> Option<f64> {
    let n = valid(forecasts).count();
    (n > 0).then(|| valid(forecasts).map(|(p, y)| (p - y) * (p - y)).sum::<f64>() / n as f64)
}

/// Forecasts with similar probability: when they are well calibrated, `mean_probability` and
/// `observed_share` agree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CalibrationBin {
    pub from: f64,
    pub to: f64,
    pub n: usize,
    pub mean_probability: f64,
    pub observed_share: f64,
}

/// Groups (probability, did it happen) pairs into `bins` equal ranges; empty ranges are left out.
pub fn calibration_table(forecasts: &[(f64, bool)], bins: usize) -> Vec<CalibrationBin> {
    let bin_of = |p: f64| ((p * bins as f64) as usize).min(bins.saturating_sub(1));
    let mut sums = vec![(0usize, 0.0, 0.0); bins];
    for (p, y) in valid(forecasts).filter(|_| bins > 0) {
        let s = &mut sums[bin_of(p)];
        *s = (s.0 + 1, s.1 + p, s.2 + y);
    }
    let edge = |i: usize| i as f64 / bins as f64;
    let filled = sums.into_iter().enumerate().filter(|(_, s)| s.0 > 0);
    filled
        .map(|(i, (n, p, y))| CalibrationBin {
            from: edge(i),
            to: edge(i + 1),
            n,
            mean_probability: p / n as f64,
            observed_share: y / n as f64,
        })
        .collect()
}
