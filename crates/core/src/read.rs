//! Every way to read data. Each function takes a [`Viewer`]; there is no unfiltered variant.

use crate::{Atlas, AtlasError, Result};
use atlas_domain::*;
use atlas_storage::{Bin, PointQuery, RecordHit, RecordQuery};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Who is reading, and which sources they were granted.
#[derive(Debug, Clone, PartialEq)]
pub struct Viewer {
    pub audience: Audience,
    /// Whoever passes the data on to this audience: the person who asks a model, the key that
    /// exports a file. Nobody can pass on what they may not see themselves.
    pub on_behalf_of: Vec<Audience>,
    /// `None` means every source the audience may see.
    pub source_ids: Option<Vec<String>>,
    /// Boards hold the operator's own notes, which no source policy covers.
    pub boards: bool,
    pub missions: bool,
    /// Whether the journal shows what administrators did.
    pub administration: bool,
    /// The person or key itself, for what belongs to them: their missions and answers.
    pub identity: Option<Owner>,
}

impl Viewer {
    pub const OPERATOR: Viewer = Viewer {
        audience: Audience::Operator,
        on_behalf_of: Vec::new(),
        source_ids: None,
        boards: true,
        missions: true,
        administration: true,
        identity: Some(Owner::Operator),
    };

    /// Whether nothing is kept from this viewer, not even what a removed source left behind.
    pub(crate) fn is_operator(&self) -> bool {
        self.audience == Audience::Operator && self.on_behalf_of.is_empty() && self.source_ids.is_none() && self.administration
    }

    /// Boards are included for people and for models on the operator's own machines.
    pub fn new(audience: Audience) -> Self {
        let person = matches!(audience, Audience::Operator | Audience::Member);
        Viewer {
            audience,
            on_behalf_of: vec![],
            source_ids: None,
            boards: person || audience == Audience::LocalAi,
            missions: person,
            administration: audience == Audience::Operator,
            identity: None,
        }
    }

    /// The same rights, passed on: only what both this viewer and `audience` may see is left.
    pub fn passing_to(&self, audience: Audience) -> Viewer {
        let mut v = Viewer { audience, administration: false, ..self.clone() };
        v.on_behalf_of.push(self.audience);
        v
    }

    fn audiences(&self) -> impl Iterator<Item = Audience> {
        self.on_behalf_of.iter().copied().chain([self.audience])
    }

    /// Somebody who looks at the page, and not a program, a model or a file.
    pub(crate) fn is_person(&self) -> bool {
        self.audiences().all(|a| matches!(a, Audience::Operator | Audience::Member))
    }

    pub fn permits(&self, p: &DataPolicy) -> Result<(), Denied> {
        self.audiences().try_for_each(|a| p.permits(a))
    }

    pub fn reveals(&self, p: &DataPolicy, field: &str) -> bool {
        self.audiences().all(|a| p.reveals(a, field))
    }

    pub(crate) fn project(&self, p: &DataPolicy, r: Record) -> Result<Record, Denied> {
        self.audiences().try_fold(r, |r, a| p.project(a, r))
    }
}

/// `at` minus some hours, unless the calendar ends before that.
pub(crate) fn hours_before(at: Timestamp, hours: i64) -> Result<Timestamp> {
    let moved = Duration::try_hours(hours).and_then(|d| at.checked_sub_signed(d));
    moved.ok_or_else(|| AtlasError::Invalid("the time is out of range".into()))
}

