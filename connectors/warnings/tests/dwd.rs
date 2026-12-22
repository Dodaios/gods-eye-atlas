use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetcher, FetcherConfig, NetworkPolicy};
use atlas_connector_warnings::DwdWarnings;
use std::io::{Cursor, Write};
use wiremock::matchers::{header, path};
use wiremock::{Mock, MockServer, ResponseTemplate};
use zip::write::SimpleFileOptions;

const FOG: &str = include_str!("fixtures/dwd-fog.xml");
const SNOW: &str = include_str!("fixtures/dwd-snow.xml");
const FROST: &str = include_str!("fixtures/dwd-frost.xml");
const FILE: &str = "/COMMUNEUNION_DWD_STAT/Z_CAP_C_EDZW_LATEST_PVW_STATUS_PREMIUMDWD_COMMUNEUNION_EN.zip";
const NOW: &str = "2026-12-22T15:40:00Z";

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let made = zip::DateTime::from_date_and_time(2026, 12, 22, 15, 37, 46).unwrap();
    for (name, body) in files {
        zip.start_file(*name, SimpleFileOptions::default().last_modified_time(made)).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn key(xml: &str) -> &str {
    xml.split_once("<identifier>").unwrap().1.split_once('<').unwrap().0
}

fn packed(files: &[&str]) -> Vec<u8> {
    let names: Vec<_> = files.iter().map(|f| format!("{}.xml", key(f))).collect();
    archive(&names.iter().zip(files).map(|(n, f)| (n.as_str(), f.as_bytes())).collect::<Vec<_>>())
}

async fn server(body: Vec<u8>) -> (MockServer, DwdWarnings) {
    let s = MockServer::start().await;
    let answer = ResponseTemplate::new(200).insert_header("etag", "\"v1\"").set_body_bytes(body);
    Mock::given(path(FILE)).respond_with(answer).mount(&s).await;
    let c = DwdWarnings::with_base_url(&s.uri(), "127.0.0.1");
    (s, c)
}

fn context(c: &DwdWarnings, now: &str) -> FetchContext {
    let http = Fetcher::new(NetworkPolicy::new(false), c.descriptor().hosts.clone(), FetcherConfig::default()).unwrap();
    FetchContext { http, now: now.parse().unwrap() }
}

async fn read(body: Vec<u8>, now: &str) -> Result<Batch, ConnectorError> {
    let (_s, c) = server(body).await;
    c.fetch(&context(&c, now)).await.map(|o| match o {
        FetchOutcome::Updated(b) => b,
        FetchOutcome::NotModified => panic!("asked for the first time"),
    })
}

fn find<'a>(b: &'a Batch, xml: &str) -> &'a Record {
    b.records.iter().find(|r| r.source_key == key(xml)).unwrap()
}

#[tokio::test]
async fn real_warnings_are_read() {
    let b = read(packed(&[FOG, SNOW, FROST]), NOW).await.unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (3, 0, true));
    assert_eq!(b.data_timestamp.unwrap().to_rfc3339(), "2026-12-22T15:37:46+00:00");

    let fog = find(&b, FOG);
    assert_eq!((fog.title.as_str(), fog.value, fog.unit.as_deref()), ("Fog", Some(1.0), None));
    assert!(fog.summary.as_ref().unwrap().starts_with("Hazard(s) to expect: severely reduced visibility possible. Recommendations"));
    assert_eq!((fog.attributes["severity"].as_str(), fog.attributes["urgency"].as_str()), (Some("Minor"), Some("Immediate")));
    assert_eq!(fog.attributes["sender"], "Deutscher Wetterdienst");
    let area = fog.attributes["area"].as_str().unwrap();
    assert_eq!(area.split(", ").count(), 4, "only municipalities, not the drawn outline: {area}");
    assert_eq!(fog.url.as_deref(), Some("https://dwd.de/warnungen"));
    // Issued at 11:26 in Germany for the time from 11:30 until 6:00 on the next day.
    assert_eq!(fog.valid_from.unwrap().to_rfc3339(), "2026-12-22T10:26:00+00:00");
    assert_eq!(fog.event_time.to_rfc3339(), "2026-12-22T10:30:00+00:00");
    assert_eq!(fog.valid_to.unwrap().to_rfc3339(), "2026-12-23T05:00:00+00:00");
}

