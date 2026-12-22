use atlas_connector::domain::*;
use atlas_connector::{Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_generic::*;
use serde_json::{Value, json};
use wiremock::matchers::{header, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn now() -> Timestamp {
    "2026-12-22T12:00:00Z".parse().unwrap()
}

fn weather(patch: Value) -> Manifest {
    let mut m = json!({
        "id": "weather-a", "name": "Weather A", "provider": "A", "license": {"name": "CC0", "attribution": "A"}, "format": "json",
        "request": {"url": "https://a.example/now.json", "interval_secs": 600},
        "mapping": {"items": "/stations", "key": "/id", "title": "/name", "longitude": "/lon", "latitude": "/lat", "time": {"from": "/t"},
                    "value": {"from": "/temp_c", "unit": "°C"}, "series": {"metric": "temperature"}},
        "kind": "weather", "layer": {"title": "A", "style": {"color": "#88aacc", "shape": "circle"}}
    });
    fn merge(a: &mut Value, b: Value) {
        match (a, b) {
            (Value::Object(a), Value::Object(b)) => b.into_iter().for_each(|(k, v)| merge(a.entry(k).or_insert(Value::Null), v)),
            (a, b) => *a = b,
        }
    }
    merge(&mut m, patch);
    serde_json::from_value(m).unwrap()
}

fn load(name: &str) -> (Manifest, Vec<u8>) {
    let dir = format!("{}/../../data/examples", env!("CARGO_MANIFEST_DIR"));
    let data = if name == "places" { "geojson" } else { "json" };
    (
        serde_json::from_slice(&std::fs::read(format!("{dir}/{name}.manifest.json")).unwrap()).unwrap(),
        std::fs::read(format!("{dir}/{name}.{data}")).unwrap(),
    )
}

#[test]
fn a_municipality_shares_totals_and_nothing_else() {
    let (m, body) = load("road-closures");
    m.validate().unwrap();
    let b = parse(&m, &body, now()).unwrap();
    // "West" has a single closure and is therefore left out.
    assert_eq!(b.records.iter().map(|r| (r.source_key.as_str(), r.value.unwrap())).collect::<Vec<_>>(), [("North", 4.0), ("South", 3.0)]);
    let stored = serde_json::to_string(&b.records).unwrap();
    for secret in ["contractor", "000-000", "Example Street", "N-1"] {
        assert!(!stored.contains(secret), "{secret} must be discarded");
    }
    let d = m.descriptor();
    assert!(d.simulated && d.policy.permits(Audience::PublicWeb).is_err() && d.policy.permits(Audience::ExternalAi).is_err());
}

#[test]
fn sources_with_different_formats_and_units_become_comparable() {
    let a = weather(json!({}));
    let b = weather(
        json!({"id": "weather-b", "mapping": {"items": "", "key": "/station", "title": "/station", "longitude": "/pos/0", "latitude": "/pos/1",
        "time": {"from": "/when", "format": "unix"}, "value": {"from": "/tempF", "unit": "°C", "scale": 0.555_555_555_555_555_6, "offset": -17.777_777_777_777_78}}}),
    );
    let c: Manifest = weather(
        json!({"id": "weather-c", "format": "csv", "mapping": {"items": null, "key": "/Kennung", "title": "/Ort", "longitude": "/Länge", "latitude": "/Breite",
        "time": {"from": "/Zeit", "format": {"pattern": "%d.%m.%Y %H:%M"}, "timezone": "Europe/Berlin"}, "value": {"from": "/Temperatur", "unit": "°C"}}}),
    );
    let ra = parse(&a, br#"{"stations":[{"id":"1","name":"Kaub","lon":7.76,"lat":50.09,"t":"2026-12-22T11:00:00Z","temp_c":5.0}]}"#, now())
        .unwrap();
    let rb = parse(&b, br#"[{"station":"Kaub","pos":[7.76,50.09],"when":1797937200,"tempF":41}]"#, now()).unwrap();
    let rc =
        parse(&c, "\u{feff}Kennung;Ort;Länge;Breite;Zeit;Temperatur\n9;Kaub;7,76;50,09;22.12.2026 12:00;5,0\n".as_bytes(), now()).unwrap();
    for r in [&ra, &rb, &rc] {
        let x = &r.records[0];
        assert_eq!((x.value, x.unit.as_deref(), x.event_time), (Some(5.0), Some("°C"), "2026-12-22T11:00:00Z".parse().unwrap()));
        assert_eq!(x.geometry, Some(Geometry::Point([7.76, 50.09])));
        assert_eq!(r.series[0].series.metric, "temperature");
    }
}

#[test]
fn a_research_forecast_keeps_its_issue_time_model_and_uncertainty() {
    let m = weather(
        json!({"id": "research-run", "mapping": {"items": "/values", "key": {"const": "basin"}, "title": {"const": "Runoff, basin 7"}, "longitude": null, "latitude": null,
        "time": {"from": "/target"}, "value": {"from": "/median", "unit": "m³/s"}, "attributes": {"model_version": "/model"},
        "series": {"metric": "runoff", "place": {"const": "Basin 7"}, "issued": {"from": "/issued"}, "p10": {"from": "/low", "unit": "m³/s"}, "p90": {"from": "/high", "unit": "m³/s"}}}}),
    );
    m.validate().unwrap();
    let row = |t: &str, v: f64| json!({"target": t, "issued": "2026-12-22T00:00:00Z", "median": v, "low": v - 2.0, "high": v + 3.0, "model": "hydro 4.2"});
    let body = json!({"values": [row("2026-12-22T06:00:00Z", 10.0), row("2026-12-22T15:00:00Z", 11.0), row("2026-12-24T00:00:00Z", 14.0)]})
        .to_string();
    let b = parse(&m, body.as_bytes(), now()).unwrap();
    assert_eq!(b.records.len(), 1);
    assert_eq!((b.records[0].value, b.records[0].attributes["model_version"].as_str()), (Some(11.0), Some("hydro 4.2")));
    let s = &b.series[0];
    assert_eq!((s.series.kind, s.points.len()), (SeriesKind::OfficialForecast, 3));
    assert_eq!((s.points[2].p10, s.points[2].value, s.points[2].p90), (Some(12.0), 14.0, Some(17.0)));
    assert!(s.points.iter().all(|p| p.issued == Some("2026-12-22T00:00:00Z".parse().unwrap())));
}

#[test]
fn a_geojson_file_keeps_its_shapes_and_stays_private() {
    let (m, body) = load("places");
    m.validate().unwrap();
    let b = parse(&m, &body, now()).unwrap();
    assert_eq!(b.records.len(), 3);
    assert!(matches!(b.records.iter().find(|r| r.source_key == "north").unwrap().geometry, Some(Geometry::Polygon(_))));
    for a in [Audience::ApiClient, Audience::LocalAi, Audience::ExternalAi, Audience::Export, Audience::PublicWeb] {
        assert!(m.policy.permits(a).is_err(), "{a:?} must be asked for explicitly");
    }
}

#[test]
fn data_without_times_gets_the_stated_one() {
    let m: Manifest = serde_json::from_value(json!({
        "id": "city-parks", "name": "City parks", "provider": "Imported file",
        "license": {"name": "Own data", "attribution": "Own data"},
        "format": "csv", "kind": "custom",
        "mapping": {"key": "/name", "title": "/name", "longitude": "/lon", "latitude": "/lat", "time": {"from": {"const": "2026-12-22"}}},
        "layer": {"title": "City parks", "style": {"color": "#c9b458", "shape": "diamond"}}
    }))
    .unwrap();
    m.validate().unwrap();
    let batch = parse(&m, b"name;lat;lon\nPark A;50.1;8.6\nPark B;50.2;8.7\n", now()).unwrap();
    assert_eq!(batch.records.len(), 2);
    assert!(batch.records.iter().all(|r| r.event_time.to_rfc3339() == "2026-12-22T00:00:00+00:00"));
}

#[test]
fn faulty_entries_are_reported_and_faulty_documents_refused() {
    let m = weather(json!({}));
    let ok = json!({"id": 1, "name": "x", "lon": 1, "lat": 2, "t": "2026-12-22", "temp_c": 1});
    let with = |k: &str, v: Value| {
        let mut o = ok.clone();
        o[k] = v;
        o
    };
    let doc = json!({"stations": [ok, with("lat", json!(120)), with("t", json!("yesterday")), with("temp_c", json!("warm")), with("id", json!(null)), with("temp_c", json!(null))]});
    let b = parse(&m, doc.to_string().as_bytes(), now()).unwrap();
    assert_eq!(b.rejected.len(), 4, "{:?}", b.rejected);
    assert!(b.rejected[0].contains("swapped"));
    for bad in ["", "{}", "<html>", r#"{"stations": 5}"#, r#"{"stations":[{"unrelated":1}]}"#] {
        assert!(matches!(parse(&m, bad.as_bytes(), now()), Err(ConnectorError::Schema(_))), "{bad}");
    }
    assert!(parse(&m, br#"{"stations":[]}"#, now()).unwrap().records.is_empty(), "an empty list is a valid answer");
}

#[test]
fn unsafe_or_inconsistent_manifests_are_refused() {
    for (why, patch) in [
        ("plain http", json!({"request": {"url": "http://a.example/x"}})),
        ("cloud credentials", json!({"request": {"url": "https://169.254.169.254/latest"}})),
        ("cloud credentials in disguise", json!({"request": {"url": "https://[::ffff:169.254.169.254]/latest"}})),
        ("password in address", json!({"request": {"url": "https://u:p@a.example/x"}})),
        ("local file", json!({"request": {"url": "file:///etc/passwd"}})),
        ("too fast", json!({"request": {"interval_secs": 1}})),
        ("faster than permitted", json!({"request": {"interval_secs": 60, "min_interval_secs": 300}})),
        ("id", json!({"id": "../up"})),
        ("pointer", json!({"mapping": {"key": "id"}})),
        ("zone", json!({"mapping": {"time": {"from": "/t", "timezone": "Mars/Base"}}})),
        ("half a position", json!({"mapping": {"longitude": null}})),
        ("no attribution", json!({"license": {"attribution": " "}})),
        ("no licence", json!({"license": {"name": ""}})),
    ] {
        assert!(weather(patch).validate_new().is_err(), "{why} must be refused");
    }
    let unknown = serde_json::from_value::<Manifest>(json!({"id": "x", "script": "rm -rf"}));
    assert!(unknown.is_err());
}

#[test]
fn any_change_needs_a_new_approval() {
    let a = weather(json!({}));
    assert_eq!(a.digest(), weather(json!({})).digest());
    assert_ne!(a.digest(), weather(json!({"request": {"url": "https://a.example/other.json"}})).digest());
    assert_ne!(a.digest(), weather(json!({"policy": {"classification": "public", "retention_days": null, "redistribute": true, "ai_local": true, "ai_external": true, "export": true, "public_web": true}})).digest());
}

#[tokio::test]
async fn it_fetches_with_its_credential_and_only_from_its_own_host() {
    let server = MockServer::start().await;
    let body = r#"{"stations":[{"id":"1","name":"Kaub","lon":7.76,"lat":50.09,"t":"2026-12-22T11:00:00Z","temp_c":5.0}]}"#;
    Mock::given(path("/now.json"))
        .and(header("x-api-key", "s3cret"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .expect(1)
        .mount(&server)
        .await;
    let c = GenericConnector::new(weather(json!({"request": {"url": format!("{}/now.json", server.uri()), "auth": {"type": "api_key", "header": "x-api-key", "secret": "weather-a"}}}))).unwrap();
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default())
        .unwrap()
        .with_header("x-api-key", "s3cret")
        .unwrap();
    let ctx = FetchContext { http, now: now() };
    let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!() };
    assert_eq!(b.records.len(), 1);
    assert!(!serde_json::to_string(c.descriptor()).unwrap().contains("s3cret"));
}

#[test]
fn the_outline_shows_structure_but_no_contents() {
    let o = outline(Format::Json, br#"{"a":[{"name":"secret","n":5}]}"#).unwrap();
    assert_eq!(serde_json::to_value(&o).unwrap(), json!({"/a": "list of 1", "/a/0/name": "text", "/a/0/n": "number"}));
    assert_eq!(outline(Format::Csv, b"id;value\n1;2").unwrap().keys().collect::<Vec<_>>(), ["/id", "/value"]);
}

#[test]
fn a_number_that_can_be_read_in_two_ways_is_refused() {
    let read = |text: &str, decimal: Value| {
        let mut m: Value = json!({"id": "numbers", "name": "N", "provider": "P", "license": {"name": "own", "attribution": "P"}, "format": "json", "kind": "x",
            "mapping": {"key": {"const": "1"}, "title": {"const": "t"}, "time": {"from": {"const": "2026-01-01"}}, "value": {"from": "/v", "unit": "m"}},
            "layer": {"title": "N", "style": {"color": "#ffffff", "shape": "circle"}}});
        m["decimal"] = decimal;
        let m: Manifest = serde_json::from_value(m).unwrap();
        let parsed = parse(&m, json!([{"v": text}]).to_string().as_bytes(), Utc::now());
        parsed.ok().and_then(|b| b.records[0].value)
    };
    assert_eq!(
        [read("12,5", Value::Null), read("0,125", Value::Null), read("1234.5", Value::Null)],
        [Some(12.5), Some(0.125), Some(1234.5)]
    );
    assert_eq!([read("1,234", Value::Null), read("1,234.5", Value::Null)], [None, None]);
    assert_eq!([read("1,234", json!("point")), read("1,234.5", json!("point"))], [Some(1234.0), Some(1234.5)]);
    assert_eq!([read("1,234", json!("comma")), read("1.234,5", json!("comma"))], [Some(1.234), Some(1234.5)]);
}

/// Five features of the real answer of NASA EONET, see `fixtures/README.md`: a source that was
/// connected with nothing but a description.
#[test]
fn the_real_natural_events_of_nasa_are_read() {
    let manifest = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/examples/nasa-eonet.manifest.json")).unwrap();
    let m: Manifest = serde_json::from_slice(&manifest).unwrap();
    m.validate().unwrap();
    let b = parse(&m, include_bytes!("fixtures/eonet.json"), "2026-12-22T12:00:00Z".parse().unwrap()).unwrap();
    // An iceberg is listed once for each position; the map shows the latest one.
    let iceberg = b.records.iter().find(|r| r.title.starts_with("Iceberg")).unwrap();
    assert_eq!(b.records.iter().filter(|r| r.id == iceberg.id).count(), 1);
    assert_eq!(
        (iceberg.attributes["category"].as_str(), iceberg.attributes["reported_by"].as_str()),
        (Some("Sea and Lake Ice"), Some("NATICE"))
    );
    // Its track has no time and cannot be shown, but it keeps the iceberg listed.
    assert_eq!((b.rejected.len(), b.unread_keys.len(), b.complete), (1, 1, true));
}

/// People copy the example of the guide, so it has to be right.
#[test]
fn the_manifest_in_the_guide_works() {
    let guide = include_str!("../../../docs/CONNECTORS.md");
    let json = guide.split("```json\n").nth(1).unwrap().split("```").next().unwrap();
    let m: Manifest = serde_json::from_str(json).unwrap();
    m.validate().unwrap();
    let body = json!({"stations": [{"id": "a", "name": "Hill", "lon": 8.0, "lat": 50.0, "observed_at": "2026-12-22T10:00:00Z", "temperature_f": 50.0}]});
    let b = parse(&m, body.to_string().as_bytes(), Utc::now()).unwrap();
    assert_eq!(b.records[0].value.map(f64::round), Some(10.0));
}

/// Approvals are stored as digests. If this one changes, every source approved with an earlier
/// version stops until somebody reviews it again, so new fields must be left out when unset.
#[test]
fn an_update_of_the_program_does_not_end_approvals() {
    let m: Manifest = serde_json::from_value(json!({
        "id": "stations", "name": "Stations", "provider": "P", "license": {"name": "CC0", "attribution": "P"}, "format": "json",
        "request": {"url": "https://a.example/x", "interval_secs": 900}, "mapping": {"key": "/id", "title": "/name", "time": {"from": "/t"}},
        "kind": "weather", "layer": {"title": "S", "style": {"color": "#8fb8de", "shape": "circle"}}
    }))
    .unwrap();
    assert_eq!(m.digest(), "dba56167fafa3b8dad119c67bed847973aa7d19ca1378dbdc2c68fba8fa1b33e");
}
