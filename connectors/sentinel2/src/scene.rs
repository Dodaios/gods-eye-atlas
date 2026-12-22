//! Scene names, their place in the bucket, and their STAC descriptions.

use crate::ID;
use crate::utm::Zone;
use atlas_connector::ConnectorError;
use atlas_connector::domain::*;
use chrono::{Datelike, NaiveDate};
use serde_json::Value;

/// A checked scene name such as `S2C_11SQA_20261217_0_L2A`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SceneId {
    // First, so that the derived order is by date.
    pub date: NaiveDate,
    pub text: String,
}

impl SceneId {
    pub fn parse(s: &str) -> Result<Self, ConnectorError> {
        let check = || {
            let mut f = s.split('_');
            let (satellite, tile, date, sequence, level) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
            let ok = satellite.len() == 3
                && satellite.starts_with("S2")
                && satellite.bytes().all(|b| b.is_ascii_alphanumeric())
                && is_tile(tile)
                && date.len() == 8
                && !sequence.is_empty()
                && sequence.bytes().all(|b| b.is_ascii_digit())
                && level == "L2A"
                && f.next().is_none();
            ok.then(|| NaiveDate::parse_from_str(date, "%Y%m%d").ok()).flatten()
        };
        let date = check().ok_or_else(|| ConnectorError::Config(format!("`{s}` is not the name of a Sentinel-2 L2A scene")))?;
        Ok(SceneId { date, text: s.to_owned() })
    }

    pub fn tile(&self) -> &str {
        self.text.split('_').nth(1).expect("checked name")
    }

    /// Key of the STAC item.
    pub fn item_key(&self) -> String {
        format!("{}{id}/{id}.json", month_prefix(self.tile(), self.date.year(), self.date.month()), id = self.text)
    }
}

/// A tile of the MGRS grid: zone without a leading zero, latitude band, 100 km square.
pub(crate) fn is_tile(s: &str) -> bool {
    let letters = s.trim_start_matches(|c: char| c.is_ascii_digit());
    let zone = &s[..s.len() - letters.len()];
    letters.len() == 3
        && letters.bytes().all(|b| b.is_ascii_uppercase())
        && !zone.starts_with('0')
        && zone.parse::<u8>().is_ok_and(|z| (1..=60).contains(&z))
}

/// `tile` must have passed [`is_tile`].
pub(crate) fn month_prefix(tile: &str, year: i32, month: u32) -> String {
    let (head, square) = tile.split_at(tile.len() - 2);
    let (zone, band) = head.split_at(head.len() - 1);
    format!("sentinel-s2-l2a-cogs/{zone}/{band}/{square}/{year}/{month}/")
}

/// Turns a STAC item into a record. `url` is where the item was read.
pub(crate) fn record(item: &Value, id: &SceneId, area: Option<&str>, url: &str, retrieved_at: Timestamp) -> Result<Record, String> {
    if item["id"] != id.text.as_str() {
        return Err(format!("the item describes `{}`", item["id"]));
    }
    let p = &item["properties"];
    let time = |key: &str| -> Result<Timestamp, String> {
        p[key].as_str().ok_or_else(|| format!("`{key}` is missing"))?.parse().map_err(|e| format!("`{key}`: {e}"))
    };
    let acquired = time("datetime")?;
    let platform = p["platform"].as_str().ok_or("`platform` is missing")?;
    let cloud =
        p["eo:cloud_cover"].as_f64().filter(|c| (0.0..=100.0).contains(c)).ok_or("`eo:cloud_cover` is missing or not a percentage")?;
    // Assets also exist as `s3://` links, which a browser cannot open.
    let asset = |name: &str| item["assets"][name]["href"].as_str().filter(|h| h.starts_with("https://")).map(str::to_owned);

    let satellite = format!("Sentinel-2{}", platform.strip_prefix("sentinel-2").unwrap_or_default().to_uppercase());
    let place = area.map_or_else(|| format!("tile {}", id.tile()), str::to_owned);
    let mut r = Record::new(ID, id.text.clone(), kinds::SATELLITE_SCENE, format!("{satellite} scene – {place}"), acquired, retrieved_at);
    r.geometry = Some(footprint(&item["geometry"])?);
    r.published_at = time("created").ok();
    r.value = Some((cloud * 10.0).round() / 10.0);
    r.unit = Some("% cloud".into());
    r.url = Some(url.to_owned());
    Ok(r.with_attr("tile", id.tile())
        .with_attr("area", area)
        .with_attr("platform", platform)
        .with_attr("cloud_cover", cloud)
        .with_attr("no_data_percentage", p["s2:nodata_pixel_percentage"].clone())
        .with_attr("water_percentage", p["s2:water_percentage"].clone())
        .with_attr("snow_ice_percentage", p["s2:snow_ice_percentage"].clone())
        .with_attr("processing_baseline", p["s2:processing_baseline"].clone())
        .with_attr("product", p["s2:product_uri"].clone())
        .with_attr("thumbnail_url", asset("thumbnail"))
        .with_attr("image_corners", corners(item))
        .with_attr("scl_url", asset("scl"))
        .with_attr("visual_url", asset("visual")))
}

