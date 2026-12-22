use crate::shape::{Polygon, joined, polygons, simplified};
use crate::{LONGEST_LIST, LONGEST_SUMMARY, LONGEST_TITLE, NO_WARNING_SYSTEM, names, page, severity, tidy, warning_style};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

const ID: &str = "us-weather-alerts";
const BASE: &str = "https://api.weather.gov";
/// One zone is one request and can be 7 MB, so they are asked for little by little.
const ZONES_PER_REFRESH: usize = 30;
/// The scheduler gives a refresh three minutes; what is missing comes with the next one.
const ZONES_FOR_SECS: u64 = 60;
const ASK_AGAIN_AFTER_HOURS: i64 = 24;
/// About 2 km, which is less than the width of a line on a map of a state.
const TOLERANCE_DEG: f64 = 0.02;
const SEVERE: f64 = 3.0;

/// Weather warnings of the U.S. National Weather Service, on land and at sea.
///
/// Interface: <https://api.weather.gov/openapi.json>. Few warnings have an outline of their own; the
/// others name forecast zones, whose shapes are collected over several refreshes and then kept in memory.
pub struct UsWeatherAlerts {
    descriptor: SourceDescriptor,
    base: String,
    zones: Mutex<HashMap<String, Zone>>,
}

enum Zone {
    Known(Vec<Polygon>),
    Unusable(Timestamp),
}

impl Default for UsWeatherAlerts {
    fn default() -> Self {
        Self::with_base_url(BASE, "api.weather.gov")
    }
}

impl UsWeatherAlerts {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        UsWeatherAlerts { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned(), zones: Mutex::default() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "US weather warnings".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "U.S. National Weather Service".into(),
        provider_url: "https://www.weather.gov".into(),
        description: "Warnings in force for the United States, its territories and the waters around them.".into(),
        documentation_url: "https://www.weather.gov/documentation/services-web-api".into(),
        license: License {
            name: "Open data of the U.S. National Weather Service, free to use for any purpose".into(),
            url: Some("https://www.weather.gov/documentation/services-web-api".into()),
            attribution: "Source: U.S. National Weather Service".into(),
            attribution_url: Some("https://www.weather.gov".into()),
        },
        coverage: Coverage {
            description: "United States with Alaska, Hawaii, Puerto Rico, Guam and Samoa, and the waters around them".into(),
            bbox: BBox { west: 130.0, south: -20.0, east: -50.0, north: 75.0 },
        },
        kinds: vec![kinds::WARNING.into()],
        update_interval_secs: 300,
        min_interval_secs: 60,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(30)),
        freshness: Freshness { current_within_secs: 1800, stale_after_secs: 3 * 3600 },
        layers: vec![LayerSpec {
            id: "us-warnings".into(),
            title: "Weather warnings, United States".into(),
            kind: kinds::WARNING.into(),
            group: "Warnings".into(),
            style: warning_style(),
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule { from: 3.0, min_value: vec![[3.0, SEVERE], [5.0, 1.0]], ..Default::default() },
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Versions,
        on_demand: None,
        known_limitations: vec![
            NO_WARNING_SYSTEM.into(),
            "Minor and moderate warnings are only shown if they have an outline of their own; most of them do not.".into(),
            "The shapes of the forecast zones are loaded slowly: in the first two hours after a start severe warnings are missing or cover only a part of their area.".into(),
            "Outlines are simplified by up to 2 km.".into(),
        ],
    }
}

#[derive(Deserialize)]
struct Feed {
    updated: Timestamp,
    features: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Props {
    id: String,
    area_desc: Option<String>,
    affected_zones: Vec<String>,
    sent: Timestamp,
    effective: Timestamp,
    onset: Option<Timestamp>,
    expires: Timestamp,
    ends: Option<Timestamp>,
    status: String,
    message_type: String,
    severity: String,
    certainty: Option<String>,
    urgency: Option<String>,
    event: String,
    sender_name: Option<String>,
    headline: Option<String>,
}

struct Alert {
    record: Record,
    /// Where it applies, if it has no outline of its own.
    zones: Vec<String>,
}

/// `None` for what is over, a test, or too weak to be looked up by zone.
fn alert(raw: &Value, now: Timestamp) -> Result<Option<Alert>, String> {
    let p = Props::deserialize(&raw["properties"]).map_err(|e| e.to_string())?;
    // `expires` is when this text lapses and a new one is due; the danger lasts until `ends`.
    let end = p.ends.unwrap_or(p.expires);
    if p.status != "Actual" || p.message_type == "Cancel" || p.urgency.as_deref() == Some("Past") || end <= now {
        return Ok(None);
    }
    let level = severity(&p.severity);
    let mut geometry = None;
    let mut zones = Vec::new();
    if !raw["geometry"].is_null() {
        geometry = joined(polygons(&raw["geometry"])?);
    } else if level >= Some(SEVERE) {
        for url in &p.affected_zones {
            let zone = zone_key(url).ok_or_else(|| format!("unknown kind of zone `{}`", tidy(url, 80)))?;
            if !zones.contains(&zone) {
                zones.push(zone);
            }
        }
        if zones.is_empty() {
            return Err("neither an outline nor a zone".into());
        }
    } else {
        return Ok(None);
    }
    let mut r = Record::new(ID, p.id, kinds::WARNING, tidy(&p.event, LONGEST_TITLE), p.onset.unwrap_or(p.effective), now);
    r.geometry = geometry;
    r.summary = p.headline.map(|h| tidy(&h, LONGEST_SUMMARY));
    r.published_at = Some(p.sent);
    // In force from the moment it is issued, which can be days before the weather comes.
    r.valid_from = Some(p.effective);
    r.valid_to = Some(end);
    r.value = level;
    r.url = page(raw["id"].as_str().map(str::to_owned));
    let record = r
        .with_attr("area", p.area_desc.and_then(|a| names(a.split(';'), LONGEST_LIST)))
        .with_attr("severity", p.severity)
        .with_attr("urgency", p.urgency)
        .with_attr("certainty", p.certainty)
        .with_attr("effective", p.effective.to_rfc3339())
        .with_attr("onset", p.onset.map(|t| t.to_rfc3339()))
        .with_attr("ends", p.ends.map(|t| t.to_rfc3339()))
        .with_attr("expires", p.expires.to_rfc3339())
        .with_attr("sender", p.sender_name.map(|s| tidy(&s, 80)));
    Ok(Some(Alert { record, zones }))
}

/// `forecast/PKZ036` out of an address, so that nothing from outside decides where a request goes.
fn zone_key(url: &str) -> Option<String> {
    let (kind, id) = url.split_once("/zones/")?.1.split_once('/')?;
    let plain = |s: &str| !s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    (plain(kind) && plain(id)).then(|| format!("{kind}/{id}"))
}

impl UsWeatherAlerts {
    /// The zones to ask for next: the most severe warnings first, and among them those that become
    /// complete soonest, so that many are seen early and few are shown in parts.
    fn wanted(&self, alerts: &[Alert], now: Timestamp) -> Vec<String> {
        let known = self.zones.lock().expect("zone lock");
        let missing = |z: &&String| match known.get(*z) {
            None => true,
            Some(Zone::Known(_)) => false,
            Some(Zone::Unusable(since)) => now - *since >= Duration::hours(ASK_AGAIN_AFTER_HOURS),
        };
        let mut open: Vec<(&Alert, Vec<&String>)> = alerts.iter().map(|a| (a, a.zones.iter().filter(missing).collect())).collect();
        open.sort_by(|(a, x), (b, y)| {
            let level = b.record.value.partial_cmp(&a.record.value).unwrap_or(std::cmp::Ordering::Equal);
            level.then(x.len().cmp(&y.len())).then_with(|| a.record.source_key.cmp(&b.record.source_key))
        });
        let mut seen = HashSet::new();
        open.into_iter().flat_map(|(_, z)| z).filter(|z| seen.insert(*z)).take(ZONES_PER_REFRESH).cloned().collect()
    }

