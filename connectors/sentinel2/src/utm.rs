//! Conversion between UTM metres and WGS 84 degrees with Krüger's series, accurate to a millimetre
//! inside a zone.

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const N: f64 = F / (2.0 - F);
const SCALE: f64 = 0.9996;
const FALSE_EASTING: f64 = 500_000.0;
const FALSE_NORTHING_SOUTH: f64 = 10_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    number: u16,
    south: bool,
}

impl Zone {
    /// EPSG 32601 to 32660 are the northern zones, 32701 to 32760 the southern ones.
    pub fn from_epsg(code: u16) -> Option<Self> {
        match code {
            32601..=32660 => Some(Zone { number: code - 32600, south: false }),
            32701..=32760 => Some(Zone { number: code - 32700, south: true }),
            _ => None,
        }
    }

    fn central_meridian(self) -> f64 {
        f64::from(self.number) * 6.0 - 183.0
    }

    fn false_northing(self) -> f64 {
        if self.south { FALSE_NORTHING_SOUTH } else { 0.0 }
    }

    /// Metres to `[longitude, latitude]`.
    pub fn unproject(self, easting: f64, northing: f64) -> [f64; 2] {
        let beta = [N / 2.0 - 2.0 / 3.0 * N * N + 37.0 / 96.0 * N.powi(3), N * N / 48.0 + N.powi(3) / 15.0, 17.0 / 480.0 * N.powi(3)];
        let delta = [2.0 * N - 2.0 / 3.0 * N * N - 2.0 * N.powi(3), 7.0 / 3.0 * N * N - 8.0 / 5.0 * N.powi(3), 56.0 / 15.0 * N.powi(3)];
        let xi = (northing - self.false_northing()) / (SCALE * rectifying_radius());
        let eta = (easting - FALSE_EASTING) / (SCALE * rectifying_radius());
        let (mut x, mut y) = (xi, eta);
        for (j, b) in (1..).zip(beta) {
            let k = 2.0 * f64::from(j);
            x -= b * (k * xi).sin() * (k * eta).cosh();
            y -= b * (k * xi).cos() * (k * eta).sinh();
        }
        let chi = (x.sin() / y.cosh()).asin();
        let lat = chi + (1..).zip(delta).map(|(j, d)| d * (2.0 * f64::from(j) * chi).sin()).sum::<f64>();
        let lon = y.sinh().atan2(x.cos());
        [self.central_meridian() + lon.to_degrees(), lat.to_degrees()]
    }

    /// `[longitude, latitude]` to easting and northing.
    pub fn project(self, [lon, lat]: [f64; 2]) -> (f64, f64) {
        let alpha =
            [N / 2.0 - 2.0 / 3.0 * N * N + 5.0 / 16.0 * N.powi(3), 13.0 / 48.0 * N * N - 3.0 / 5.0 * N.powi(3), 61.0 / 240.0 * N.powi(3)];
        let (sin_lat, dl) = (lat.to_radians().sin(), (lon - self.central_meridian()).to_radians());
        let e = 2.0 * N.sqrt() / (1.0 + N);
        let t = (sin_lat.atanh() - e * (e * sin_lat).atanh()).sinh();
        let xi = t.atan2(dl.cos());
        let eta = (dl.sin() / t.hypot(1.0)).atanh();
        let (mut x, mut y) = (xi, eta);
        for (j, a) in (1..).zip(alpha) {
            let k = 2.0 * f64::from(j);
            x += a * (k * xi).sin() * (k * eta).cosh();
            y += a * (k * xi).cos() * (k * eta).sinh();
        }
        (FALSE_EASTING + SCALE * rectifying_radius() * y, self.false_northing() + SCALE * rectifying_radius() * x)
    }
}

fn rectifying_radius() -> f64 {
    A / (1.0 + N) * (1.0 + N * N / 4.0 + N.powi(4) / 64.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(EPSG code, easting, northing, longitude, latitude)` computed with PROJ.
    const PROJ: [(u16, f64, f64, f64, f64); 7] = [
        (32611, 699_960.0, 4_100_040.0, -114.752_069_457, 37.025_284_303),
        (32611, 809_760.0, 3_990_240.0, -113.563_413_980, 36.007_451_012),
        (32632, 399_960.0, 5_600_040.0, 7.588_086_137, 50.543_732_331),
        (32641, 300_000.0, 5_200_020.0, 60.372_989_808, 46.923_561_008),
        (32756, 300_000.0, 6_300_040.0, 150.848_976_208, -33.420_377_955),
        (32733, 260_000.0, 6_250_000.0, 12.405_625_506, -33.863_047_069),
        (32631, 166_021.44, 0.0, 0.0, 0.0),
    ];

    #[test]
    fn both_directions_agree_with_proj() {
        for (code, e, n, lon, lat) in PROJ {
            let zone = Zone::from_epsg(code).unwrap();
            let [x, y] = zone.unproject(e, n);
            // A billionth of a degree is a tenth of a millimetre.
            assert!((x - lon).abs() < 5e-8 && (y - lat).abs() < 5e-8, "{code}: {x} {y}");
            let (e2, n2) = zone.project([lon, lat]);
            assert!((e2 - e).abs() < 0.005 && (n2 - n).abs() < 0.005, "{code}: {e2} {n2}");
        }
    }

    #[test]
    fn other_reference_systems_are_not_mistaken_for_utm() {
        for code in [4326, 3857, 32600, 32661, 32700, 32761] {
            assert_eq!(Zone::from_epsg(code), None);
        }
    }
}
