//! Traffic cameras of the Land Transport Authority: <https://data.gov.sg/collections/354/view>
//!
//! Each picture has an address of its own, so the list has to be asked for often. Since 30 June
//! 2026 only the cameras at the two land checkpoints and the way to Sentosa are left.

use crate::shared::*;
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, async_trait};
use serde::Deserialize;
use serde_json::Value;

const OPERATOR: Operator = Operator {
    id: "singapore-cameras",
    layer: "Singapore cameras",
    pictures: "https://images.data.gov.sg/",
    page: "https://onemotoring.lta.gov.sg/content/onemotoring/home/driving/traffic_information/traffic-cameras.html",
    area: BBox { west: 103.55, south: 1.13, east: 104.15, north: 1.5 },
};

pub struct SingaporeCameras {
    descriptor: SourceDescriptor,
    url: String,
}

impl Default for SingaporeCameras {
    fn default() -> Self {
        Self::with_base_url("https://api.data.gov.sg", "api.data.gov.sg")
    }
}

impl SingaporeCameras {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        SingaporeCameras { descriptor: descriptor(host), url: format!("{}/v1/transport/traffic-images", base.trim_end_matches('/')) }
    }

    pub fn parse(body: &[u8], retrieved_at: Timestamp) -> Result<Batch, ConnectorError> {
        let list: List = serde_json::from_slice(body).map_err(ConnectorError::schema)?;
        let newest = list.items.into_iter().max_by_key(|i| i.timestamp).ok_or_else(|| ConnectorError::schema("`items` is empty"))?;
        let batch = read(newest.cameras, |e| text(e, "camera_id"), |key, e: Entry| camera(key, e, retrieved_at))?;
        Ok(Batch { data_timestamp: Some(newest.timestamp), ..batch })
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        name: "Singapore Traffic Cameras".into(),
        provider: "Land Transport Authority, via data.gov.sg".into(),
        provider_url: "https://www.lta.gov.sg".into(),
        description: "Traffic cameras at the Woodlands and Tuas Checkpoints and at the Sentosa Gateway.".into(),
        documentation_url: "https://data.gov.sg/collections/354/view".into(),
        license: License {
            name: "Singapore Open Data Licence 1.0".into(),
            url: Some("https://data.gov.sg/open-data-licence".into()),
            attribution: "Contains information from Traffic Images, accessed at the time shown with each entry, from the Land Transport Authority, which is made available under the terms of the Singapore Open Data Licence version 1.0".into(),
            attribution_url: Some("https://data.gov.sg/open-data-licence".into()),
        },
        coverage: Coverage { description: "Checkpoints and Sentosa Gateway in Singapore".into(), bbox: OPERATOR.area },
        update_interval_secs: 5 * MINUTE,
        min_interval_secs: MINUTE,
        freshness: Freshness { current_within_secs: 15 * MINUTE, stale_after_secs: HOUR },
        known_limitations: vec![
            "The authority switched off most public cameras on 30 June 2026 and kept those at the checkpoints and the Sentosa Gateway.".into(),
            "Cameras have only a number. The list says nothing about the road or the direction.".into(),
            "Pictures can show people by chance. The address of a picture is only good until the next one.".into(),
        ],
        ..OPERATOR.source(host)
    }
}

#[derive(Deserialize)]
struct List {
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    timestamp: Timestamp,
    cameras: Vec<Value>,
}

#[derive(Deserialize)]
struct Entry {
    timestamp: Timestamp,
    image: String,
    location: Place,
}

#[derive(Deserialize)]
struct Place {
    latitude: f64,
    longitude: f64,
}

fn camera(key: String, e: Entry, retrieved_at: Timestamp) -> Result<Option<Record>, String> {
    let title = format!("Traffic camera {key}");
    let position = [e.location.longitude, e.location.latitude];
    OPERATOR.record(Camera { key, title, position, pictures: vec![e.image], stated: Some(e.timestamp) }, retrieved_at).map(Some)
}

#[async_trait]
impl Connector for SingaporeCameras {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        refresh(ctx, &self.url, Self::parse).await
    }
}
