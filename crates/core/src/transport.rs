//! Weather beside the totals of an airport. Both are shown next to each other; that one is the
//! reason for the other is never more than a hypothesis of a person.

use crate::boards::edge;
use crate::{Atlas, AtlasError, Result, Viewer, WeatherValue, new_id};
use atlas_domain::*;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;

/// Wind of force 7 and more, from where headwinds are felt on the ground and at the airport.
const STRONG_WIND: f64 = 13.9;
/// Hours of history without which nobody can say what is usual.
const NEEDED_HISTORY: i64 = 24;

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct WeatherBeside {
    pub record_id: String,
    pub place: String,
    pub at: Timestamp,
    pub flights: f64,
    /// Percent of the published flights that are 15 minutes late or more.
    /// Missing if the provider does not say.
    pub delayed_percent: Option<f64>,
    pub cancelled_percent: Option<f64>,
    /// The middle of the last seven days. Missing until a full day is known.
    pub usual_delayed_percent: Option<f64>,
    /// Model values at the airport, not measurements.
    pub weather: Vec<WeatherValue>,
    /// What stands out, as keys: `strong_wind`, `freezing_precipitation`, `more_delays`.
    pub notable: Vec<String>,
}

fn percent(r: &Record, key: &str) -> Option<f64> {
    let (n, all) = (r.attributes.get(key)?.as_f64()?, r.value?);
    (all > 0.0).then(|| (1000.0 * n / all).round() / 10.0)
}

impl Atlas {
    pub fn weather_beside(&self, viewer: &Viewer, record_id: &str) -> Result<WeatherBeside> {
        let v = self.record(viewer, record_id)?;
        let r = &v.record;
        let (Some(Geometry::Point(at)), true) = (&r.geometry, r.kind == "airport_activity") else {
            return Err(AtlasError::Invalid("weather is compared with the totals of an airport only".into()));
        };
        let history = self.revisions(viewer, record_id)?;
        let mut shares: Vec<(Timestamp, f64)> = history
            .iter()
            .filter(|h| h.record.event_time > r.event_time - Duration::days(7) && h.record.event_time < r.event_time)
            .filter_map(|h| Some((h.record.event_time, percent(&h.record, "delayed_15_min_or_more")?)))
            .collect();
        let known = shares.iter().map(|(t, _)| *t).min().map(|first| r.event_time - first);
        shares.sort_by(|a, b| a.1.total_cmp(&b.1));
        let usual = known.filter(|k| *k >= Duration::hours(NEEDED_HISTORY)).map(|_| shares[shares.len() / 2].1);
        let weather = self.weather_at(viewer, *at, Some(r.event_time))?;
        let value = |metric: &str| weather.iter().find(|w| w.metric == metric).map(|w| w.value);
        let delayed = percent(r, "delayed_15_min_or_more");
        let mut notable = Vec::new();
        if value("wind_speed_10m").is_some_and(|w| w >= STRONG_WIND) {
            notable.push("strong_wind".to_owned());
        }
        if value("temperature_2m").is_some_and(|t| t <= 0.5) && value("precipitation_rate").is_some_and(|p| p >= 0.1) {
            notable.push("freezing_precipitation".to_owned());
        }
        if usual.zip(delayed).is_some_and(|(u, d)| d >= u + 5.0 && d >= 1.5 * u) {
            notable.push("more_delays".to_owned());
        }
        Ok(WeatherBeside {
            record_id: r.id.clone(),
            place: r.title.clone(),
            at: r.event_time,
            flights: r.value.unwrap_or(0.0),
            delayed_percent: delayed,
            cancelled_percent: percent(r, "cancelled"),
            usual_delayed_percent: usual,
            weather,
            notable,
        })
    }

    /// Writes the comparison on a board as an assumption that somebody still has to check.
    pub fn note_weather_hypothesis(&self, viewer: &Viewer, board: &str, record_id: &str, at: [f64; 2], actor: &str) -> Result<BoardNode> {
        let w = self.weather_beside(viewer, record_id)?;
        if w.notable.is_empty() {
            return Err(AtlasError::Conflict("neither the weather nor the delays stand out".into()));
        }
        let now = self.now();
        let airport = self.pin_record(viewer, board, record_id, at, actor)?;
        let mut body = match w.delayed_percent {
            Some(d) => format!("{d} % of {} flights are 15 minutes late or more", w.flights),
            None => format!("{} flights, delays are not known", w.flights),
        };
        if let Some(u) = w.usual_delayed_percent {
            body += &format!(", usual are {u} %");
        }
        body += ".\n";
        for v in &w.weather {
            body += &format!("{}: {} {}\n", v.label, v.value, v.unit);
        }
        body += "The weather comes from a model. Other reasons were not looked at: staff, technology, delays at other airports.";
        let mut derived_from = vec![airport.source_id.clone().unwrap_or_default()];
        derived_from.extend(w.weather.iter().map(|v| v.source_id.clone()));
        derived_from.sort();
        derived_from.dedup();
        let node = BoardNode {
            id: new_id("node"),
            board_id: board.to_owned(),
            node_type: NodeType::Hypothesis,
            class: EvidenceClass::HumanHypothesis,
            title: "The weather could play a part in the delays".into(),
            body,
            x: at[0],
            y: at[1] + 220.0,
            width: None,
            height: None,
            parent_id: None,
            record_id: None,
            record_revision: None,
            record: None,
            source_id: None,
            derived_from,
            data: json!({ "notable": w.notable }),
            created_by: actor.to_owned(),
            created_at: now,
            updated_at: now,
        };
        let why = "Same place and time. That alone says nothing about a cause.".to_owned();
        let link = edge(board, &node.id, &airport.id, Relation::RefersTo, EvidenceStatus::Unconfirmed, why, actor, now);
        self.0.db.put_board_items(std::slice::from_ref(&node), &[link], now)?;
        Ok(node)
    }
}