#[tokio::test]
async fn outlines_have_longitude_first_and_holes_belong_to_their_outline() {
    let b = read(packed(&[SNOW, FROST]), NOW).await.unwrap();
    let Some(Geometry::Polygon(snow)) = &find(&b, SNOW).geometry else { panic!("one outline") };
    assert_eq!((snow[0][0], snow.len()), ([9.9604, 47.5661], 2), "in the Alps, with a hole");
    assert_eq!(find(&b, SNOW).title, "Light snowfall");
    let Some(Geometry::MultiPolygon(frost)) = &find(&b, FROST).geometry else { panic!("two outlines") };
    assert_eq!(frost.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    for [lon, lat] in b.records.iter().flat_map(|r| r.geometry.as_ref().unwrap().positions()) {
        assert!((5.0..16.0).contains(&lon) && (47.0..56.0).contains(&lat));
    }
}

#[tokio::test]
async fn cancelled_and_expired_warnings_are_out_and_an_end_may_be_missing() {
    let cancelled = FOG.replace("<msgType>Alert", "<msgType>Cancel");
    let endless = SNOW.replace("<expires>2026-12-23T18:00:00+01:00</expires>", "");
    // The frost ends at 10:00 in Germany.
    let files = packed(&[&cancelled, &endless, FROST]);
    let b = read(files.clone(), "2026-12-23T08:59:00Z").await.unwrap();
    assert_eq!((b.records.len(), b.rejected.len()), (2, 0));
    assert_eq!(find(&b, SNOW).valid_to, None);
    assert_eq!(read(files, "2026-12-23T09:00:00Z").await.unwrap().records.len(), 1);
}

#[tokio::test]
async fn an_empty_archive_means_that_no_warning_is_in_force() {
    let b = read(archive(&[]), NOW).await.unwrap();
    assert!(b.complete && b.records.is_empty() && b.rejected.is_empty());
    assert_eq!(b.data_timestamp, Some(NOW.parse().unwrap()));
}

#[tokio::test]
async fn a_bad_file_is_isolated_but_a_damaged_archive_is_refused() {
    let cut = &FOG[..2000];
    let swapped = FROST.replacen("<polygon>", "<polygon>151.0,10.0 ", 1);
    let b = read(packed(&[cut, &swapped, SNOW]), NOW).await.unwrap();
    assert_eq!((b.records.len(), b.rejected.len(), b.complete), (1, 2, true));
    assert_eq!(b.unread_keys, [key(FOG), key(FROST)]);
    let foreign = read(archive(&[("readme.txt", b"moved"), ("a.xml", SNOW.as_bytes())]), NOW).await.unwrap();
    assert!(!foreign.complete, "nobody knows what the other file was");

    let whole = packed(&[FOG, SNOW]);
    for bad in [&whole[..whole.len() / 2], b"", b"<html>maintenance</html>", &packed(&[cut])] {
        assert!(matches!(read(bad.to_vec(), NOW).await, Err(ConnectorError::Schema(_))));
    }
}

#[tokio::test]
async fn archives_that_unpack_without_end_are_refused() {
    let zeros = vec![b' '; (2 << 20) + 1];
    let err = read(archive(&[("a.xml", &zeros)]), NOW).await.unwrap_err();
    assert!(err.to_string().contains("larger"), "{err}");
    let names: Vec<_> = (0..33).map(|i| format!("{i}.xml")).collect();
    let many: Vec<_> = names.iter().map(|n| (n.as_str(), &zeros[1..])).collect();
    assert!(read(archive(&many), NOW).await.unwrap_err().to_string().contains("larger"));
    let names: Vec<_> = (0..5001).map(|i| format!("{i}.xml")).collect();
    let many: Vec<_> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    assert!(read(archive(&many), NOW).await.unwrap_err().to_string().contains("5001 files"));
}

#[tokio::test]
async fn an_unchanged_archive_is_not_loaded_again_and_a_damaged_one_is() {
    let (s, c) = server(packed(&[FOG])).await;
    let unchanged = Mock::given(path(FILE)).and(header("if-none-match", "\"v1\"")).respond_with(ResponseTemplate::new(304));
    unchanged.with_priority(1).expect(1).mount(&s).await;
    let ctx = context(&c, NOW);
    assert!(matches!(c.fetch(&ctx).await, Ok(FetchOutcome::Updated(_))));
    assert!(matches!(c.fetch(&ctx).await, Ok(FetchOutcome::NotModified)));

    let (s, c) = server(b"damaged".to_vec()).await;
    let ctx = context(&c, NOW);
    assert!(c.fetch(&ctx).await.is_err() && c.fetch(&ctx).await.is_err());
    assert!(s.received_requests().await.unwrap().iter().all(|r| !r.headers.contains_key("if-none-match")));
}
