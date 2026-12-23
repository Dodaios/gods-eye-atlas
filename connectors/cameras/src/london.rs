//! The "JamCams" of Transport for London: <https://api.tfl.gov.uk/Place/Type/JamCam>
//!
//! Each entry also names a short video. It is not passed on.

use crate::shared::*;
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;

const OPERATOR: Operator = Operator {
    id: "london-cameras",
    layer: "London cameras",
    pictures: "https://s3-eu-west-1.amazonaws.com/jamcams.tfl.gov.uk/",
    page: "https://tfl.gov.uk/traffic/status/",
    area: BBox { west: -0.6, south: 51.2, east: 0.4, north: 51.8 },
};
/// "Refreshed every three minutes - sometimes more often":
/// <https://tfl.gov.uk/info-for/open-data-users/our-open-data>
const PICTURE_EVERY_SECS: u64 = 3 * MINUTE;

pub struct LondonCameras {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for LondonCameras {
    fn default() -> Self {
        Self::with_base_url("https://api.tfl.gov.uk", "api.tfl.gov.uk")
    }
}

impl LondonCameras {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        LondonCameras { descriptor: descriptor(host), url: format!("{}/Place/Type/JamCam", base.trim_end_matches('/')) }
    }

    pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
        let entries = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
        read(entries, |e| text(e, "id"), |key, e: Entry| camera(key, e, retrieved_at))
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        name: "London Traffic Cameras".into(),
        provider: "Transport for London".into(),
        provider_url: "https://tfl.gov.uk".into(),
        description: "Traffic cameras on the main roads of London (JamCams).".into(),
        documentation_url: "https://tfl.gov.uk/info-for/open-data-users/our-open-data".into(),
        license: License {
            name: "TfL Transport Data Service licence (based on OGL 2.0)".into(),
            url: Some("https://tfl.gov.uk/corporate/terms-and-conditions/transport-data-service".into()),
            attribution: "Powered by TfL Open Data. Contains OS data © Crown copyright and database rights 2016 and Geomni UK Map data © and database rights [2019]".into(),
            attribution_url: Some("https://tfl.gov.uk/info-for/open-data-users/".into()),
        },
        coverage: Coverage { description: "Greater London".into(), bbox: OPERATOR.area },
        // The page with the terms refuses programs, so a person has to read it.
        lifecycle: Lifecycle::RequiresReview,
        known_limitations: vec![
            "The terms are known to this project from excerpts only: a licence based on the Open Government Licence 2.0 that asks for the names shown with the map. Read the page before you switch this on.".into(),
            "Pictures can show people by chance. TfL says that it zooms the public ones out until single vehicles cannot be identified.".into(),
            "Cameras are moved, and many are switched off for a time: for repairs, or while TfL uses them itself.".into(),
            "The direction is read from the operator's description and missing where that does not begin with one. The time is that of the last change of the entry, not of the picture.".into(),
        ],
        ..OPERATOR.source(host)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    common_name: String,
    lat: f64,
    lon: f64,
    additional_properties: Vec<Property>,
}

#[derive(Deserialize)]
struct Property {
    key: String,
    value: String,
    modified: Option<Timestamp>,
}

fn camera(key: String, e: Entry, retrieved_at: Timestamp) -> Result<Option<Record>, String> {
    let property = |name: &str| {
        e.additional_properties.iter().find(|p| p.key == name).map(|p| p.value.as_str()).ok_or_else(|| format!("`{name}` is missing"))
    };
    if !flag(property("available")?)? {
        return Ok(None);
    }
    let camera = Camera {
        key,
        title: tidy(&e.common_name),
        position: [e.lon, e.lat],
        pictures: vec![property("imageUrl")?.to_owned()],
        stated: e.additional_properties.iter().filter_map(|p| p.modified).max(),
    };
    let mut r = OPERATOR.record(camera, retrieved_at)?;
    // Slashes arrive as `\/`. "Home" is the position a camera returns to, which tells nobody anything.
    let view = property("view").unwrap_or_default().replace("\\/", "/");
    let shown = tidy(view.trim_end().trim_end_matches("(Home)").trim_end_matches("(home)"));
    r.summary = Some(shown).filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("home") && v != "defaultPresetName");
    Ok(Some(
        r.with_attr("picture_every_secs", PICTURE_EVERY_SECS).with_attr("direction", looks(&view)).with_attr("road", road(&e.common_name)),
    ))
}

/// `A406 Billet Upass E` stands at the A406; `Ferry Lane` has no number.
fn road(name: &str) -> Option<&str> {
    let first = name.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    let number = first.strip_prefix(['A', 'B', 'M'])?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(first)
}

#[async_trait]
impl Connector for LondonCameras {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        refresh(ctx, &self.url, Self::parse).await
    }
}
