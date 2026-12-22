//! The excerpts are real, see `fixtures/README.md`. Damaged answers are made from them.

use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_cameras::*;
use serde_json::{Value, json};
use std::time::Duration as Wait;
use wiremock::matchers::{path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NYC: &[u8] = include_bytes!("fixtures/nyc.json");
const TFL: &[u8] = include_bytes!("fixtures/tfl.json");
const FINLAND: &[u8] = include_bytes!("fixtures/finland.json");
const D1: &[u8] = include_bytes!("fixtures/california-d1.json");
const D7: &[u8] = include_bytes!("fixtures/california-d7.json");
const SINGAPORE: &[u8] = include_bytes!("fixtures/singapore.json");

fn stated(r: &Record) -> String {
    r.published_at.expect("a time of the entry").to_rfc3339()
}

fn now() -> Timestamp {
    "2026-12-22T15:30:00Z".parse().unwrap()
}

fn get<'a>(b: &'a Batch, key: &str) -> &'a Record {
    b.records.iter().find(|r| r.source_key == key).unwrap_or_else(|| panic!("no {key}"))
}

fn attr<'a>(r: &'a Record, key: &str) -> Option<&'a str> {
    r.attributes.get(key).map(|v| v.as_str().unwrap())
}

/// The fixture after `change`.
fn changed(body: &[u8], change: impl Fn(&mut Value)) -> Vec<u8> {
    let mut v = serde_json::from_slice(body).unwrap();
    change(&mut v);
    v.to_string().into_bytes()
}

type Parse = fn(&[u8], Timestamp) -> Result<Batch, ConnectorError>;

