use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum GeoError {
    #[error("longitude {0} is outside -180..=180")]
    Longitude(f64),
    #[error("latitude {0} is outside -90..=90 (are longitude and latitude swapped?)")]
    Latitude(f64),
    #[error("coordinate is not a finite number")]
    NotFinite,
    #[error("{0} needs at least {1} positions, found {2}")]
    TooFewPositions(&'static str, usize, usize),
    #[error("polygon ring is not closed")]
    OpenRing,
    #[error("bounding box must be west,south,east,north")]
    BadBBox,
}

/// A GeoJSON geometry in WGS 84, longitude first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "coordinates")]
pub enum Geometry {
    Point([f64; 2]),
    MultiPoint(Vec<[f64; 2]>),
    LineString(Vec<[f64; 2]>),
    MultiLineString(Vec<Vec<[f64; 2]>>),
    Polygon(Vec<Vec<[f64; 2]>>),
    MultiPolygon(Vec<Vec<Vec<[f64; 2]>>>),
}

impl Geometry {
    pub fn point(lon: f64, lat: f64) -> Result<Self, GeoError> {
        let g = Geometry::Point([lon, lat]);
        g.validate()?;
        Ok(g)
    }

    /// Parses a GeoJSON geometry, dropping any third (elevation) coordinate, and validates it.
    pub fn from_geojson(value: &serde_json::Value) -> Result<Self, String> {
        fn flatten(v: &serde_json::Value) -> serde_json::Value {
            match v.as_array() {
                Some(a) if a.first().is_some_and(|x| x.is_number()) => a.iter().take(2).cloned().collect(),
                Some(a) => a.iter().map(flatten).collect(),
                None => v.clone(),
            }
        }
        let shaped = serde_json::json!({ "type": value["type"], "coordinates": flatten(&value["coordinates"]) });
        let g: Geometry = serde_json::from_value(shaped).map_err(|e| format!("unsupported geometry: {e}"))?;
        g.validate().map_err(|e| e.to_string())?;
        Ok(g)
    }

    pub fn positions(&self) -> Vec<[f64; 2]> {
        match self {
            Geometry::Point(p) => vec![*p],
            Geometry::MultiPoint(v) | Geometry::LineString(v) => v.clone(),
            Geometry::MultiLineString(v) | Geometry::Polygon(v) => v.iter().flatten().copied().collect(),
            Geometry::MultiPolygon(v) => v.iter().flatten().flatten().copied().collect(),
        }
    }

    pub fn validate(&self) -> Result<(), GeoError> {
        for [lon, lat] in self.positions() {
            if !lon.is_finite() || !lat.is_finite() {
                return Err(GeoError::NotFinite);
            }
            if !(-90.0..=90.0).contains(&lat) {
                return Err(GeoError::Latitude(lat));
            }
            if !(-180.0..=180.0).contains(&lon) {
                return Err(GeoError::Longitude(lon));
            }
        }
        let line = |v: &Vec<[f64; 2]>| {
            if v.len() < 2 { Err(GeoError::TooFewPositions("a line", 2, v.len())) } else { Ok(()) }
        };
        let ring = |v: &Vec<[f64; 2]>| {
            if v.len() < 4 {
                Err(GeoError::TooFewPositions("a polygon ring", 4, v.len()))
            } else if v.first() != v.last() {
                Err(GeoError::OpenRing)
            } else {
                Ok(())
            }
        };
        match self {
            Geometry::Point(_) => Ok(()),
            Geometry::MultiPoint(v) if v.is_empty() => Err(GeoError::TooFewPositions("a multipoint", 1, 0)),
            Geometry::MultiPoint(_) => Ok(()),
            Geometry::LineString(v) => line(v),
            Geometry::MultiLineString(v) => v.iter().try_for_each(line),
            Geometry::Polygon(v) if v.is_empty() => Err(GeoError::TooFewPositions("a polygon", 1, 0)),
            Geometry::Polygon(v) => v.iter().try_for_each(ring),
            Geometry::MultiPolygon(v) => v.iter().flatten().try_for_each(ring),
        }
    }

    pub fn bbox(&self) -> BBox {
        let mut b = BBox { west: f64::MAX, south: f64::MAX, east: f64::MIN, north: f64::MIN };
        for [lon, lat] in self.positions() {
            b.west = b.west.min(lon);
            b.east = b.east.max(lon);
            b.south = b.south.min(lat);
            b.north = b.north.max(lat);
        }
        b
    }

    /// A representative position: the point itself, or the centre of the bounding box.
    pub fn center(&self) -> [f64; 2] {
        if let Geometry::Point(p) = self {
            return *p;
        }
        let b = self.bbox();
        let lat = (b.south + b.north) / 2.0;
        if b.west <= -180.0 && b.east >= 180.0 {
            // An area cut in two at the 180th meridian: the middle is there and not at Greenwich.
            let around = self.positions().into_iter().map(|[lon, _]| lon.rem_euclid(360.0));
            let (west, east) = around.fold((f64::MAX, f64::MIN), |(w, e), lon| (w.min(lon), e.max(lon)));
            if east - west < b.east - b.west {
                return [normalize_longitude((west + east) / 2.0), lat];
            }
        }
        [(b.west + b.east) / 2.0, lat]
    }
}

/// A geographic window. `west > east` means the window crosses the antimeridian.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BBox {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
}

