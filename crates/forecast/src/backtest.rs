use crate::evaluate::{Pair, Scores, score};
use crate::models::{Model, ModelInfo, Persistence, models};
use crate::{ForecastError, Regular, insufficient, invalid};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::ops::Range;

const MIN_OBSERVED: usize = 48;
const MIN_TRAIN: usize = 24;
const MAX_FILLED_SHARE: f64 = 1.0 / 3.0;
const MAX_STEPS: usize = 3000;
/// Past errors needed per lead time before an interval is stated.
const MIN_ERRORS: usize = 8;
/// Issue times per window. More of them mostly repeat the same errors and cost time.
const MAX_ORIGINS: usize = 100;
/// Values a model is fitted on, unless a daily pattern needs more.
const MAX_TRAIN: usize = 1000;

/// One model with its errors in both windows. `null` scores mean that the history is too short for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    pub model: ModelInfo,
    /// Errors in the earlier window, on which the choice between models is based.
    pub validation: Option<Scores>,
    /// Errors in the later window, which plays no part in that choice.
    pub test: Option<Scores>,
}

/// Which slots are forecast from where. Depends on the length of the series, never on its values.
pub(crate) struct Plan {
    pub horizon: usize,
    /// Slots in the validation window and, right after it, in the test window.
    pub window: usize,
    pub test_start: usize,
    /// Index of the last known value for each forecast; the very last one is the real forecast.
    pub origins: Vec<usize>,
    train: usize,
}

impl Plan {
    pub fn new(s: &Regular, horizon: usize) -> Result<Plan, ForecastError> {
        let (n, observed) = (s.values.len(), s.observed());
        if !(1..=MAX_STEPS).contains(&horizon) {
            return invalid(format!("the horizon must be 1 to {MAX_STEPS} steps, not {horizon}"));
        }
        if observed < MIN_OBSERVED {
            return insufficient(format!("{observed} regular values since the last long gap, at least {MIN_OBSERVED} are needed"));
        }
        if s.filled_share() > MAX_FILLED_SHARE {
            return insufficient(format!("{:.0} % of the expected values are missing", 100.0 * s.filled_share()));
        }
        // Two horizons per window, so that the longest lead time is judged from more than one situation.
        let window = (n / 5).max(2 * horizon).max(horizon + MIN_ERRORS - 1);
        let needed = 2 * window + MIN_TRAIN.max(horizon);
        if needed > n {
            return insufficient(format!("looking {horizon} steps ahead needs at least {needed} regular values, {n} are available"));
        }
        let period = s.daily_period();
        let mut stride = window.div_ceil(MAX_ORIGINS);
        // A stride that divides the day would only ever test the same times of day.
        while stride > 1 && period.is_some_and(|p| gcd(p, stride) > 1) {
            stride += 1;
        }
        let past = (n - 2 * window - 1..n - 1).step_by(stride).filter(|i| !s.filled[*i]);
        Ok(Plan {
            horizon,
            window,
            test_start: n - window,
            origins: past.chain([n - 1]).collect(),
            train: MAX_TRAIN.max(4 * period.unwrap_or(0)),
        })
    }

    fn validation(&self) -> Range<usize> {
        self.test_start - self.window..self.test_start
    }

