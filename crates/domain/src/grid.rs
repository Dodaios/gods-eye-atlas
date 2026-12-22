use crate::{BBox, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A regular longitude/latitude raster of one metric, row-major from the north-west corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Grid {
    pub source_id: String,
    pub metric: String,
    pub label: String,
    pub unit: String,
    /// When the model run started.
    pub issued: Timestamp,
    /// The time the values are for.
    pub valid_at: Timestamp,
    pub width: u32,
    pub height: u32,
    pub bbox: BBox,
    /// Missing cells are NaN.
    #[serde(skip)]
    pub values: Vec<f32>,
}

impl Grid {
    pub fn id(&self) -> String {
        format!("{}:{}:{}", self.source_id, self.metric, self.valid_at.format("%Y%m%dT%H"))
    }

    /// Bilinear interpolation at a position; `None` outside the grid or between missing cells.
    pub fn sample(&self, lon: f64, lat: f64) -> Option<f64> {
        let b = &self.bbox;
        if lat > b.north || lat < b.south {
            return None;
        }
        let (dx, dy) = ((b.east - b.west) / f64::from(self.width - 1), (b.north - b.south) / f64::from(self.height - 1));
        let x = (lon - b.west) / dx;
        let y = (b.north - lat) / dy;
        if x < 0.0 || x > f64::from(self.width - 1) {
            return None;
        }
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.width as usize - 1), (y0 + 1).min(self.height as usize - 1));
        let (fx, fy) = (x - x0 as f64, y - y0 as f64);
        // A missing neighbour matters only if the place really lies between it and the others.
        let part = |i: usize, j: usize, weight: f64| match weight {
            0.0 => 0.0,
            w => f64::from(self.values[j * self.width as usize + i]) * w,
        };
        let v =
            part(x0, y0, (1.0 - fx) * (1.0 - fy)) + part(x1, y0, fx * (1.0 - fy)) + part(x0, y1, (1.0 - fx) * fy) + part(x1, y1, fx * fy);
        v.is_finite().then_some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_interpolated_and_absent_outside_or_beside_a_gap() {
        let g = Grid {
            source_id: "s".into(),
            metric: "t".into(),
            label: String::new(),
            unit: String::new(),
            issued: Timestamp::default(),
            valid_at: Timestamp::default(),
            width: 3,
            height: 3,
            bbox: BBox { west: 0.0, south: 0.0, east: 2.0, north: 2.0 },
            values: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, f32::NAN],
        };
        let at = |lon, lat| g.sample(lon, lat);
        assert_eq!([at(0.0, 2.0), at(1.0, 1.0), at(0.5, 1.5), at(2.0, 1.0)], [0.0, 4.0, 2.0, 5.0].map(Some));
        assert_eq!([at(-0.1, 1.0), at(1.0, 2.1), at(1.5, 0.5), at(2.0, 0.0)], [None; 4]);
    }
}
