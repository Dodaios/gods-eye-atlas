use atlas_connector::ConnectorError;
use atlas_connector::domain::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Everything needed to connect a source without writing code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Lower-case letters, digits and hyphens; stays the same for the life of the source.
    pub id: String,
    pub name: String,
    pub provider: String,
    #[serde(default)]
    pub provider_url: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub documentation_url: String,
    pub license: License,
    pub format: Format,
    /// Where to fetch from. Without it the source only accepts file imports.
    #[serde(default)]
    pub request: Option<Request>,
    pub mapping: Mapping,
    /// Kind of the produced records, for example `weather` or `road_closure`.
    pub kind: String,
    pub layer: Layer,
    #[serde(default)]
    pub coverage: Option<Coverage>,
    #[serde(default)]
    pub freshness: Option<Freshness>,
    /// What may be done with the data. The default shares it with nobody.
    #[serde(default = "DataPolicy::private")]
    pub policy: DataPolicy,
    /// Stores only totals per group. Individual entries are discarded before anything is saved.
    #[serde(default)]
    pub aggregate: Option<Aggregate>,
    /// The document always lists everything there is. An entry that a newer one no longer has is
    /// taken off the map; its history stays. Totals per group always work like this.
    ///
    /// Left out when it is not set: a field that is always written would change the digest of every
    /// manifest that was approved before the field existed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
    /// How numbers in texts are written. Without it, a number that could be read both ways, such as
    /// `1,234`, is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimal: Option<Decimal>,
    /// Marks demonstration data. It is labelled SIMULATED everywhere and never published.
    #[serde(default)]
    pub simulated: bool,
}

/// The mark before the decimals; the other one separates thousands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Decimal {
    /// `1,234.5`
    Point,
    /// `1.234,5`
    Comma,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Json,
    Geojson,
    Csv,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub url: String,
    pub interval_secs: u64,
    /// The provider's published limit; the interval may not be shorter.
    #[serde(default = "one_minute")]
    pub min_interval_secs: u64,
    #[serde(default = "no_auth")]
    pub auth: Auth,
}

fn one_minute() -> u64 {
    60
}

fn no_auth() -> Auth {
    Auth::None
}

