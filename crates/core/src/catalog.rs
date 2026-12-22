//! Looks for datasets in an open-data catalogue. Nothing found here is used by itself: a person
//! picks a file, describes it and approves the description like any other.

use crate::{Atlas, AtlasError, Result};
use atlas_connector::{Fetcher, FetcherConfig, Place, place_of};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

const MAX_SAMPLE_BYTES: usize = 16 * 1024 * 1024;
const SHOWN: usize = 20;
const MAX_TEXT: usize = 400;

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CatalogPage {
    pub total: u64,
    pub datasets: Vec<CatalogDataset>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CatalogDataset {
    pub id: String,
    pub title: String,
    pub description: String,
    pub publisher: Option<String>,
    /// As the catalogue states it. Missing means that the use is not allowed by anything written.
    pub license: Option<String>,
    pub license_url: Option<String>,
    pub files: Vec<CatalogFile>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CatalogFile {
    pub name: String,
    /// `geojson`, `json` or `csv`; other files are left out.
    pub format: String,
    pub url: String,
}

/// Some catalogues give texts in several languages.
fn text(v: &Value) -> Option<String> {
    let s = match v {
        Value::String(s) => s.as_str(),
        Value::Object(m) => ["en", "de"].iter().find_map(|l| m.get(*l)?.as_str()).or_else(|| m.values().find_map(Value::as_str))?,
        _ => return None,
    };
    let s = crate::research::plain(s, MAX_TEXT);
    (!s.is_empty()).then_some(s)
}

fn web_address(v: &Value) -> Option<String> {
    let url: reqwest::Url = v.as_str()?.parse().ok()?;
    let loopback = matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
    (url.scheme() == "https" || (url.scheme() == "http" && loopback)).then(|| url.into())
}

fn dataset(p: &Value) -> Option<CatalogDataset> {
    let files = p["resources"].as_array().into_iter().flatten().filter_map(|r| {
        let format = r["format"].as_str().unwrap_or_default().to_lowercase();
        let format = ["geojson", "json", "csv"].into_iter().find(|f| format.rsplit(['/', '+']).next() == Some(f))?;
        let url = web_address(&r["url"])?;
        Some(CatalogFile { name: text(&r["name"]).unwrap_or_else(|| format.to_uppercase()), format: format.into(), url })
    });
    Some(CatalogDataset {
        id: p["id"].as_str().or_else(|| p["name"].as_str())?.to_owned(),
        title: text(&p["title"]).or_else(|| text(&p["name"]))?,
        description: text(&p["notes"]).unwrap_or_default(),
        publisher: text(&p["organization"]["title"]).or_else(|| text(&p["author"])),
        license: text(&p["license_title"]),
        license_url: web_address(&p["license_url"]),
        files: files.collect(),
    })
}

impl Atlas {
    /// A fetcher for the one host a person typed or picked.
    fn fetcher_to(&self, url: &reqwest::Url, max_bytes: usize) -> Result<Fetcher> {
        let host = url.host_str().ok_or_else(|| AtlasError::Invalid("the address has no host".into()))?.to_owned();
        Fetcher::new(self.0.network.clone(), vec![host], FetcherConfig { max_bytes, attempts: 1, ..Default::default() })
            .map_err(|e| AtlasError::Unavailable(e.to_string()))
    }

    /// Searches a catalogue that runs CKAN, the software behind most public data portals.
    pub async fn search_catalog(&self, address: &str, words: &str, actor: &str) -> Result<CatalogPage> {
        let invalid = |e: String| AtlasError::Invalid(format!("the address of the catalogue: {e}"));
        let base = address.trim().trim_end_matches('/');
        let mut url: reqwest::Url = format!("{base}/api/3/action/package_search").parse().map_err(|e| invalid(format!("{e}")))?;
        if place_of(url.host_str().unwrap_or_default()) == Place::LinkLocal {
            return Err(invalid("link-local addresses cannot be asked".into()));
        }
        url.query_pairs_mut().append_pair("q", words.trim()).append_pair("rows", &SHOWN.to_string());
        let answer = self
            .fetcher_to(&url, 8 * 1024 * 1024)?
            .get_json(url.as_str())
            .await
            .map_err(|e| AtlasError::Unavailable(format!("the catalogue cannot be searched: {e}")))?;
        let (true, Some(found)) = (answer["success"] == true, answer["result"]["results"].as_array()) else {
            return Err(AtlasError::Unavailable("this address does not answer like a CKAN catalogue".into()));
        };
        let host = url.host_str().unwrap_or_default();
        self.log_system(actor, "search_catalog", &format!("Searched the catalogue at {host}"));
        Ok(CatalogPage { total: answer["result"]["count"].as_u64().unwrap_or(0), datasets: found.iter().filter_map(dataset).collect() })
    }

    /// The contents of a file, so that its description can be suggested. Nothing is stored. A
    /// catalogue on the internet cannot send the server into its own network.
    pub async fn read_catalog_file(&self, catalog: &str, address: &str, actor: &str) -> Result<String> {
        let place = |a: &str| -> Result<(reqwest::Url, Place)> {
            let url: reqwest::Url = a.trim().parse().map_err(|e| AtlasError::Invalid(format!("the address: {e}")))?;
            let place = place_of(url.host_str().unwrap_or_default());
            Ok((url, place))
        };
        let ((_, from), (url, to)) = (place(catalog)?, place(address)?);
        if to == Place::LinkLocal || to != Place::Internet && from != to {
            return Err(AtlasError::Forbidden("the catalogue points to an address inside your own network".into()));
        }
        self.log_system(actor, "read_catalog_file", &format!("Looked at a file at {}", url.host_str().unwrap_or_default()));
        let body = self.fetcher_to(&url, MAX_SAMPLE_BYTES)?.get(url.as_str()).await.map_err(|e| AtlasError::Unavailable(e.to_string()))?;
        String::from_utf8(body).map_err(|_| AtlasError::Invalid("the file is not text in UTF-8".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn datasets_are_read_as_catalogues_write_them() {
        let d = dataset(&json!({
            "id": "works",
            "title": {"de": "Baustellen", "en": "Road works"}, "notes": "<b>Current</b> road works", "license_title": "CC BY 4.0",
            "license_url": "javascript:alert(1)", "organization": {"title": "City"},
            "resources": [
                {"name": "Works", "format": "GeoJSON", "url": "https://data.example.org/works.geojson"},
                {"name": "Old", "format": "application/vnd.geo+json", "url": "http://data.example.org/works.json"},
                {"name": "Table", "format": "text/csv", "url": "https://data.example.org/works.csv"},
                {"name": "Plan", "format": "PDF", "url": "https://data.example.org/plan.pdf"}
            ]
        }))
        .unwrap();
        assert_eq!((d.title.as_str(), d.description.as_str(), d.license_url), ("Road works", "Current road works", None));
        let files: Vec<_> = d.files.iter().map(|f| (f.name.as_str(), f.format.as_str())).collect();
        assert_eq!(files, [("Works", "geojson"), ("Table", "csv")], "only readable files with a safe address");
    }
}
