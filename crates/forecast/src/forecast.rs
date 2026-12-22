use crate::backtest::{Candidate, Plan, evaluate};
use crate::{ForecastError, ModelInfo, Scores, insufficient, invalid, regularize};
use atlas_domain::{Point, Timestamp};
use chrono::Duration;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A model replaces persistence only if it lowers the validation error by at least this share;
/// smaller gains are mostly chance.
const MIN_GAIN: f64 = 0.01;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForecastOptions {
    /// Spacing of the values to use and to predict; by default the typical spacing of the data.
    pub step: Option<Duration>,
    /// Copied to the result.
    pub unit: String,
}

/// A forecast computed on this machine from past values alone. It is not an official forecast.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LocalForecast {
    pub model: ModelInfo,
    /// Time of the last measurement used; nothing newer was known to the model.
    pub issued: Timestamp,
    pub data_available_until: Timestamp,
    pub step_secs: i64,
    pub unit: String,
    /// Every point carries `issued`, `p10` and `p90`.
    pub points: Vec<Point>,
    /// Errors of the shown model since `tested_from`. That period cannot win a model its place, only
    /// cost it: one that did worse than "no change" in it is not shown.
    pub performance: Scores,
    pub tested_from: Timestamp,
    pub candidates: Vec<Candidate>,
    /// Measurements used.
    pub n_observations: usize,
    /// Share of grid values that were missing and interpolated.
    pub filled_share: f64,
    pub limitations: Vec<String>,
}

/// Forecasts up to `horizon` after the last measurement with the model that had the smallest mean
/// absolute error in the validation window. If it has been worse than "no change" since then, the
/// latest value is kept instead. P10 and P90 come from the model's own earlier errors.
pub fn forecast(points: &[Point], horizon: Duration, options: ForecastOptions) -> Result<LocalForecast, ForecastError> {
    let s = regularize(points, options.step)?;
    if horizon <= Duration::zero() {
        return invalid("the horizon must be positive");
    }
    let steps = (horizon.num_seconds().max(1) as u64).div_ceil(s.step_secs as u64) as usize;
    let plan = Plan::new(&s, steps)?;
    let evaluated = evaluate(&s, &plan);

    let error = |c: &Candidate| c.validation.as_ref().map_or(f64::INFINITY, |v| v.overall.mae);
    let to_beat = error(&evaluated[0].0) * (1.0 - MIN_GAIN);
    let better = evaluated.iter().enumerate().filter(|(_, (c, _))| error(c) < to_beat);
    let best = better.min_by(|a, b| error(&a.1.0).total_cmp(&error(&b.1.0))).map_or(0, |(i, _)| i);
    // The later test window may only reject the choice. Picking another model by it would make the
    // errors reported for that window look smaller than they are.
    let failed = evaluated[best].0.test.as_ref().is_some_and(|t| t.overall.skill.is_some_and(|s| s < 0.0));
    let chosen = if failed { 0 } else { best };
    let (Candidate { model, test: Some(performance), .. }, Some(latest)) = &evaluated[chosen] else {
        return insufficient("too few measurements in the most recent period to test a forecast");
    };
    if latest.band.len() < steps {
        return insufficient("too many missing values to estimate how uncertain a forecast this far ahead is");
    }

    let last = s.values.len() - 1;
    let issued = s.time(last);
    let ahead = latest.path.iter().zip(&latest.band).enumerate();
    let points_ahead: Vec<Point> = ahead
        .map(|(i, (value, (lo, hi)))| Point {
            at: s.time(last + 1 + i),
            issued: Some(issued),
            value: *value,
            p10: Some(value + lo),
            p90: Some(value + hi),
        })
        .collect();

    let mut limitations = vec![
        "Computed from past values of this series alone: weather forecasts, upstream stations and human operation are not considered."
            .to_owned(),
        "P10 to P90 reflects past errors of this model; situations unlike the tested period can lead to larger errors.".to_owned(),
    ];
    if failed {
        let name = &evaluated[best].0.model.id;
        limitations.push(format!(
            "The best model of the earlier period (`{name}`) has since been worse than assuming that the latest value stays as it is, so that is what is shown."
        ));
    } else if chosen == 0 {
        limitations
            .push("No model was clearly better than assuming that the latest value stays as it is, so that is what is shown.".into());
    }
    if let Some(c) = performance.overall.coverage.filter(|c| !(0.7..=0.9).contains(c)) {
        limitations.push(format!("In the test period {:.0} % of the measurements were inside P10 to P90 instead of 80 %.", 100.0 * c));
    }
    if plan.window < 4 * steps {
        limitations
            .push("The history covers only a few periods as long as this forecast; in such cases P10 to P90 is often too narrow.".into());
    }
    if latest.band.iter().all(|(lo, hi)| lo == hi) {
        limitations.push("Past errors were zero because the values did not change; a stuck sensor would look the same.".into());
    }
    if s.filled_share() > 0.0 {
        limitations.push(format!("{:.1} % of the values were missing and interpolated.", 100.0 * s.filled_share()));
    }
    let unused = points.len() - s.observed();
    if unused > 0 {
        let why = "unreadable, repeated, between two steps, or before a longer gap";
        limitations.push(format!("{unused} of {} supplied values were not used ({why}).", points.len()));
    }

    Ok(LocalForecast {
        model: model.clone(),
        issued,
        data_available_until: issued,
        step_secs: s.step_secs,
        unit: options.unit,
        points: points_ahead,
        performance: performance.clone(),
        tested_from: s.time(plan.test_start),
        n_observations: s.observed(),
        filled_share: s.filled_share(),
        limitations,
        candidates: evaluated.into_iter().map(|(candidate, _)| candidate).collect(),
    })
}
