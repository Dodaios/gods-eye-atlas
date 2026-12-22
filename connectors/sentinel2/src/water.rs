//! Compares the water coverage of two scenes of the same tile.

use crate::cog::{Cog, Level, Placement, Window};
use crate::scene::SceneId;
use atlas_connector::domain::*;
use atlas_connector::{ConnectorError, Fetcher};
use futures_util::future::try_join;
use schemars::JsonSchema;
use serde::Serialize;

/// Classes of the Scene Classification band.
const WATER: u8 = 6;
const SNOW_OR_ICE: u8 = 11;
/// No data, saturated, cloud shadow, clouds of medium and high probability, thin cirrus, snow or ice.
/// A frozen lake is still a lake: counted as land, every winter would look like a drought.
const UNUSABLE: [u8; 7] = [0, 1, 3, 8, 9, 10, SNOW_OR_ICE];

/// The finest level that stays below this is used: the whole tile at 160 m, about 20 km at 20 m.
const MAX_PIXELS: u64 = 1024 * 1024;
const MIN_USABLE_SHARE: f64 = 0.2;

/// What the comparison needs to know about a scene. Convert it from a record of this source.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub id: String,
    pub tile: String,
    pub acquired: Timestamp,
    /// The Scene Classification band as a cloud-optimised GeoTIFF.
    pub scl_url: String,
}

impl TryFrom<&Record> for Scene {
    type Error = ConnectorError;

    fn try_from(r: &Record) -> Result<Self, ConnectorError> {
        let id = SceneId::parse(&r.source_key)?;
        let scl_url = r.attributes.get("scl_url").and_then(|v| v.as_str());
        let scl_url = scl_url.ok_or_else(|| ConnectorError::Config(format!("{} has no scene classification", id.text)))?;
        Ok(Scene { tile: id.tile().to_owned(), acquired: r.event_time, scl_url: scl_url.to_owned(), id: id.text })
    }
}

