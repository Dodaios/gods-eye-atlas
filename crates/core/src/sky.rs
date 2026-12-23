//! What moves is held in memory until the next report and never written down.

use crate::read::{LayerData, LayerNote, LayerQuery, TimeBasis, feature};
use crate::{Atlas, RecordView, Result, Viewer};
use atlas_domain::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::RwLock;

/// So long a thing keeps its number.
const SAME_NUMBER: Duration = Duration::hours(1);
/// Ten thousand aircraft are in the air at once, and the point is to see all of them.
const MOST_SHOWN: usize = 25_000;

struct Report {
    at: Timestamp,
    things: Vec<Record>,
}

/// The newest reports of sources that keep nothing, each source by the part of the Earth it was
/// asked about.
pub(crate) struct Sky {
    sources: RwLock<HashMap<String, Sightings>>,
}

struct Sightings {
    /// Makes the numbers used on the map. It is another one for each source and after every hour, so
    /// that nobody can follow a number for a day or find it again in another source.
    salt: (Timestamp, String),
    /// By the part of the Earth.
    reports: BTreeMap<String, Report>,
}

impl Sky {
    pub fn new() -> Self {
        Sky { sources: RwLock::default() }
    }

    pub fn put(&self, d: &SourceDescriptor, part: &str, moving: Vec<Moving>, now: Timestamp) -> Result<usize> {
        let kind = d.kinds.first().cloned().unwrap_or_default();
        let mut all = self.sources.write().expect("sky lock");
        if all.get(&d.id).is_none_or(|s| now - s.salt.0 >= SAME_NUMBER) {
            let salt = (now, crate::access::random_secret()?);
            all.insert(d.id.clone(), Sightings { salt, reports: BTreeMap::new() });
        }
        let Some(source) = all.get_mut(&d.id) else { return Ok(0) };
        let things: Vec<_> = moving
            .into_iter()
            .map(|m| {
                let digest = Sha256::digest(format!("{}:{}", source.salt.1, m.key));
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
        let old = now - Duration::seconds(d.freshness.stale_after_secs as i64);
        source.reports.retain(|_, r| r.at > old);
        source.reports.insert(part.to_owned(), Report { at: now, things });
        Ok(n)
    }

    pub fn clear(&self, source_id: &str) {
        self.sources.write().expect("sky lock").remove(source_id);
    }

    /// Every thing once, in its newest report.
    fn all(&self, d: &SourceDescriptor, now: Timestamp) -> Vec<Record> {
        let old = now - Duration::seconds(d.freshness.stale_after_secs as i64);
        let sources = self.sources.read().expect("sky lock");
        let mut newest: HashMap<&str, &Record> = HashMap::new();
        for r in sources.get(&d.id).into_iter().flat_map(|s| s.reports.values()).filter(|r| r.at > old).flat_map(|r| &r.things) {
            let e = newest.entry(&r.id).or_insert(r);
            if r.event_time > e.event_time {
                *e = r;
            }
        }
        newest.into_values().cloned().collect()
    }
}

/// A program with a key could ask every minute and write down what nothing here writes down.
pub(crate) fn only_people(viewer: &Viewer) -> Result<()> {
    if viewer.is_person() {
        return Ok(());
    }
    Err(crate::AtlasError::Forbidden("what moves is shown on the map to people only".into()))
}

impl Atlas {
    /// One thing that moves, as last reported. For the page that shows the map only: `record` does not
    /// know it, so no tool, board, export or journal can pass it on.
    pub fn moving_record(&self, viewer: &Viewer, id: &str) -> Option<Result<RecordView>> {
        let d = self.descriptor(id.split_once(':')?.0).ok().filter(|d| d.keeps == Keeps::Nothing)?;
        let found = self.check(viewer, &d.id).and_then(|_| only_people(viewer)).and_then(|()| {
            let r = self.0.sky.all(&d, self.now()).into_iter().find(|r| r.id == id);
            r.ok_or_else(|| crate::AtlasError::NotFound("this aircraft; it was not reported again".into()))
        });
        Some(found.map(|record| {
            let at = record.retrieved_at;
            RecordView { record, revision: 1, known_from: at, verified_at: at, simulated: d.simulated }
        }))
    }

    pub(crate) fn moving_layer(&self, viewer: &Viewer, d: &SourceDescriptor, spec: &LayerSpec, q: &LayerQuery) -> Result<LayerData> {
        only_people(viewer)?;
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
