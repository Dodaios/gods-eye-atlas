use crate::Regular;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelInfo {
    pub id: String,
    pub version: String,
    pub description: String,
}

/// A forecasting method. `fit` sees nothing but the training slice, oldest value first.
pub trait Model {
    fn id(&self) -> &'static str;
    /// Changes whenever the same data could lead to different numbers.
    fn version(&self) -> &'static str {
        "1"
    }
    /// One plain sentence for readers without a statistics background.
    fn description(&self) -> &'static str;
    /// `None` when the slice is too short for this method.
    fn fit(&self, train: &[f64]) -> Option<Fitted>;

    fn info(&self) -> ModelInfo {
        ModelInfo { id: self.id().into(), version: self.version().into(), description: self.description().into() }
    }
}

type Path = Box<dyn Fn(usize) -> Vec<f64>>;

pub struct Fitted {
    low: f64,
    high: f64,
    path: Path,
}

impl Fitted {
    fn new(train: &[f64], path: impl Fn(usize) -> Vec<f64> + 'static) -> Option<Self> {
        let (min, max) = train.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        Some(Fitted { low: min - (max - min), high: max + (max - min), path: Box::new(path) })
    }

    /// A forecast given directly as a function of the number of steps ahead.
    fn by_step(train: &[f64], value: impl Fn(usize) -> f64 + 'static) -> Option<Self> {
        Self::new(train, move |steps| (1..=steps).map(&value).collect())
    }

    /// Values for 1 to `steps` steps ahead. They never leave the training range by more than its own
    /// width, which keeps a badly conditioned fit from running away.
    pub fn predict(&self, steps: usize) -> Vec<f64> {
        (self.path)(steps).into_iter().map(|v| v.clamp(self.low, self.high)).collect()
    }
}

/// All methods that suit the spacing of `series`; persistence, the yardstick, comes first.
pub fn models(series: &Regular) -> Vec<Box<dyn Model>> {
    let mut all: Vec<Box<dyn Model>> = vec![
        Box::new(Persistence),
        Box::new(DampedDrift),
        Box::new(MovingAverage),
        Box::new(ExponentialSmoothing),
        Box::new(HoltDamped),
        Box::new(Autoregression),
    ];
    if let Some(period) = series.daily_period() {
        all.push(Box::new(SeasonalNaive { period }));
        all.push(Box::new(DailyPattern { period }));
    }
    all
}

fn mean(x: &[f64]) -> f64 {
    x.iter().sum::<f64>() / x.len() as f64
}

/// Sum of `phi^1 ..= phi^steps`.
fn damped_steps(phi: f64, steps: usize) -> f64 {
    phi * (1.0 - phi.powi(steps as i32)) / (1.0 - phi)
}

/// The parameters with the smallest training error; the first of several equal ones.
fn best_by<P>(options: impl IntoIterator<Item = P>, error: impl Fn(&P) -> f64) -> Option<P> {
    options.into_iter().map(|p| (error(&p), p)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, p)| p)
}

pub(crate) struct Persistence;

impl Model for Persistence {
    fn id(&self) -> &'static str {
        "persistence"
    }
    fn description(&self) -> &'static str {
        "Assumes the latest measured value stays as it is."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let last = *train.last()?;
        Fitted::by_step(train, move |_| last)
    }
}

struct DampedDrift;

impl Model for DampedDrift {
    fn id(&self) -> &'static str {
        "damped_drift"
    }
    fn description(&self) -> &'static str {
        "Continues the average change of the last 12 steps and lets it fade out."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let last = *train.last()?;
        let slope = (last - train.get(train.len().checked_sub(13)?)?) / 12.0;
        Fitted::by_step(train, move |h| last + slope * damped_steps(0.9, h))
    }
}

struct MovingAverage;

impl Model for MovingAverage {
    fn id(&self) -> &'static str {
        "moving_average"
    }
    fn description(&self) -> &'static str {
        "Expects the average of the most recent values; how many are averaged is chosen from past data."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let (n, last) = (train.len(), *train.last()?);
        let mut sums = vec![0.0; n + 1];
        for (i, v) in train.iter().enumerate() {
            sums[i + 1] = sums[i] + (v - last);
        }
        let average = |end: usize, width: usize| (sums[end] - sums[end - width]) / width as f64;
        let widths = (2..).map(|e| 1usize << e).take_while(|w| *w <= n / 2);
        let width = best_by(widths, |w| (n / 2..n).map(|t| (train[t] - last - average(t, *w)).powi(2)).sum())?;
        let level = last + average(n, width);
        Fitted::by_step(train, move |_| level)
    }
}

struct ExponentialSmoothing;

impl Model for ExponentialSmoothing {
    fn id(&self) -> &'static str {
        "exponential_smoothing"
    }
    fn description(&self) -> &'static str {
        "Expects a weighted average of all past values in which recent ones count most."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let start = mean(train.get(..8)?);
        let smooth =
            |alpha: f64| train.iter().fold((start, 0.0), |(level, sse), v| (level + alpha * (v - level), sse + (v - level) * (v - level)));
        let alpha = best_by([0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9], |a| smooth(*a).1)?;
        let level = smooth(alpha).0;
        Fitted::by_step(train, move |_| level)
    }
}

struct HoltDamped;

