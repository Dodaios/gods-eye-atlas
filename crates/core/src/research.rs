//! Looking things up in public reference works, for missions that are allowed to.

use crate::{Atlas, AtlasError, Result};
use atlas_connector::{ConnectorError, Fetcher, FetcherConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ResearchSettings {
    /// Off until the operator switches it on; a mission additionally needs its own permission.
    pub enabled: bool,
    /// Address of a MediaWiki REST API. The default is the English Wikipedia (CC BY-SA 4.0).
    pub base_url: String,
}

impl Default for ResearchSettings {
    fn default() -> Self {
        ResearchSettings { enabled: false, base_url: "https://en.wikipedia.org/w/rest.php/v1".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub title: String,
    pub url: String,
    pub excerpt: String,
}

const MAX_EXCERPT: usize = 600;

/// Text without markup, at most `max` characters. The result is shown and stored as text, never as HTML.
pub(crate) fn plain(html: &str, max: usize) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            c if !inside && !c.is_control() => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&quot;", "\"").replace("&#039;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

impl Atlas {
    pub fn research_settings(&self) -> Result<ResearchSettings> {
        Ok(self.0.db.setting("research")?.unwrap_or_default())
    }

    pub fn set_research_settings(&self, s: ResearchSettings, actor: &str) -> Result<ResearchSettings> {
        research_fetcher(self, &s).map_err(|e| AtlasError::Invalid(e.to_string()))?;
        self.0.db.set_setting("research", &s)?;
        self.log_system(
            actor,
            "research_settings",
            if s.enabled { "External reference search enabled" } else { "External reference search disabled" },
        );
        Ok(s)
    }

    /// One search. Returns the documents and the bytes that were transferred.
    pub(crate) async fn search_references(&self, query: &str, limit: u32) -> Result<(Vec<Document>, u64)> {
        let s = self.research_settings()?;
        if !s.enabled {
            return Err(AtlasError::Unavailable("external reference search is switched off in the settings".into()));
        }
        let unavailable = |e: ConnectorError| AtlasError::Unavailable(e.to_string());
        let http = research_fetcher(self, &s).map_err(unavailable)?;
        let mut url = url_of(&s.base_url, "search/page").map_err(unavailable)?;
        url.query_pairs_mut().append_pair("q", query).append_pair("limit", &limit.to_string());
        let answer = http.get_json(url.as_str()).await.map_err(unavailable)?;
        let pages =
            answer["pages"].as_array().ok_or_else(|| AtlasError::Unavailable("unexpected answer of the reference search".into()))?;
        let origin = url.origin().ascii_serialization();
        let document = |p: &Value| {
            let key = p["key"].as_str()?;
            let mut link = reqwest_url(&origin)?;
            link.path_segments_mut().ok()?.extend(["wiki", key]);
            Some(Document {
                title: plain(p["title"].as_str()?, MAX_EXCERPT),
                url: link.into(),
                excerpt: plain(p["excerpt"].as_str().unwrap_or_default(), MAX_EXCERPT),
            })
        };
        Ok((pages.iter().filter_map(document).take(limit as usize).collect(), http.usage().snapshot().bytes))
    }
}

fn reqwest_url(s: &str) -> Option<reqwest::Url> {
    s.parse().ok()
}

fn url_of(base: &str, path: &str) -> Result<reqwest::Url, ConnectorError> {
    format!("{}/{path}", base.trim_end_matches('/')).parse().map_err(|e| ConnectorError::Config(format!("invalid address: {e}")))
}

fn research_fetcher(atlas: &Atlas, s: &ResearchSettings) -> Result<Fetcher, ConnectorError> {
    let host =
        url_of(&s.base_url, "")?.host_str().map(str::to_owned).ok_or_else(|| ConnectorError::Config("the address has no host".into()))?;
    Fetcher::new(atlas.0.network.clone(), vec![host], FetcherConfig { max_bytes: 2 * 1024 * 1024, ..Default::default() })
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn markup_becomes_plain_text() {
        assert_eq!(plain("The <span class=\"x\">Rhine</span> &amp; <script>alert(1)</script>Main", 99), "The Rhine & alert(1)Main");
    }
}
