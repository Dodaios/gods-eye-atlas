use crate::read::hours_before;
use crate::{Atlas, AtlasError, Result, SeriesView, Viewer};
use atlas_domain::*;
use atlas_forecast::{Change, Evaluation, ForecastError, ForecastOptions, LocalForecast, detect_change, evaluate_official, forecast};
use atlas_storage::PointQuery;
use schemars::JsonSchema;
use serde::Serialize;

/// Longer histories add little to a forecast of a few days.
const HISTORY_DAYS: i64 = 60;

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OfficialForecastView {
    pub series: Series,
    /// The newest issue known at the requested time.
    pub points: Vec<Point>,
    /// How earlier issues compare with what was measured later.
    pub evaluation: Evaluation,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ForecastView {
    pub observed: SeriesView,
    /// Computed on this machine from past values. It is not an official forecast.
    pub local: Option<LocalForecast>,
    /// Why there is no local forecast.
    pub local_unavailable: Option<String>,
    pub official: Vec<OfficialForecastView>,
    pub change: Option<Change>,
}

impl From<ForecastError> for AtlasError {
    fn from(e: ForecastError) -> Self {
        AtlasError::Invalid(e.to_string())
    }
}

impl Atlas {
    /// Everything known about the future of one measured series. With `as_of`, only what was known
    /// at that time is used, so that a past forecast can be checked against what followed.
    pub fn forecast(&self, viewer: &Viewer, series_id: &str, hours: u32, as_of: Option<Timestamp>) -> Result<ForecastView> {
        let now = as_of.unwrap_or_else(|| self.now());
        let q = PointQuery { from: Some(hours_before(now, 24 * HISTORY_DAYS)?), to: Some(now), as_of, latest_issue: false };
        let observed = self.series(viewer, series_id, &q)?;
        if observed.series.kind != SeriesKind::Observation {
            return Err(AtlasError::Invalid("choose a measured series; this one is a forecast".into()));
        }
        let hours = hours.clamp(1, 24 * 14);
        let options = ForecastOptions { step: None, unit: observed.series.unit.clone() };
        let (local, local_unavailable) = match forecast(&observed.points, Duration::hours(i64::from(hours)), options) {
            Ok(f) => (Some(f), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let change = detect_change(&observed.points, Duration::hours(24), &observed.series.unit).ok();
        let mut official = Vec::new();
        for s in self.list_series(viewer)?.into_iter().filter(|s| predicts(s, &observed.series)) {
            let points = self.series(viewer, &s.id, &PointQuery { as_of, latest_issue: true, ..Default::default() })?.points;
            let all = self.series(viewer, &s.id, &PointQuery { as_of, ..Default::default() })?.points;
            let evaluation = evaluate_official(&all, &observed.points, Duration::minutes(15));
            official.push(OfficialForecastView { series: s, points, evaluation });
        }
        Ok(ForecastView { observed, local, local_unavailable, official, change })
    }
}

/// Whether `f` is a forecast of what `o` measures: same quantity, unit and place.
pub(crate) fn predicts(f: &Series, o: &Series) -> bool {
    let near = match (f.lon.zip(f.lat), o.lon.zip(o.lat)) {
        (Some(a), Some(b)) => haversine_km(a.into(), b.into()) < 2.0,
        _ => f.place.eq_ignore_ascii_case(&o.place),
    };
    f.kind == SeriesKind::OfficialForecast && f.metric == o.metric && f.unit == o.unit && near
}
