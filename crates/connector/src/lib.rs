//! Everything a data connector needs, and nothing else.
//!
//! A connector describes its source with a [`SourceDescriptor`] and turns the provider's response
//! into a [`Batch`]. It never opens its own connections: the [`Fetcher`] it is given only reaches
//! the hosts the descriptor names, honours the offline switch, and applies the provider's limits.

mod fetcher;
mod network;

pub use async_trait::async_trait;
pub use atlas_domain as domain;
pub use fetcher::{Fetched, Fetcher, FetcherConfig, redact_url};
pub use network::{NetworkPolicy, Place, Usage, UsageSnapshot, place_of};

use atlas_domain::{BBox, Grid, Moving, Record, SeriesBatch, SourceDescriptor, Timestamp};
use std::time::Duration;

#[derive(Debug, Clone, thiserror::Error)]
pub enum ConnectorError {
    #[error("network use is switched off")]
    Offline,
    #[error("host {0} is not on this connector's allow-list")]
    HostNotAllowed(String),
    #[error("{url} answered HTTP {status}")]
    Http { status: u16, url: String },
    #[error("the provider asked us to slow down")]
    RateLimited { retry_after: Option<Duration> },
    #[error("request timed out")]
    Timeout,
    #[error("connection failed: {0}")]
    Network(String),
    #[error("response is larger than the {0} byte limit")]
    TooLarge(usize),
    /// The provider's format is not what the connector was written for. The last valid data is kept.
    #[error("unexpected response format: {0}")]
    Schema(String),
    #[error("configuration problem: {0}")]
    Config(String),
}

impl ConnectorError {
    pub fn schema(msg: impl std::fmt::Display) -> Self {
        ConnectorError::Schema(msg.to_string())
    }

    /// Whether trying again shortly could help.
    pub fn is_transient(&self) -> bool {
        match self {
            ConnectorError::Timeout | ConnectorError::Network(_) | ConnectorError::RateLimited { .. } => true,
            ConnectorError::Http { status, .. } => *status >= 500 || *status == 429,
            _ => false,
        }
    }
}

/// The normalised content of one successful refresh.
#[derive(Debug, Clone, Default)]
pub struct Batch {
    pub records: Vec<Record>,
    pub series: Vec<SeriesBatch>,
    pub grids: Vec<Grid>,
    /// Only from sources that keep nothing.
    pub moving: Vec<Moving>,
    /// Time of the newest data in the response, as stated by the provider.
    pub data_timestamp: Option<Timestamp>,
    /// Items that were skipped because they failed validation, with the reason.
    pub rejected: Vec<String>,
    /// The response lists everything there is: what it no longer has is over.
    pub complete: bool,
    /// Keys of skipped items. They are still listed, so nothing about them is over.
    pub unread_keys: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum FetchOutcome {
    /// The provider confirmed that nothing changed.
    NotModified,
    Updated(Batch),
}

pub struct FetchContext {
    pub http: Fetcher,
    pub now: Timestamp,
}

#[async_trait]
pub trait Connector: Send + Sync {
    fn descriptor(&self) -> &SourceDescriptor;

    /// Everything the source has. Sources with [`SourceDescriptor::on_demand`] are never asked for
    /// that and need not implement it.
    async fn fetch(&self, _ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        Err(ConnectorError::Config("this source is only asked for the part being looked at".into()))
    }

    /// Everything inside `area`, one cell of [`SourceDescriptor::on_demand`].
    async fn fetch_area(&self, _ctx: &FetchContext, _area: BBox) -> Result<FetchOutcome, ConnectorError> {
        Err(ConnectorError::Config("this source cannot be asked for a part".into()))
    }
}
