//! Imitates the providers' web services in their own formats. Everything is invented, repeatable for
//! a given start time, and named so that nobody can mistake it for a real event.

use atlas_core::domain::*;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, TimeZone};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A repeatable sequence of numbers between 0 and 1 (SplitMix64).
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn around(&mut self, centre: f64, spread: f64) -> f64 {
        centre + (self.roll() + self.roll() + self.roll() - 1.5) * spread
    }
}

/// What a test has asked a provider to do instead of answering properly.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    Down,
    Malformed,
}

#[derive(Clone)]
pub struct Provider {
    start: Timestamp,
    clock: Arc<dyn atlas_core::Clock>,
    faults: Arc<Mutex<HashMap<String, Fault>>>,
}

type Reply = Result<Response, StatusCode>;

impl Provider {
    pub fn new(clock: Arc<dyn atlas_core::Clock>) -> Self {
        Provider { start: clock.now(), clock, faults: Arc::default() }
    }

    pub fn router(self) -> Router {
        Router::new()
            .route("/usgs/{feed}", get(quakes))
            .route("/pegel/stations.json", get(stations))
            .route("/pegel/stations/{name}/W/measurements.json", get(levels))
            .route("/pegel/stations/{name}/WV/measurements.json", get(level_forecast))
            .route("/pegel/stations/{name}/14TWVH/measurements.json", get(level_outlook))
            .route("/pegel/stations/{name}", get(station))
            .route("/avinor", get(flights))
            .route("/dwd/uvi.json", get(uv))
            .route("/catalog/api/3/action/package_search", get(catalog))
            .route("/catalog/works.csv", get(works))
            .route("/opensky/api/states/all", get(world_aircraft))
            .route("/adsb/v2/point/{lat}/{lon}/{radius}", get(near_aircraft))
            .route("/camera/{name}", get(camera))
            .route("/streets/{z}/{x}/{y}", get(|| async { include_bytes!("tile.pbf").as_slice() }))
            // A test breaks a provider with `/fault/usgs/down` or `/malformed` and repairs it with `/none`.
            .route("/fault/{provider}/{fault}", post(set_fault))
            .with_state(self)
    }

    fn answer(&self, provider: &str, body: impl IntoResponse) -> Reply {
        match self.faults.lock().expect("faults").get(provider) {
            Some(Fault::Down) => Err(StatusCode::SERVICE_UNAVAILABLE),
            Some(Fault::Malformed) => Ok("<html>maintenance</html>".into_response()),
            None => Ok(body.into_response()),
        }
    }
}

/// An open-data catalogue with one dataset that can be used and one that cannot.
async fn catalog(Query(q): Query<HashMap<String, String>>, headers: axum::http::HeaderMap) -> Json<Value> {
    let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
    let all = [
        json!({"id": "works", "title": "Road works", "notes": "Current works in the invented city of Lab", "license_title": "CC BY 4.0",
            "license_url": "https://creativecommons.org/licenses/by/4.0/", "organization": {"title": "City of Lab"},
            "resources": [{"name": "Works", "format": "CSV", "url": format!("http://{host}/catalog/works.csv")},
                {"name": "Plan", "format": "PDF", "url": "https://data.example.org/plan.pdf"}]}),
        json!({"id": "old-plans", "title": "Old road plans", "resources": [{"name": "Plan", "format": "PDF", "url": "https://data.example.org/old.pdf"}]}),
    ];
    let words = q.get("q").map(|w| w.to_lowercase()).unwrap_or_default();
    let found: Vec<_> = all.into_iter().filter(|d| d.to_string().to_lowercase().contains(&words)).collect();
    Json(json!({"success": true, "result": {"count": found.len(), "results": found}}))
}

/// Where the invented aircraft number `i` is now: they fly around the Earth at one speed.
fn flight(p: &Provider, i: usize) -> (f64, f64, f64) {
    if i == 0 {
        return (7.1, 50.9, 0.0); // A helicopter that stands in the air near Kaub, where the exact report is looked at.
    }
    let mut dice = Dice(1000 + i as u64);
    let hours = (p.clock.now() - p.start).num_seconds() as f64 / 3600.0;
    let (lon, lat, east) = (dice.roll() * 360.0, -40.0 + dice.roll() * 105.0, dice.roll() > 0.5);
    let moved = if east { hours * 9.0 } else { hours * -9.0 };
    ((lon + moved).rem_euclid(360.0) - 180.0, lat, if east { 90.0 } else { 270.0 })
}

