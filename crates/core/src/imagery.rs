use crate::{Atlas, AtlasError, RecordFilter, RecordView, Result, Viewer};
use atlas_connector_sentinel2::{ID as SENTINEL, Scene, WaterChange, water_change};
use atlas_domain::*;
use serde_json::Value;

const MAX_PREVIEW_BYTES: usize = 5 * 1024 * 1024;

impl Atlas {
    /// The provider's small preview picture of a scene, fetched through this installation so that
    /// the interface itself never contacts another host. Kept on disk for later offline use.
    pub async fn preview_image(&self, viewer: &Viewer, record_id: &str) -> Result<(Vec<u8>, &'static str)> {
        let r = self.record(viewer, record_id)?.record;
        let url = r
            .attributes
            .get("thumbnail_url")
            .and_then(Value::as_str)
            .ok_or_else(|| AtlasError::NotFound("a preview of this record".into()))?;
        let dir = self.0.data_dir.join("previews");
        let file = dir.join(crate::publish::file_name(record_id));
        if let Ok(b) = tokio::fs::read(&file).await
            && let Some(t) = image_type(&b)
        {
            return Ok((b, t));
        }
        let entry = self.entry(&r.source_id)?;
        let http = self.fetcher_for(entry.connector.as_ref()).map_err(|e| AtlasError::Unavailable(e.to_string()))?;
        let body = http.get(url).await.map_err(|e| AtlasError::Unavailable(e.to_string()))?;
        if body.len() > MAX_PREVIEW_BYTES {
            return Err(AtlasError::Unavailable("the preview is unusually large".into()));
        }
        // The provider's word on the type is not enough: this is served from our own address.
        let kind = image_type(&body).ok_or_else(|| AtlasError::Unavailable("the preview is not an image".into()))?;
        if tokio::fs::create_dir_all(&dir).await.is_ok() {
            let _ = atlas_storage::private_file(&file);
            let _ = tokio::fs::write(&file, &body).await;
        }
        Ok((body, kind))
    }

    /// Compares the water surface in two stored scenes. Reads only the needed parts of both images.
    pub async fn water_change(&self, viewer: &Viewer, earlier: &str, later: &str, bbox: Option<BBox>) -> Result<WaterChange> {
        Ok(self.measured_water_change(viewer, earlier, later, bbox).await?.0)
    }

    /// Also returns how many bytes were downloaded for it.
    pub(crate) async fn measured_water_change(
        &self,
        viewer: &Viewer,
        earlier: &str,
        later: &str,
        bbox: Option<BBox>,
    ) -> Result<(WaterChange, u64)> {
        let scene = |id: &str| {
            let r = self.record(viewer, id)?.record;
            Scene::try_from(&r).map_err(|e| AtlasError::Invalid(e.to_string()))
        };
        let (a, b) = (scene(earlier)?, scene(later)?);
        let entry = self.entry(SENTINEL)?;
        let http = self.fetcher_for(entry.connector.as_ref()).map_err(|e| AtlasError::Unavailable(e.to_string()))?;
        let change = water_change(&http, &a, &b, bbox).await.map_err(|e| match e {
            atlas_connector::ConnectorError::Config(m) => AtlasError::Invalid(m),
            e => AtlasError::Unavailable(e.to_string()),
        })?;
        Ok((change, http.usage().snapshot().bytes))
    }

    /// The two newest usable scenes of one tile whose centre lies in `area`, earlier one first.
    pub(crate) fn scene_pair(&self, viewer: &Viewer, area: BBox) -> Result<Option<(RecordView, RecordView)>> {
        let f = RecordFilter { kinds: vec![kinds::SATELLITE_SCENE.into()], bbox: Some(area), limit: Some(200), ..Default::default() };
        let clear = |r: &RecordView| r.record.attributes.get("cloud_cover").and_then(Value::as_f64).is_some_and(|c| c < 40.0);
        let mut scenes = self.records(viewer, &f)?.items.into_iter().filter(clear);
        let Some(newest) = scenes.next() else { return Ok(None) };
        let tile = newest.record.attributes.get("tile").cloned();
        let earlier = scenes.find(|r| {
            r.record.attributes.get("tile") == tile.as_ref() && newest.record.event_time - r.record.event_time > Duration::hours(12)
        });
        Ok(earlier.map(|e| (e, newest)))
    }
}

fn image_type(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        _ => None,
    }
}
