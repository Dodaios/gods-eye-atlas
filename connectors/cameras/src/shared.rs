//! What the five lists have in common.

use atlas_connector::domain::*;
use atlas_connector::{Batch, ConnectorError, FetchContext, FetchOutcome, Fetched};
use serde::de::DeserializeOwned;
use serde_json::Value;

pub(crate) const MINUTE: u64 = 60;
pub(crate) const HOUR: u64 = 3600;
pub(crate) const DAY: u64 = 24 * HOUR;

/// Who publishes a list, and what its entries have to look like.
pub(crate) struct Operator {
    pub id: &'static str,
    pub layer: &'static str,
    /// Every picture address begins like this. A host alone would not do for London, whose
    /// pictures share theirs with the storage of strangers.
    pub pictures: &'static str,
    /// Where the operator shows its cameras to everybody.
    pub page: &'static str,
    pub area: BBox,
}

pub(crate) struct Camera {
    pub key: String,
    pub title: String,
    pub position: [f64; 2],
    /// The first one is shown; the others look in other directions.
    pub pictures: Vec<String>,
    /// When the operator changed the entry. That is no time of a picture, so it is not shown as one.
    pub stated: Option<Timestamp>,
}

impl Operator {
    /// The part of the description that is the same for all five.
    pub fn source(&self, host: &str) -> SourceDescriptor {
        // The core fetches the pictures through the same allow-list.
        let mut hosts = vec![host.to_owned()];
        hosts.extend(self.pictures.split('/').nth(2).filter(|h| *h != host).map(str::to_owned));
        SourceDescriptor {
            id: self.id.into(),
            name: String::new(),
            version: env!("CARGO_PKG_VERSION").into(),
            provider: String::new(),
            provider_url: String::new(),
            description: String::new(),
            documentation_url: String::new(),
            license: License { name: String::new(), url: None, attribution: String::new(), attribution_url: None },
            coverage: Coverage { description: String::new(), bbox: self.area },
            kinds: vec![kinds::CAMERA.into()],
            update_interval_secs: 6 * HOUR,
            min_interval_secs: HOUR,
            auth: Auth::None,
            hosts,
            // Everybody may look, as at the operator's own page. But a street can show people, so
            // no address of a picture goes to a model, into a file or onto the public website,
            // whatever the licence would allow. Nothing needs to expire: only the list is kept.
            policy: DataPolicy { classification: Classification::Public, ..DataPolicy::private() },
            freshness: Freshness { current_within_secs: DAY, stale_after_secs: 7 * DAY },
            layers: vec![LayerSpec {
                id: self.id.into(),
                title: self.layer.into(),
                kind: kinds::CAMERA.into(),
                group: "Cameras".into(),
                style: LayerStyle { color: "#8ecae6".into(), shape: "camera".into(), radius_by_value: vec![], color_by_value: vec![] },
                visible_by_default: true,
                window_hours: None,
                zoom: ZoomRule::from(8.0),
            }],
            lifecycle: Lifecycle::Pilot,
            simulated: false,
            keeps: Keeps::Latest,
            on_demand: None,
            known_limitations: vec![],
        }
    }

    pub fn record(&self, c: Camera, retrieved_at: Timestamp) -> Result<Record, String> {
        if c.title.is_empty() {
            return Err("no name".into());
        }
        if !self.area.contains(c.position) {
            return Err(format!("position {:?} is outside the area of this operator", c.position));
        }
        if let Some(wrong) = c.pictures.iter().find(|p| !self.owns(p)) {
            return Err(format!("picture address `{wrong}` does not belong to this operator"));
        }
        let [first, others @ ..] = &c.pictures[..] else { return Err("no picture address".into()) };
        let mut r = Record::new(self.id, c.key, kinds::CAMERA, c.title, retrieved_at, retrieved_at)
            .with_attr("picture_url", first.as_str())
            .with_attr("official_page", self.page);
        if !others.is_empty() {
            r = r.with_attr("views", c.pictures.clone());
        }
        r.geometry = Some(Geometry::Point(c.position));
        r.published_at = c.stated;
        Ok(r)
    }

    /// `..`, `%2e` and `\` would let an address leave the folder it seems to be in.
    fn owns(&self, address: &str) -> bool {
        address.strip_prefix(self.pictures).is_some_and(|rest| {
            !rest.is_empty() && !rest.contains("..") && rest.bytes().all(|b| b.is_ascii_graphic() && !b"%\\".contains(&b))
        })
    }
}

/// Reads all entries of a list. `camera` answers `None` for one its operator has switched off.
/// An entry that cannot be read is reported and does not end the camera it is about.
pub(crate) fn read<T: DeserializeOwned>(
    entries: Vec<Value>,
    key: impl Fn(&Value) -> Option<String>,
    camera: impl Fn(String, T) -> Result<Option<Record>, String>,
) -> Result<Batch, ConnectorError> {
    if entries.is_empty() {
        return Err(ConnectorError::schema("the list holds no cameras"));
    }
    let total = entries.len();
    let mut batch = Batch { complete: true, ..Default::default() };
    for (i, entry) in entries.into_iter().enumerate() {
        let Some(key) = key(&entry) else {
            // It could be about any camera, so none may be taken for gone.
            batch.complete = false;
            batch.rejected.push(format!("entry {}: no identifier", i + 1));
            continue;
        };
        match serde_json::from_value(entry).map_err(|e| e.to_string()).and_then(|e| camera(key.clone(), e)) {
            Ok(record) => batch.records.extend(record),
            Err(e) => {
                batch.rejected.push(format!("{key}: {e}"));
                batch.unread_keys.push(key);
            }
        }
    }
    if batch.rejected.len() == total {
        return Err(ConnectorError::schema(format!("none of {total} cameras could be read: {}", batch.rejected[0])));
    }
    Ok(batch)
}