async fn world_aircraft(State(p): State<Provider>) -> Reply {
    let now = p.clock.now().timestamp();
    let states: Vec<Value> = (0..1500)
        .map(|i| {
            let (lon, lat, heading) = flight(&p, i);
            json!([
                format!("{i:06x}"),
                "LAB12  ",
                "Lab",
                now,
                now,
                lon,
                lat,
                10_000.0,
                false,
                240.0,
                heading,
                0.0,
                null,
                10_300.0,
                null,
                false,
                0,
                4
            ])
        })
        .collect();
    p.answer("opensky", Json(json!({"time": now, "states": states})))
}

/// A few airliners around the place asked about, one light aircraft and one that must not be shown.
async fn near_aircraft(State(p): State<Provider>, Path((lat, lon, _)): Path<(f64, f64, u32)>) -> Reply {
    let mut all: Vec<Value> = (0..12)
        .map(|i| {
            let (x, y) = (lon - 0.9 + 0.16 * i as f64, lat - 0.5 + 0.09 * i as f64);
            json!({"hex": format!("ab{i:04x}"), "flight": format!("LAB{}  ", 100 + i), "r": "LN-LAB", "t": "A320", "alt_baro": 31_000 - 2_000 * i, "gs": 420.0,
                "track": 60.0, "baro_rate": 0, "category": "A3", "lat": y, "lon": x, "seen_pos": 1.0})
        })
        .collect();
    all.push(json!({"hex": "abff01", "flight": "LNPRIV  ", "r": "LN-PRIV", "t": "C172", "alt_baro": 2_000, "gs": 90.0, "track": 200.0, "category": "A1", "lat": lat + 0.3, "lon": lon - 0.3, "seen_pos": 1.0}));
    all.push(json!({"hex": "abff02", "flight": "SECRET1 ", "dbFlags": 1, "t": "C17", "alt_baro": 9_000, "category": "A5", "lat": lat + 0.2, "lon": lon + 0.3, "seen_pos": 1.0}));
    p.answer("adsb", Json(json!({"ac": all, "now": p.clock.now().timestamp_millis(), "total": all.len()})))
}

async fn camera(State(p): State<Provider>, Path(name): Path<String>) -> Reply {
    let picture: &[u8] = if name.starts_with('1') { include_bytes!("camera-1.png") } else { include_bytes!("camera-2.png") };
    p.answer("camera", picture)
}

async fn works() -> &'static str {
    "id,name,lon,lat,reported_at,contact\nw1,Bridge closed,7.77,50.08,2026-12-20,office@example.org\nw2,One lane only,7.60,50.36,2026-12-21,office@example.org\n"
}

async fn set_fault(State(p): State<Provider>, Path((provider, fault)): Path<(String, String)>) -> StatusCode {
    let mut faults = p.faults.lock().expect("faults");
    match fault.as_str() {
        "down" => faults.insert(provider, Fault::Down),
        "malformed" => faults.insert(provider, Fault::Malformed),
        "none" => faults.remove(&provider),
        _ => return StatusCode::BAD_REQUEST,
    };
    StatusCode::NO_CONTENT
}

/// Longitude, latitude and spread of zones where the Earth really shakes, with usual depths.
const ZONES: &[(&str, f64, f64, f64, f64)] = &[
    ("Zone Honshu", 142.0, 38.0, 4.0, 40.0),
    ("Zone Kuril", 150.0, 46.0, 3.0, 60.0),
    ("Zone Aleutian", -170.0, 52.5, 6.0, 40.0),
    ("Zone Alaska", -150.0, 61.0, 4.0, 45.0),
    ("Zone California", -119.0, 36.0, 3.0, 9.0),
    ("Zone Mexico", -98.0, 16.5, 4.0, 30.0),
    ("Zone Chile", -71.5, -31.0, 5.0, 50.0),
    ("Zone Peru", -76.0, -12.0, 4.0, 60.0),
    ("Zone Tonga", -174.5, -19.0, 4.0, 220.0),
    ("Zone Vanuatu", 167.5, -16.0, 3.0, 90.0),
    ("Zone Papua", 149.0, -5.5, 4.0, 60.0),
    ("Zone Banda", 128.0, -6.5, 4.0, 150.0),
    ("Zone Sumatra", 97.0, 1.5, 4.0, 35.0),
    ("Zone Philippines", 126.0, 8.0, 3.0, 60.0),
    ("Zone Taiwan", 122.0, 23.8, 1.5, 20.0),
    ("Zone Hindu Kush", 70.8, 36.5, 1.5, 190.0),
    ("Zone Anatolia", 38.0, 38.0, 3.0, 9.0),
    ("Zone Hellas", 22.5, 37.5, 2.0, 15.0),
    ("Zone Italy", 13.2, 42.7, 1.5, 9.0),
    ("Zone Iceland", -19.5, 64.5, 1.5, 6.0),
    ("Zone Atlantic ridge", -32.0, 2.0, 9.0, 10.0),
    ("Zone New Zealand", 176.5, -39.5, 2.5, 60.0),
];

