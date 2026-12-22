//! The shared vocabulary of God's Eye Atlas.
//!
//! This crate performs no IO. Connectors produce these types, storage persists them, and every
//! interface (REST, MCP, desktop, public export) reads them through the same permission rules.

mod access;
mod activity;
mod board;
mod geo;
mod grid;
mod mission;
mod moving;
mod policy;
mod record;
mod series;
mod source;

pub use access::{ApiAccess, ApiKey, Integration, IntegrationState, Role, Scope, User};
pub use activity::{Activity, Outcome, Stream};
pub use board::{Board, BoardContent, BoardEdge, BoardNode, EvidenceClass, EvidenceStatus, NodeType, Relation};
pub use geo::{BBox, GeoError, Geometry, haversine_km, normalize_longitude};
pub use grid::Grid;
pub use mission::{BudgetUsed, Finding, Mission, MissionBudget, MissionState, MissionStep, Owner, StepStatus};
pub use moving::Moving;
pub use policy::{Audience, Classification, DataPolicy, Denied};
pub use record::{Record, RecordStatus, Revision, kinds};
pub use series::{Point, Series, SeriesBatch, SeriesKind};
pub use source::{
    Auth, Coverage, Freshness, Keeps, LayerSpec, LayerStyle, License, Lifecycle, OnDemand, SourceDescriptor, SourceState, SourceStatus,
    StateInput, ZoomRule, derive_state,
};

pub use chrono::{DateTime, Duration, Utc};

/// Every timestamp inside the platform is UTC; connectors convert at the boundary.
pub type Timestamp = DateTime<Utc>;