impl Model for HoltDamped {
    fn id(&self) -> &'static str {
        "holt_damped"
    }
    fn description(&self) -> &'static str {
        "Follows the smoothed level and trend of the series and lets the trend fade out."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let start = (train[0], (train.get(8)? - train[0]) / 8.0, 0.0);
        let smooth = |(alpha, beta, phi): (f64, f64, f64)| {
            train[1..].iter().fold(start, |(level, trend, sse), v| {
                let expected = level + phi * trend;
                let error = v - expected;
                (expected + alpha * error, phi * trend + alpha * beta * error, sse + error * error)
            })
        };
        let grid = [0.2, 0.5, 0.8, 0.95].into_iter().flat_map(|a| [0.05, 0.2, 0.5].map(|b| (a, b)));
        let options = grid.flat_map(|(a, b)| [0.85, 0.97].map(|phi| (a, b, phi)));
        let best = best_by(options, |o| smooth(*o).2)?;
        let (level, trend, _) = smooth(best);
        Fitted::by_step(train, move |h| level + trend * damped_steps(best.2, h))
    }
}

struct SeasonalNaive {
    period: usize,
}

impl Model for SeasonalNaive {
    fn id(&self) -> &'static str {
        "seasonal_naive"
    }
    fn description(&self) -> &'static str {
        "Repeats the values measured at the same time of day on the latest day."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let day = train[train.len().checked_sub(3 * self.period)?..][2 * self.period..].to_vec();
        Fitted::by_step(train, move |h| day[(h - 1) % day.len()])
    }
}

struct DailyPattern {
    period: usize,
}

impl Model for DailyPattern {
    fn id(&self) -> &'static str {
        "daily_pattern"
    }
    fn description(&self) -> &'static str {
        "Starts from the latest value and adds the average daily pattern and trend of the last three days; the trend fades out."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        const DAYS: usize = 3;
        let (p, last) = (self.period, *train.last()?);
        let recent = &train[train.len().checked_sub(DAYS * p + 1)?..];
        // How far the value had moved `h` steps after this time of day, averaged over the days.
        let moved = |h: usize| (0..DAYS).map(|d| recent[d * p + h] - recent[d * p]).sum::<f64>() / DAYS as f64;
        let slope = moved(p) / p as f64;
        let pattern: Vec<f64> = (0..p).map(|h| moved(h) - slope * h as f64).collect();
        // A day later the trend counts for four fifths.
        let phi = 0.8_f64.powf(1.0 / p as f64);
        Fitted::by_step(train, move |h| last + pattern[h % p] + slope * damped_steps(phi, h))
    }
}

const MAX_ORDER: usize = 12;

pub(crate) struct Autoregression;

impl Model for Autoregression {
    fn id(&self) -> &'static str {
        "autoregression"
    }
    fn description(&self) -> &'static str {
        "Predicts each change from the changes just before it, using up to 12 of them as far as past data support it."
    }
    fn fit(&self, train: &[f64]) -> Option<Fitted> {
        let last = *train.last()?;
        let mut changes: Vec<f64> = train.windows(2).map(|w| w[1] - w[0]).collect();
        let max_order = MAX_ORDER.min(changes.len() / 4);
        if max_order == 0 {
            return None;
        }
        let drift = mean(&changes);
        changes.iter_mut().for_each(|c| *c -= drift);
        let largest = changes.iter().fold(0.0, |m: f64, c| m.max(c.abs()));
        let weights = ar_weights(&changes, max_order);
        let recent: Vec<f64> = changes.iter().rev().take(weights.len()).copied().collect();
        Fitted::new(train, move |steps| {
            let (mut recent, mut level) = (recent.clone(), last);
            (0..steps)
                .map(|_| {
                    // No predicted change exceeds the largest one seen, so an unstable fit stays finite.
                    let next = dot(&weights, &recent).clamp(-largest, largest);
                    recent.insert(0, next);
                    recent.pop();
                    level += drift + next;
                    level
                })
                .collect()
        })
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Least-squares weights of the preceding values (nearest first) with a small ridge. The number of
/// weights is the one with the lowest AIC.
///
/// One Cholesky factorisation serves all orders: its leading blocks factorise the smaller problems,
/// and each further row lowers the residual sum of squares by `z[i]^2`.
pub(crate) fn ar_weights(x: &[f64], max_order: usize) -> Vec<f64> {
    let lag = |k: usize| &x[max_order - k..x.len() - k];
    let total = dot(lag(0), lag(0));
    // Scaled by the predictors, not by `total`: a spike that only they contain must not drown the ridge.
    let ridge = 1e-6 * (1..=max_order).map(|k| dot(lag(k), lag(k))).sum::<f64>() / max_order as f64;
    if ridge < 1e-200 {
        return Vec::new();
    }
    let mut l = vec![vec![0.0; max_order]; max_order];
    let mut z = vec![0.0; max_order];
    for i in 0..max_order {
        for j in 0..=i {
            let rest = dot(lag(i + 1), lag(j + 1)) - dot(&l[i][..j], &l[j][..j]);
            l[i][j] = if i == j { (rest + ridge).max(ridge).sqrt() } else { rest / l[j][j] };
        }
        z[i] = (dot(lag(i + 1), lag(0)) - dot(&l[i][..i], &z[..i])) / l[i][i];
    }
    let rows = (x.len() - max_order) as f64;
    let aic = |order: &usize| {
        let rss = total - dot(&z[..*order], &z[..*order]);
        rows * rss.max(total * 1e-12).ln() + 2.0 * *order as f64
    };
    let order = best_by(0..=max_order, aic).unwrap_or(0);
    let mut weights = vec![0.0; order];
    for i in (0..order).rev() {
        let later: f64 = (i + 1..order).map(|k| l[k][i] * weights[k]).sum();
        weights[i] = (z[i] - later) / l[i][i];
    }
    weights
}
