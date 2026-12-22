//! Sentinel-2 scenes from the public archive of cloud-optimised GeoTIFFs on AWS.
//!
//! Bucket: <https://registry.opendata.aws/sentinel-2-l2a-cogs/>. Every scene has a folder with a
//! STAC item, a preview and one GeoTIFF per band. The connector lists the newest scenes of a few
//! areas; [`water_change`] compares two scenes without downloading either.

mod cog;
mod scene;
mod utm;
mod water;

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, async_trait};
use chrono::Datelike;
use futures_util::{StreamExt, TryStreamExt, stream};
use scene::SceneId;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::Mutex;
pub use water::{ClassRaster, Scene, WaterChange, class, water_change};

pub const ID: &str = "sentinel2-scenes";
const BASE: &str = "https://sentinel-cogs.s3.us-west-2.amazonaws.com";
const HOST: &str = "sentinel-cogs.s3.us-west-2.amazonaws.com";
/// Enough for about a month of passes at the latitude of central Europe.
const SCENES_PER_AREA: usize = 12;
const PARALLEL_REQUESTS: usize = 6;

/// A place to watch. `bbox` is the water of interest, which should lie inside the tile.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub name: String,
    /// MGRS tile without a leading zero, such as `11SQA`.
    pub tile: String,
    pub bbox: BBox,
}

impl Area {
    pub fn defaults() -> Vec<Area> {
        let area = |name: &str, tile: &str, [west, south, east, north]: [f64; 4]| Area {
            name: name.into(),
            tile: tile.into(),
            bbox: BBox { west, south, east, north },
        };
        vec![
            area("Lake Mead, United States", "11SQA", [-114.75, 36.04, -114.0, 36.55]),
            area("Rhine between Bingen and Kaub, Germany", "32UMA", [7.72, 49.94, 7.95, 50.12]),
            area("North Aral Sea, Kazakhstan", "41TLM", [60.4, 46.0, 61.7, 46.9]),
        ]
    }
}

/// What the last refresh handed over.
#[derive(Default)]
struct Delivered {
    scenes: BTreeSet<SceneId>,
    newest: Option<Timestamp>,
}

pub struct SentinelScenes {
    descriptor: SourceDescriptor,
    base: String,
    areas: Vec<Area>,
    delivered: Mutex<Delivered>,
}

