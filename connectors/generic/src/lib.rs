//! Connects a source from a [`Manifest`] alone: no code, no scripts, no expressions.
//!
//! The manifest names the address, the format, where each value sits in the response, and what may
//! be done with the data. The same mapping reads a fetched response and an imported file.

mod manifest;
mod parse;

pub use manifest::*;
pub use parse::{outline, parse};

use atlas_connector::domain::SourceDescriptor;
use atlas_connector::{Connector, ConnectorError, FetchContext, FetchOutcome, Fetched, async_trait};

pub struct GenericConnector {
    manifest: Manifest,
    descriptor: SourceDescriptor,
}

impl GenericConnector {
    pub fn new(manifest: Manifest) -> Result<Self, ConnectorError> {
        manifest.validate()?;
        Ok(GenericConnector { descriptor: manifest.descriptor(), manifest })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
}

#[async_trait]
impl Connector for GenericConnector {
    fn descriptor(&self) -> &SourceDescriptor {
        &self.descriptor
    }

    async fn fetch(&self, ctx: &FetchContext) -> Result<FetchOutcome, ConnectorError> {
        let Some(r) = &self.manifest.request else {
            return Err(ConnectorError::Config("this source has no address; import a file instead".into()));
        };
        match ctx.http.get_if_changed(&r.url).await? {
            Fetched::NotModified => Ok(FetchOutcome::NotModified),
            Fetched::Body(b) => match parse(&self.manifest, &b, ctx.now) {
                Ok(batch) => Ok(FetchOutcome::Updated(batch)),
                Err(e) => {
                    // The next request must bring the document again, not a "not modified".
                    ctx.http.forget(&r.url);
                    Err(e)
                }
            },
        }
    }
}
