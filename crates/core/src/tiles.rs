//! Pieces of the detailed street map and of the daily satellite picture. They are fetched when
//! somebody looks at a place, through this installation, so that the page itself never contacts
//! anybody else, and kept so that the same place is there without the internet later.

use crate::{Atlas, AtlasError, Result};
use atlas_connector::{ConnectorError, Fetcher, FetcherConfig};
use atlas_domain::{Duration, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tokio::sync::Semaphore;

const MAX_TILE_BYTES: usize = 4 * 1024 * 1024;
/// Streets change slowly; after this time a stored piece is asked for again if that is possible.
const FRESH: Duration = Duration::days(30);
/// Pieces are kept up to this size together, those not used for longest go first.
const MAX_STORED: u64 = 600 * 1024 * 1024;
/// An empty piece takes a place on the disk as well.
const LEAST: u64 = 4096;
/// So that a fast flight over the map does not ask for hundreds of pieces at once.
const AT_ONCE: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Background {
    /// Vector tiles of OpenFreeMap, made from OpenStreetMap.
    Streets,
    /// The Earth as a weather satellite saw it on one day (NASA GIBS).
    Satellite,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MapSettings {
    /// Fetch streets and satellite pictures for the places people look at.
    pub details: bool,
}

impl Default for MapSettings {
    fn default() -> Self {
        MapSettings { details: true }
    }
}

pub(crate) struct Tiles {
    turns: Semaphore,
    http: OnceLock<Fetcher>,
    servers: MapServers,
    /// Bytes stored, as far as this program knows; counted once at the first new piece.
    stored: std::sync::Mutex<Option<u64>>,
}

/// Addresses in front of the numbers of a piece.
#[derive(Debug, Clone)]
pub struct MapServers {
    pub streets: String,
    pub satellite: String,
}

impl Default for MapServers {
    fn default() -> Self {
        MapServers {
            streets: "https://tiles.openfreemap.org/planet/latest".into(),
            satellite: "https://gibs.earthdata.nasa.gov/wmts/epsg3857/best".into(),
        }
    }
}

impl MapServers {
    fn hosts(&self) -> Vec<String> {
        [&self.streets, &self.satellite].iter().filter_map(|a| a.split('/').nth(2)?.split(':').next().map(str::to_owned)).collect()
    }
}

impl Tiles {
    pub fn new(servers: MapServers) -> Self {
        Tiles { turns: Semaphore::new(AT_ONCE), http: OnceLock::new(), servers, stored: Default::default() }
    }
}

/// The last day of which the satellite has seen the whole Earth and the pictures are ready.
fn latest_day(now: Timestamp) -> String {
    (now - Duration::hours(30)).format("%Y-%m-%d").to_string()
}

impl Background {
    fn most_detail(self) -> u8 {
        match self {
            Background::Streets => 14,
            Background::Satellite => 9,
        }
    }

    pub fn media_type(self) -> &'static str {
        match self {
            Background::Streets => "application/x-protobuf",
            Background::Satellite => "image/jpeg",
        }
    }

    fn address(self, servers: &MapServers, day: &str, z: u8, x: u32, y: u32) -> String {
        match self {
            Background::Streets => format!("{}/{z}/{x}/{y}.pbf", servers.streets),
            Background::Satellite => format!(
                "{}/VIIRS_NOAA20_CorrectedReflectance_TrueColor/default/{}/GoogleMapsCompatible_Level9/{z}/{y}/{x}.jpg",
                servers.satellite, day
            ),
        }
    }

    fn file(self, root: &Path, day: &str, z: u8, x: u32, y: u32) -> PathBuf {
        match self {
            Background::Streets => root.join(format!("streets/{z}/{x}/{y}.pbf")),
            Background::Satellite => root.join(format!("satellite/{}/{z}/{x}/{y}.jpg", day)),
        }
    }
}

impl Atlas {
    pub fn map_settings(&self) -> Result<MapSettings> {
        Ok(self.0.db.setting("map")?.unwrap_or_default())
    }

    pub fn set_map_settings(&self, s: MapSettings, actor: &str) -> Result<MapSettings> {
        self.0.db.set_setting("map", &s)?;
        self.log_system(actor, "map_settings", if s.details { "Detailed maps are fetched" } else { "Detailed maps are no longer fetched" });
        Ok(s)
    }

    /// One piece of a map. `None` means that there is nothing at this place, such as open sea.
    pub async fn tile(&self, map: Background, z: u8, x: u32, y: u32) -> Result<Option<Vec<u8>>> {
        if z > map.most_detail() || x >= 1 << z || y >= 1 << z {
            return Err(AtlasError::Invalid("there is no such piece of the map".into()));
        }
        let (now, day) = (self.now(), latest_day(self.now()));
        let file = map.file(&self.0.data_dir.join("tiles"), &day, z, x, y);
        let stored = tokio::fs::read(&file).await.ok();
        let age = file.metadata().and_then(|m| m.modified()).ok().map(|t| now - Timestamp::from(t));
        let show = |b: Vec<u8>| Ok((!b.is_empty()).then_some(b));
        if let Some(b) = stored.clone()
            && age.is_some_and(|a| a < FRESH)
        {
            return show(b);
        }
        let asked = if self.map_settings()?.details { self.ask_for_tile(map, &day, z, x, y).await } else { Err(ConnectorError::Offline) };
        match asked {
            Ok(b) => {
                let piece = b.clone();
                // A piece that cannot be stored is still shown.
                if let Err(e) = self.blocking(move |atlas| atlas.store_tile(&file, &piece, now)).await {
                    tracing::warn!("a piece of the map was not stored: {e}");
                }
                show(b)
            }
            // An old piece is better than none.
            Err(e) => match stored {
                Some(b) => show(b),
                None => Err(AtlasError::Unavailable(e.to_string())),
            },
        }
    }

    async fn ask_for_tile(&self, map: Background, day: &str, z: u8, x: u32, y: u32) -> std::result::Result<Vec<u8>, ConnectorError> {
        let tiles = &self.0.tiles;
        let http = match tiles.http.get() {
            Some(h) => h.clone(),
            None => {
                let config = FetcherConfig { max_bytes: MAX_TILE_BYTES, attempts: 2, ..Default::default() };
                let new = Fetcher::new(self.0.network.clone(), tiles.servers.hosts(), config)?;
                tiles.http.get_or_init(|| new).clone()
            }
        };
        let _turn = tiles.turns.acquire().await.map_err(|e| ConnectorError::Network(e.to_string()))?;
        match http.get(&map.address(&tiles.servers, day, z, x, y)).await {
            // Where there is nothing, the services say so in this way.
            Err(ConnectorError::Http { status: 204 | 404, .. }) => Ok(vec![]),
            other => other,
        }
    }

    /// Writes a piece whole or not at all, and makes room first if that is needed.
    fn store_tile(&self, file: &Path, piece: &[u8], now: Timestamp) -> Result<()> {
        let failed = |e: std::io::Error| AtlasError::Internal(format!("{}: {e}", file.display()));
        let size = (piece.len() as u64).max(LEAST);
        let mut stored = self.0.tiles.stored.lock().expect("tile lock");
        let known = match *stored {
            Some(n) if n + size <= MAX_STORED => n,
            _ => self.make_room(now, MAX_STORED - MAX_STORED / 5),
        };
        std::fs::create_dir_all(file.parent().unwrap_or(file)).map_err(failed)?;
        let part = file.with_extension("part");
        let written =
            atlas_storage::private_file(&part).and_then(|()| std::fs::write(&part, piece)).and_then(|()| std::fs::rename(&part, file));
        *stored = Some(known + size);
        written.map_err(|e| {
            let _ = std::fs::remove_file(&part);
            failed(e)
        })
    }

    pub(crate) fn trim_tiles(&self, now: Timestamp) {
        let mut stored = self.0.tiles.stored.lock().expect("tile lock");
        *stored = Some(self.make_room(now, MAX_STORED));
    }

    /// Removes the oldest pieces until all together have at most `target` bytes, and pictures of
    /// earlier days that nobody asks for any more. Returns what is left.
    fn make_room(&self, now: Timestamp, target: u64) -> u64 {
        let root = self.0.data_dir.join("tiles");
        let mut files = Vec::new();
        collect(&root, &mut files);
        let keep_days = now - Duration::days(3);
        files.retain(|(path, at, _)| {
            let old = path.starts_with(root.join("satellite")) && *at < keep_days;
            !(old && std::fs::remove_file(path).is_ok())
        });
        let mut size: u64 = files.iter().map(|f| f.2).sum();
        files.sort_by_key(|f| f.1);
        for (path, _, bytes) in files {
            if size <= target {
                break;
            }
            if std::fs::remove_file(path).is_ok() {
                size -= bytes;
            }
        }
        size
    }
}

fn collect(dir: &Path, out: &mut Vec<(PathBuf, Timestamp, u64)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            collect(&e.path(), out);
            let _ = std::fs::remove_dir(e.path()); // Works only if nothing is left in it.
        } else if let Ok(t) = m.modified() {
            out.push((e.path(), t.into(), m.len().max(LEAST)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MemorySecrets, Options};
    use std::sync::Arc;

    #[test]
    fn room_is_made_by_taking_the_oldest_pieces() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options { connectors: vec![], secrets: Arc::new(MemorySecrets::default()), ..Options::new(dir.path()) };
        let atlas = Atlas::open(options).unwrap();
        let now = Timestamp::from(std::time::SystemTime::now());
        let file = |n: u32| dir.path().join(format!("tiles/streets/9/1/{n}.pbf"));
        for n in 0..4 {
            atlas.store_tile(&file(n), if n == 3 { b"" } else { b"x" }, now).unwrap();
            let age = std::time::Duration::from_secs(u64::from(100 - n));
            std::fs::File::options().append(true).open(file(n)).unwrap().set_modified(std::time::SystemTime::now() - age).unwrap();
        }
        assert_eq!(*atlas.0.tiles.stored.lock().unwrap(), Some(4 * LEAST), "an empty piece counts as well");
        assert_eq!(atlas.make_room(now, 2 * LEAST), 2 * LEAST);
        assert_eq!([0, 1, 2, 3].map(|n| file(n).exists()), [false, false, true, true]);
        assert!(!file(2).with_extension("part").exists());
    }
}
