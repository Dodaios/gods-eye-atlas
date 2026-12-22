use crate::*;
use atlas_domain::{Audience, Stream};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PublishReport {
    pub files: usize,
    pub bytes: u64,
    pub sources: Vec<String>,
    /// Sources that were left out, with the reason.
    pub left_out: Vec<String>,
}

impl Atlas {
    /// Writes the data of the public website as static files. Only sources whose policy names the
    /// public web take part; boards, missions, keys, settings and the journal have no way in here,
    /// because this function never reads them.
    pub fn publish(&self, dir: &Path) -> Result<PublishReport> {
        let viewer = Viewer::new(Audience::PublicWeb);
        let mut out = Files { dir, files: 0, bytes: 0 };
        let mut report = PublishReport { files: 0, bytes: 0, sources: vec![], left_out: vec![] };
        for s in self.sources(&Viewer::OPERATOR)? {
            let id = s.descriptor.id.clone();
            if self.may_see(&viewer, &id) {
                report.sources.push(id);
            } else {
                report.left_out.push(format!("{id}: its policy does not name the public web"));
            }
        }
        let sources: Vec<Value> = self
            .sources(&viewer)?
            .into_iter()
            .map(|s| {
                // Errors may name internal addresses, and the visitor cannot act on them.
                json!({"id": s.descriptor.id, "name": s.descriptor.name, "provider": s.descriptor.provider, "provider_url": s.descriptor.provider_url,
                    "description": s.descriptor.description, "documentation_url": s.descriptor.documentation_url, "license": s.descriptor.license,
                    "coverage": s.descriptor.coverage, "kinds": s.descriptor.kinds, "known_limitations": s.descriptor.known_limitations, "simulated": false,
                    "update_interval_secs": s.descriptor.update_interval_secs, "freshness": s.descriptor.freshness,
                    "status": {"source_id": s.status.source_id, "state": s.status.state, "enabled": s.status.enabled, "last_success": s.status.last_success,
                               "data_timestamp": s.status.data_timestamp, "record_count": s.status.record_count}})
            })
            .collect();
        out.write("sources.json", &sources)?;
        let layers = self.layers(&viewer)?;
        out.write("layers.json", &layers)?;
        for l in &layers {
            out.write(&format!("layers/{}.json", l.spec.id), &self.layer_data(&viewer, &l.spec.id, &LayerQuery::default())?)?;
            // Everything the page can select, with its details.
            let f = RecordFilter {
                kinds: vec![l.spec.kind.clone()],
                source_ids: vec![l.source_id.clone()],
                from: l.spec.window_hours.map(|h| self.now() - Duration::hours(i64::from(h))),
                valid_at: l.spec.window_hours.is_none().then(|| self.now()),
                limit: Some(1000),
                ..Default::default()
            };
            let (mut records, mut cursor) = (Vec::new(), None);
            while records.len() < 5000 {
                let page = self.records(&viewer, &RecordFilter { cursor, ..f.clone() })?;
                records.extend(page.items);
                cursor = page.next;
                if cursor.is_none() {
                    break;
                }
            }
            out.write(&format!("records/{}.json", l.spec.id), &records)?;
        }
        let series = self.list_series(&viewer)?;
        out.write("series.json", &series)?;
        for s in &series {
            let q = storage::PointQuery { from: Some(self.now() - Duration::days(30)), latest_issue: true, ..Default::default() };
            out.write(&format!("series/{}.json", file_name(&s.id)), &self.series(&viewer, &s.id, &q)?)?;
        }
        let grids = self.grids(&viewer)?;
        out.write("grids.json", &grids)?;
        for g in &grids {
            out.write(
                &format!("grids/{}-{}.json", file_name(&g.metric), g.valid_at.format("%Y%m%dT%H")),
                &self.grid(&viewer, &g.metric, Some(g.valid_at))?,
            )?;
        }
        out.write("places.json", &places::all())?;
        out.write("meta.json", &json!({"generated_at": self.now(), "version": env!("CARGO_PKG_VERSION"), "attribution": self.attribution(report.sources.clone())}))?;
        (report.files, report.bytes) = (out.files, out.bytes);
        let mut a = Activity::new(
            Stream::System,
            "publisher",
            "publish",
            format!("Public snapshot written: {} files, {} sources", report.files, report.sources.len()),
            self.now(),
        );
        a.count = Some(report.files as u64);
        self.log(vec![a]);
        Ok(report)
    }
}

/// Series ids contain colons, which not every web server and file system accepts.
pub(crate) fn file_name(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

struct Files<'a> {
    dir: &'a Path,
    files: usize,
    bytes: u64,
}

impl Files<'_> {
    fn write(&mut self, name: &str, value: &impl Serialize) -> Result<()> {
        let path = self.dir.join(name);
        let fail = |e: std::io::Error| AtlasError::Internal(format!("{}: {e}", path.display()));
        let body = serde_json::to_vec(value).map_err(|e| AtlasError::Internal(e.to_string()))?;
        std::fs::create_dir_all(path.parent().unwrap_or(self.dir)).map_err(fail)?;
        // A visitor must never download half a file.
        let part = path.with_extension("part");
        std::fs::write(&part, &body).map_err(fail)?;
        std::fs::rename(&part, &path).map_err(fail)?;
        self.files += 1;
        self.bytes += body.len() as u64;
        Ok(())
    }
}