fn all() -> [(Box<dyn Connector>, &'static [u8], Parse); 5] {
    [
        (Box::new(NycCameras::default()), NYC, NycCameras::parse),
        (Box::new(LondonCameras::default()), TFL, LondonCameras::parse),
        (Box::new(FinlandRoadCameras::default()), FINLAND, FinlandRoadCameras::parse),
        (Box::new(CaliforniaCameras::default()), D7, |b, t| CaliforniaCameras::parse(b, 7, t)),
        (Box::new(SingaporeCameras::default()), SINGAPORE, SingaporeCameras::parse),
    ]
}

#[test]
fn new_york() {
    let b = NycCameras::parse(NYC, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (4, 0, true));
    let r = get(&b, "00000000-0000-4000-8000-000000000001");
    assert_eq!((r.id.as_str(), r.title.as_str()), ("nyc-cameras:00000000-0000-4000-8000-000000000001", "Example Av @ 1 St"));
    assert_eq!(r.summary.as_deref(), Some("Manhattan"));
    assert_eq!(r.geometry, Some(Geometry::Point([-73.971111, 40.771111])));
    assert_eq!(attr(r, "picture_url"), Some("https://webcams.nyctmc.org/api/cameras/00000000-0000-4000-8000-000000000001/image"));
    // The list states no time, so the entry is as old as its retrieval.
    assert_eq!((r.event_time, r.published_at, r.value), (now(), None, None));
    let titles: Vec<_> = b.records.iter().map(|r| r.title.as_str()).collect();
    assert!(titles.contains(&"C9-EXP-09-EB at EXA Int-Ex9") && titles.contains(&"Example Tun Approach(Bet 1Ave & 2Ave) @ W3 ST"));
    assert!(!titles.iter().any(|t| t.contains("Closed")), "it is switched off");
}

#[test]
fn london() {
    let b = LondonCameras::parse(TFL, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (4, 0, true));
    let r = get(&b, "JamCams_00002.00865");
    assert_eq!((r.title.as_str(), attr(r, "road"), attr(r, "direction")), ("A406 Billet Upass E", Some("A406"), Some("west")));
    assert_eq!(attr(r, "picture_url"), Some("https://s3-eu-west-1.amazonaws.com/jamcams.tfl.gov.uk/00002.00865.jpg"));
    assert_eq!(
        (r.event_time, stated(r).as_str()),
        (now(), "2026-12-16T16:15:32.727+00:00"),
        "a change of the entry is no time of a picture"
    );
    assert_eq!(r.attributes["picture_every_secs"], 180);
    let r = get(&b, "JamCams_00001.03654");
    assert_eq!((r.summary.as_deref(), attr(r, "direction"), attr(r, "road")), (Some("N/WEST-A2 Old Kent Rd"), Some("north-west"), None));
    let r = get(&b, "JamCams_00001.09650");
    assert_eq!((r.summary.as_deref(), attr(r, "direction")), (Some("Zoom - Angel station"), None));
    assert_eq!(get(&b, "JamCams_00002.00823").summary, None, "`Home` says nothing");
}

#[test]
fn finland() {
    let b = FinlandRoadCameras::parse(FINLAND, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (7, 0, true));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T15:28:07+00:00");
    let r = get(&b, "C01503");
    assert_eq!((r.title.as_str(), attr(r, "road")), ("Road 51, Inkoo", Some("51")));
    assert_eq!(attr(r, "picture_url"), Some("https://weathercam.digitraffic.fi/C0150301.jpg"));
    let views = ["C0150301", "C0150302", "C0150309"].map(|v| format!("https://weathercam.digitraffic.fi/{v}.jpg"));
    assert_eq!(r.attributes["views"], json!(views));
    assert_eq!(stated(r), "2026-12-22T15:25:38+00:00");
    // Of three directions only the second is switched on.
    let r = get(&b, "C01632");
    assert_eq!(attr(r, "picture_url"), Some("https://weathercam.digitraffic.fi/C0163202.jpg"));
    assert!(!r.attributes.contains_key("views"));
    assert_eq!((get(&b, "C02590").title.as_str(), attr(get(&b, "C02590"), "road")), ("Åland Eckerö", None));
}

#[test]
fn a_finnish_station_without_a_working_direction_is_left_out_and_many_directions_are_cut() {
    let body = changed(FINLAND, |v| {
        v["features"][0]["properties"]["presets"] = (0..12).map(|i| json!({"id": format!("C01503{i:02}"), "inCollection": true})).collect();
        v["features"][1]["properties"]["presets"][1]["inCollection"] = json!(false);
        v["features"][2]["properties"]["collectionStatus"] = json!("REMOVED_TEMPORARILY");
        v["features"][3]["properties"]["collectionStatus"] = json!("SOMETHING_NEW");
    });
    let b = FinlandRoadCameras::parse(&body, now()).unwrap();
    assert_eq!(get(&b, "C01503").attributes["views"].as_array().unwrap().len(), 8);
    assert_eq!((b.records.len(), b.unread_keys.as_slice(), b.complete), (4, &["C12628".to_owned()][..], true));
}

#[test]
fn california() {
    let b = CaliforniaCameras::parse(D7, 7, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (1, 0, true));
    let r = get(&b, "d7-1");
    assert_eq!((r.title.as_str(), r.summary.as_deref()), ("I-110 : (196) Avenue 26 Off Ramp", Some("Cypress Park")));
    assert_eq!(r.geometry, Some(Geometry::Point([-118.2215, 34.0837])));
    // Minutes in the list. Its `direction` is the side of the road, so none is claimed here.
    assert_eq!((&r.attributes["picture_every_secs"], attr(r, "road"), attr(r, "direction")), (&json!(120), Some("I-110"), None));
    // 16:27:07 in California during summer time.
    assert_eq!(stated(r), "2024-05-07T23:27:07+00:00");

    let b = CaliforniaCameras::parse(D1, 1, now()).unwrap();
    assert_eq!(b.records.len(), 3);
    // It stands on the eastbound side and looks west.
    assert_eq!((attr(get(&b, "d1-11"), "direction"), &get(&b, "d1-11").attributes["picture_every_secs"]), (Some("west"), &json!(600)));
    let r = get(&b, "d1-160");
    assert_eq!((attr(r, "direction"), r.attributes.get("picture_every_secs")), (Some("north"), None), "the interval is `Not Reported`");
}

#[test]
fn california_leaves_out_what_is_not_reported() {
    let body = changed(D1, |v| {
        v["data"][0]["cctv"]["inService"] = json!("Not Reported");
        v["data"][1]["cctv"]["imageData"]["static"]["currentImageURL"] = json!("Not Reported");
        v["data"][2]["cctv"]["location"]["nearbyPlace"] = json!("Not Reported");
    });
    let b = CaliforniaCameras::parse(&body, 1, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.records[0].summary.as_deref()), (1, 0, None));
}

