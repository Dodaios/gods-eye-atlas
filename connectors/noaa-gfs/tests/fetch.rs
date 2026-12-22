//! The choice of model run and steps, against a small imitation of the bucket.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_noaa_gfs::{HOURS_AHEAD, NoaaGfs};
use chrono::{Datelike, TimeZone, Timelike};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn at(h: u32) -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 22, h, 0, 0).unwrap()
}

/// A global field with the same value everywhere, which GRIB2 stores without any data.
fn constant_field(code: [u8; 3], surface: u8, height: u32, run: Timestamp, step: i64, value: f32) -> Vec<u8> {
    let section = |number: u8, body: &[&[u8]]| {
        let body = body.concat();
        [&(body.len() as u32 + 5).to_be_bytes()[..], &[number], &body].concat()
    };
    let points = 360u32 * 181;
    let south = 90_000_000u32 | 1 << 31;
    let grid = [360u32, 181, 0, u32::MAX, 90_000_000, 0].map(u32::to_be_bytes).concat();
    let body = [
        section(
            1,
            &[
                &[0, 7, 0, 0, 2, 1, 1],
                &(run.year() as u16).to_be_bytes(),
                &[run.month() as u8, run.day() as u8, run.hour() as u8, 0, 0, 0, 1],
            ],
        ),
        section(
            3,
            &[
                &[0],
                &points.to_be_bytes(),
                &[0, 0, 0, 0],
                &[6; 16],
                &grid,
                &[48],
                &south.to_be_bytes(),
                &359_000_000u32.to_be_bytes(),
                &1_000_000u32.to_be_bytes(),
                &1_000_000u32.to_be_bytes(),
                &[0],
            ],
        ),
        section(
            4,
            &[
                &[0, 0, 0, 0, code[1], code[2], 2, 0, 96, 0, 0, 0, 1],
                &(step as u32).to_be_bytes(),
                &[surface, 0],
                &height.to_be_bytes(),
                &[255, 0, 0, 0, 0, 0],
            ],
        ),
        section(5, &[&points.to_be_bytes(), &[0, 0], &value.to_be_bytes(), &[0, 0, 0, 0, 0, 0]]),
        section(6, &[&[255]]),
        section(7, &[]),
        b"7777".to_vec(),
    ]
    .concat();
    [&b"GRIB\0\0"[..], &[code[0], 2], &(body.len() as u64 + 16).to_be_bytes(), &body].concat()
}

/// Publishes one forecast step; `without` leaves a parameter out.
async fn publish(s: &MockServer, run: Timestamp, step: i64, without: &str) {
    let fields = [
        ("PRMSL", "mean sea level", [0, 3, 1], 101, 0, 101_325.0f32),
        ("TMP", "2 m above ground", [0, 0, 0], 103, 2, 280.0 + step as f32),
        ("UGRD", "10 m above ground", [0, 2, 2], 103, 10, -3.0),
        ("VGRD", "10 m above ground", [0, 2, 3], 103, 10, 4.0),
        ("PRATE", "surface", [0, 1, 7], 1, 0, 0.001),
    ];
    let (mut file, mut index) = (Vec::new(), String::new());
    let time = if step == 0 { "anl".into() } else { format!("{step} hour fcst") };
    for (i, (parameter, level, code, surface, height, value)) in fields.into_iter().filter(|f| f.0 != without).enumerate() {
        index += &format!("{}:{}:d={}:{parameter}:{level}:{time}:\n", i + 1, file.len(), run.format("%Y%m%d%H"));
        file.extend(constant_field(code, surface, height, run, step, value));
    }
    let name = format!("/gfs.{}/{h}/atmos/gfs.t{h}z.pgrb2.1p00.f{step:03}", run.format("%Y%m%d"), h = run.format("%H"));
    Mock::given(method("GET"))
        .and(path(format!("{name}.idx")))
        .respond_with(ResponseTemplate::new(200).set_body_string(index))
        .mount(s)
        .await;
    let serve = move |r: &Request| {
        let range = r.headers["range"].to_str().unwrap().strip_prefix("bytes=").unwrap().split_once('-').unwrap();
        let (a, b): (usize, usize) = (range.0.parse().unwrap(), range.1.parse().unwrap());
        ResponseTemplate::new(206).set_body_bytes(&file[a..=b.min(file.len() - 1)])
    };
    Mock::given(method("GET")).and(path(name)).respond_with(serve).mount(s).await;
}

async fn publish_run(s: &MockServer, run: Timestamp, steps: impl IntoIterator<Item = i64>) {
    for step in steps {
        publish(s, run, step, "").await;
    }
}

struct Setup {
    server: MockServer,
    connector: NoaaGfs,
    http: Fetcher,
}