/// A place in the source's data: a JSON pointer such as `/properties/name` (for CSV, `/` plus the
/// column name), or a fixed value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Field {
    Pointer(String),
    Constant {
        #[serde(rename = "const")]
        value: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    /// Pointer to the list of entries. The default is the whole document, or `/features`.
    #[serde(default)]
    pub items: Option<String>,
    pub key: Field,
    pub title: Field,
    #[serde(default)]
    pub summary: Option<Field>,
    #[serde(default)]
    pub longitude: Option<String>,
    #[serde(default)]
    pub latitude: Option<String>,
    pub time: TimeField,
    #[serde(default)]
    pub published_at: Option<TimeField>,
    #[serde(default)]
    pub valid_from: Option<TimeField>,
    #[serde(default)]
    pub valid_to: Option<TimeField>,
    #[serde(default)]
    pub value: Option<Number>,
    #[serde(default)]
    pub uncertainty: Option<Number>,
    #[serde(default)]
    pub quality: Option<Field>,
    #[serde(default)]
    pub url: Option<Field>,
    /// Attribute name to pointer.
    #[serde(default)]
    pub attributes: BTreeMap<String, String>,
    /// Also keep the values as a time series, one per key.
    #[serde(default)]
    pub series: Option<SeriesMapping>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Number {
    pub from: String,
    /// The unit after conversion.
    pub unit: String,
    /// Conversion into `unit`: `value * scale + offset`.
    #[serde(default = "one")]
    pub scale: f64,
    #[serde(default)]
    pub offset: f64,
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimeField {
    /// For data without times of their own, a fixed one: `{"const": "2026-01-31"}`.
    pub from: Field,
    #[serde(default)]
    pub format: TimeFormat,
    /// IANA zone of times that carry none, such as `Europe/Berlin`.
    #[serde(default)]
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimeFormat {
    /// RFC 3339, or an ISO date or date-time without a zone.
    #[default]
    Iso,
    Unix,
    UnixMs,
    /// A strftime pattern such as `%d.%m.%Y %H:%M`.
    Pattern(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeriesMapping {
    pub metric: String,
    /// Groups entries into one series; the default is the record key.
    #[serde(default)]
    pub place: Option<Field>,
    /// Set for predictions: when the forecast was issued.
    #[serde(default)]
    pub issued: Option<TimeField>,
    #[serde(default)]
    pub p10: Option<Number>,
    #[serde(default)]
    pub p90: Option<Number>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Aggregate {
    pub group_by: Field,
    /// Groups with fewer entries are left out, so that single entries cannot be recognised.
    #[serde(default = "smallest_group")]
    pub min_group_size: u32,
    /// What is being counted, for example `closed roads`.
    pub unit: String,
}

fn smallest_group() -> u32 {
    3
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub title: String,
    #[serde(default = "group")]
    pub group: String,
    pub style: LayerStyle,
    #[serde(default)]
    pub window_hours: Option<u32>,
}

fn group() -> String {
    "Connected sources".into()
}

fn problem<T>(msg: impl std::fmt::Display) -> Result<T, ConnectorError> {
    Err(ConnectorError::Config(msg.to_string()))
}

impl Manifest {
    /// Checks everything that can be checked without contacting the source.
    pub fn validate(&self) -> Result<(), ConnectorError> {
        let id_ok = (3..=64).contains(&self.id.len())
            && self.id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !self.id.starts_with('-');
        if !id_ok {
            return problem("id must be 3 to 64 lower-case letters, digits or hyphens");
        }
        if self.name.trim().is_empty() || self.kind.trim().is_empty() || self.license.attribution.trim().is_empty() {
            return problem("name, kind and license.attribution must not be empty");
        }
        if let Some(r) = &self.request {
            let host = self.host()?;
            if r.interval_secs < r.min_interval_secs.max(10) {
                return problem(format!("the interval may not be shorter than {} seconds", r.min_interval_secs.max(10)));
            }
            if let Auth::ApiKey { header, secret } = &r.auth
                && (header.trim().is_empty() || secret.trim().is_empty())
            {
                return problem("auth needs a header and the name of a stored credential");
            }
            // 169.254.169.254 and its relatives hand out cloud credentials to anyone who asks.
            if atlas_connector::place_of(&host) == atlas_connector::Place::LinkLocal {
                return problem("link-local addresses cannot be connected");
            }
        }
        let geojson = self.format == Format::Geojson;
        let m = &self.mapping;
        if self.format == Format::Csv && m.items.is_some() {
            return problem("CSV files have no nested list; remove mapping.items");
        }
        if !geojson && m.longitude.is_some() != m.latitude.is_some() {
            return problem("longitude and latitude belong together");
        }
        let mut pointers: Vec<&str> = m.items.iter().chain(&m.longitude).chain(&m.latitude).map(String::as_str).collect();
        pointers.extend(m.attributes.values().map(String::as_str));
        pointers.extend([&m.key, &m.title].into_iter().chain(m.summary.iter()).chain(&m.quality).chain(&m.url).filter_map(|f| match f {
            Field::Pointer(p) => Some(p.as_str()),
            Field::Constant { .. } => None,
        }));
        pointers.extend(m.value.iter().chain(&m.uncertainty).map(|n| n.from.as_str()));
        let mut times: Vec<&TimeField> = vec![&m.time];
        times.extend(m.published_at.iter().chain(&m.valid_from).chain(&m.valid_to));
        if let Some(s) = &m.series {
            if m.value.is_none() {
                return problem("a series needs mapping.value");
            }
            times.extend(&s.issued);
            pointers.extend(s.p10.iter().chain(&s.p90).map(|n| n.from.as_str()));
        }
        for t in times {
            if let Field::Pointer(p) = &t.from {
                pointers.push(p);
            }
            if let Some(z) = &t.timezone
                && z.parse::<chrono_tz::Tz>().is_err()
            {
                return problem(format!("unknown time zone {z}"));
            }
        }
        match pointers.iter().find(|p| !p.is_empty() && !p.starts_with('/')) {
            Some(p) => problem(format!("`{p}` is not a pointer; it must start with /")),
            None => Ok(()),
        }
    }

    pub(crate) fn host(&self) -> Result<String, ConnectorError> {
        let Some(r) = &self.request else { return problem("this source has no address; import a file instead") };
        let url = reqwest::Url::parse(&r.url).map_err(|e| ConnectorError::Config(format!("invalid address: {e}")))?;
        let loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if url.scheme() != "https" && !loopback {
            return problem("the address must use https");
        }
        if !url.username().is_empty() || url.password().is_some() {
            return problem("credentials do not belong in the address; use auth");
        }
        url.host_str().map(str::to_owned).ok_or_else(|| ConnectorError::Config("the address has no host".into()))
    }

    /// What was not asked for in earlier versions. It applies when a manifest is saved or approved;
    /// what was approved before goes on.
    pub fn validate_new(&self) -> Result<(), ConnectorError> {
        self.validate()?;
        if self.license.name.trim().is_empty() {
            return Err(ConnectorError::Config("license.name is empty; find out what the provider allows and write it down".into()));
        }
        Ok(())
    }

    /// Digest an administrator approves. Any change to the manifest changes it.
    pub fn digest(&self) -> String {
        let canonical = serde_json::to_value(self).unwrap_or_default().to_string();
        Sha256::digest(canonical.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn descriptor(&self) -> SourceDescriptor {
        let interval = self.request.as_ref().map_or(86_400, |r| r.interval_secs);
        SourceDescriptor {
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.digest()[..12].to_owned(),
            provider: self.provider.clone(),
            provider_url: self.provider_url.clone(),
            description: self.description.clone(),
            documentation_url: self.documentation_url.clone(),
            license: self.license.clone(),
            coverage: self.coverage.clone().unwrap_or(Coverage { description: "Not stated".into(), bbox: BBox::WORLD }),
            kinds: vec![self.kind.clone()],
            update_interval_secs: interval,
            min_interval_secs: self.request.as_ref().map_or(0, |r| r.min_interval_secs),
            auth: self.request.as_ref().map_or(Auth::None, |r| r.auth.clone()),
            hosts: self.host().into_iter().collect(),
            // Demonstration data never leaves the installation, whatever the manifest says.
            policy: if self.simulated { DataPolicy { public_web: false, ..self.policy.clone() } } else { self.policy.clone() },
            freshness: self
                .freshness
                .unwrap_or(Freshness { current_within_secs: interval.saturating_mul(3), stale_after_secs: interval.saturating_mul(12) }),
            layers: vec![LayerSpec {
                id: self.id.clone(),
                title: self.layer.title.clone(),
                kind: self.kind.clone(),
                group: self.layer.group.clone(),
                style: self.layer.style.clone(),
                visible_by_default: true,
                window_hours: self.layer.window_hours,
                zoom: ZoomRule::default(),
            }],
            lifecycle: Lifecycle::Ready,
            simulated: self.simulated,
            keeps: Keeps::default(),
            on_demand: None,
            known_limitations: vec![],
        }
    }
}
