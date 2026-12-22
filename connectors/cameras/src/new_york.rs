//! Cameras of the New York City Department of Transportation: <https://webcams.nyctmc.org/map>

use crate::shared::*;
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;

const OPERATOR: Operator = Operator {
    id: "nyc-cameras",
    layer: "New York City cameras",
    pictures: "https://webcams.nyctmc.org/",
    page: "https://webcams.nyctmc.org/map",
    area: BBox { west: -74.3, south: 40.45, east: -73.65, north: 40.95 },
};

pub struct NycCameras {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for NycCameras {
    fn default() -> Self {
        Self::with_base_url("https://webcams.nyctmc.org", "webcams.nyctmc.org")
    }
}

impl NycCameras {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        NycCameras { descriptor: descriptor(host), url: format!("{}/api/cameras", base.trim_end_matches('/')) }
    }

    pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
        let entries = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
        read(entries, |e| text(e, "id"), |key, e: Entry| camera(key, e, retrieved_at))
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        name: "New York City Traffic Cameras".into(),
        provider: "New York City Department of Transportation".into(),
        provider_url: "https://www.nyc.gov/html/dot/html/motorist/atis.shtml".into(),
        description: "Traffic cameras in the five boroughs, as the city shows them on its own map.".into(),
        documentation_url: "https://webcams.nyctmc.org/map".into(),
        license: License {
            name: "© New York City DOT, all rights reserved; viewing only".into(),
            url: Some("https://www.nyc.gov/main/terms-of-use.html".into()),
            attribution: "Traffic cameras: New York City Department of Transportation".into(),
            attribution_url: Some("https://webcams.nyctmc.org/map".into()),
        },
        coverage: Coverage { description: "New York City".into(), bbox: OPERATOR.area },
        lifecycle: Lifecycle::RequiresReview,
        known_limitations: vec![
            "There is no licence for reuse. Whoever publishes or sells something with these cameras has to ask NYC DOT first.".into(),
            "The city says that it records nothing; there are no earlier pictures.".into(),
            "Pictures can show people by chance. Cameras are moved, and many are switched off for a time.".into(),
            "The list does not say when it was made or how often a picture changes.".into(),
        ],
        ..OPERATOR.source(host)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    name: String,
    latitude: f64,
    longitude: f64,
    area: Option<String>,
    is_online: String,
    image_url: String,
}

fn camera(key: String, e: Entry, retrieved_at: Timestamp) -> Result<Option<Record>, String> {
    if !flag(&e.is_online)? {
        return Ok(None);
    }
    let camera = Camera { key, title: tidy(&e.name), position: [e.longitude, e.latitude], pictures: vec![e.image_url], stated: None };
    let mut r = OPERATOR.record(camera, retrieved_at)?;
    r.summary = e.area;
    Ok(Some(r))
}

#[async_trait]
impl Connector for NycCameras {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        refresh(ctx, &self.url, Self::parse).await
    }
}
