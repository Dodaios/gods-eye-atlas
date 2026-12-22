//! Road weather cameras of Fintraffic: <https://tie.digitraffic.fi/swagger/>, "Weathercam".
//!
//! A station looks in up to eight directions, called presets. Each has its own picture.

use crate::shared::*;
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;

const OPERATOR: Operator = Operator {
    id: "finland-road-cameras",
    layer: "Finnish road cameras",
    pictures: "https://weathercam.digitraffic.fi/",
    page: "https://www.fintraffic.fi/en/fintraffic/traffic-situation",
    area: BBox { west: 19.0, south: 59.5, east: 31.7, north: 70.2 },
};
const MOST_VIEWS: usize = 8;
/// Main roads of class I and II, regional, connecting and other public roads, and plain "road".
const ROAD_CLASSES: [&str; 6] = ["vt", "kt", "st", "yt", "mt", "tie"];

pub struct FinlandRoadCameras {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for FinlandRoadCameras {
    fn default() -> Self {
        Self::with_base_url("https://tie.digitraffic.fi", "tie.digitraffic.fi")
    }
}

impl FinlandRoadCameras {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        FinlandRoadCameras { descriptor: descriptor(host), url: format!("{}/api/weathercam/v1/stations", base.trim_end_matches('/')) }
    }

    pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
        let list: List = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
        let batch = read(list.features, |e| text(e, "id"), |key, e: Station| station(key, e, retrieved_at))?;
        Ok(Batch { data_timestamp: Some(list.data_updated_time), ..batch })
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        name: "Finland Road Weather Cameras".into(),
        provider: "Fintraffic".into(),
        provider_url: "https://www.fintraffic.fi/en".into(),
        description: "Road weather cameras along the public roads of Finland, with all directions a station looks in.".into(),
        documentation_url: "https://www.digitraffic.fi/en/road-traffic/".into(),
        license: License {
            name: "CC BY 4.0".into(),
            url: Some("https://creativecommons.org/licenses/by/4.0/".into()),
            attribution: "Source: Fintraffic / digitraffic.fi, license CC 4.0 BY".into(),
            attribution_url: Some("https://www.digitraffic.fi/en/terms-of-service/".into()),
        },
        coverage: Coverage { description: "Public roads of Finland".into(), bbox: OPERATOR.area },
        known_limitations: vec![
            "Pictures can show people by chance. After an accident Fintraffic stops passing on pictures of the place.".into(),
            "Cameras are moved, and some are switched off for a time.".into(),
            "The time is that of the last change of the entry, not of the picture.".into(),
        ],
        ..OPERATOR.source(host)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct List {
    data_updated_time: Timestamp,
    features: Vec<Value>,
}

#[derive(Deserialize)]
struct Station {
    geometry: Place,
    properties: Properties,
}

#[derive(Deserialize)]
struct Place {
    coordinates: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Properties {
    name: String,
    collection_status: String,
    data_updated_time: Option<Timestamp>,
    presets: Vec<Preset>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Preset {
    id: String,
    in_collection: bool,
}

fn station(key: String, s: Station, retrieved_at: Timestamp) -> Result<Option<Record>, String> {
    let p = s.properties;
    match p.collection_status.as_str() {
        "GATHERING" => {}
        "REMOVED_TEMPORARILY" | "REMOVED_PERMANENTLY" => return Ok(None),
        other => return Err(format!("unknown status `{other}`")),
    }
    let views = p.presets.iter().filter(|v| v.in_collection).take(MOST_VIEWS);
    let pictures: Vec<_> = views.map(|v| format!("{}{}.jpg", OPERATOR.pictures, v.id)).collect();
    if pictures.is_empty() {
        return Ok(None);
    }
    let [lon, lat, ..] = s.geometry.coordinates[..] else { return Err("incomplete coordinates".into()) };
    let (road, title) = name(&p.name);
    let camera = Camera { key, title, position: [lon, lat], pictures, stated: p.data_updated_time };
    Ok(Some(OPERATOR.record(camera, retrieved_at)?.with_attr("road", road)))
}

/// `vt1_Espoo_Kehä_III` is "Road 1, Espoo Kehä III". The names were typed by hand, so there are
/// also ` vt22_Muhos`, `vt_21_Ylitornio` and `Tie 103 Vuosaari`, and some without a road.
fn name(raw: &str) -> (Option<&str>, String) {
    let raw = raw.trim();
    let (class, rest) = raw.split_at(raw.find(|c: char| !c.is_alphabetic()).unwrap_or(raw.len()));
    let rest = rest.trim_start_matches(['_', ' ']);
    let (number, place) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len()));
    if number.is_empty() || !ROAD_CLASSES.contains(&class.to_lowercase().as_str()) {
        return (None, tidy(raw));
    }
    let place = tidy(place);
    (Some(number), if place.is_empty() { format!("Road {number}") } else { format!("Road {number}, {place}") })
}

#[async_trait]
impl Connector for FinlandRoadCameras {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        refresh(ctx, &self.url, Self::parse).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technical_names_become_readable() {
        for (raw, road, title) in [
            ("kt51_Inkoo", Some("51"), "Road 51, Inkoo"),
            ("vt1_Espoo_Kehä_III", Some("1"), "Road 1, Espoo Kehä III"),
            ("st101_Helsinki_Pakila", Some("101"), "Road 101, Helsinki Pakila"),
            ("yt18710_Oulu_Kuivasjärvi", Some("18710"), "Road 18710, Oulu Kuivasjärvi"),
            ("Mt476_Heinävesi_Latvalampi", Some("476"), "Road 476, Heinävesi Latvalampi"),
            (" vt22_Muhos_Kosulankylä", Some("22"), "Road 22, Muhos Kosulankylä"),
            ("vt12 Hollola Hämeenkoski", Some("12"), "Road 12, Hollola Hämeenkoski"),
            ("vt_21_Ylitornio_Aavasaksa", Some("21"), "Road 21, Ylitornio Aavasaksa"),
            ("Tie 103 Vuosaari, Niinisaarentie", Some("103"), "Road 103, Vuosaari, Niinisaarentie"),
            ("st551_Vesanto_ Löttökorpi_K", Some("551"), "Road 551, Vesanto Löttökorpi K"),
            ("vt4", Some("4"), "Road 4"),
            ("Vuosaaren_varareitti_kam1", None, "Vuosaaren varareitti kam1"),
            ("Åland_Eckerö", None, "Åland Eckerö"),
        ] {
            assert_eq!(name(raw), (road, title.to_owned()), "{raw}");
        }
    }
}
