//! Asks a provider about the part of the Earth somebody is looking at, once for everybody and
//! never more often than agreed.

use crate::{Atlas, AtlasError, Result, Viewer};
use atlas_connector::{ConnectorError, FetchContext, FetchOutcome};
use atlas_domain::*;
use atlas_storage::HealthRow;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

/// Cells asked about for one view. Whoever sees more than that has to come closer.
const CELLS_PER_VIEW: usize = 4;
const TIME_LIMIT: std::time::Duration = std::time::Duration::from_secs(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LookState {
    /// What is stored for this view is new enough.
    Fresh,
    /// The provider was asked and has answered.
    Updated,
    Offline,
    /// The source is switched off, or the provider asked for a pause.
    Paused,
    /// The provider did not answer properly; the state of the source says why.
    Failed,
    /// As many requests as agreed for one day were made.
    LimitReached,
    /// The layer is not asked for by place.
    NotNeeded,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LookReport {
    pub state: LookState,
    /// When asking again makes sense.
    pub again_in_secs: u64,
}

/// When which cell was asked for last.
#[derive(Default)]
pub(crate) struct Looks(Mutex<HashMap<(String, i64, i64), Timestamp>>);

#[derive(Default, Serialize, Deserialize)]
struct Asked {
    day: String,
    n: u32,
}

/// The cells of a view, the one in the middle first.
fn cells(view: BBox, size: f64, only_middle: bool) -> Vec<(i64, i64)> {
    let [lon, lat] = view.center();
    let cell = |lon: f64, lat: f64| (((lon + 180.0) / size).floor() as i64, ((lat + 90.0) / size).floor() as i64);
    if only_middle {
        return vec![cell(lon, lat)];
    }
    let (columns, rows) = ((360.0 / size).round() as i64, (180.0 / size).round() as i64);
    let middle = cell(lon, lat.clamp(-89.999, 89.999));
    let seen = |&(x, y): &(i64, i64)| {
        let (west, south) = (x as f64 * size - 180.0, y as f64 * size - 90.0);
        view.split().iter().any(|v| v.west < west + size && v.east > west && v.south < south + size && v.north > south)
    };
    let around = (-2..=2).flat_map(|dx| (-2..=2).map(move |dy| (dx, dy)));
    let mut all: Vec<(i64, i64)> = around.map(|(dx, dy)| ((middle.0 + dx).rem_euclid(columns), middle.1 + dy)).collect();
    all.retain(|c| (0..rows).contains(&c.1) && seen(c));
    all.sort_unstable();
    all.dedup();
    let away = |&(x, y): &(i64, i64)| {
        let dx = (((x as f64 + 0.5) * size - 180.0 - lon) + 540.0).rem_euclid(360.0) - 180.0;
        let dy = (y as f64 + 0.5) * size - 90.0 - lat;
        dx * dx + dy * dy
    };
    all.sort_by(|a, b| away(a).total_cmp(&away(b)));
    all.truncate(CELLS_PER_VIEW);
    all
}

impl Atlas {
    /// Called by the page when the map comes to rest, and again while it stays there.
    pub async fn look_at(&self, viewer: &Viewer, layer_id: &str, view: BBox) -> Result<LookReport> {
        let d = self.visible_sources(viewer).into_iter().find(|d| d.layers.iter().any(|l| l.id == layer_id));
        let d = d.ok_or_else(|| AtlasError::NotFound(format!("layer {layer_id}")))?;
        let Some(rule) = d.on_demand else { return Ok(LookReport { state: LookState::NotNeeded, again_in_secs: 3600 }) };
        let answer = |state, again_in_secs| Ok(LookReport { state, again_in_secs });
        let entry = self.entry(&d.id)?;
        let mut state = LookState::Fresh;
        for (x, y) in cells(view, rule.cell_deg, d.keeps == Keeps::Nothing) {
            // Everybody else who looks at the same place waits here and then finds it answered.
            let _turn = entry.busy.lock().await;
            let now = self.now();
            let key = (d.id.clone(), x, y);
            let last = self.0.looks.0.lock().expect("look lock").get(&key).copied();
            if last.is_some_and(|t| (now - t).num_seconds() < rule.keep_secs as i64) {
                continue;
            }
            if self.0.network.is_offline() {
                return answer(LookState::Offline, 60);
            }
            let h = self.health(&d.id)?;
            if !h.enabled {
                return answer(LookState::Paused, 600);
            }
            if let Some(until) = h.suspended_until.filter(|t| *t > now) {
                return answer(LookState::Paused, (until - now).num_seconds().max(1) as u64);
            }
            if !self.may_ask_once_more(&d.id, rule.per_day, now)? {
                return answer(LookState::LimitReached, 3600);
            }
            // Noted before asking: a cell that fails is not asked for again at once either.
            self.0.looks.0.lock().expect("look lock").insert(key, now);
            let west = x as f64 * rule.cell_deg - 180.0;
            let south = y as f64 * rule.cell_deg - 90.0;
            let area = BBox { west, south, east: (west + rule.cell_deg).min(180.0), north: (south + rule.cell_deg).min(90.0) };
            let result = match self.fetcher(&entry) {
                Err(e) => Err(e),
                Ok(http) => {
                    let ctx = FetchContext { http, now };
                    tokio::time::timeout(TIME_LIMIT, entry.connector.fetch_area(&ctx, area)).await.unwrap_or(Err(ConnectorError::Timeout))
                }
            };
            let asked = d.clone();
            let failed = result.is_err();
            let stored = self.blocking(move |a| a.accept_area(&asked, &format!("{x}/{y}"), result, now)).await;
            if failed {
                let pause = self.health(&d.id)?.suspended_until.map_or(60, |t| (t - now).num_seconds().max(1) as u64);
                return answer(LookState::Failed, pause);
            }
            stored?;
            state = LookState::Updated;
        }
        answer(state, rule.keep_secs)
    }

    fn may_ask_once_more(&self, source_id: &str, per_day: u32, now: Timestamp) -> Result<bool> {
        let key = format!("asked/{source_id}");
        let day = now.format("%Y-%m-%d").to_string();
        let mut a = self.0.db.setting::<Asked>(&key)?.filter(|a| a.day == day).unwrap_or(Asked { day, n: 0 });
        if a.n >= per_day {
            return Ok(false);
        }
        a.n += 1;
        self.0.db.set_setting(&key, &a)?;
        Ok(true)
    }

    fn accept_area(
        &self,
        d: &SourceDescriptor,
        part: &str,
        result: std::result::Result<FetchOutcome, ConnectorError>,
        now: Timestamp,
    ) -> Result<()> {
        let batch = match result {
            Ok(FetchOutcome::Updated(b)) => b,
            Ok(FetchOutcome::NotModified) => return Ok(()),
            Err(e) => {
                self.0.db.note_refresh(&HealthRow { last_attempt: Some(now), ..self.health(&d.id)? })?;
                return Err(self.record_failure(&d.id, d, &e, now, 0));
            }
        };
        let h = self.health(&d.id)?;
        if !h.enabled {
            return Err(AtlasError::Conflict(format!("{} was switched off meanwhile", d.name)));
        }
        let data_timestamp = batch.data_timestamp.or(Some(now));
        self.store_part(d, part, batch, now, &mut Default::default())?;
        self.0.db.note_refresh(&HealthRow {
            last_attempt: Some(now),
            last_success: Some(now),
            data_timestamp,
            consecutive_failures: 0,
            last_error: None,
            suspended_until: None,
            ..h
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_comes_first_and_the_date_line_is_no_wall() {
        let view = BBox { west: -74.6, south: 40.2, east: -73.4, north: 41.3 };
        let c = cells(view, 1.0, false);
        assert_eq!((c.len(), c[0]), (4, (105, 130)), "the cell from 75 to 74 west, 40 to 41 north");
        assert_eq!(cells(view, 2.0, true).len(), 1);
        let across = BBox { west: 179.5, south: 0.2, east: -179.5, north: 0.8 };
        let mut c = cells(across, 1.0, false);
        c.sort();
        assert_eq!(c, [(0, 90), (359, 90)]);
        assert_eq!(cells(BBox::WORLD, 1.0, false).len(), CELLS_PER_VIEW, "nobody can ask for the whole Earth");
    }
}