    /// Returns what went wrong. The warnings are shown with the zones that are known, so no failure
    /// here is one of the whole refresh.
    async fn load_zones(&self, ctx: &FetchContext, wanted: Vec<String>) -> Vec<String> {
        let (started, mut problems) = (Instant::now(), Vec::new());
        for key in wanted {
            if started.elapsed().as_secs() >= ZONES_FOR_SECS {
                break;
            }
            let answer = ctx.http.get_json(&format!("{}/zones/{key}", self.base)).await;
            let zone = match answer.map(|a| polygons(&a["geometry"]).map(|p| simplified(&p, TOLERANCE_DEG))) {
                Ok(Ok(shape)) if !shape.is_empty() => Zone::Known(shape),
                Ok(shape) => {
                    problems.push(format!("zone {key}: {}", shape.err().unwrap_or_else(|| "no outline".into())));
                    Zone::Unusable(ctx.now)
                }
                // The service is busy or gone: asking for the next zone would only add to that.
                Err(e) if e.is_transient() || matches!(e, ConnectorError::Offline) => {
                    problems.push(format!("zone {key}: {e}"));
                    break;
                }
                Err(e) => {
                    problems.push(format!("zone {key}: {e}"));
                    Zone::Unusable(ctx.now)
                }
            };
            self.zones.lock().expect("zone lock").insert(key, zone);
        }
        problems
    }

    fn outline(&self, zones: &[String]) -> Option<Geometry> {
        let known = self.zones.lock().expect("zone lock");
        let shapes = zones.iter().filter_map(|z| match known.get(z) {
            Some(Zone::Known(shape)) => Some(shape.clone()),
            _ => None,
        });
        joined(shapes.flatten().collect())
    }
}

#[async_trait]
impl Connector for UsWeatherAlerts {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let body = ctx.http.get(&format!("{}/alerts/active?status=actual", self.base)).await?;
        let feed: Feed = serde_json::from_slice(&body).map_err(ConnectorError::schema)?;
        let mut batch = Batch { data_timestamp: Some(feed.updated), complete: true, ..Default::default() };
        let mut alerts = Vec::new();
        for raw in &feed.features {
            match alert(raw, ctx.now) {
                Ok(a) => alerts.extend(a),
                Err(e) => {
                    let key = raw["properties"]["id"].as_str().map(str::to_owned);
                    batch.rejected.push(format!("{}: {e}", key.as_deref().unwrap_or("alert without id")));
                    // Without its key nobody can tell whether this is one of the stored warnings.
                    batch.complete &= key.is_some();
                    batch.unread_keys.extend(key);
                }
            }
        }
        if !feed.features.is_empty() && batch.rejected.len() == feed.features.len() {
            return Err(ConnectorError::schema(format!("none of {} alerts could be read: {}", feed.features.len(), batch.rejected[0])));
        }
        let wanted = self.wanted(&alerts, ctx.now);
        batch.rejected.extend(self.load_zones(ctx, wanted).await);
        for Alert { mut record, zones } in alerts {
            if !zones.is_empty() {
                record.geometry = self.outline(&zones);
            }
            if record.geometry.is_some() {
                batch.records.push(record);
            } else {
                // It is in force all the same; it follows as soon as the shape of a zone is known.
                batch.unread_keys.push(record.source_key);
            }
        }
        Ok(FetchOutcome::Updated(batch))
    }
}
