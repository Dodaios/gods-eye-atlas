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

    /// Bilinear interpolation at a position; `None` outside the grid or next to missing cells.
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
        let at = |i: usize, j: usize| f64::from(self.values[j * self.width as usize + i]);
        let v = at(x0, y0) * (1.0 - fx) * (1.0 - fy) + at(x1, y0) * fx * (1.0 - fy) + at(x0, y1) * (1.0 - fx) * fy + at(x1, y1) * fx * fy;
        v.is_finite().then_some(v)
    }
}
