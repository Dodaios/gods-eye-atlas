use crate::shape::{Polygon, Ring, inside, joined};
use crate::{LONGEST_LIST, LONGEST_SUMMARY, LONGEST_TITLE, NO_WARNING_SYSTEM, names, page, severity, tidy, warning_style};
use atlas_connector::domain::*;
use atlas_connector::{Batch, Connector, ConnectorError, FetchContext, FetchOutcome, Fetched, async_trait};
use chrono::NaiveDate;
use quick_xml::Reader;
use quick_xml::encoding::DecodingReader;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use zip::ZipArchive;

const ID: &str = "dwd-warnings";
const BASE: &str = "https://opendata.dwd.de/weather/alerts/cap";
/// Everything in force, by municipality. The same by district is a larger download with three times
/// as many points, because there the drawn area is cut along every district border.
const FILE: &str = "COMMUNEUNION_DWD_STAT/Z_CAP_C_EDZW_LATEST_PVW_STATUS_PREMIUMDWD_COMMUNEUNION_EN.zip";

/// A real archive has some dozens of files of up to 100 kB. Beyond these limits it is no list of warnings.
const MOST_FILES: usize = 5_000;
const LARGEST_FILE: u64 = 2 << 20;
const LARGEST_TOTAL: usize = 64 << 20;

/// Weather warnings of the German Weather Service.
///
/// Files: <https://opendata.dwd.de/weather/alerts/cap/>, in the Common Alerting Protocol.
pub struct DwdWarnings {
    descriptor: SourceDescriptor,
    base: String,
}

impl Default for DwdWarnings {
    fn default() -> Self {
        Self::with_base_url(BASE, "opendata.dwd.de")
    }
}

impl DwdWarnings {
    pub fn with_base_url(base: &str, host: &str) -> Self {
        DwdWarnings { descriptor: descriptor(host), base: base.trim_end_matches('/').to_owned() }
    }
}

fn descriptor(host: &str) -> SourceDescriptor {
    SourceDescriptor {
        id: ID.into(),
        name: "DWD weather warnings".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        provider: "Deutscher Wetterdienst".into(),
        provider_url: "https://www.dwd.de".into(),
        description: "Weather warnings in force for Germany and its coasts.".into(),
        documentation_url: "https://opendata.dwd.de/weather/alerts/cap/".into(),
        license: License {
            name: "CC BY 4.0".into(),
            url: Some("https://creativecommons.org/licenses/by/4.0/".into()),
            // The second part is asked for by every single file.
            attribution: "Source: Deutscher Wetterdienst. Areas: © GeoBasis-DE / BKG 2021 (data modified)".into(),
            attribution_url: Some("https://www.dwd.de".into()),
        },
        coverage: Coverage {
            description: "Germany with its coastal waters".into(),
            bbox: BBox { west: 5.0, south: 47.0, east: 16.0, north: 56.0 },
        },
        kinds: vec![kinds::WARNING.into()],
        update_interval_secs: 300,
        min_interval_secs: 60,
        auth: Auth::None,
        hosts: vec![host.into()],
        policy: DataPolicy::open(Some(30)),
        freshness: Freshness { current_within_secs: 3600, stale_after_secs: 6 * 3600 },
        layers: vec![LayerSpec {
            id: "german-warnings".into(),
            title: "Weather warnings, Germany".into(),
            kind: kinds::WARNING.into(),
            group: "Warnings".into(),
            style: warning_style(),
            visible_by_default: true,
            window_hours: None,
            zoom: ZoomRule::from(4.0),
        }],
        lifecycle: Lifecycle::Pilot,
        simulated: false,
        keeps: Keeps::Versions,
        on_demand: None,
        known_limitations: vec![
            NO_WARNING_SYSTEM.into(),
            "Texts are the English edition of the provider; the German one is authoritative.".into(),
            "Height limits of a warning, such as \"above 800 m\", are not drawn.".into(),
        ],
    }
}

/// What this connector uses of one CAP file.
#[derive(Default)]
struct Cap {
    /// `identifier`, `sent`, `msgType`, … of the message and its first `info`.
    fields: HashMap<String, String>,
    outline: Vec<Polygon>,
    places: Vec<String>,
}

#[derive(Default)]
struct Area {
    name: String,
    rings: Vec<Ring>,
    holes: Vec<Ring>,
}