impl Setup {
    async fn new() -> Self {
        let server = MockServer::start().await;
        let connector = NoaaGfs::with_base_url(&server.uri(), "127.0.0.1");
        let http = Fetcher::new(NetworkPolicy::new(false), connector.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
        Setup { server, connector, http }
    }

    async fn fetch(&self, now: Timestamp) -> Result<Option<Batch>, ConnectorError> {
        match self.connector.fetch(&FetchContext { http: self.http.clone(), now }).await? {
            FetchOutcome::Updated(b) => Ok(Some(b)),
            FetchOutcome::NotModified => Ok(None),
        }
    }
}

fn valid_hours(b: &Batch, metric: &str) -> Vec<i64> {
    b.grids.iter().filter(|g| g.metric == metric).map(|g| (g.valid_at - at(0)).num_hours()).collect()
}

#[tokio::test]
async fn an_incomplete_run_is_passed_over_for_the_previous_one() {
    let s = Setup::new().await;
    // At 10:00 the 06Z run has begun to appear, but its last step is still missing.
    publish_run(&s.server, at(6), [3, 9, 15]).await;
    publish_run(&s.server, at(0), HOURS_AHEAD.map(|h| 9 + h)).await;
    let b = s.fetch(at(10)).await.unwrap().unwrap();
    assert_eq!(b.data_timestamp, Some(at(0)));
    assert!(b.grids.iter().all(|g| g.issued == at(0)));
    assert_eq!(valid_hours(&b, "temperature_2m"), [9, 15, 21, 33]);
    assert_eq!(b.grids.len(), 6 * HOURS_AHEAD.len());
    assert_eq!(b.rejected, Vec::<String>::new());
}

#[tokio::test]
async fn units_are_converted_and_the_raster_closes_at_the_antimeridian() {
    let s = Setup::new().await;
    publish_run(&s.server, at(0), HOURS_AHEAD.map(|h| 9 + h)).await;
    let b = s.fetch(at(9)).await.unwrap().unwrap();
    let value = |metric: &str| {
        let g = b.grids.iter().find(|g| g.metric == metric).unwrap();
        assert_eq!((g.width, g.height, g.values.len(), g.bbox), (361, 181, 361 * 181, BBox::WORLD));
        (g.sample(179.9, 12.3).unwrap(), g.unit.clone())
    };
    for (metric, expected, unit) in [
        ("temperature_2m", 289.0 - 273.15, "°C"),
        ("wind_speed_10m", 5.0, "m/s"),
        ("wind_u_10m", -3.0, "m/s"),
        ("wind_v_10m", 4.0, "m/s"),
        ("pressure_msl", 1013.25, "hPa"),
        ("precipitation_rate", 3.6, "mm/h"),
    ] {
        let (v, u) = value(metric);
        assert!((v - expected).abs() < 1e-3 && u == unit, "{metric}: {v} {u}");
    }
}

#[tokio::test]
async fn delivered_steps_are_not_downloaded_again() {
    let s = Setup::new().await;
    publish_run(&s.server, at(0), [9, 12, 15, 18, 21, 24, 33, 36]).await;
    assert!(s.fetch(at(10)).await.unwrap().is_some());
    let before = s.http.usage().snapshot().requests;
    assert!(s.fetch(at(10)).await.unwrap().is_none());
    assert_eq!(s.http.usage().snapshot().requests - before, 1, "only the look for the 06Z run");

    // Three hours later the same run is still the newest, and new forecast times come into view.
    let b = s.fetch(at(12)).await.unwrap().unwrap();
    assert_eq!(valid_hours(&b, "temperature_2m"), [12, 18, 24, 36]);
    // Another three hours on, two of the four times are already known.
    publish_run(&s.server, at(0), [27, 39]).await;
    let b = s.fetch(at(15)).await.unwrap().unwrap();
    assert_eq!(valid_hours(&b, "temperature_2m"), [27, 39]);
}

#[tokio::test]
async fn a_newer_run_replaces_all_steps() {
    let s = Setup::new().await;
    publish_run(&s.server, at(0), [9, 15, 21, 33]).await;
    s.fetch(at(10)).await.unwrap();
    publish_run(&s.server, at(6), [3, 9, 15, 27]).await;
    let b = s.fetch(at(10)).await.unwrap().unwrap();
    assert_eq!(b.data_timestamp, Some(at(6)));
    assert_eq!(valid_hours(&b, "pressure_msl"), [9, 15, 21, 33]);
}

#[tokio::test]
async fn an_older_run_never_replaces_a_newer_one() {
    let s = Setup::new().await;
    publish_run(&s.server, at(6), [3, 9, 15, 27]).await;
    publish_run(&s.server, at(0), [12, 18, 24, 36]).await;
    s.fetch(at(10)).await.unwrap();
    // The step for 12:00 + 24 h of the 06Z run has not appeared yet.
    assert!(s.fetch(at(12)).await.unwrap().is_none());
}

#[tokio::test]
async fn one_missing_field_is_reported_and_the_others_are_kept() {
    let s = Setup::new().await;
    for h in HOURS_AHEAD {
        publish(&s.server, at(0), 9 + h, "UGRD").await;
    }
    let b = s.fetch(at(9)).await.unwrap().unwrap();
    assert_eq!(b.grids.len(), 3 * HOURS_AHEAD.len());
    assert!(b.rejected[0].contains("UGRD"), "{:?}", b.rejected);
}

#[tokio::test]
async fn nothing_published_and_server_trouble_are_different_errors() {
    let s = Setup::new().await;
    assert!(s.fetch(at(9)).await.unwrap_err().to_string().contains("none of the last 5 model runs"));
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(403)).with_priority(1).mount(&s.server).await;
    assert!(matches!(s.fetch(at(9)).await, Err(ConnectorError::Http { status: 403, .. })));
}
