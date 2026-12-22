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
    /// One of the map's marker shapes: `circle`, `ring`, `diamond`, `square`, `triangle`, `bar`, `plane`.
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