impl Default for SentinelScenes {
    fn default() -> Self {
        Self::new(Area::defaults())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Listing {
    #[serde(default)]
    common_prefixes: Vec<CommonPrefix>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CommonPrefix {
    prefix: String,
}

impl SentinelScenes {
    pub fn new(areas: Vec<Area>) -> Self {
        Self::with_base_url(BASE, HOST, areas)
    }

    pub fn with_base_url(base: &str, host: &str, areas: Vec<Area>) -> Self {
        SentinelScenes {
            descriptor: descriptor(host, &areas),
            base: base.trim_end_matches('/').to_owned(),
            areas,
            delivered: Mutex::default(),
        }
    }

    /// Names of all scenes of `tile` in one month, oldest first. The archive starts in 2017.
    pub async fn scene_ids(&self, http: &Fetcher, tile: &str, year: i32, month: u32) -> Result<Vec<String>, ConnectorError> {
        Ok(self.list(http, tile, year, month).await?.into_iter().map(|id| id.text).collect())
    }

    /// Describes any scene of the archive, for comparisons with the past.
    pub async fn scene(&self, http: &Fetcher, id: &str, now: Timestamp) -> Result<Record, ConnectorError> {
        self.describe(http, &SceneId::parse(id)?, None, now).await
    }

    async fn list(&self, http: &Fetcher, tile: &str, year: i32, month: u32) -> Result<Vec<SceneId>, ConnectorError> {
        if !scene::is_tile(tile) {
            return Err(ConnectorError::Config(format!("`{tile}` is not an MGRS tile such as 11SQA")));
        }
        let url = format!("{}/?list-type=2&delimiter=/&prefix={}", self.base, scene::month_prefix(tile, year, month));
        let body = String::from_utf8(http.get(&url).await?).map_err(ConnectorError::schema)?;
        if !body.contains("<ListBucketResult") {
            return Err(ConnectorError::schema("the answer is not a bucket listing"));
        }
        let listing: Listing = quick_xml::de::from_str(&body).map_err(ConnectorError::schema)?;
        let names = listing.common_prefixes.iter().filter_map(|p| p.prefix.trim_end_matches('/').rsplit('/').next());
        let mut ids: Vec<SceneId> = names.filter_map(|n| SceneId::parse(n).ok()).collect();
        ids.sort();
        Ok(ids)
    }

    async fn describe(&self, http: &Fetcher, id: &SceneId, area: Option<&str>, now: Timestamp) -> Result<Record, ConnectorError> {
        let url = format!("{}/{}", self.base, id.item_key());
        let item = http.get_json(&url).await?;
        scene::record(&item, id, area, &url, now).map_err(|e| ConnectorError::schema(format!("{}: {e}", id.text)))
    }

    /// The newest scenes of an area; the previous month is only read while the current one is short.
    async fn newest(&self, http: &Fetcher, area: &Area, now: Timestamp) -> Result<Vec<SceneId>, ConnectorError> {
        let mut ids = self.list(http, &area.tile, now.year(), now.month()).await?;
        if ids.len() < SCENES_PER_AREA {
            let (year, month) = if now.month() == 1 { (now.year() - 1, 12) } else { (now.year(), now.month() - 1) };
            let mut earlier = self.list(http, &area.tile, year, month).await?;
            earlier.append(&mut ids);
            ids = earlier;
        }
        Ok(ids.split_off(ids.len().saturating_sub(SCENES_PER_AREA)))
    }
}

#[async_trait]
impl Connector for SentinelScenes {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    /// Returns the scenes that appeared since the last refresh. A published scene does not change;
    /// a reprocessed one gets a new name.
    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let mut current = Vec::new();
        for area in &self.areas {
            current.extend(self.newest(&ctx.http, area, ctx.now).await?.into_iter().map(|id| (id, area.name.as_str())));
        }
        let new: Vec<_> = {
            let delivered = self.delivered.lock().expect("delivery lock");
            current.iter().filter(|(id, _)| !delivered.scenes.contains(id)).cloned().collect()
        };
        if new.is_empty() {
            return Ok(FetchOutcome::NotModified);
        }
        let jobs: Vec<_> = new
            .into_iter()
            .map(|(id, area)| async move {
                match self.describe(&ctx.http, &id, Some(area), ctx.now).await {
                    // The folder can appear before its description; it is tried again next time.
                    Err(e @ (ConnectorError::Schema(_) | ConnectorError::Http { status: 404, .. })) => Ok(Err((id, e))),
                    other => other.map(Ok),
                }
            })
            .collect();
        let read: Vec<Result<Record, (SceneId, ConnectorError)>> = stream::iter(jobs).buffered(PARALLEL_REQUESTS).try_collect().await?;

        let mut batch = Batch::default();
        let mut failed = BTreeSet::new();
        for r in read {
            match r {
                Ok(record) => batch.records.push(record),
                Err((id, e)) => {
                    batch.rejected.push(e.to_string());
                    failed.insert(id);
                }
            }
        }
        if batch.records.is_empty() {
            return Err(ConnectorError::schema(format!("no new scene could be read: {}", batch.rejected[0])));
        }
        let mut delivered = self.delivered.lock().expect("delivery lock");
        delivered.scenes = current.into_iter().map(|(id, _)| id).filter(|id| !failed.contains(id)).collect();
        delivered.newest = delivered.newest.max(batch.records.iter().map(|r| r.event_time).max());
        batch.data_timestamp = delivered.newest;
        Ok(FetchOutcome::Updated(batch))
    }
}

fn descriptor(host: &str, areas: &[Area]) -> SourceDescriptor {
    let names: Vec<&str> = areas.iter().map(|a| a.name.as_str()).collect();
    let union = |a: BBox, b: BBox| BBox {
        west: a.west.min(b.west),
        south: a.south.min(b.south),
        east: a.east.max(b.east),
        north: a.north.max(b.north),
    };
    SourceDescriptor {
        id: ID.into(),
        name: "Sentinel-2 Scenes".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "European Union, Copernicus programme; archive by Element 84 on AWS Open Data".into(),
        provider_url: "https://sentinels.copernicus.eu".into(),
        description: "Newest optical satellite scenes of selected waters, with cloud cover, preview and links to the image bands.".into(),
        documentation_url: "https://registry.opendata.aws/sentinel-2-l2a-cogs/".into(),
        license: License {
            name: "Copernicus Sentinel Data Terms and Conditions".into(),
            url: Some("https://sentinel.esa.int/documents/247904/690755/Sentinel_Data_Legal_Notice".into()),
            attribution: format!("Contains modified Copernicus Sentinel data [{}]", Utc::now().year()),
            attribution_url: Some("https://sentinels.copernicus.eu".into()),
        },
        coverage: Coverage {
            description: format!("Only the selected areas: {}", names.join("; ")),
            bbox: areas.iter().map(|a| a.bbox).reduce(union).unwrap_or(BBox::WORLD),
        },
        kinds: vec![kinds::SATELLITE_SCENE.into()],
        update_interval_secs: 6 * 3600,
        min_interval_secs: 600,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(None),
        freshness: Freshness { current_within_secs: 10 * 86_400, stale_after_secs: 30 * 86_400 },
        layers: vec![LayerSpec {
            id: "satellite-scenes".into(),
            title: "Satellite scenes".into(),
            kind: kinds::SATELLITE_SCENE.into(),
            group: "Earth observation".into(),
            style: LayerStyle {
                color: "#5cc8ff".into(),
                shape: "square".into(),
                radius_by_value: vec![],
                color_by_value: vec![(0.0, "#5cc8ff".into()), (30.0, "#8fb4c9".into()), (70.0, "#8a8f98".into())],
            },
            visible_by_default: false,
            window_hours: None,
            zoom: ZoomRule::from(5.0),
        }],
        lifecycle: Lifecycle::Ready,
        simulated: false,
        keeps: Keeps::default(),
        on_demand: None,
        known_limitations: vec![
            "A satellite passes every two to five days, and clouds hide the ground on many passes.".into(),
            "Cloud cover is an estimate for the whole 110 km tile, not for the water inside it.".into(),
            "Some passes only cover a strip of the tile; `no_data_percentage` gives the empty share.".into(),
        ],
    }
}