pub(crate) async fn refresh(
    ctx: &FetchContext,
    url: &str,
    parse: fn(&[u8], Timestamp) -> Result<Batch, ConnectorError>,
) -> Result<FetchOutcome, ConnectorError> {
    match ctx.http.get_if_changed(url).await? {
        Fetched::NotModified => Ok(FetchOutcome::NotModified),
        Fetched::Body(b) => parse(&b, ctx.now).map(FetchOutcome::Updated).inspect_err(|_| ctx.http.forget(url)),
    }
}

/// A non-empty text under `name`.
pub(crate) fn text(entry: &Value, name: &str) -> Option<String> {
    entry[name].as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// The operators write `true` and `false` as text. Anything else is a new format, not a camera
/// that is switched off.
pub(crate) fn flag(s: &str) -> Result<bool, String> {
    s.parse().map_err(|_| format!("`{s}` is neither true nor false"))
}

/// Names come from technical systems: `C3-SIE-02-EB_at_WSE_Int-Ex3`.
pub(crate) fn tidy(name: &str) -> String {
    name.split(|c: char| c == '_' || c.is_whitespace()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Where a camera looks, if a description begins with it: `Zoom east - Swan Jct`, `N/WEST-A2`.
/// `North Edgware Road` and `E/B` say something about the road, not about the camera.
pub(crate) fn looks(description: &str) -> Option<&'static str> {
    let text = description.to_ascii_lowercase();
    let mut rest = text.trim_start();
    for lead in ["zoom", "facing"] {
        rest = rest.strip_prefix(lead).map_or(rest, |r| r.trim_start_matches([' ', '-']));
    }
    let word = |s: &str| s.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (first, mut rest) = rest.split_at(word(rest));
    let mut direction = compass(first)?;
    if matches!(direction, "north" | "south") {
        let next = rest.trim_start_matches([' ', '/']);
        let (second, after) = next.split_at(word(next));
        if let Some(d @ ("east" | "west")) = compass(second) {
            direction = compass(&format!("{direction}{d}"))?;
            rest = after;
        }
    }
    let rest = rest.trim_start();
    let ends = rest.is_empty() || rest.starts_with(['-', '(']);
    (ends || ["facing", "home", "zoom", "twds", "towards"].contains(&&rest[..word(rest)])).then_some(direction)
}

fn compass(word: &str) -> Option<&'static str> {
    Some(match word {
        "n" | "north" => "north",
        "ne" | "northeast" => "north-east",
        "e" | "east" => "east",
        "se" | "southeast" => "south-east",
        "s" | "south" => "south",
        "sw" | "southwest" => "south-west",
        "w" | "west" => "west",
        "nw" | "northwest" => "north-west",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_direction_is_only_read_where_one_is_meant() {
        for (text, expected) in [
            ("West", Some("west")),
            ("East Facing (Home)", Some("east")),
            ("Facing South West (Home)", Some("south-west")),
            ("N/WEST-A2 Old Kent Rd", Some("north-west")),
            ("SOUTH/East - Seven Sisters Road", Some("south-east")),
            ("SE - Kennington Rd", Some("south-east")),
            ("SouthEast-Harleyford Rd twds Oval", Some("south-east")),
            ("ZOOM - NORTH WEST - Scrubs Lane Mitre Bridge", Some("north-west")),
            ("Zoom east - Swan Jct", Some("east")),
            ("West twds M4 J1", Some("west")),
            ("EAST - East Hill", Some("east")),
            ("NORTH - South Lambeth Road", Some("north")),
            ("East (C020)", Some("east")),
            ("North Edgware Road", None),
            ("Zoom-East  Putney Station", None),
            ("Zoom - West End Lane above Thameslink station", None),
            ("East India DLR platforms", None),
            ("E/B VMS 11/716", None),
            ("S/B Stoke Newington Rd", None),
            ("A23 N/B", None),
            ("Zoom", None),
            ("Straße", None),
            ("", None),
        ] {
            assert_eq!(looks(text), expected, "{text}");
        }
    }

    #[test]
    fn a_picture_address_cannot_leave_the_folder_of_its_operator() {
        let o = Operator { id: "x", layer: "", pictures: "https://s3.example.org/cams/", page: "", area: BBox::WORLD };
        assert!(o.owns("https://s3.example.org/cams/00001.jpg") && o.owns("https://s3.example.org/cams/a/b.jpg?size=1"));
        for bad in [
            "https://s3.example.org/cams/",
            "http://s3.example.org/cams/1.jpg",
            "https://s3.example.org/other/1.jpg",
            "https://s3.example.org/cams/../other/1.jpg",
            "https://s3.example.org/cams/%2e%2e/other/1.jpg",
            "https://s3.example.org/cams/..\\other/1.jpg",
            "https://s3.example.org.evil.test/cams/1.jpg",
            "https://s3.example.org@evil.test/cams/1.jpg",
            "https://s3.example.org/cams/1.jpg\n",
            "",
        ] {
            assert!(!o.owns(bad), "{bad}");
        }
    }
}