/// Where the corners of the picture lie: north-west, north-east, south-east, south-west. The
/// footprint is no substitute, because it covers only the part that the satellite saw.
fn corners(item: &Value) -> Option<[[f64; 2]; 4]> {
    let zone = Zone::from_epsg(u16::try_from(item["properties"]["proj:epsg"].as_u64()?).ok()?)?;
    let image = &item["assets"]["visual"];
    let t: Vec<f64> = serde_json::from_value(image["proj:transform"].clone()).ok()?;
    let [height, width]: [f64; 2] = serde_json::from_value(image["proj:shape"].clone()).ok()?;
    let [dx, 0.0, west, 0.0, dy, north] = t[..] else { return None };
    let (east, south) = (west + width * dx, north + height * dy);
    let corners = [(west, north), (east, north), (east, south), (west, south)];
    Some(corners.map(|(e, n)| zone.unproject(e, n).map(|x| (x * 1e5).round() / 1e5)))
}

/// The outline with a metre of precision and without repeated corners.
fn footprint(geometry: &Value) -> Result<Geometry, String> {
    let ring = |ring: Vec<[f64; 2]>| {
        let mut out: Vec<_> = ring.iter().map(|p| p.map(|x| (x * 1e5).round() / 1e5)).collect();
        out.dedup();
        out
    };
    let polygon = |p: Vec<Vec<[f64; 2]>>| p.into_iter().map(ring).collect();
    let g = match Geometry::from_geojson(geometry)? {
        Geometry::Polygon(p) => Geometry::Polygon(polygon(p)),
        Geometry::MultiPolygon(m) => Geometry::MultiPolygon(m.into_iter().map(polygon).collect()),
        _ => return Err("the footprint is not an area".into()),
    };
    g.validate().map_err(|e| e.to_string())?;
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_names_lead_to_their_place_in_the_bucket() {
        let id = SceneId::parse("S2C_11SQA_20261217_0_L2A").unwrap();
        assert_eq!(id.tile(), "11SQA");
        assert_eq!(id.item_key(), "sentinel-s2-l2a-cogs/11/S/QA/2026/12/S2C_11SQA_20261217_0_L2A/S2C_11SQA_20261217_0_L2A.json");
        assert_eq!(SceneId::parse("S2A_7CDK_20180110_0_L2A").unwrap().item_key().find("/7/C/DK/2018/1/"), Some(20));
    }

    #[test]
    fn names_that_could_leave_the_archive_are_refused() {
        for s in [
            "",
            "S2C_11SQA_20261217_0_L1C",
            "S2C_11SQA_20261317_0_L2A",
            "S2C_../../_20261217_0_L2A",
            "S2C_61SQA_20261217_0_L2A",
            "S2C_11SQA_20261217_0_L2A_x",
            "S2C_05VNK_20261217_0_L2A",
        ] {
            assert!(SceneId::parse(s).is_err(), "{s}");
        }
    }

    #[test]
    fn scenes_sort_by_date_before_satellite() {
        let (a, b) = (SceneId::parse("S2C_11SQA_20261207_0_L2A").unwrap(), SceneId::parse("S2A_11SQA_20261209_0_L2A").unwrap());
        assert!(a < b);
    }
}