impl BBox {
    pub const WORLD: BBox = BBox { west: -180.0, south: -90.0, east: 180.0, north: 90.0 };

    /// Parses `west,south,east,north`. Longitudes beyond ±180 (a panned map) are normalised.
    pub fn parse(s: &str) -> Result<Self, GeoError> {
        let v: Vec<f64> = s.split(',').map(|p| p.trim().parse().map_err(|_| GeoError::BadBBox)).collect::<Result<_, _>>()?;
        let [west, south, east, north] = v[..] else { return Err(GeoError::BadBBox) };
        if [west, south, east, north].iter().any(|x| !x.is_finite()) || south > north {
            return Err(GeoError::BadBBox);
        }
        let (south, north) = (south.max(-90.0), north.min(90.0));
        if east - west >= 360.0 {
            return Ok(BBox { west: -180.0, south, east: 180.0, north });
        }
        Ok(BBox { west: normalize_longitude(west), south, east: normalize_longitude(east), north })
    }

    pub fn crosses_antimeridian(&self) -> bool {
        self.west > self.east
    }

    /// One or two ordinary boxes covering the window, so a spatial index never sees `west > east`.
    pub fn split(&self) -> Vec<BBox> {
        if self.crosses_antimeridian() { vec![BBox { east: 180.0, ..*self }, BBox { west: -180.0, ..*self }] } else { vec![*self] }
    }

    /// The middle, also of a window across the antimeridian.
    pub fn center(&self) -> [f64; 2] {
        let east = if self.crosses_antimeridian() { self.east + 360.0 } else { self.east };
        [normalize_longitude((self.west + east) / 2.0), (self.south + self.north) / 2.0]
    }

    pub fn contains(&self, [lon, lat]: [f64; 2]) -> bool {
        self.split().iter().any(|b| lon >= b.west && lon <= b.east && lat >= b.south && lat <= b.north)
    }
}

pub fn normalize_longitude(lon: f64) -> f64 {
    if (-180.0..=180.0).contains(&lon) { lon } else { (lon + 180.0).rem_euclid(360.0) - 180.0 }
}

pub fn haversine_km([lon1, lat1]: [f64; 2], [lon2, lat2]: [f64; 2]) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let (dp, dl) = ((lat2 - lat1).to_radians(), (lon2 - lon1).to_radians());
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * 6371.0088 * a.sqrt().min(1.0).asin()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn swapped_coordinates_are_rejected_with_a_hint() {
        let err = Geometry::point(48.1, 111.5).unwrap_err();
        assert!(err.to_string().contains("swapped"), "{err}");
    }

    #[test]
    fn antimeridian_window_splits_into_two_boxes() {
        let b = BBox::parse("170,-20,-170,0").unwrap();
        assert!(b.crosses_antimeridian());
        assert_eq!(b.split().len(), 2);
        assert_eq!((b.center(), BBox::parse("170,0,-160,0").unwrap().center()), ([180.0, -10.0], [-175.0, 0.0]));
        assert!(b.contains([179.0, -10.0]) && b.contains([-179.0, -10.0]) && !b.contains([0.0, -10.0]));
    }

    #[test]
    fn a_map_panned_past_180_still_yields_a_valid_window() {
        let b = BBox::parse("170,-20,200,0").unwrap();
        assert_eq!((b.west, b.east), (170.0, -160.0));
        assert_eq!(BBox::parse("-400,-90,400,90").unwrap(), BBox::WORLD);
    }

    #[test]
    fn elevation_is_dropped_and_open_rings_are_refused() {
        let g = Geometry::from_geojson(&serde_json::json!({"type":"Point","coordinates":[7.0,50.0,12.5]})).unwrap();
        assert_eq!(g, Geometry::Point([7.0, 50.0]));
        let open = serde_json::json!({"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,1]]]});
        assert!(Geometry::from_geojson(&open).unwrap_err().contains("not closed"));
    }

    #[test]
    fn haversine_matches_a_known_distance() {
        let d = haversine_km([13.405, 52.52], [2.3522, 48.8566]); // Berlin – Paris
        assert!((d - 878.0).abs() < 3.0, "{d}");
    }

    proptest! {
        #[test]
        fn normalized_longitude_is_always_in_range(lon in -5000.0f64..5000.0) {
            let n = normalize_longitude(lon);
            prop_assert!((-180.0..=180.0).contains(&n));
            prop_assert!(((n - lon) / 360.0 - ((n - lon) / 360.0).round()).abs() < 1e-9);
        }

        #[test]
        fn distance_is_symmetric_and_bounded(a in -180.0f64..180.0, b in -90.0f64..90.0, c in -180.0f64..180.0, d in -90.0f64..90.0) {
            let (x, y) = (haversine_km([a,b],[c,d]), haversine_km([c,d],[a,b]));
            prop_assert!((x - y).abs() < 1e-6 && x <= 20016.0);
        }
    }

    #[test]
    fn the_middle_of_an_area_across_the_date_line_is_there() {
        let part = |w: f64, e: f64| vec![vec![[w, 50.0], [e, 50.0], [e, 54.0], [w, 54.0], [w, 50.0]]];
        let islands = Geometry::MultiPolygon(vec![part(176.0, 180.0), part(-180.0, -172.0)]);
        assert_eq!(islands.center(), [-178.0, 52.0]);
        assert_eq!(Geometry::Polygon(part(-170.0, 170.0)).center(), [0.0, 52.0]);
    }
}
