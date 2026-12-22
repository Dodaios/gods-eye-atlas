use crate::{LONGEST_LIST, LONGEST_TITLE, NO_WARNING_SYSTEM, names, page, tidy};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use chrono::NaiveDateTime;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

const ID: &str = "gdacs-alerts";
const BASE: &str = "https://www.gdacs.org/gdacsapi/api/events/geteventlist";
/// The list of current events ends after its 100 newest. On many days forest fires fill it, and an
/// orange earthquake of three days ago is no longer in it, so the serious ones are asked for apart.
const LISTS: [&str; 2] = ["EVENTS4APP", "latest?alertlevel=Orange;Red"];
/// The second list goes back six months.
const SERIOUS_FOR_DAYS: i64 = 7;

/// Current disasters worldwide from the Global Disaster Alert and Coordination System.
///
/// Interface: <https://www.gdacs.org/gdacsapi/swagger/index.html>
pub struct GdacsAlerts {
    descriptor: SourceDescriptor,
    base: String,
}

impl Default for GdacsAlerts {
    fn default() -> Self {
        Self::with_base_url(BASE, "www.gdacs.org")
    }
}

impl GdacsAlerts {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        GdacsAlerts { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "GDACS disaster alerts".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Global Disaster Alert and Coordination System (UN OCHA and European Commission JRC)".into(),
        provider_url: "https://www.gdacs.org".into(),
        description: "Current floods, storms, droughts, volcanoes, large fires and serious earthquakes worldwide, rated by their expected effect on people."
            .into(),
        documentation_url: "https://www.gdacs.org/gdacsapi/swagger/index.html".into(),
        license: License {
            name: "GDACS terms of use".into(),
            url: Some("https://www.gdacs.org/documents/2025/GDACS_Terms_of_use_Mar_25.pdf".into()),
            attribution: "Global Disaster Alert and Coordination System (GDACS)".into(),
            attribution_url: Some("https://www.gdacs.org".into()),
        },
        coverage: Coverage { description: "Worldwide".into(), bbox: BBox::WORLD },
        kinds: vec![kinds::DISASTER.into()],
        update_interval_secs: 900,
        min_interval_secs: 300,
        auth: Auth::None,
        hosts: vec![host.into()],
        // The terms say how far the alerts can be trusted, but not that they may be published again.
        policy: DataPolicy { redistribute: false, public_web: false, ..DataPolicy::open(None) },
        freshness: Freshness { current_within_secs: 12 * 3600, stale_after_secs: 36 * 3600 },
        layers: vec![LayerSpec {
            id: "disasters".into(),
            title: "Disaster alerts".into(),
            kind: kinds::DISASTER.into(),
            group: "Natural events".into(),
            style: LayerStyle {
                color: "#ff9a3c".into(),
                shape: "diamond".into(),
                radius_by_value: vec![],
                // The provider's own names of its levels.
                color_by_value: vec![(1.0, "#7fc97a".into()), (2.0, "#ff9a3c".into()), (3.0, "#f0483e".into())],
            },
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule { min_value: vec![[0.0, 2.0], [3.0, 1.0]], ..Default::default() },
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Versions,
        on_demand: None,
        known_limitations: vec![
            NO_WARNING_SYSTEM.into(),
            "The levels come from automatic models of the expected effect; nobody checks earthquakes, tsunamis and storms before they are published.".into(),
            "Each disaster is one point, however large the affected area is.".into(),
            "The provider lists at most 100 current events; on busy days older green ones are missing.".into(),
            "Earthquakes with a green level are left out, because the earthquake layer has them.".into(),
        ],
    }
}

#[derive(Deserialize)]
struct Feed {
    features: Vec<Value>,
}

/// Times have no zone; the provider documents them as UTC.
#[derive(Deserialize)]
struct Props {
    eventtype: String,
    eventid: i64,
    name: String,
    alertlevel: String,
    fromdate: NaiveDateTime,
    todate: NaiveDateTime,
    datemodified: NaiveDateTime,
    country: Option<String>,
    source: Option<String>,
    url: Option<Pages>,
    severitydata: Option<Severity>,
}

#[derive(Deserialize)]
struct Pages {
    report: Option<String>,
}

#[derive(Deserialize)]
struct Severity {
    severity: Option<f64>,
    severitytext: Option<String>,
    severityunit: Option<String>,
}

/// The event and the time of the last report about it.
fn event(raw: &Value, now: Timestamp) -> Result<(Record, Timestamp), String> {
    let p = Props::deserialize(&raw["properties"]).map_err(|e| e.to_string())?;
    let hazard = match p.eventtype.as_str() {
        "EQ" => "earthquake",
        "TC" => "tropical cyclone",
        "FL" => "flood",
        "VO" => "volcano",
        "WF" => "wildfire",
        "DR" => "drought",
        "TS" => "tsunami",
        other => return Err(format!("unknown type of event `{}`", tidy(other, 20))),
    };
    let level = match p.alertlevel.as_str() {
        "Green" => 1.0,
        "Orange" => 2.0,
        "Red" => 3.0,
        other => return Err(format!("unknown level `{}`", tidy(other, 20))),
    };
    let (from, to) = (p.fromdate.and_utc(), p.todate.and_utc());
    // Names of large droughts are lists of countries, sometimes with a gap.
    let title = names(p.name.split(','), LONGEST_TITLE).ok_or("no name")?;
    let mut r = Record::new(ID, format!("{}{}", p.eventtype, p.eventid), kinds::DISASTER, title, from, now);
    r.geometry = Some(Geometry::from_geojson(&raw["geometry"])?);
    r.published_at = Some(p.datemodified.and_utc());
    // No end: `todate` is the last day with a report, also of events that go on.
    r.valid_from = Some(from);
    r.value = Some(level);
    r.url = page(p.url.and_then(|u| u.report));
    // Floods carry the text "Magnitude 0", which only means that there is no measure for them.
    let measured =
        p.severitydata.filter(|s| s.severity.is_some_and(|v| v != 0.0) || s.severityunit.as_ref().is_some_and(|u| !u.is_empty()));
    let r = r
        .with_attr("hazard", hazard)
        .with_attr("alert_level", p.alertlevel)
        .with_attr("severity_text", measured.and_then(|s| s.severitytext).map(|t| tidy(&t, LONGEST_LIST)))
        .with_attr("country", p.country.and_then(|c| names(c.split(','), LONGEST_LIST)))
        .with_attr("from", from.to_rfc3339())
        .with_attr("to", to.to_rfc3339())
        .with_attr("source", p.source.filter(|s| !s.is_empty()).map(|s| tidy(&s, 60)));
    Ok((r, to))
}

/// `eventtype` and `eventid`, which together stay the same over all reports about one event.
fn key(raw: &Value) -> Option<String> {
    let p = &raw["properties"];
    Some(format!("{}{}", p["eventtype"].as_str()?, p["eventid"].as_i64()?))
}

#[async_trait]
impl Connector for GdacsAlerts {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let mut batch = Batch { complete: true, ..Default::default() };
        let mut seen = HashSet::new();
        // Both are needed: with one missing, serious events would look as if they were over.
        for (i, list) in LISTS.iter().enumerate() {
            let body = ctx.http.get(&format!("{}/{list}", self.base)).await?;
            let feed: Feed = serde_json::from_slice(&body).map_err(ConnectorError::schema)?;
            let mut readable = 0;
            for raw in &feed.features {
                let key = key(raw);
                if key.as_ref().is_some_and(|k| !seen.insert(k.clone())) {
                    readable += 1;
                    continue;
                }
                match event(raw, ctx.now) {
                    Ok((r, last_report)) => {
                        readable += 1;
                        batch.data_timestamp = batch.data_timestamp.max(r.published_at);
                        let recent = i == 0 || ctx.now - last_report < Duration::days(SERIOUS_FOR_DAYS);
                        let known_elsewhere = r.attributes["hazard"] == "earthquake" && r.value < Some(2.0);
                        if recent && !known_elsewhere {
                            batch.records.push(r);
                        }
                    }
                    Err(e) => {
                        batch.rejected.push(format!("{}: {e}", key.as_deref().unwrap_or("event without id")));
                        // Without its key nobody can tell whether this is one of the stored events.
                        batch.complete &= key.is_some();
                        batch.unread_keys.extend(key);
                    }
                }
            }
            // The whole world is never without any: an empty list is a fault of the service.
            if readable == 0 {
                let why = batch.rejected.first().map_or("it is empty", |e| e);
                return Err(ConnectorError::schema(format!("nothing in the list {list} could be read: {why}")));
            }
        }
        Ok(FetchOutcome::Updated(batch))
    }
}