/// The meaning of each value in [`ClassRaster::classes`].
pub mod class {
    pub const UNUSABLE: u8 = 0;
    pub const LAND: u8 = 1;
    pub const WATER_IN_BOTH: u8 = 2;
    pub const WATER_GAINED: u8 = 3;
    pub const WATER_LOST: u8 = 4;
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ClassRaster {
    pub width: u32,
    pub height: u32,
    /// Longitude and latitude of the north-west, north-east, south-east and south-west corners,
    /// the order MapLibre expects for an image.
    pub corners: [[f64; 2]; 4],
    /// Row by row from the north-west; see [`class`].
    #[serde(skip)]
    pub classes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct WaterChange {
    pub scene_a: String,
    pub scene_b: String,
    pub acquired_a: Timestamp,
    pub acquired_b: Timestamp,
    pub tile: String,
    /// Share of water in the compared area, 0 to 1.
    pub water_fraction_a: f64,
    pub water_fraction_b: f64,
    /// Water in scene B where scene A shows none.
    pub gained_km2: f64,
    /// Water in scene A where scene B shows none.
    pub lost_km2: f64,
    /// The area that is usable in both scenes; every other figure refers to it.
    pub compared_km2: f64,
    /// Share of the requested area that is unusable in at least one scene, 0 to 1.
    pub unusable_share: f64,
    pub pixel_size_m: f64,
    pub method: String,
    pub limitations: Vec<String>,
    pub attribution: String,
    pub raster: ClassRaster,
}

/// Compares where scenes `a` and `b` show water, inside `bbox` or on the whole tile. Refuses scenes
/// of different tiles and areas of which less than a fifth is usable in both.
pub async fn water_change(http: &Fetcher, a: &Scene, b: &Scene, bbox: Option<BBox>) -> Result<WaterChange, ConnectorError> {
    if a.tile != b.tile {
        return Err(ConnectorError::Config(format!("the scenes show different tiles ({} and {})", a.tile, b.tile)));
    }
    let (mut cog_a, mut cog_b) = try_join(Cog::open(http, &a.scl_url), Cog::open(http, &b.scl_url)).await?;
    if (cog_a.placement, &cog_a.levels) != (cog_b.placement, &cog_b.levels) {
        return Err(ConnectorError::schema("the two scenes do not share a pixel grid"));
    }
    let place = cog_a.placement;
    let area = match bbox {
        Some(b) => metres(&place, &b)?,
        None => [place.west, place.north - place.height, place.west + place.width, place.north],
    };
    let (level, window) = choose_level(&place, &cog_a.levels, area)?;
    let (classes_a, classes_b) = try_join(cog_a.read(http, level, window), cog_b.read(http, level, window)).await?;
    let pixel = (place.width / f64::from(cog_a.levels[level].width), place.height / f64::from(cog_a.levels[level].height));

    let counts = Counts::new(&classes_a, &classes_b);
    let total = classes_a.len() as f64;
    let usable = counts.usable as f64;
    if usable / total < MIN_USABLE_SHARE {
        return Err(ConnectorError::Config(format!(
            "only {:.0} % of the area is free of clouds and gaps in both scenes; at least {:.0} % is needed",
            usable / total * 100.0,
            MIN_USABLE_SHARE * 100.0
        )));
    }
    let km2 = |pixels: u32| f64::from(pixels) * pixel.0 * pixel.1 / 1e6;
    let corner = |x: u32, y: u32| place.zone.unproject(place.west + f64::from(x) * pixel.0, place.north - f64::from(y) * pixel.1);
    let Window { x0, y0, x1, y1 } = window;
    Ok(WaterChange {
        scene_a: a.id.clone(),
        scene_b: b.id.clone(),
        acquired_a: a.acquired,
        acquired_b: b.acquired,
        tile: a.tile.clone(),
        water_fraction_a: f64::from(counts.water_a) / usable,
        water_fraction_b: f64::from(counts.water_b) / usable,
        gained_km2: km2(counts.gained),
        lost_km2: km2(counts.lost),
        compared_km2: km2(counts.usable),
        unusable_share: 1.0 - usable / total,
        pixel_size_m: pixel.0,
        method: method(pixel.0, level),
        limitations: limitations(pixel.0, &counts),
        attribution: attribution(a.acquired, b.acquired),
        raster: ClassRaster {
            width: window.width(),
            height: window.height(),
            corners: [corner(x0, y0), corner(x1, y0), corner(x1, y1), corner(x0, y1)],
            classes: counts.classes,
        },
    })
}

#[derive(Default)]
struct Counts {
    classes: Vec<u8>,
    usable: u32,
    water_a: u32,
    water_b: u32,
    gained: u32,
    lost: u32,
    /// Left out because of snow or ice in at least one scene.
    frozen: u32,
}

impl Counts {
    fn new(a: &[u8], b: &[u8]) -> Self {
        let mut c = Counts { classes: Vec::with_capacity(a.len()), ..Default::default() };
        for (&a, &b) in a.iter().zip(b) {
            if UNUSABLE.contains(&a) || UNUSABLE.contains(&b) {
                c.frozen += u32::from(a == SNOW_OR_ICE || b == SNOW_OR_ICE);
                c.classes.push(class::UNUSABLE);
                continue;
            }
            let (wet_a, wet_b) = (a == WATER, b == WATER);
            c.usable += 1;
            c.water_a += u32::from(wet_a);
            c.water_b += u32::from(wet_b);
            c.gained += u32::from(!wet_a && wet_b);
            c.lost += u32::from(wet_a && !wet_b);
            c.classes.push(match (wet_a, wet_b) {
                (false, false) => class::LAND,
                (true, true) => class::WATER_IN_BOTH,
                (false, true) => class::WATER_GAINED,
                (true, false) => class::WATER_LOST,
            });
        }
        c
    }
}

/// Points along the edges of a rectangle; straight edges of one projection are curved in the other.
fn outline([x0, y0, x1, y1]: [f64; 4]) -> impl Iterator<Item = [f64; 2]> {
    (0..=8).map(|i| f64::from(i) / 8.0).flat_map(move |t| {
        let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        [[x, y0], [x, y1], [x0, y], [x1, y]]
    })
}

fn bounds(points: impl Iterator<Item = [f64; 2]>) -> [f64; 4] {
    points.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |[a, b, c, d], [x, y]| [a.min(x), b.min(y), c.max(x), d.max(y)])
}

/// The part of `bbox` on the tile as `west, south, east, north` in UTM metres.
fn metres(place: &Placement, bbox: &BBox) -> Result<[f64; 4], ConnectorError> {
    let outside = || ConnectorError::Config("the selected area lies outside the tile of these scenes".into());
    let tile = [place.west, place.north - place.height, place.west + place.width, place.north];
    let t = bounds(outline(tile).map(|[e, n]| place.zone.unproject(e, n)));
    // Limited to the tile first: the projection is only defined near its zone.
    let b = [bbox.west.max(t[0]), bbox.south.max(t[1]), bbox.east.min(t[2]), bbox.north.min(t[3])];
    if b[0] >= b[2] || b[1] >= b[3] {
        return Err(outside());
    }
    let m = bounds(outline(b).map(|p| place.zone.project(p).into()));
    let m = [m[0].max(tile[0]), m[1].max(tile[1]), m[2].min(tile[2]), m[3].min(tile[3])];
    if m[0] >= m[2] || m[1] >= m[3] { Err(outside()) } else { Ok(m) }
}

/// The finest level on which `area` stays within the pixel limit, and the pixels that cover it.
fn choose_level(place: &Placement, levels: &[Level], [west, south, east, north]: [f64; 4]) -> Result<(usize, Window), ConnectorError> {
    let covers = |l: &Level| {
        let (sx, sy) = (f64::from(l.width) / place.width, f64::from(l.height) / place.height);
        let low = |metres: f64, scale: f64, size: u32| ((metres * scale + 1e-6).floor() as u32).min(size - 1);
        let high = |metres: f64, scale: f64, size: u32| ((metres * scale - 1e-6).ceil() as u32).min(size);
        let (x0, y0) = (low(west - place.west, sx, l.width), low(place.north - north, sy, l.height));
        let (x1, y1) = (high(east - place.west, sx, l.width), high(place.north - south, sy, l.height));
        Window { x0, y0, x1: x1.max(x0 + 1), y1: y1.max(y0 + 1) }
    };
    let mut choices = levels.iter().map(covers).enumerate();
    choices
        .find(|(_, w)| u64::from(w.width()) * u64::from(w.height()) <= MAX_PIXELS)
        .ok_or_else(|| ConnectorError::schema("the scene classification has no coarse overview"))
}

fn method(pixel: f64, level: usize) -> String {
    let source = if level == 0 { "" } else { " (each holds the most frequent class of the 20 m pixels below it)" };
    format!(
        "Pixel-by-pixel comparison of the Scene Classification (SCL) that ships with both Sentinel-2 Level-2A products, at {pixel:.0} m \
         per pixel{source}. Class 6 counts as water. Pixels that are empty, saturated, cloud shadow, cloud, cirrus, snow or ice (classes 0, 1, 3, 8, \
         9, 10, 11) in either scene are left out of both. Areas are UTM grid areas, within 0.3 % of the true area."
    )
}

fn limitations(pixel: f64, c: &Counts) -> Vec<String> {
    let mut out = vec![
        "The classification is automatic. It confuses terrain shadow and dark ground with water, and can miss shallow, turbid or \
         sun-glinting water."
            .to_owned(),
        format!("Water narrower than about {pixel:.0} m is not resolved, and changes one pixel wide along a shore may be noise."),
        "Two moments do not show a trend: reservoir operation, tides, seasons and a single flood look alike.".to_owned(),
    ];
    let frozen = f64::from(c.frozen) / c.classes.len() as f64;
    if frozen >= 0.01 {
        out.insert(
            0,
            format!("Snow or ice hides {:.0} % of the area in at least one scene. Water below it cannot be seen.", frozen * 100.0),
        );
    }
    let unusable = 1.0 - f64::from(c.usable) / c.classes.len() as f64;
    if unusable >= 0.05 {
        out.insert(0, format!("{:.0} % of the area could not be compared; the figures say nothing about it.", unusable * 100.0));
    }
    out
}

/// The Copernicus terms ask for the year of the data.
fn attribution(a: Timestamp, b: Timestamp) -> String {
    let (first, last) = (a.min(b).format("%Y").to_string(), a.max(b).format("%Y").to_string());
    let years = if first == last { first } else { format!("{first}, {last}") };
    format!("Contains modified Copernicus Sentinel data [{years}]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utm::Zone;

    const LEVELS: [Level; 5] = [
        Level { width: 5490, height: 5490 },
        Level { width: 2745, height: 2745 },
        Level { width: 1373, height: 1373 },
        Level { width: 687, height: 687 },
        Level { width: 344, height: 344 },
    ];

    fn place() -> Placement {
        Placement { zone: Zone::from_epsg(32611).unwrap(), west: 699_960.0, north: 4_100_040.0, width: 109_800.0, height: 109_800.0 }
    }

    #[test]
    fn a_pixel_counts_only_if_both_scenes_are_usable() {
        //        both   gained lost   land cloud  no data
        let a = [WATER, 5, WATER, 4, WATER, 0];
        let b = [WATER, WATER, 5, 5, 9, WATER];
        let c = Counts::new(&a, &b);
        assert_eq!(c.classes, [2, 3, 4, 1, 0, 0]);
        assert_eq!((c.usable, c.water_a, c.water_b, c.gained, c.lost), (4, 2, 2, 1, 1));
    }

    #[test]
    fn a_frozen_lake_is_unknown_and_not_lost() {
        let c = Counts::new(&[WATER, WATER, SNOW_OR_ICE, 5], &[WATER, SNOW_OR_ICE, WATER, 5]);
        assert_eq!((c.usable, c.gained, c.lost), (2, 0, 0));
        assert!(limitations(160.0, &c).iter().any(|l| l.contains("Snow or ice hides 50 % of the area")));
    }

    #[test]
    fn a_small_area_is_read_at_full_resolution_and_the_tile_as_an_overview() {
        let whole = [699_960.0, 3_990_240.0, 809_760.0, 4_100_040.0];
        assert_eq!(choose_level(&place(), &LEVELS, whole).unwrap(), (3, Window { x0: 0, y0: 0, x1: 687, y1: 687 }));
        let small = [700_000.0, 4_090_000.0, 710_000.0, 4_100_000.0];
        assert_eq!(choose_level(&place(), &LEVELS, small).unwrap(), (0, Window { x0: 2, y0: 2, x1: 502, y1: 502 }));
    }

    #[test]
    fn an_area_beyond_the_tile_is_cut_or_refused() {
        let all = metres(&place(), &BBox::WORLD).unwrap();
        assert!((all[0] - 699_960.0).abs() < 1.0 && (all[3] - 4_100_040.0).abs() < 1.0, "{all:?}");
        assert!(metres(&place(), &BBox { west: 7.0, south: 49.0, east: 8.0, north: 50.0 }).is_err());
        assert!(metres(&place(), &BBox { west: 170.0, south: 36.2, east: -170.0, north: 36.4 }).is_err());
    }

    #[test]
    fn the_attribution_names_the_years_of_the_data() {
        let t = |s: &str| s.parse::<Timestamp>().unwrap();
        assert!(attribution(t("2026-01-01T00:00:00Z"), t("2021-07-01T00:00:00Z")).ends_with("[2021, 2026]"));
        assert!(attribution(t("2026-01-01T00:00:00Z"), t("2026-07-01T00:00:00Z")).ends_with("[2026]"));
    }
}
