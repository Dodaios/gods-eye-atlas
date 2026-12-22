//! What moves is held in memory until the next report and never written down.

use crate::read::{LayerData, LayerNote, LayerQuery, TimeBasis, feature};
use crate::{Atlas, RecordView, Result, Viewer};
use atlas_domain::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::RwLock;

/// Ten thousand aircraft are in the air at once, and the point is to see all of them.
const MOST_SHOWN: usize = 25_000;

struct Report {
    at: Timestamp,
    things: Vec<Record>,
}

/// The newest reports of sources that keep nothing, each source by the part of the Earth it was
/// asked about.
pub(crate) struct Sky {
    /// Different at every start, so that not even the numbers used on the map connect two days.
    salt: String,
    reports: RwLock<HashMap<String, BTreeMap<String, Report>>>,
}

impl Sky {
    pub fn new() -> Result<Self> {
        Ok(Sky { salt: crate::access::random_secret()?, reports: RwLock::default() })
    }

    pub fn put(&self, d: &SourceDescriptor, part: &str, moving: Vec<Moving>, now: Timestamp) -> usize {
        let kind = d.kinds.first().cloned().unwrap_or_default();
        let things: Vec<_> = moving
            .into_iter()
            .map(|m| {
                let digest = Sha256::digest(format!("{}:{}", self.salt, m.key));
                let key: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
                let mut r = Record::new(&d.id, key, &kind, m.title.unwrap_or_else(|| "Aircraft".into()), m.seen_at, now);
                r.geometry = Some(Geometry::Point([m.lon, m.lat]));
                (r.value, r.unit) = (m.value, m.unit);
                r.attributes.extend(m.attributes);
                match m.heading {
                    Some(h) => r.with_attr("heading", h),
                    None => r,
                }
            })
            .collect();
        let n = things.len();
        let mut all = self.reports.write().expect("sky lock");
        let parts = all.entry(d.id.clone()).or_default();
        let old = now - Duration::seconds(d.freshness.stale_after_secs as i64);
        parts.retain(|_, r| r.at > old);
        parts.insert(part.to_owned(), Report { at: now, things });
        n
    }

    pub fn clear(&self, source_id: &str) {
        self.reports.write().expect("sky lock").remove(source_id);
    }

    /// Every thing once, in its newest report.
    fn all(&self, d: &SourceDescriptor, now: Timestamp) -> Vec<Record> {
        let old = now - Duration::seconds(d.freshness.stale_after_secs as i64);
        let reports = self.reports.read().expect("sky lock");
        let mut newest: HashMap<&str, &Record> = HashMap::new();
        for r in reports.get(&d.id).into_iter().flat_map(BTreeMap::values).filter(|r| r.at > old).flat_map(|r| &r.things) {
            let e = newest.entry(&r.id).or_insert(r);
            if r.event_time > e.event_time {
                *e = r;
            }
        }
        newest.into_values().cloned().collect()
    }
}

impl Atlas {
    /// One thing that moves, as last reported. Only the page that shows the map asks for this.
    pub(crate) fn moving_record(&self, viewer: &Viewer, id: &str) -> Option<Result<RecordView>> {
        let d = self.descriptor(id.split_once(':')?.0).ok().filter(|d| d.keeps == Keeps::Nothing)?;
        let found = self.check(viewer, &d.id).and_then(|_| {
            let r = self.0.sky.all(&d, self.now()).into_iter().find(|r| r.id == id);
            r.ok_or_else(|| crate::AtlasError::NotFound("this aircraft; it was not reported again".into()))
        });
        Some(found.map(|record| {
            let at = record.retrieved_at;
            RecordView { record, revision: 1, known_from: at, verified_at: at, simulated: d.simulated }
        }))
    }

    pub(crate) fn moving_layer(&self, d: &SourceDescriptor, spec: &LayerSpec, q: &LayerQuery) -> Result<LayerData> {
        let state = self.status(d)?.state;
        let mut things = if q.at.is_some() { vec![] } else { self.0.sky.all(d, self.now()) };
        let inside = |r: &Record| match (&r.geometry, q.bbox) {
            (Some(Geometry::Point(p)), Some(b)) => b.contains(*p),
            _ => true,
        };
        things.retain(|r| inside(r) && q.min_value.is_none_or(|m| r.value.is_some_and(|v| v >= m)));
        things.truncate(MOST_SHOWN);
        let note = match state {
            _ if !things.is_empty() => LayerNote::Data,
            _ if q.at.is_some() => LayerNote::NotKept,
            SourceState::Disabled => LayerNote::SourceDisabled,
            SourceState::Pending => LayerNote::AwaitingFirstRefresh,
            SourceState::Unavailable => LayerNote::SourceUnavailable,
            SourceState::Offline => LayerNote::SourceUnavailable,
            _ => LayerNote::NoEvents,
        };
        Ok(LayerData {
            r#type: "FeatureCollection",
            total: things.len() as u64,
            features: things
                .into_iter()
                .filter_map(|record| {
                    let at = record.retrieved_at;
                    feature(&RecordView { record, revision: 1, known_from: at, verified_at: at, simulated: d.simulated })
                })
                .collect(),
            layer_id: spec.id.clone(),
            state,
            note,
            time_basis: TimeBasis::Current,
            binned: false,
        })
    }
}
