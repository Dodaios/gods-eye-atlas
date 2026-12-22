//! Transparent statistical forecasts with time-ordered backtesting.
//!
//! Every number here is derived from the supplied values alone: no network, no clock, no randomness.
//! The forecast that is shown to a user is the last step of the very procedure whose past performance
//! is reported next to it, and too little data is an error rather than a guess.

mod backtest;
mod change;
mod evaluate;
mod forecast;
mod models;
mod regular;
#[cfg(test)]
mod tests;

pub use backtest::{Candidate, backtest};
pub use change::{Change, ChangeClass, detect_change};
pub use evaluate::{CalibrationBin, Evaluation, Metrics, Scores, brier_score, calibration_table, evaluate_official};
pub use forecast::{ForecastOptions, LocalForecast, forecast};
pub use models::{Fitted, Model, ModelInfo, models};
pub use regular::{Regular, regularize};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ForecastError {
    /// The data do not support an honest answer.
    Insufficient { reason: String },
    /// The request itself makes no sense.
    Invalid { reason: String },
}

impl std::fmt::Display for ForecastError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ForecastError::Insufficient { reason } => write!(f, "not enough data: {reason}"),
            ForecastError::Invalid { reason } => write!(f, "invalid request: {reason}"),
        }
    }
}

impl std::error::Error for ForecastError {}

pub(crate) fn insufficient<T>(reason: impl Into<String>) -> Result<T, ForecastError> {
    Err(ForecastError::Insufficient { reason: reason.into() })
}

pub(crate) fn invalid<T>(reason: impl Into<String>) -> Result<T, ForecastError> {
    Err(ForecastError::Invalid { reason: reason.into() })
}
