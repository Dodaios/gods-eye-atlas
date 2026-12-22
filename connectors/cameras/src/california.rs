//! Cameras on the state highways of California, one list for each of the twelve districts of Caltrans:
//! <https://cwwp2.dot.ca.gov/documentation/cctv/cctv.htm>
//!
//! Each entry also names a video stream and the twelve pictures before. They are not passed on.

use crate::shared::*;
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;

const OPERATOR: Operator = Operator {
    id: "california-cameras",
    layer: "California highway cameras",
    pictures: "https://cwwp2.dot.ca.gov/data/",
    page: "https://quickmap.dot.ca.gov/",
    area: BBox { west: -124.6, south: 32.4, east: -114.0, north: 42.1 },
};
const DISTRICTS: std::ops::RangeInclusive<u8> = 1..=12;
/// How the lists write that a field is empty.
const NOT_REPORTED: &str = "Not Reported";

pub struct CaliforniaCameras {
    descriptor: SourceDescriptor,
    base: String,
}

impl Default for CaliforniaCameras {
    fn default() -> Self {
        Self::with_base_url("https://cwwp2.dot.ca.gov", "cwwp2.dot.ca.gov")
    }
}

impl CaliforniaCameras {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        CaliforniaCameras { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned() }
    }

    /// The list of one district. Its times say when an entry was last edited, sometimes years ago,
    /// so they say nothing about the age of the list.
    pub fn parse(body: &[u8], district: u8, retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
        let list: List = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
        // Numbers are only unique within a district.
        let key = |e: &Value| text(&e["cctv"], "index").map(|i| format!("d{district}-{i}"));
        read(list.data, key, |key, e: Entry| camera(key, e.cctv, retrieved_at))
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        name: "California Highway Cameras".into(),
        provider: "California Department of Transportation (Caltrans)".into(),
        provider_url: "https://dot.ca.gov".into(),
        description: "Cameras along the state highways of California, from all twelve districts of Caltrans.".into(),
        documentation_url: "https://cwwp2.dot.ca.gov/documentation/cctv/cctv.htm".into(),
        license: License {
            name: "Caltrans conditions of use: public domain unless otherwise indicated".into(),
            url: Some("https://dot.ca.gov/conditions-of-use".into()),
            attribution: "Traffic cameras: California Department of Transportation (Caltrans)".into(),
            attribution_url: Some("https://cwwp2.dot.ca.gov".into()),
        },
        coverage: Coverage { description: "State highways of California".into(), bbox: OPERATOR.area },
        update_interval_secs: DAY,
        min_interval_secs: 6 * HOUR,
        freshness: Freshness { current_within_secs: 2 * DAY, stale_after_secs: 7 * DAY },
        known_limitations: vec![
            "Caltrans excepts copyrighted material, for example photographs, from the public domain. Ask before publishing a picture."
                .into(),
            "Pictures can show people by chance. Cameras are moved, and many are switched off for a time.".into(),
            "The time is when Caltrans last edited the entry, sometimes years ago, not the time of the picture.".into(),
            "The direction is only known where the operator writes `Looking North` or the like into the name.".into(),
        ],
        ..OPERATOR.source(host)
    }
}

#[derive(Deserialize)]
struct List {
    data: Vec<Value>,
}

#[derive(Deserialize)]
struct Entry {
    cctv: Cctv,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cctv {
    record_timestamp: Edited,
    location: Location,
    in_service: String,
    image_data: ImageData,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edited {
    /// Next to it are date and time in Californian time, some with hours of one digit.
    record_epoch: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    location_name: String,
    nearby_place: String,
    longitude: String,
    latitude: String,
    route: String,
}

#[derive(Deserialize)]
struct ImageData {
    r#static: Still,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Still {
    /// In minutes.
    current_image_update_frequency: String,
    #[serde(rename = "currentImageURL")]
    current_image_url: String,
}

fn camera(key: String, c: Cctv, retrieved_at: Timestamp) -> Result<Option<Record>, String> {
    let given = |s: &str| Some(tidy(s)).filter(|s| !s.is_empty() && s != NOT_REPORTED);
    let still = c.image_data.r#static;
    if c.in_service == NOT_REPORTED || !flag(&c.in_service)? || given(&still.current_image_url).is_none() {
        return Ok(None);
    }
    let degrees = |s: &str| s.trim().parse::<f64>().map_err(|_| format!("`{s}` is not a position"));
    let l = c.location;
    let stated = c.record_timestamp.record_epoch.parse().ok().and_then(|s| DateTime::from_timestamp(s, 0));
    let camera = Camera {
        key,
        title: given(&l.location_name).unwrap_or_default(),
        position: [degrees(&l.longitude)?, degrees(&l.latitude)?],
        pictures: vec![still.current_image_url],
        stated,
    };
    let mut r = OPERATOR.record(camera, retrieved_at)?;
    r.summary = given(&l.nearby_place);
    let minutes = still.current_image_update_frequency.parse::<u64>().ok().filter(|m| *m > 0);
    // The field `direction` names the side of the road the camera stands on, not where it looks.
    let direction = l.location_name.split_once("Looking ").and_then(|(_, d)| looks(d));
    Ok(Some(
        r.with_attr("picture_every_secs", minutes.map(|m| m * MINUTE)).with_attr("direction", direction).with_attr("road", given(&l.route)),
    ))
}

#[async_trait]
impl Connector for CaliforniaCameras {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    /// Asks one district after another, always for the whole list: an unchanged district would
    /// otherwise be missing from a round in which another one changed.
    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let mut all = Batch { complete: true, ..Default::default() };
        let mut answered = false;
        let mut first_error = None;
        for district in DISTRICTS {
            let url = format!("{}/data/d{district}/cctv/cctvStatusD{district:02}.json", self.base);
            match ctx.http.get(&url).await.and_then(|b| Self::parse(&b, district, ctx.now)) {
                Ok(b) => {
                    answered = true;
                    all.records.extend(b.records);
                    all.rejected.extend(b.rejected);
                    all.unread_keys.extend(b.unread_keys);
                    all.complete &= b.complete;
                }
                Err(e) => {
                    // The cameras of a district that did not answer are still there.
                    all.complete = false;
                    all.rejected.push(format!("district {district}: {e}"));
                    let enough = matches!(e, ConnectorError::RateLimited { .. });
                    first_error.get_or_insert(e);
                    if enough {
                        all.rejected.push(format!("the districts after {district} were not asked"));
                        break;
                    }
                }
            }
        }
        if let Some(e) = first_error.filter(|_| !answered) {
            return Err(e);
        }
        Ok(FetchOutcome::Updated(all))
    }
}