/// How the past is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeBasis {
    /// The present state.
    Current,
    /// What this installation knew at that time, including values that were corrected later.
    Knowledge,
    /// Before this installation started recording: events in the order they happened, with today's
    /// values. It does not show what was known then.
    EventChronology,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RecordFilter {
    pub kinds: Vec<String>,
    pub source_ids: Vec<String>,
    pub bbox: Option<BBox>,
    /// Earliest event time.
    pub from: Option<Timestamp>,
    /// Latest event time.
    pub to: Option<Timestamp>,
    /// Only what is valid at this time.
    pub valid_at: Option<Timestamp>,
    /// Shows the state of this earlier time.
    pub as_of: Option<Timestamp>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub text: Option<String>,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RecordView {
    #[serde(flatten)]
    pub record: Record,
    pub revision: u32,
    /// When this revision became known here.
    pub known_from: Timestamp,
    /// When the provider last confirmed it.
    pub verified_at: Timestamp,
    /// Invented for trying things out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simulated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Attribution {
    pub source_id: String,
    pub name: String,
    pub text: String,
    pub url: Option<String>,
    pub license: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RecordList {
    pub items: Vec<RecordView>,
    /// Pass as `cursor` to continue; `null` at the end.
    pub next: Option<String>,
    pub time_basis: TimeBasis,
    /// Sources that were connected only after the requested time, so their entries are missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub without_history: Vec<String>,
    pub attribution: Vec<Attribution>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LayerView {
    #[serde(flatten)]
    pub spec: LayerSpec,
    pub source_id: String,
    pub source_name: String,
    pub state: SourceState,
    pub coverage: Coverage,
    pub simulated: bool,
    /// The layer is filled for the part of the Earth being looked at; see `/layers/{id}/look`.
    pub on_demand: bool,
    /// Whether earlier states can be shown.
    pub has_history: bool,
    /// The source is off until somebody has read its conditions and switched it on.
    pub needs_review: bool,
}

/// Why a layer looks the way it does. An empty map is never left unexplained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayerNote {
    Data,
    /// The source works and reports nothing for this view.
    NoEvents,
    /// The view lies outside the area the source covers.
    NoCoverage,
    SourceUnavailable,
    AwaitingFirstRefresh,
    SourceDisabled,
    /// Nothing was stored for that time.
    NoHistory,
    /// The source is one of which the past is not kept, on purpose or because of its size.
    NotKept,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LayerData {
    /// Always `FeatureCollection`.
    pub r#type: &'static str,
    pub features: Vec<Value>,
    pub layer_id: String,
    pub state: SourceState,
    pub note: LayerNote,
    pub time_basis: TimeBasis,
    /// Totals per cell instead of single features, because there are too many to draw.
    pub binned: bool,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LayerQuery {
    pub at: Option<Timestamp>,
    pub bbox: Option<BBox>,
    /// Overrides the layer's own time window.
    pub window_hours: Option<u32>,
    pub min_value: Option<f64>,
    /// More features than this are summarised into cells.
    pub limit: Option<usize>,
    /// Cell size in degrees for the summary.
    pub cell: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SeriesView {
    pub series: Series,
    pub points: Vec<Point>,
    pub time_basis: TimeBasis,
    pub attribution: Vec<Attribution>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct GridView {
    #[serde(flatten)]
    pub grid: Grid,
    /// Row by row from the north-west corner; missing cells are `null`.
    pub values: Vec<Option<f32>>,
    pub attribution: Vec<Attribution>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WeatherValue {
    pub metric: String,
    pub label: String,
    pub value: f64,
    pub unit: String,
    pub valid_at: Timestamp,
    pub issued: Timestamp,
    pub source_id: String,
}

const MAX_FEATURES: usize = 5_000;
/// Asks a policy whether anything at all is withheld. No field has this name.
pub(crate) const EVERY_FIELD: &str = "*";

impl Atlas {
    pub fn may_see(&self, viewer: &Viewer, source_id: &str) -> bool {
        self.entry(source_id).is_ok_and(|e| {
            viewer.permits(&e.connector.descriptor().policy).is_ok()
                && viewer.source_ids.as_ref().is_none_or(|ids| ids.iter().any(|i| i == source_id))
        })
    }

    /// Whether `viewer` may see this field of a source, and so everything calculated from it.
    pub(crate) fn may_see_field(&self, viewer: &Viewer, source_id: &str, field: &str) -> bool {
        self.may_see(viewer, source_id) && self.descriptor(source_id).is_ok_and(|d| viewer.reveals(&d.policy, field))
    }

    pub(crate) fn visible_sources(&self, viewer: &Viewer) -> Vec<SourceDescriptor> {
        let all = self.entries().into_iter().map(|e| e.connector.descriptor().clone());
        all.filter(|d| self.may_see(viewer, &d.id)).collect()
    }

    pub(crate) fn check(&self, viewer: &Viewer, source_id: &str) -> Result<SourceDescriptor> {
        let d = self.descriptor(source_id)?;
        viewer.permits(&d.policy)?;
        if !self.may_see(viewer, source_id) {
            return Err(AtlasError::Forbidden(format!("no access to the source {source_id}")));
        }
        Ok(d)
    }

    pub fn attribution(&self, source_ids: impl IntoIterator<Item = String>) -> Vec<Attribution> {
        let ids: std::collections::BTreeSet<_> = source_ids.into_iter().collect();
        let of = |id: String| {
            let d = self.descriptor(&id).ok()?;
            // Said once more here, because this line follows the data to wherever it is shown.
            let invented = d.simulated && !d.license.attribution.to_lowercase().contains("simulated");
            Some(Attribution {
                source_id: id,
                name: d.name,
                text: if invented { format!("Simulated data. {}", d.license.attribution) } else { d.license.attribution },
                url: d.license.attribution_url,
                license: d.license.name,
            })
        };
        ids.into_iter().filter_map(of).collect()
    }

    /// Before the first recorded revision nobody can say what was known, only what had happened.
    /// One source with a history is enough to show what was known; those that came later are named.
    fn time_basis(&self, as_of: Option<Timestamp>, source_ids: &[String]) -> Result<(TimeBasis, Vec<String>)> {
        let Some(t) = as_of else { return Ok((TimeBasis::Current, vec![])) };
        let (known, later): (Vec<_>, Vec<_>) = self.0.db.since(source_ids)?.into_iter().partition(|(_, since)| *since <= t);
        Ok(match known.is_empty() {
            true => (TimeBasis::EventChronology, vec![]),
            false => (TimeBasis::Knowledge, later.into_iter().map(|(id, _)| id).collect()),
        })
    }

    fn storage_query(&self, viewer: &Viewer, f: &RecordFilter) -> Result<(RecordQuery, TimeBasis, Vec<String>)> {
        // A filter on a field that is withheld would reveal it one comparison at a time. The search
        // index knows every text of a record, so where any field is withheld there is no search.
        let gives_away = |d: &SourceDescriptor| {
            (f.min_value.is_some() || f.max_value.is_some()) && !viewer.reveals(&d.policy, "value")
                || f.text.is_some() && !viewer.reveals(&d.policy, EVERY_FIELD)
        };
        let wanted = |d: &SourceDescriptor| f.source_ids.is_empty() || f.source_ids.contains(&d.id);
        let sources: Vec<_> = self.visible_sources(viewer).into_iter().filter(|d| wanted(d) && !gives_away(d)).collect();
        // A source that never has such records says nothing about the past of the others.
        let can_have = |d: &&SourceDescriptor| f.kinds.is_empty() || d.kinds.iter().any(|k| f.kinds.contains(k));
        let relevant: Vec<String> = sources.iter().filter(can_have).map(|d| d.id.clone()).collect();
        let (basis, without_history) = self.time_basis(f.as_of, &relevant)?;
        let ids = sources.into_iter().map(|d| d.id).collect();
        let to = if basis == TimeBasis::EventChronology { f.to.into_iter().chain(f.as_of).min() } else { f.to };
        let q = RecordQuery {
            kinds: f.kinds.clone(),
            source_ids: Some(ids),
            bbox: f.bbox,
            from: f.from,
            to,
            valid_at: f.valid_at,
            as_of: f.as_of.filter(|_| basis == TimeBasis::Knowledge),
            min_value: f.min_value,
            max_value: f.max_value,
            text: f.text.clone().filter(|t| !t.trim().is_empty()),
            include_withdrawn: false,
            limit: f.limit,
            cursor: f.cursor.clone(),
        };
        Ok((q, basis, without_history))
    }

    fn view(&self, viewer: &Viewer, hit: RecordHit) -> Result<RecordView> {
        let d = self.descriptor(&hit.record.source_id)?;
        Ok(RecordView {
            simulated: d.simulated,
            record: viewer.project(&d.policy, hit.record)?,
            revision: hit.revision,
            known_from: hit.known_from,
            verified_at: hit.verified_at,
        })
    }

    pub fn records(&self, viewer: &Viewer, f: &RecordFilter) -> Result<RecordList> {
        let (q, time_basis, without_history) = self.storage_query(viewer, f)?;
        let page = self.0.db.query_records(&q)?;
        let items = page.items.into_iter().map(|h| self.view(viewer, h)).collect::<Result<Vec<_>>>()?;
        let attribution = self.attribution(items.iter().map(|i| i.record.source_id.clone()));
        Ok(RecordList { items, next: page.next, time_basis, without_history, attribution })
    }

    pub fn count(&self, viewer: &Viewer, f: &RecordFilter) -> Result<u64> {
        Ok(self.0.db.count_records(&self.storage_query(viewer, f)?.0)?)
    }

    pub fn bins(&self, viewer: &Viewer, f: &RecordFilter, cell: f64) -> Result<Vec<Bin>> {
        Ok(self.0.db.bin_records(&self.storage_query(viewer, f)?.0, cell)?)
    }

    pub fn record(&self, viewer: &Viewer, id: &str) -> Result<RecordView> {
        let hit = self.0.db.record(id)?;
        self.check(viewer, &hit.record.source_id)?;
        self.view(viewer, hit)
    }

    pub fn revisions(&self, viewer: &Viewer, id: &str) -> Result<Vec<Revision>> {
        let policy = self.check(viewer, &self.0.db.record(id)?.record.source_id)?.policy;
        let revisions = self.0.db.revisions(id)?;
        let show = |r: Revision| {
            // Names of withheld fields are withheld as well.
            let record = viewer.project(&policy, r.record)?;
            let changed = r.changed.into_iter().filter(|c| viewer.reveals(&policy, c)).collect();
            Ok(Revision { record, changed, ..r })
        };
        revisions.into_iter().map(show).collect()
    }

    pub fn layers(&self, viewer: &Viewer) -> Result<Vec<LayerView>> {
        let mut out = Vec::new();
        for d in self.visible_sources(viewer) {
            let state = self.status(&d)?.state;
            for spec in d.layers {
                out.push(LayerView {
                    spec,
                    source_id: d.id.clone(),
                    source_name: d.name.clone(),
                    state,
                    coverage: d.coverage.clone(),
                    simulated: d.simulated,
                    on_demand: d.on_demand.is_some(),
                    has_history: d.keeps == Keeps::Versions,
                    needs_review: d.lifecycle == Lifecycle::RequiresReview && !self.health(&d.id)?.enabled,
                });
            }
        }
        Ok(out)
    }

    pub fn layer_data(&self, viewer: &Viewer, layer_id: &str, q: &LayerQuery) -> Result<LayerData> {
        let d = self.visible_sources(viewer).into_iter().find(|d| d.layers.iter().any(|l| l.id == layer_id));
        let d = d.ok_or_else(|| AtlasError::NotFound(format!("layer {layer_id}")))?;
        let spec = d.layers.iter().find(|l| l.id == layer_id).cloned().expect("found above");
        if d.keeps == Keeps::Nothing {
            return self.moving_layer(viewer, &d, &spec, q);
        }
        let at = q.at.unwrap_or_else(|| self.now());
        let window = q.window_hours.or(spec.window_hours);
        let f = RecordFilter {
            kinds: vec![spec.kind.clone()],
            source_ids: vec![d.id.clone()],
            bbox: q.bbox,
            from: window.map(|h| hours_before(at, i64::from(h))).transpose()?,
            to: window.map(|_| at),
            valid_at: window.is_none().then_some(at),
            as_of: q.at,
            min_value: q.min_value,
            ..Default::default()
        };
        let (time_basis, _) = self.time_basis(q.at, &f.source_ids)?;
        let total = self.count(viewer, &f)?;
        let limit = q.limit.unwrap_or(MAX_FEATURES).clamp(1, MAX_FEATURES);
        let binned = total > limit as u64;
        let features = if binned {
            let bins = self.bins(viewer, &f, q.cell.unwrap_or(2.0))?;
            let highest = viewer.reveals(&d.policy, "value");
            bins.into_iter()
                .map(|b| json!({"type": "Feature", "geometry": {"type": "Point", "coordinates": [b.lon, b.lat]}, "properties": {"count": b.count, "value": b.max_value.filter(|_| highest)}}))
                .collect()
        } else {
            let list = self.records(viewer, &RecordFilter { limit: Some(limit), ..f })?;
            list.items.iter().filter_map(feature).collect::<Vec<_>>()
        };
        let state = self.status(&d)?.state;
        let outside = q.bbox.is_some_and(|b| !overlaps(&b, &d.coverage.bbox));
        // What the source no longer allows to be kept is not there because it was deleted.
        let deleted = d.policy.retention_days.is_some_and(|days| q.at.is_some_and(|at| self.now() - at > Duration::days(i64::from(days))));
        let note = match state {
            _ if !features.is_empty() => LayerNote::Data,
            SourceState::Disabled => LayerNote::SourceDisabled,
            SourceState::Pending => LayerNote::AwaitingFirstRefresh,
            SourceState::Unavailable => LayerNote::SourceUnavailable,
            _ if outside => LayerNote::NoCoverage,
            _ if q.at.is_some() && d.keeps != Keeps::Versions => LayerNote::NotKept,
            _ if q.at.is_some() && (deleted || time_basis == TimeBasis::EventChronology) => LayerNote::NoHistory,
            // Switched off before anything was ever stored.
            SourceState::Offline if self.status(&d)?.last_success.is_none() => LayerNote::SourceUnavailable,
            _ => LayerNote::NoEvents,
        };
        Ok(LayerData { r#type: "FeatureCollection", features, layer_id: layer_id.to_owned(), state, note, time_basis, binned, total })
    }

    pub fn list_series(&self, viewer: &Viewer) -> Result<Vec<Series>> {
        Ok(self.0.db.list_series()?.into_iter().filter(|s| self.may_see(viewer, &s.source_id)).collect())
    }

    pub fn series(&self, viewer: &Viewer, id: &str, q: &PointQuery) -> Result<SeriesView> {
        let series = self.0.db.series(id)?;
        let d = self.check(viewer, &series.source_id)?;
        if !viewer.reveals(&d.policy, "value") {
            return Err(AtlasError::Forbidden(format!("the values of {} are not shared", d.name)));
        }
        let (time_basis, _) = self.time_basis(q.as_of, std::slice::from_ref(&series.source_id))?;
        // Values from before the first recording can only be shown as they are known today.
        let q = match time_basis {
            TimeBasis::EventChronology => PointQuery { as_of: None, to: q.to.into_iter().chain(q.as_of).min(), ..q.clone() },
            _ => q.clone(),
        };
        let points = self.0.db.points(id, &q)?;
        Ok(SeriesView { attribution: self.attribution([series.source_id.clone()]), series, points, time_basis })
    }

    pub fn grids(&self, viewer: &Viewer) -> Result<Vec<Grid>> {
        Ok(self.0.db.list_grids()?.into_iter().filter(|g| self.may_see(viewer, &g.source_id)).collect())
    }

    pub fn grid(&self, viewer: &Viewer, metric: &str, at: Option<Timestamp>) -> Result<GridView> {
        let grid = self.0.db.grid(metric, at.unwrap_or_else(|| self.now()))?;
        self.check(viewer, &grid.source_id)?;
        let round = |v: &f32| v.is_finite().then(|| (v * 100.0).round() / 100.0);
        Ok(GridView { values: grid.values.iter().map(round).collect(), attribution: self.attribution([grid.source_id.clone()]), grid })
    }

    /// Model values at one place, interpolated between the four surrounding grid points.
    pub fn weather_at(&self, viewer: &Viewer, [lon, lat]: [f64; 2], at: Option<Timestamp>) -> Result<Vec<WeatherValue>> {
        Geometry::point(lon, lat).map_err(|e| AtlasError::Invalid(e.to_string()))?;
        let at = at.unwrap_or_else(|| self.now());
        let metrics: std::collections::BTreeSet<_> = self.grids(viewer)?.into_iter().map(|g| g.metric).collect();
        let mut out = Vec::new();
        for m in metrics {
            let g = self.0.db.grid(&m, at)?;
            // The nearest field may still be far away; a value for another day would be misleading.
            if (g.valid_at - at).abs() > Duration::hours(7) {
                continue;
            }
            if let Some(v) = g.sample(lon, lat) {
                out.push(WeatherValue {
                    metric: g.metric,
                    label: g.label,
                    value: (v * 10.0).round() / 10.0,
                    unit: g.unit,
                    valid_at: g.valid_at,
                    issued: g.issued,
                    source_id: g.source_id,
                });
            }
        }
        Ok(out)
    }

    /// How much is stored, per source and kind of data.
    pub fn storage_summary(&self) -> Result<Map<String, Value>> {
        let mut per_source = BTreeMap::new();
        for e in self.entries() {
            let id = e.connector.descriptor().id.clone();
            per_source.insert(id.clone(), self.0.db.count_records(&RecordQuery { source_ids: Some(vec![id]), ..Default::default() })?);
        }
        let mut m = Map::new();
        m.insert("records".into(), json!(per_source));
        m.insert("bytes".into(), self.0.db.size_bytes().into());
        m.insert("knowledge_since".into(), json!(self.0.db.knowledge_since()?));
        Ok(m)
    }
}

fn overlaps(a: &BBox, b: &BBox) -> bool {
    a.split().iter().any(|a| b.split().iter().any(|b| a.west <= b.east && b.west <= a.east && a.south <= b.north && b.south <= a.north))
}

/// The few properties the map needs to draw and label a record; the rest is loaded on selection.
pub(crate) fn feature(v: &RecordView) -> Option<Value> {
    let r = &v.record;
    let geometry = r.geometry.as_ref()?;
    let mut p = json!({"id": r.id, "title": r.title, "value": r.value, "unit": r.unit, "t": r.event_time.timestamp_millis(), "revision": v.revision});
    for key in ["trend", "state", "heading"] {
        if let Some(a) = r.attributes.get(key) {
            p[key] = a.clone();
        }
    }
    Some(json!({"type": "Feature", "geometry": geometry, "properties": p}))
}