async fn quakes(State(p): State<Provider>, Path(_): Path<String>) -> Reply {
    let mut dice = Dice(7);
    let now = p.clock.now();
    let mut features: Vec<Value> = (0..900)
        .map(|i| {
            let (zone, lon, lat, spread, depth) = ZONES[(dice.roll() * ZONES.len() as f64) as usize];
            // Ten times fewer events for every whole magnitude.
            let magnitude = (2.5 - dice.roll().max(1e-4).log10()).min(7.4);
            let at = p.start - Duration::seconds((dice.roll() * 30.0 * 86_400.0) as i64);
            let (x, y) = (dice.around(lon, spread * 2.0), dice.around(lat, spread * 1.6));
            quake(
                &format!("sim{i:04}"),
                zone,
                magnitude,
                [(x + 540.0).rem_euclid(360.0) - 180.0, y, (depth * (0.3 + dice.roll())).round()],
                at,
                at,
            )
        })
        .collect();
    // Two events for the comparison of depths, and one that is corrected later.
    features.push(quake("simA", "Zone Example A", 5.6, [142.4, 38.3, 35.0], p.start - Duration::hours(5), p.start));
    features.push(quake("simB", "Zone Example B", 5.9, [-71.2, -30.4, 112.0], p.start - Duration::hours(9), p.start));
    let corrected = now - p.start > Duration::minutes(2);
    let (magnitude, updated) = if corrected { (4.7, p.start + Duration::minutes(2)) } else { (4.4, p.start) };
    features.push(quake("simC", "Zone Example C", magnitude, [22.1, 37.2, 12.0], p.start - Duration::minutes(50), updated));
    features.retain(|f| f["properties"]["time"].as_i64() <= Some(now.timestamp_millis()));
    p.answer("usgs", Json(json!({"type": "FeatureCollection", "metadata": {"generated": now.timestamp_millis(), "status": 200, "count": features.len()}, "features": features})))
}

fn quake(id: &str, zone: &str, magnitude: f64, position: [f64; 3], at: Timestamp, updated: Timestamp) -> Value {
    let magnitude = (magnitude * 10.0).round() / 10.0;
    json!({"type": "Feature", "id": id, "geometry": {"type": "Point", "coordinates": position}, "properties": {
        "mag": magnitude, "place": zone, "time": at.timestamp_millis(), "updated": updated.timestamp_millis(),
        "url": format!("https://example.org/simulated/{id}"), "status": "automatic", "tsunami": 0, "sig": (magnitude * magnitude * 15.0) as i64, "net": "sim", "nst": 40,
        "gap": 60.0, "rms": 0.6, "magType": "mb", "type": "earthquake", "title": format!("M {magnitude:.1} - {zone}")}})
}