#[test]
fn singapore() {
    let b = SingaporeCameras::parse(SINGAPORE, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (8, 0, true));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T15:28:35+00:00");
    let r = get(&b, "2701");
    assert_eq!(r.title, "Traffic camera 2701");
    assert_eq!(stated(r), "2026-12-22T15:26:35+00:00");
    assert_eq!(attr(r, "picture_url").unwrap().split('/').nth(2), Some("images.data.gov.sg"));
}

#[test]
fn every_source_is_complete_and_only_there_to_be_looked_at() {
    let allowed = ["picture_url", "views", "picture_every_secs", "direction", "road", "official_page"];
    for (c, body, parse) in all() {
        let d = c.descriptor();
        for text in [&d.name, &d.provider, &d.provider_url, &d.description, &d.documentation_url, &d.license.name, &d.license.attribution] {
            assert!(!text.is_empty(), "{}", d.id);
        }
        assert!(d.license.url.is_some() && !d.coverage.description.is_empty() && !d.known_limitations.is_empty());
        assert!(d.min_interval_secs <= d.update_interval_secs && d.freshness.current_within_secs < d.freshness.stale_after_secs);
        assert_eq!((d.keeps, d.layers.len(), d.layers[0].style.shape.as_str(), d.layers[0].zoom.from), (Keeps::Latest, 1, "camera", 8.0));
        for a in [Audience::LocalAi, Audience::ExternalAi, Audience::Export, Audience::PublicWeb] {
            assert!(d.policy.permits(a).is_err(), "{} {a:?}", d.id);
        }
        assert!(d.policy.permits(Audience::Member).is_ok());

        for r in parse(body, now()).unwrap().records {
            assert!(r.attributes.keys().all(|k| allowed.contains(&k.as_str())), "{:?}", r.attributes);
            assert!(d.coverage.bbox.contains(r.geometry.as_ref().unwrap().center()));
            assert!(attr(&r, "official_page").unwrap().starts_with("https://"));
            let views = r.attributes.get("views").and_then(Value::as_array).cloned().unwrap_or_default();
            for p in views.iter().chain([&r.attributes["picture_url"]]).map(|p| p.as_str().unwrap()) {
                let host = p.strip_prefix("https://").and_then(|p| p.split('/').next()).unwrap();
                assert!(d.hosts.iter().any(|h| h == host), "{p}");
            }
            let text = serde_json::to_string(&r).unwrap();
            assert!(![".mp4", ".m3u8", "/previous/"].iter().any(|v| text.contains(v)), "videos and earlier pictures stay out: {text}");
        }
    }
}