    fn test(&self) -> Range<usize> {
        self.test_start..self.test_start + self.window
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// What a model says at one point in time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Issue {
    pub origin: usize,
    pub path: Vec<f64>,
    /// Distances of P10 and P90 from `path`, for the first steps with enough past errors.
    pub band: Vec<(f64, f64)>,
}

/// Forecasts from every origin in time order. Fitting and intervals use only values up to the origin:
/// an error enters the interval of a later forecast once its own target time has passed.
pub(crate) fn run(s: &Regular, model: &dyn Model, plan: &Plan) -> Option<Vec<Issue>> {
    let mut issues: Vec<Issue> = Vec::with_capacity(plan.origins.len());
    // Per step ahead: known errors in ascending order, and the first issue still waiting for its target.
    let mut known: Vec<(Vec<f64>, usize)> = vec![(Vec::new(), 0); plan.horizon];
    for &origin in &plan.origins {
        let path = model.fit(&s.values[(origin + 1).saturating_sub(plan.train)..=origin])?.predict(plan.horizon);
        for (i, (errors, next)) in known.iter_mut().enumerate() {
            while let Some(earlier) = issues.get(*next).filter(|e| e.origin + i < origin) {
                let target = earlier.origin + i + 1;
                if !s.filled[target] {
                    let error = s.values[target] - earlier.path[i];
                    errors.insert(errors.partition_point(|e| *e < error), error);
                }
                *next += 1;
            }
        }
        issues.push(Issue { origin, path, band: band(&known) });
    }
    Some(issues)
}

/// Empirical P10 and P90 of the errors per step. They enclose zero and move apart with the lead time.
fn band(known: &[(Vec<f64>, usize)]) -> Vec<(f64, f64)> {
    let enough = known.iter().map(|k| &k.0).take_while(|e| e.len() >= MIN_ERRORS);
    // Ranks out of n + 1, because a new error is as likely to fall beyond the extremes as between two old ones.
    let rank = |e: &[f64]| ((e.len() + 1) / 10).max(1);
    let (mut down, mut up): (Vec<f64>, Vec<f64>) = enough.map(|e| (-e[rank(e) - 1].min(0.0), e[e.len() - rank(e)].max(0.0))).unzip();
    non_decreasing(&mut down);
    non_decreasing(&mut up);
    down.into_iter().zip(up).map(|(d, u)| (-d, u)).collect()
}

/// Replaces `x` by the closest non-decreasing sequence (pool adjacent violators). A running maximum
/// would also be monotone but keeps every upward outlier and makes the intervals too wide.
pub(crate) fn non_decreasing(x: &mut [f64]) {
    let mut blocks: Vec<(f64, usize)> = Vec::new();
    for &v in x.iter() {
        let mut block = (v, 1);
        while let Some((mean, n)) = blocks.pop_if(|b| b.0 > block.0) {
            let total = n + block.1;
            block = ((mean * n as f64 + block.0 * block.1 as f64) / total as f64, total);
        }
        blocks.push(block);
    }
    let pooled = blocks.into_iter().flat_map(|(mean, n)| std::iter::repeat_n(mean, n));
    x.iter_mut().zip(pooled).for_each(|(x, v)| *x = v);
}

fn scores(s: &Regular, issues: &[Issue], reference: &[Issue], targets: Range<usize>) -> Option<Scores> {
    let first = targets.start - 1;
    let origins = issues.iter().zip(reference).filter(|(i, _)| i.origin >= first);
    let pairs = origins.flat_map(|(issue, reference)| {
        let origin = issue.origin;
        let steps = (0..issue.path.len()).take_while(move |i| origin + i + 1 < targets.end);
        steps.filter(move |i| !s.filled[origin + i + 1]).map(move |i| Pair {
            origin: origin as i64,
            lead_secs: (i as i64 + 1) * s.step_secs,
            forecast: issue.path[i],
            band: issue.band.get(i).map(|(lo, hi)| (issue.path[i] + lo, issue.path[i] + hi)),
            observed: s.values[origin + i + 1],
            reference: Some(reference.path[i]),
        })
    });
    score(pairs)
}

/// Every model with its scores and its forecast from the end of the series; persistence comes first.
pub(crate) fn evaluate(s: &Regular, plan: &Plan) -> Vec<(Candidate, Option<Issue>)> {
    let reference = run(s, &Persistence, plan).unwrap_or_default();
    let judge = |model: Box<dyn Model>| {
        let issues = run(s, &*model, plan);
        let within = |targets: Range<usize>| scores(s, issues.as_ref()?, &reference, targets);
        let candidate = Candidate { model: model.info(), validation: within(plan.validation()), test: within(plan.test()) };
        (candidate, issues.and_then(|mut i| i.pop()))
    };
    models(s).into_iter().map(judge).collect()
}

/// Rolling-origin evaluation of all models for up to `horizon` steps ahead: each forecast is fitted
/// on nothing but the values before it, over two consecutive windows at the end of the series.
pub fn backtest(series: &Regular, horizon: usize) -> Result<Vec<Candidate>, ForecastError> {
    let plan = Plan::new(series, horizon)?;
    Ok(evaluate(series, &plan).into_iter().map(|(candidate, _)| candidate).collect())
}