/// Name, river, kilometre, longitude, latitude and usual level in centimetres.
const GAUGES: &[(&str, &str, f64, f64, f64, f64)] = &[
    ("KAUB", "RHEIN", 546.3, 7.765, 50.085, 210.0),
    ("KÖLN", "RHEIN", 688.0, 6.963, 50.937, 310.0),
    ("MAXAU", "RHEIN", 362.3, 8.306, 49.039, 480.0),
    ("EMMERICH", "RHEIN", 851.9, 6.246, 51.829, 260.0),
    ("DRESDEN", "ELBE", 55.6, 13.738, 51.054, 150.0),
    ("SPEYER", "RHEIN", 400.6, 8.449, 49.324, 370.0),
    ("MAINZ", "RHEIN", 498.3, 8.276, 50.004, 290.0),
    ("BINGEN", "RHEIN", 528.4, 7.9, 49.97, 190.0),
    ("KOBLENZ", "RHEIN", 591.5, 7.605, 50.359, 220.0),
    ("DÜSSELDORF", "RHEIN", 744.2, 6.77, 51.226, 270.0),
    ("WORMS", "RHEIN", 443.4, 8.376, 49.641, 170.0),
    ("TRIER UP", "MOSEL", 195.3, 6.627, 49.732, 270.0),
    ("COCHEM", "MOSEL", 51.6, 7.168, 50.143, 230.0),
    ("WÜRZBURG", "MAIN", 251.9, 9.926, 49.796, 160.0),
    ("FRANKFURT OSTHAFEN", "MAIN", 37.6, 8.722, 50.107, 180.0),
    ("PLOCHINGEN", "NECKAR", 201.0, 9.42, 48.707, 150.0),
    ("HEIDELBERG UP", "NECKAR", 26.1, 8.716, 49.414, 230.0),
    ("MAGDEBURG-STROMBRÜCKE", "ELBE", 326.6, 11.644, 52.13, 140.0),
    ("WITTENBERGE", "ELBE", 453.9, 11.757, 52.986, 220.0),
    ("TORGAU", "ELBE", 154.2, 13.01, 51.557, 130.0),
    ("SCHÖNA", "ELBE", 2.1, 14.235, 50.877, 170.0),
    ("BREMEN GROSSE WESERBRÜCKE", "WESER", 366.7, 8.803, 53.074, 520.0),
    ("HANN.MÜNDEN", "WESER", 0.7, 9.65, 51.42, 200.0),
    ("PASSAU DONAU", "DONAU", 2226.7, 13.45, 48.577, 480.0),
    ("REGENSBURG EISERNE BRÜCKE", "DONAU", 2379.3, 12.104, 49.021, 320.0),
    ("FRANKFURT1 (ODER)", "ODER", 584.0, 14.556, 52.344, 190.0),
];

/// A slow flood wave, the daily rhythm of power plants and a little unrest.
fn level(gauge: usize, at: Timestamp) -> f64 {
    let hours = at.timestamp() as f64 / 3600.0;
    let phase = gauge as f64 * 1.7;
    let unrest = Dice(at.timestamp() as u64 ^ (gauge as u64) << 40).roll() - 0.5;
    (GAUGES[gauge].5
        + 45.0 * (hours / 260.0 + phase).sin()
        + 14.0 * (hours / 71.0 + phase).sin()
        + 2.5 * (hours / 24.0 * std::f64::consts::TAU).sin()
        + unrest * 2.0)
        .round()
}

fn quarter(at: Timestamp) -> Timestamp {
    Utc.timestamp_opt(at.timestamp() / 900 * 900, 0).unwrap()
}

fn station_json(i: usize, now: Timestamp, with_forecast: bool) -> Value {
    let (name, river, km, lon, lat, _) = GAUGES[i];
    let mut series = vec![json!({"shortname": "W", "longname": "WASSERSTAND ROHDATEN", "unit": "cm", "equidistance": 15,
        "currentMeasurement": {"timestamp": quarter(now).to_rfc3339(), "value": level(i, quarter(now)), "stateMnwMhw": "normal", "stateNswHsw": "normal"}})];
    if with_forecast {
        series.push(json!({"shortname": "WV", "longname": "WASSERSTANDVORHERSAGE", "unit": "cm", "equidistance": 120}));
    }
    json!({"uuid": format!("00000000-0000-4000-8000-{i:012}"), "number": format!("{i:08}"), "shortname": name, "longname": name, "km": km,
        "agency": "SIMULATED", "longitude": lon, "latitude": lat, "water": {"shortname": river, "longname": river}, "timeseries": series})
}

fn gauge(name: &str) -> Result<usize, StatusCode> {
    GAUGES.iter().position(|g| g.0 == name.trim_end_matches(".json")).ok_or(StatusCode::NOT_FOUND)
}

async fn stations(State(p): State<Provider>) -> Reply {
    let now = p.clock.now();
    p.answer("pegel", Json((0..GAUGES.len()).map(|i| station_json(i, now, false)).collect::<Vec<_>>()))
}

async fn station(State(p): State<Provider>, Path(name): Path<String>) -> Reply {
    p.answer("pegel", Json(station_json(gauge(&name)?, p.clock.now(), true)))
}

async fn levels(State(p): State<Provider>, Path(name): Path<String>) -> Reply {
    let (i, end) = (gauge(&name)?, quarter(p.clock.now()));
    let row = |n: i64| {
        let at = end - Duration::minutes(15 * n);
        json!({"timestamp": at.to_rfc3339(), "value": level(i, at)})
    };
    p.answer("pegel", Json((0..31 * 96).rev().map(row).collect::<Vec<_>>()))
}

