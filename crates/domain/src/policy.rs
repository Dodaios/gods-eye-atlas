use crate::Record;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    /// Visible to the operator only.
    Private,
    /// Visible inside the operating organisation.
    Organization,
    /// Explicitly approved for sharing outside the organisation.
    Shared,
    Public,
}

/// Who is about to receive data. Every output path names its audience; there is no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    /// The operator's own interface on this installation.
    Operator,
    /// Someone else who is signed in to this installation.
    Member,
    /// A holder of an Atlas API key.
    ApiClient,
    /// A model running on this device or an operator-controlled host.
    LocalAi,
    /// A model or MCP client that sends data to a third party.
    ExternalAi,
    /// A file leaving the installation.
    Export,
    /// The public read-only website.
    PublicWeb,
}

/// What may be done with the data of one source. Rights are granted, never assumed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DataPolicy {
    pub classification: Classification,
    /// Days to keep records and revisions; `null` keeps them until the operator deletes them.
    pub retention_days: Option<u32>,
    pub redistribute: bool,
    pub ai_local: bool,
    pub ai_external: bool,
    pub export: bool,
    pub public_web: bool,
    /// When set, only these attribute names ever leave this installation's own interface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_fields: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the data policy of this source does not permit {0:?} access")]
pub struct Denied(pub Audience);

impl DataPolicy {
    /// Open data whose licence allows redistribution with attribution.
    pub fn open(retention_days: Option<u32>) -> Self {
        DataPolicy {
            classification: Classification::Public,
            retention_days,
            redistribute: true,
            ai_local: true,
            ai_external: true,
            export: true,
            public_web: true,
            approved_fields: None,
        }
    }

    /// The starting point for anything an operator connects: usable locally, shared with nobody.
    pub fn private() -> Self {
        DataPolicy {
            classification: Classification::Private,
            retention_days: None,
            redistribute: false,
            ai_local: false,
            ai_external: false,
            export: false,
            public_web: false,
            approved_fields: None,
        }
    }

    pub fn permits(&self, audience: Audience) -> Result<(), Denied> {
        let outside_ok = matches!(self.classification, Classification::Public | Classification::Shared);
        let ok = match audience {
            Audience::Operator => true,
            Audience::Member | Audience::ApiClient => self.classification != Classification::Private,
            Audience::LocalAi => self.ai_local,
            Audience::ExternalAi => self.ai_external && outside_ok,
            Audience::Export => self.export,
            Audience::PublicWeb => self.public_web && self.redistribute && self.classification == Classification::Public,
        };
        if ok { Ok(()) } else { Err(Denied(audience)) }
    }

    /// Whether `audience` may see this field, named as in [`DataPolicy::approved_fields`].
    pub fn reveals(&self, audience: Audience, field: &str) -> bool {
        let inside = matches!(audience, Audience::Operator | Audience::Member);
        self.permits(audience).is_ok() && (inside || self.approved_fields.as_ref().is_none_or(|a| a.iter().any(|f| f == field)))
    }

    /// Returns the record as `audience` may see it, or the refusal.
    pub fn project(&self, audience: Audience, mut record: Record) -> Result<Record, Denied> {
        self.permits(audience)?;
        if !matches!(audience, Audience::Operator | Audience::Member)
            && let Some(fields) = &self.approved_fields
        {
            record.attributes.retain(|k, _| fields.iter().any(|f| f == k));
            if !fields.iter().any(|f| f == "summary") {
                record.summary = None;
            }
            if !fields.iter().any(|f| f == "value") {
                record.value = None;
                record.unit = None;
                record.uncertainty = None;
            }
        }
        Ok(record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    const ALL: [Audience; 6] =
        [Audience::Operator, Audience::ApiClient, Audience::LocalAi, Audience::ExternalAi, Audience::Export, Audience::PublicWeb];

    #[test]
    fn private_data_reaches_nobody_but_the_operator() {
        let p = DataPolicy::private();
        for a in ALL {
            assert_eq!(p.permits(a).is_ok(), a == Audience::Operator, "{a:?}");
        }
    }

    #[test]
    fn a_public_web_flag_alone_does_not_publish_organisation_data() {
        let p = DataPolicy { classification: Classification::Organization, ..DataPolicy::open(None) };
        assert!(p.permits(Audience::PublicWeb).is_err());
        assert!(p.permits(Audience::ExternalAi).is_err());
        assert!(p.permits(Audience::ApiClient).is_ok());
    }

    #[test]
    fn unapproved_fields_are_removed_for_everyone_but_the_operator() {
        let now = Utc::now();
        let r = Record { summary: Some("internal note".into()), ..Record::new("s", "1", "road_closure", "A", now, now) }
            .with_attr("closure", "full")
            .with_attr("contact_phone", "secret");
        let p = DataPolicy { approved_fields: Some(vec!["closure".into()]), ..DataPolicy::open(None) };
        let seen = p.project(Audience::ApiClient, r.clone()).unwrap();
        assert_eq!(seen.attributes.keys().collect::<Vec<_>>(), ["closure"]);
        assert_eq!(seen.summary, None);
        assert!(p.reveals(Audience::ApiClient, "closure") && !p.reveals(Audience::ApiClient, "value"));
        assert!(p.reveals(Audience::Member, "value") && !DataPolicy::private().reveals(Audience::Member, "value"));
        assert_eq!(p.project(Audience::Operator, r.clone()).unwrap(), r);
    }
}
