use crate::*;
use atlas_domain::{Audience, Stream};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RecordFormat {
    #[default]
    Csv,
    Geojson,
    Json,
}

const MAX_ROWS: usize = 50_000;

impl Atlas {
    /// Records as a file. The licence and the wording it asks for travel with every row, because
    /// the file will be read where this application cannot add them.
    pub fn export_records(&self, viewer: &Viewer, filter: &RecordFilter, format: RecordFormat, actor: &str) -> Result<String> {
        let viewer = viewer.passing_to(Audience::Export);
        let mut rows = Vec::new();
        let mut cursor = filter.cursor.clone();
        let mut attribution = std::collections::BTreeMap::new();
        loop {
            let page = self.records(&viewer, &RecordFilter { cursor, limit: Some(1000), ..filter.clone() })?;
            attribution.extend(page.attribution.into_iter().map(|a| (a.source_id.clone(), a)));
            rows.extend(page.items);
            cursor = page.next;
            if cursor.is_none() || rows.len() >= MAX_ROWS {
                break;
            }
        }
        let mut a = Activity::new(Stream::System, actor, "export", format!("{} records exported", rows.len()), self.now());
        a.count = Some(rows.len() as u64);
        self.log(vec![a]);
        let internal = |e: serde_json::Error| AtlasError::Internal(e.to_string());
        Ok(match format {
            RecordFormat::Json => serde_json::to_string_pretty(
                &json!({"exported_at": self.now(), "attribution": attribution.values().collect::<Vec<_>>(), "records": rows}),
            )
            .map_err(internal)?,
            RecordFormat::Geojson => {
                let features: Vec<_> = rows
                    .iter()
                    .map(|r| {
                        let mut properties = serde_json::to_value(r)?;
                        let geometry = properties.as_object_mut().and_then(|o| o.remove("geometry"));
                        properties["attribution"] = json!(attribution.get(&r.record.source_id).map(|a| &a.text));
                        Ok(json!({"type": "Feature", "id": r.record.id, "geometry": geometry, "properties": properties}))
                    })
                    .collect::<Result<_, _>>()
                    .map_err(internal)?;
                serde_json::to_string(&json!({"type": "FeatureCollection", "features": features})).map_err(internal)?
            }
            RecordFormat::Csv => {
                let mut out = String::from(
                    "id,kind,title,event_time,value,unit,longitude,latitude,revision,source,retrieved_at,original,attributes,license,attribution,simulated\r\n",
                );
                for r in &rows {
                    let (r, revision, simulated) = (&r.record, r.revision, r.simulated);
                    let center = r.geometry.as_ref().map(|g| g.center());
                    let number = |v: Option<f64>| v.map(|v| v.to_string()).unwrap_or_default();
                    let source = attribution.get(&r.source_id);
                    let cells = [
                        text(&r.id),
                        text(&r.kind),
                        text(&r.title),
                        r.event_time.to_rfc3339(),
                        number(r.value),
                        text(r.unit.as_deref().unwrap_or_default()),
                        number(center.map(|c| c[0])),
                        number(center.map(|c| c[1])),
                        revision.to_string(),
                        text(&r.source_id),
                        r.retrieved_at.to_rfc3339(),
                        text(r.url.as_deref().unwrap_or_default()),
                        text(&serde_json::to_string(&r.attributes).map_err(internal)?),
                        text(source.map(|a| a.license.as_str()).unwrap_or_default()),
                        text(source.map(|a| a.text.as_str()).unwrap_or_default()),
                        simulated.to_string(),
                    ];
                    out.push_str(&cells.join(","));
                    out.push_str("\r\n");
                }
                out
            }
        })
    }
}

/// A quoted cell. A leading `=`, `+`, `-` or `@` would be run as a formula by a spreadsheet, and
/// these texts come from outside.
fn text(s: &str) -> String {
    let guard = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", s.replace('"', "\"\""))
}
