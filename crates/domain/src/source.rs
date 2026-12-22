use crate::{BBox, DataPolicy, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct License {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The exact text the provider requires next to the data.
    pub attribution: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Coverage {
    pub description: String,
    /// Where the source can report at all. Outside it, absence of data means "no coverage".
    pub bbox: BBox,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Auth {
    None,
    /// The secret's name in the credential store; never the secret itself.
    ApiKey {
        header: String,
        secret: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Lifecycle {
    Foundation,
    Pilot,
    Ready,
    Expansion,
    RequiresReview,
    RequiresCredentials,
    LinkOnly,
    Disabled,
}

/// Age limits of the newest data, judged against what this source normally delivers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Freshness {
    pub current_within_secs: u64,
    pub stale_after_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerStyle {
    /// Accent colour as `#rrggbb`.
    pub color: String,
    /// One of the map's marker shapes: `circle`, `ring`, `diamond`, `square`, `triangle`, `bar`, `plane`,
    /// `camera`, `drop`, `flame`, `wind`.
    pub shape: String,
    /// `[value, radius in px]` pairs; empty means a fixed size.
    #[serde(default)]
    pub radius_by_value: Vec<[f64; 2]>,
    /// `[value, colour]` pairs; empty means the accent colour.
    #[serde(default)]
    pub color_by_value: Vec<(f64, String)>,
}

/// How one kind of record is drawn. The map renders from this alone, so a new source needs no
/// change to the interface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LayerSpec {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub group: String,
    pub style: LayerStyle,
    pub visible_by_default: bool,
    /// Default time window in hours for events; `null` shows whatever is currently valid.
    #[serde(default)]
    pub window_hours: Option<u32>,
    /// What is seen at which distance.
    #[serde(default)]
    pub zoom: ZoomRule,
}

/// From far away only what matters for the whole Earth is shown; the closer one looks, the more
/// appears. Zoom 0 is the whole Earth, 4 a continent, 7 a region, 10 a city, 14 a street.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ZoomRule {
    /// The layer appears from this zoom on. Layers that begin later than 4 are only ever asked for
    /// in the part of the Earth being looked at.
    pub from: f64,
    /// `[zoom, smallest value]` pairs in rising order: from that zoom on, entries of at least that
    /// value are shown. Empty means all of them.
    pub min_value: Vec<[f64; 2]>,
    /// This layer gives way as soon as the named one has something to show for the same place.
    pub replaced_by: Option<String>,
}

impl ZoomRule {
    pub fn from(zoom: f64) -> Self {
        ZoomRule { from: zoom, ..Default::default() }
    }
}

/// What this installation keeps of a source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Keeps {
    /// Every version of every entry, so that the past can be shown as it was known.
    #[default]
    Versions,
    /// Only the newest state. For networks of thousands of stations whose every value would be a
    /// new version.
    Latest,
    /// Nothing: what the source reports lives in memory until the next report and is never written
    /// down. For everything that moves, so that nobody's way can be followed afterwards.
    Nothing,
}

/// Asked only about the part of the Earth somebody is looking at, and only while they do.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OnDemand {
    /// Side of the square cells in degrees that are asked for. The same cell is asked for once,
    /// however many people look at it.
    pub cell_deg: f64,
    /// An answer counts as fresh for this long.
    pub keep_secs: u64,
    /// Requests this installation makes in one day at most.
    pub per_day: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub provider: String,
    pub provider_url: String,
    pub description: String,
    pub documentation_url: String,
    pub license: License,
    pub coverage: Coverage,
    pub kinds: Vec<String>,
    /// How often to refresh by default. Never below `min_interval_secs`.
    pub update_interval_secs: u64,
    /// The provider's published limit.
    pub min_interval_secs: u64,
    pub auth: Auth,
    /// The only hosts the connector may contact.
    pub hosts: Vec<String>,
    pub policy: DataPolicy,
    pub freshness: Freshness,
    pub layers: Vec<LayerSpec>,
    pub lifecycle: Lifecycle,
    /// True for demonstration data. It is labelled SIMULATED everywhere and never published.
    #[serde(default)]
    pub simulated: bool,
    #[serde(default)]
    pub keeps: Keeps,
    /// `null` for sources that are asked for everything on a schedule.
    #[serde(default)]
    pub on_demand: Option<OnDemand>,
    #[serde(default)]
    pub known_limitations: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SourceState {
    /// Refreshed on schedule and the provider's newest data is as fresh as it gets.
    Live,
    /// Within the normal publication rhythm of a slower source.
    Current,
    Delayed,
    Stale,
    /// Network use is switched off; stored data is shown with its age.
    Offline,
    /// The source has never delivered, or is failing without stored data.
    Unavailable,
    /// Enabled, waiting for its first refresh.
    Pending,
    NoCoverage,
    Disabled,
    Simulated,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceStatus {
    pub source_id: String,
    pub state: SourceState,
    pub enabled: bool,
    pub last_attempt: Option<Timestamp>,
    pub last_success: Option<Timestamp>,
    /// Time of the newest data the provider delivered.
    pub data_timestamp: Option<Timestamp>,
    pub data_age_secs: Option<i64>,
    pub next_refresh: Option<Timestamp>,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
    pub record_count: u64,
    /// Requests are suspended until this time after repeated failures.
    pub suspended_until: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy)]
pub struct StateInput {
    pub enabled: bool,
    pub simulated: bool,
    pub offline: bool,
    pub now: Timestamp,
    pub last_attempt: Option<Timestamp>,
    pub last_success: Option<Timestamp>,
    pub data_timestamp: Option<Timestamp>,
    pub interval_secs: u64,
    pub freshness: Freshness,
}

/// The one place where freshness is judged, so every interface agrees.
pub fn derive_state(i: StateInput) -> SourceState {
    if !i.enabled {
        return SourceState::Disabled;
    }
    if i.simulated {
        return SourceState::Simulated;
    }
    if i.offline {
        return SourceState::Offline;
    }
    let Some(success) = i.last_success else {
        return if i.last_attempt.is_some() { SourceState::Unavailable } else { SourceState::Pending };
    };
    let age = (i.now - i.data_timestamp.unwrap_or(success)).num_seconds().max(0) as u64;
    let since_success = (i.now - success).num_seconds().max(0) as u64;
    // Not having heard from the provider ages the data too, whatever its own timestamp says.
    let missed_refreshes = since_success > i.interval_secs.saturating_mul(3).max(120);
    if age > i.freshness.stale_after_secs || since_success > i.freshness.stale_after_secs {
        SourceState::Stale
    } else if age > i.freshness.current_within_secs || missed_refreshes {
        SourceState::Delayed
    } else if i.interval_secs <= 900 {
        SourceState::Live
    } else {
        SourceState::Current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    fn input(now: Timestamp) -> StateInput {
        StateInput {
            enabled: true,
            simulated: false,
            offline: false,
            now,
            last_attempt: Some(now),
            last_success: Some(now),
            data_timestamp: Some(now),
            interval_secs: 60,
            freshness: Freshness { current_within_secs: 3600, stale_after_secs: 86_400 },
        }
    }

    #[test]
    fn states_follow_age_and_contact() {
        let now = Utc::now();
        let i = input(now);
        assert_eq!(derive_state(i), SourceState::Live);
        assert_eq!(derive_state(StateInput { interval_secs: 21_600, ..i }), SourceState::Current);
        assert_eq!(derive_state(StateInput { data_timestamp: Some(now - Duration::hours(2)), ..i }), SourceState::Delayed);
        assert_eq!(derive_state(StateInput { data_timestamp: Some(now - Duration::hours(30)), ..i }), SourceState::Stale);
        // The provider's data looks fresh, but we have not reached it for ten minutes.
        assert_eq!(derive_state(StateInput { last_success: Some(now - Duration::minutes(10)), ..i }), SourceState::Delayed);
        assert_eq!(derive_state(StateInput { last_success: None, ..i }), SourceState::Unavailable);
        assert_eq!(derive_state(StateInput { last_success: None, last_attempt: None, ..i }), SourceState::Pending);
    }

    #[test]
    fn simulated_offline_and_disabled_never_look_live() {
        let i = input(Utc::now());
        assert_eq!(derive_state(StateInput { simulated: true, ..i }), SourceState::Simulated);
        assert_eq!(derive_state(StateInput { offline: true, ..i }), SourceState::Offline);
        assert_eq!(derive_state(StateInput { enabled: false, simulated: true, ..i }), SourceState::Disabled);
    }
}