#[test]
fn foreign_or_unprotected_picture_addresses_are_refused() {
    type Set = fn(&mut Value, &str);
    let cases: [(&[u8], Parse, Set, &[&str]); 4] = [
        (NYC, NycCameras::parse, |v, a| v[0]["imageUrl"] = json!(a), &["http://webcams.nyctmc.org/api/cameras/x/image"]),
        (
            TFL,
            LondonCameras::parse,
            |v, a| v[0]["additionalProperties"][1]["value"] = json!(a),
            &["https://s3-eu-west-1.amazonaws.com/somebody-else/1.jpg", "https://s3-eu-west-1.amazonaws.com/jamcams.tfl.gov.uk/../x/1.jpg"],
        ),
        (
            D1,
            |b, t| CaliforniaCameras::parse(b, 1, t),
            |v, a| v["data"][0]["cctv"]["imageData"]["static"]["currentImageURL"] = json!(a),
            &["http://cwwp2.dot.ca.gov/data/d1/cctv/image/a/a.jpg", "https://192.168.0.10/a.jpg"],
        ),
        (
            SINGAPORE,
            SingaporeCameras::parse,
            |v, a| v["items"][0]["cameras"][0]["image"] = json!(a),
            &["https://images.data.gov.sg.evil.test/1.jpg", "https://images.data.gov.sg@evil.test/1.jpg", ""],
        ),
    ];
    for (body, parse, set, addresses) in cases {
        let before = parse(body, now()).unwrap().records.len();
        for a in addresses {
            let b = parse(&changed(body, |v| set(v, a)), now()).unwrap();
            assert_eq!((b.records.len(), b.rejected.len(), b.unread_keys.len(), b.complete), (before - 1, 1, 1, true), "{a}");
        }
    }
}

#[test]
fn one_damaged_entry_is_reported_and_the_others_are_kept() {
    let body = changed(NYC, |v| {
        v[0]["latitude"] = json!(0.0);
        v[1]["isOnline"] = json!("maybe");
        v[2]["name"] = json!(" ");
    });
    let b = NycCameras::parse(&body, now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.unread_keys.len(), b.complete), (2, 3, 3, true), "{:?}", b.rejected);
    // Without an identifier nobody knows which camera it is about, so none is taken for gone.
    let b = NycCameras::parse(&changed(NYC, |v| v[0]["id"] = Value::Null), now()).unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.unread_keys.len(), b.complete), (3, 1, 0, false));
}

#[test]
fn a_damaged_answer_is_an_error_and_never_an_empty_map() {
    for (c, body, parse) in all() {
        for damaged in
            [&b""[..], b"[]", b"{}", b"<html>", br#"{"data":[]}"#, br#"{"items":[{}]}"#, br#"[{"id":"x"}]"#, &body[..body.len() / 2]]
        {
            assert!(parse(damaged, now()).is_err(), "{} {}", c.descriptor().id, String::from_utf8_lossy(&damaged[..damaged.len().min(40)]));
        }
    }
    // All of them switched off is an answer, not damage.
    let off = changed(NYC, |v| v.as_array_mut().unwrap().iter_mut().for_each(|c| c["isOnline"] = json!("false")));
    let b = NycCameras::parse(&off, now()).unwrap();
    assert!(b.records.is_empty() && b.complete);
}

fn context(c: &dyn Connector) -> FetchContext {
    let config = FetcherConfig { attempts: 1, first_backoff: Wait::from_millis(1), ..Default::default() };
    FetchContext { http: Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), config).unwrap(), now: now() }
}

#[tokio::test]
async fn each_list_is_asked_for_once_and_only_sent_again_when_it_changed() {
    let s = MockServer::start().await;
    for (at, body) in [
        ("/api/cameras", NYC),
        ("/Place/Type/JamCam", TFL),
        ("/api/weathercam/v1/stations", FINLAND),
        ("/v1/transport/traffic-images", SINGAPORE),
    ] {
        let unchanged = wiremock::matchers::header("if-none-match", "\"1\"");
        Mock::given(path(at)).and(unchanged).respond_with(ResponseTemplate::new(304)).with_priority(1).expect(1).mount(&s).await;
        let answer = ResponseTemplate::new(200).insert_header("etag", "\"1\"").set_body_bytes(body);
        Mock::given(path(at)).respond_with(answer).expect(1).mount(&s).await;
    }
    let (url, host) = (s.uri(), "127.0.0.1");
    let sources: [(Box<dyn Connector>, usize); 4] = [
        (Box::new(NycCameras::with_base_url(&url, host)), 4),
        (Box::new(LondonCameras::with_base_url(&url, host)), 4),
        (Box::new(FinlandRoadCameras::with_base_url(&url, host)), 7),
        (Box::new(SingaporeCameras::with_base_url(&url, host)), 8),
    ];
    for (c, expected) in sources {
        let ctx = context(&*c);
        let FetchOutcome::Updated(b) = c.fetch(&ctx).await.unwrap() else { panic!() };
        assert_eq!(b.records.len(), expected);
        assert!(matches!(c.fetch(&ctx).await.unwrap(), FetchOutcome::NotModified));
    }
}