fn read(xml: &[u8]) -> Result<Cap, String> {
    let mut reader = Reader::from_reader(DecodingReader::new(xml));
    let (mut cap, mut area, mut name) = (Cap::default(), Area::default(), String::new());
    let (mut path, mut text, mut buf) = (Vec::<String>::new(), String::new(), Vec::new());
    let (mut infos, mut closed) = (0, false);
    loop {
        match reader.read_event_into(&mut buf).map_err(|e| format!("not well-formed XML: {e}"))? {
            Event::Decl(d) => {
                if let Some(encoding) = d.encoder() {
                    reader.get_mut().set_encoding(encoding);
                }
            }
            Event::Start(e) => {
                path.push(e.local_name().as_ref().to_owned());
                text.clear();
            }
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::CData(t) => text.push_str(&t.xml10_content()),
            Event::GeneralRef(r) => match r.resolve_char_ref() {
                Ok(Some(c)) => text.push(c),
                _ => text.push_str(quick_xml::escape::resolve_predefined_entity(&r).unwrap_or("")),
            },
            Event::End(_) => {
                let value = text.trim();
                match path.iter().map(String::as_str).collect::<Vec<_>>()[..] {
                    // A second `info` says the same in another language.
                    ["alert", "info", ..] if infos > 0 => {}
                    ["alert", "info", "area", "areaDesc"] => area.name = value.to_owned(),
                    ["alert", "info", "area", "polygon"] => area.rings.push(ring(value)?),
                    ["alert", "info", "area", "geocode", "valueName"] => name = value.to_owned(),
                    ["alert", "info", "area", "geocode", "value"] if name == "EXCLUDE_POLYGON" => area.holes.push(ring(value)?),
                    ["alert", "info", "area"] => cap.add(std::mem::take(&mut area)),
                    ["alert", field] | ["alert", "info", field] if !value.is_empty() => {
                        cap.fields.insert(field.to_owned(), value.to_owned());
                    }
                    ["alert"] => closed = true,
                    _ => {}
                }
                infos += usize::from(path == ["alert", "info"]);
                path.pop();
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    if closed { Ok(cap) } else { Err("no complete <alert>".into()) }
}

impl Cap {
    /// One area holds the drawn outline and is called "polygonal event area"; the others are the
    /// municipalities in it, without a shape.
    fn add(&mut self, area: Area) {
        if area.rings.is_empty() {
            self.places.push(area.name);
            return;
        }
        let mut polygons: Vec<Polygon> = area.rings.into_iter().map(|r| vec![r]).collect();
        for hole in area.holes {
            if let Some(p) = polygons.iter_mut().find(|p| inside(&p[0], hole[0])) {
                p.push(hole);
            }
        }
        self.outline.extend(polygons);
    }
}

/// `50.836057,10.495268 50.832654,10.50645 …`, latitude first.
fn ring(text: &str) -> Result<Ring, String> {
    let point = |pair: &str| {
        let (lat, lon) = pair.split_once(',')?;
        // Four decimals are about 10 m; the borders of municipalities are not known any better.
        let number = |s: &str| s.parse::<f64>().ok().map(|x| (x * 1e4).round() / 1e4);
        Some([number(lon)?, number(lat)?])
    };
    let mut ring: Ring =
        text.split_whitespace().map(|p| point(p).ok_or_else(|| format!("`{}` is no position", tidy(p, 40)))).collect::<Result<_, _>>()?;
    ring.dedup();
    Ok(ring)
}

/// `None` for what is over or was cancelled.
fn warning(cap: Cap, now: Timestamp) -> Result<Option<Record>, String> {
    let need = |k: &str| cap.fields.get(k).ok_or_else(|| format!("missing <{k}>"));
    let get = |k: &str| cap.fields.get(k).cloned();
    let time = |k: &str| {
        let parsed =
            get(k).map(|t| DateTime::parse_from_rfc3339(&t).map(|t| t.to_utc()).map_err(|e| format!("<{k}> `{}`: {e}", tidy(&t, 40))));
        parsed.transpose()
    };
    let sent = time("sent")?.ok_or("missing <sent>")?;
    let (effective, onset, expires) = (time("effective")?.unwrap_or(sent), time("onset")?, time("expires")?);
    if need("status")? != "Actual" || need("msgType")? == "Cancel" || expires.is_some_and(|t| t <= now) {
        return Ok(None);
    }
    // The service writes "light snowfall".
    let event = tidy(need("event")?, LONGEST_TITLE);
    let title = event.chars().next().map(|c| c.to_uppercase().chain(event.chars().skip(1)).collect::<String>()).unwrap_or_default();
    let mut r = Record::new(ID, need("identifier")?, kinds::WARNING, title, onset.unwrap_or(effective), now);
    let word = need("severity")?;
    r.value = severity(word);
    r.summary = get("instruction").or_else(|| get("description")).map(|t| tidy(&t, LONGEST_SUMMARY));
    r.published_at = Some(sent);
    // In force from the moment it is issued, which can be hours before the weather comes.
    r.valid_from = Some(effective);
    r.valid_to = expires;
    r.url = page(get("web"));
    let r = r
        .with_attr("area", names(cap.places.iter().map(String::as_str), LONGEST_LIST))
        .with_attr("severity", word.as_str())
        .with_attr("urgency", get("urgency"))
        .with_attr("certainty", get("certainty"))
        .with_attr("effective", effective.to_rfc3339())
        .with_attr("onset", onset.map(|t| t.to_rfc3339()))
        .with_attr("expires", expires.map(|t| t.to_rfc3339()))
        .with_attr("sender", get("senderName").map(|s| tidy(&s, 80)));
    let geometry = joined(cap.outline).ok_or("no outline")?;
    geometry.validate().map_err(|e| e.to_string())?;
    Ok(Some(Record { geometry: Some(geometry), ..r }))
}

/// An archive without files is a valid answer: no warning is in force.
fn parse(body: Vec<u8>, now: Timestamp) -> Result<Batch, ConnectorError> {
    let mut archive = ZipArchive::new(Cursor::new(body)).map_err(|e| ConnectorError::schema(format!("not a zip archive: {e}")))?;
    let files = archive.len();
    if files > MOST_FILES {
        return Err(ConnectorError::schema(format!("the archive has {files} files")));
    }
    let mut batch = Batch { complete: true, ..Default::default() };
    let mut total = 0;
    for i in 0..files {
        let mut xml = Vec::new();
        let (name, result) = match archive.by_index(i) {
            Ok(file) => {
                batch.data_timestamp = batch.data_timestamp.max(file.last_modified().and_then(utc));
                let name = file.name().to_owned();
                (name, file.take(LARGEST_FILE + 1).read_to_end(&mut xml).map_err(|e| e.to_string()))
            }
            Err(e) => (format!("file {i}"), Err(e.to_string())),
        };
        // The sizes stated in the archive may be false, so what comes out is counted.
        total += xml.len();
        if xml.len() as u64 > LARGEST_FILE || total > LARGEST_TOTAL {
            return Err(ConnectorError::schema("the archive is larger than warnings can be"));
        }
        match result.and_then(|_| read(&xml)).and_then(|cap| warning(cap, now)) {
            Ok(r) => batch.records.extend(r),
            Err(e) => {
                batch.rejected.push(format!("{}: {e}", tidy(&name, 120)));
                // Files are named after the identifier of their warning.
                match name.strip_suffix(".xml") {
                    Some(key) => batch.unread_keys.push(key.to_owned()),
                    None => batch.complete = false,
                }
            }
        }
    }
    if files > 0 && batch.rejected.len() == files {
        return Err(ConnectorError::schema(format!("none of {files} files could be read: {}", batch.rejected[0])));
    }
    // Files carry the time at which the archive was made. An empty one says nothing about its age.
    batch.data_timestamp = Some(batch.data_timestamp.map_or(now, |t| t.min(now)));
    Ok(batch)
}

fn utc(t: zip::DateTime) -> Option<Timestamp> {
    let day = NaiveDate::from_ymd_opt(t.year().into(), t.month().into(), t.day().into())?;
    Some(day.and_hms_opt(t.hour().into(), t.minute().into(), t.second().into())?.and_utc())
}

#[async_trait]
impl Connector for DwdWarnings {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let url = format!("{}/{FILE}", self.base);
        match ctx.http.get_if_changed(&url).await? {
            Fetched::NotModified => Ok(FetchOutcome::NotModified),
            Fetched::Body(b) => parse(b, ctx.now).inspect_err(|_| ctx.http.forget(&url)).map(FetchOutcome::Updated),
        }
    }
}