async fn level_forecast(State(p): State<Provider>, Path(name): Path<String>) -> Reply {
    let i = gauge(&name)?;
    if i > 1 {
        return Err(StatusCode::NOT_FOUND);
    }
    let day = p.clock.now().timestamp() / 86_400;
    let issued = Utc.timestamp_opt(day * 86_400 + 5 * 3600, 0).unwrap();
    let row = |n: i64| {
        let at = issued + Duration::hours(2 * n);
        // The official forecast is good, not perfect: its error grows with the distance.
        let value = level(i, at) + n as f64 * 0.12;
        json!({"initialized": issued.to_rfc3339(), "timestamp": at.to_rfc3339(), "value": value.round(), "type": if n < 24 { "forecast" } else { "estimate" }})
    };
    p.answer("pegel", Json((1..48).map(row).collect::<Vec<_>>()))
}

async fn level_outlook(State(p): State<Provider>, Path(name): Path<String>) -> Reply {
    let i = gauge(&name)?;
    if i > 1 {
        return Err(StatusCode::NOT_FOUND);
    }
    let issued = Utc.timestamp_opt(p.clock.now().timestamp() / 86_400 * 86_400, 0).unwrap();
    let row = |n: i64| {
        let at = issued + Duration::days(n);
        let (value, spread) = ((level(i, at) + n as f64).round(), (2.0 + 6.0 * n as f64).round());
        json!({"initialized": issued.to_rfc3339(), "timestamp": at.to_rfc3339(), "value": value, "percentile10": value - spread, "percentile90": value + 1.4 * spread, "type": "forecast"})
    };
    p.answer("pegel", Json((0..14).map(row).collect::<Vec<_>>()))
}

async fn flights(State(p): State<Provider>, Query(_): Query<HashMap<String, String>>) -> Reply {
    let mut dice = Dice(11);
    let now = p.clock.now();
    let airports = ["BGO", "TRD", "SVG", "TOS", "CPH", "ARN", "AMS", "FRA", "LHR", "HEL"];
    let mut rows = String::new();
    for n in 0..160 {
        let at = p.start - Duration::hours(5) + Duration::minutes(n * 9);
        let arrival = dice.roll() < 0.5;
        let delay = if dice.roll() < 0.2 { (dice.roll() * 70.0) as i64 } else { 0 };
        let (code, time) = if n % 37 == 5 {
            ("C", String::new())
        } else if at + Duration::minutes(delay) < now {
            (if arrival { "A" } else { "D" }, format!(" time=\"{}\"", (at + Duration::minutes(delay)).format("%Y-%m-%dT%H:%M:%SZ")))
        } else if delay > 0 {
            ("E", format!(" time=\"{}\"", (at + Duration::minutes(delay)).format("%Y-%m-%dT%H:%M:%SZ")))
        } else {
            ("", String::new())
        };
        let status = if code.is_empty() { String::new() } else { format!("<status code=\"{code}\"{time}/>") };
        rows += &format!(
            "<flight uniqueID=\"{n}\"><airline>ZZ</airline><flight_id>ZZ{}</flight_id><dom_int>D</dom_int><schedule_time>{}</schedule_time><arr_dep>{}</arr_dep><airport>{}</airport>{status}</flight>\n",
            100 + n,
            at.format("%Y-%m-%dT%H:%M:%SZ"),
            if arrival { "A" } else { "D" },
            airports[(dice.roll() * airports.len() as f64) as usize]
        );
    }
    p.answer(
        "avinor",
        format!("<?xml version=\"1.0\" encoding=\"iso-8859-1\"?>\n<airport name=\"OSL\"><flights lastUpdate=\"{}\">\n{rows}</flights></airport>", now.format("%Y-%m-%dT%H:%M:%SZ")),
    )
}

async fn uv(State(p): State<Provider>) -> Reply {
    let mut file: Value =
        serde_json::from_str(include_str!("../../../connectors/dwd-uvi/tests/fixtures/uvi-2026-11-17.json")).expect("recorded file");
    file["last_update"] = json!(p.clock.now().format("%Y-%m-%dT07:30:00").to_string());
    file["forecast_day"] = json!(p.clock.now().format("%Y-%m-%dT00:00:00").to_string());
    p.answer("dwd", Json(file))
}