/// Answers of the twelve districts; all without one of their own get the list of district 1.
async fn districts(special: &[(u8, ResponseTemplate)]) -> MockServer {
    let s = MockServer::start().await;
    for (d, answer) in special {
        let at = format!("/data/d{d}/cctv/cctvStatusD{d:02}.json");
        Mock::given(path(at)).respond_with(answer.clone()).with_priority(1).expect(1).mount(&s).await;
    }
    let any = path_regex(r"^/data/d(\d+)/cctv/cctvStatusD\d\d\.json$");
    Mock::given(any).respond_with(ResponseTemplate::new(200).set_body_bytes(D1)).mount(&s).await;
    s
}

async fn california_from(s: &MockServer) -> Result<Batch, ConnectorError> {
    let c = CaliforniaCameras::with_base_url(&s.uri(), "127.0.0.1");
    c.fetch(&context(&c)).await.map(|o| match o {
        FetchOutcome::Updated(b) => b,
        FetchOutcome::NotModified => panic!("the lists are always read"),
    })
}

#[tokio::test]
async fn california_asks_twelve_districts() {
    let s = districts(&[(7, ResponseTemplate::new(200).set_body_bytes(D7))]).await;
    let b = california_from(&s).await.unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (11 * 3 + 1, 0, true));
    assert_eq!(b.records.iter().map(|r| &r.id).collect::<std::collections::HashSet<_>>().len(), b.records.len());
    let asked: Vec<_> = s.received_requests().await.unwrap().iter().map(|r| r.url.path().to_owned()).collect();
    assert_eq!(
        (asked.len(), asked[0].as_str(), asked[11].as_str()),
        (12, "/data/d1/cctv/cctvStatusD01.json", "/data/d12/cctv/cctvStatusD12.json")
    );
}

#[tokio::test]
async fn failed_districts_do_not_take_the_others_with_them() {
    // The first two, so that their failures cannot be mistaken for the whole round.
    let s = districts(&[(1, ResponseTemplate::new(503)), (2, ResponseTemplate::new(200).set_body_string("<html>"))]).await;
    let b = california_from(&s).await.unwrap();
    assert_eq!((b.records.len(), b.complete), (10 * 3, false), "nothing may count as gone");
    assert!(b.rejected[0].starts_with("district 1: ") && b.rejected[0].contains("503"), "{:?}", b.rejected);
    assert!(b.rejected[1].starts_with("district 2: ") && b.rejected.len() == 2);
}

#[tokio::test]
async fn california_stops_asking_when_told_to_slow_down() {
    let s = districts(&[(3, ResponseTemplate::new(429))]).await;
    let b = california_from(&s).await.unwrap();
    assert_eq!((b.records.len(), b.complete, s.received_requests().await.unwrap().len()), (6, false, 3));
}

#[tokio::test]
async fn california_without_any_answer_is_an_error() {
    let s = MockServer::start().await;
    Mock::given(path_regex(".*")).respond_with(ResponseTemplate::new(500)).expect(12).mount(&s).await;
    assert!(matches!(california_from(&s).await, Err(ConnectorError::Http { status: 500, .. })));
}
