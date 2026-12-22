use atlas_connector::domain::Geometry;
use serde_json::Value;

pub type Ring = Vec<[f64; 2]>;
/// The outline first, then its holes.
pub type Polygon = Vec<Ring>;

/// All polygons of a GeoJSON geometry. Some zones of the U.S. service are collections of several.
pub fn polygons(geometry: &Value) -> Result<Vec<Polygon>, String> {
    if let Some(parts) = geometry["geometries"].as_array() {
        let mut all = Vec::new();
        for part in parts {
            all.extend(polygons(part)?);
        }
        return Ok(all);
    }
    match Geometry::from_geojson(geometry)? {
        Geometry::Polygon(p) => Ok(vec![p]),
        Geometry::MultiPolygon(m) => Ok(m),
        _ => Err("the shape is not an area".into()),
    }
}

/// One area out of several; `None` if there is nothing.
pub fn joined(mut polygons: Vec<Polygon>) -> Option<Geometry> {
    match polygons.len() {
        0 => None,
        1 => polygons.pop().map(Geometry::Polygon),
        _ => Some(Geometry::MultiPolygon(polygons)),
    }
}

/// Coarser outlines for a map. Islands and holes smaller than `tolerance` disappear, unless nothing
/// else would be left. All values are in degrees.
pub fn simplified(polygons: &[Polygon], tolerance: f64) -> Vec<Polygon> {
    let coarse = |polygon: &Polygon| {
        let mut rings = polygon.iter();
        let mut out = vec![ring(&reduced(rings.next()?, tolerance))?];
        out.extend(rings.filter_map(|hole| ring(&reduced(hole, tolerance))));
        Some(out)
    };
    let out: Vec<Polygon> = polygons.iter().filter_map(coarse).collect();
    if !out.is_empty() {
        return out;
    }
    polygons.iter().filter_map(|p| ring(p.first()?)).max_by_key(Vec::len).map(|r| vec![vec![r]]).unwrap_or_default()
}

/// Rounded to about 100 m; `None` if that leaves no area.
fn ring(points: &[[f64; 2]]) -> Option<Ring> {
    let mut out: Ring = points.iter().map(|p| p.map(|x| (x * 1e3).round() / 1e3)).collect();
    out.dedup();
    (out.len() >= 4).then_some(out)
}

/// Douglas-Peucker: keeps the points that are further than `tolerance` from the line without them.
/// Without recursion, since a coast line can have 40,000 points.
fn reduced(points: &[[f64; 2]], tolerance: f64) -> Ring {
    let Some(last) = points.len().checked_sub(1) else { return vec![] };
    let mut keep = vec![false; points.len()];
    (keep[0], keep[last]) = (true, true);
    let mut open = vec![(0, last)];
    while let Some((a, b)) = open.pop() {
        let far = (a + 1..b).map(|i| (i, distance(points[i], points[a], points[b]))).max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, d)) = far
            && d > tolerance
        {
            keep[i] = true;
            open.extend([(a, i), (i, b)]);
        }
    }
    points.iter().zip(keep).filter_map(|(p, k)| k.then_some(*p)).collect()
}

/// From a point to a stretch of line; of a closed ring, both ends are the same point.
fn distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// Whether a point lies in a ring, by counting the edges to its east.
pub fn inside(ring: &[[f64; 2]], [x, y]: [f64; 2]) -> bool {
    ring.windows(2)
        .filter(|e| (e[0][1] > y) != (e[1][1] > y) && x < (e[1][0] - e[0][0]) * (y - e[0][1]) / (e[1][1] - e[0][1]) + e[0][0])
        .count()
        % 2
        == 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn square(west: f64, south: f64, side: f64) -> Ring {
        vec![[west, south], [west + side, south], [west + side, south + side], [west, south + side], [west, south]]
    }

    #[test]
    fn small_bends_islands_and_holes_disappear_but_corners_stay() {
        let mut coast = square(0.0, 0.0, 1.0);
        coast.splice(1..1, (1..1000).map(|i| [f64::from(i) / 1000.0, 0.01 * f64::from(i % 2)]));
        let out = simplified(&[vec![coast, square(0.25, 0.25, 0.5), square(0.8, 0.8, 0.005)], vec![square(3.0, 3.0, 0.01)]], 0.02);
        assert_eq!(out, [vec![square(0.0, 0.0, 1.0), square(0.25, 0.25, 0.5)]]);
    }

    #[test]
    fn a_zone_that_is_only_a_small_island_is_kept() {
        let out = simplified(&[vec![square(145.1234, 13.0, 0.01)]], 0.02);
        assert_eq!(out[0][0].len(), 5);
        assert_eq!(out[0][0][0], [145.123, 13.0]);
    }

    #[test]
    fn collections_are_unpacked_and_lines_are_refused() {
        let area = |x: f64| json!({"type": "Polygon", "coordinates": [square(x, 0.0, 1.0)]});
        let both = polygons(&json!({"type": "GeometryCollection", "geometries": [area(0.0), area(2.0)]})).unwrap();
        assert!(matches!(joined(both), Some(Geometry::MultiPolygon(m)) if m.len() == 2));
        assert_eq!(joined(vec![]), None);
        assert!(polygons(&json!({"type": "LineString", "coordinates": [[0, 0], [1, 1]]})).is_err());
        assert!(polygons(&Value::Null).is_err());
    }

    #[test]
    fn a_point_is_inside_or_outside() {
        let s = square(10.0, 50.0, 1.0);
        assert!(inside(&s, [10.5, 50.5]) && !inside(&s, [11.5, 50.5]) && !inside(&s, [9.5, 50.5]));
    }
}
