use crate::{Atlas, AtlasError, RecordFilter, RecordView, Result, Viewer};
use atlas_connector::ConnectorError;
use atlas_connector_sentinel2::{ID as SENTINEL, Scene, WaterChange, water_change};
use atlas_domain::*;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_PREVIEW_BYTES: usize = 5 * 1024 * 1024;
/// Several people who look at the same camera see the same picture.
const SAME_PICTURE: Duration = Duration::from_secs(15);
/// Many failures last a moment only, but impatient clicks must not become requests.
const SAME_FAILURE: Duration = Duration::from_secs(3);
/// After a provider asked to slow down.
const PAUSE: Duration = Duration::from_secs(120);
const LONGEST_PAUSE: Duration = Duration::from_secs(86_400);

/// What came, or why nothing did.
type Shot = std::result::Result<Picture, String>;

/// The last few pictures of cameras. They are never written to a disk.
#[derive(Default)]
pub(crate) struct Pictures {
    /// By address.
    last: Mutex<HashMap<String, (Instant, Shot)>>,
    /// Whoever asks for the same picture at the same time waits for the first one.
    turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Sources that asked for a pause.
    paused: Mutex<HashMap<String, Instant>>,
}

impl Pictures {
    fn known(&self, url: &str) -> Option<Shot> {
        let mut last = self.last.lock().expect("picture lock");
        last.retain(|_, (at, shot)| at.elapsed() < if shot.is_ok() { SAME_PICTURE } else { SAME_FAILURE });
        last.get(url).map(|(_, p)| p.clone())
    }
}

/// A picture from a provider, checked to be one.
#[derive(Clone)]
pub struct Picture {
    pub body: Vec<u8>,
    pub media_type: &'static str,
    /// Whether the page may keep it. Pictures of cameras are looked at and forgotten.
    pub keep: bool,
}

impl Atlas {
    /// The provider's small preview picture of a scene, fetched through this installation so that
    /// the interface itself never contacts another host. Kept on disk for later offline use.
    pub async fn preview_image(&self, viewer: &Viewer, record_id: &str, view: usize) -> Result<Picture> {
        let r = self.record(viewer, record_id)?.record;
        if r.kind == kinds::CAMERA {
            return self.camera_picture(&r, view).await;
        }
        self.stored_preview(&r).await
    }

    /// What a camera of an authority shows now. Fetched because somebody clicked on it, passed on
    /// and forgotten: no archive, and nothing looks at it but people.
    async fn camera_picture(&self, r: &Record, view: usize) -> Result<Picture> {
        let views = r.attributes.get("views").and_then(Value::as_array);
        let address = match views {
            Some(v) => v.get(view),
            None => r.attributes.get("picture_url").filter(|_| view == 0),
        };
        let url = address.and_then(Value::as_str).ok_or_else(|| AtlasError::NotFound("this view of the camera".into()))?;
        let turn = self.0.pictures.turns.lock().expect("picture lock").entry(url.to_owned()).or_default().clone();
        let _turn = turn.lock().await;
        if let Some(known) = self.0.pictures.known(url) {
            return known.map_err(AtlasError::Unavailable);
        }
        let result = self.fetch_picture(&r.source_id, url).await;
        self.0.pictures.last.lock().expect("picture lock").insert(url.to_owned(), (Instant::now(), result.clone()));
        self.0.pictures.turns.lock().expect("picture lock").remove(url);
        // Forgotten in time also when nobody opens another camera.
        let atlas = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(SAME_PICTURE).await;
            atlas.0.pictures.known("");
        });
        result.map_err(AtlasError::Unavailable)
    }

    async fn fetch_picture(&self, source_id: &str, url: &str) -> Shot {
        let text = |e: AtlasError| e.to_string();
        let entry = self.entry(source_id).map_err(text)?;
        if !self.health(source_id).map_err(text)?.enabled {
            return Err("this source is switched off".into());
        }
        let paused = self.0.pictures.paused.lock().expect("picture lock").get(source_id).copied();
        if paused.is_some_and(|until| until > Instant::now()) {
            return Err("the provider asked for a pause".into());
        }
        let http = self.fetcher_for(entry.connector.as_ref()).map_err(|e| e.to_string())?;
        let body = http.get(url).await.map_err(|e| {
            if let ConnectorError::RateLimited { retry_after } = &e {
                let pause = retry_after.unwrap_or(PAUSE).clamp(PAUSE, LONGEST_PAUSE);
                self.0.pictures.paused.lock().expect("picture lock").insert(source_id.to_owned(), Instant::now() + pause);
            }
            format!("the camera does not answer: {e}")
        })?;
        if body.len() > MAX_PREVIEW_BYTES {
            return Err("the picture is unusually large".into());
        }
        let media_type = image_type(&body).ok_or("the camera sent no picture")?;
        Ok(Picture { body, media_type, keep: false })
    }

    async fn stored_preview(&self, r: &Record) -> Result<Picture> {
        let url = r
            .attributes
            .get("thumbnail_url")
            .and_then(Value::as_str)
            .ok_or_else(|| AtlasError::NotFound("a preview of this record".into()))?;
        let dir = self.0.data_dir.join("previews");
        let file = dir.join(crate::publish::file_name(&r.id));
        if let Ok(b) = tokio::fs::read(&file).await
            && let Some(t) = image_type(&b)
        {
            return Ok(Picture { body: b, media_type: t, keep: true });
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
        Ok(Picture { body, media_type: kind, keep: true })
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
            r.record.attributes.get("tile") == tile.as_ref()
                && newest.record.event_time - r.record.event_time > atlas_domain::Duration::hours(12)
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
