use crate::{Db, Result, StorageError, ms};
use atlas_domain::{Grid, Timestamp};
use rusqlite::{OptionalExtension, params};

impl Db {
    /// Replaces all grids of the delivering source: a new model run supersedes the old one as a whole.
    pub fn replace_grids(&self, source_id: &str, grids: &[Grid]) -> Result<()> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM grids WHERE source_id = ?", [source_id])?;
        for g in grids {
            let bytes: Vec<u8> = g.values.iter().flat_map(|v| v.to_le_bytes()).collect();
            tx.execute(
                "INSERT INTO grids (id, source_id, metric, valid_at, issued, meta, data) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![g.id(), g.source_id, g.metric, ms(g.valid_at), ms(g.issued), serde_json::to_string(g)?, bytes],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Descriptions without values.
    pub fn list_grids(&self) -> Result<Vec<Grid>> {
        let conn = self.read();
        let mut st = conn.prepare_cached("SELECT meta FROM grids ORDER BY metric, valid_at")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|m| read_meta(&m?)).collect()
    }

    /// The grid of a metric whose valid time is closest to `at`.
    pub fn grid(&self, metric: &str, at: Timestamp) -> Result<Grid> {
        let row = self
            .read()
            .prepare_cached("SELECT meta, data FROM grids WHERE metric = ? ORDER BY abs(valid_at - ?) LIMIT 1")?
            .query_row(params![metric, ms(at)], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .optional()?;
        let (meta, data) = row.ok_or_else(|| StorageError::NotFound(format!("grid {metric}")))?;
        let mut g = read_meta(&meta)?;
        g.values = data.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        Ok(g)
    }
}

fn read_meta(meta: &str) -> Result<Grid> {
    Ok(serde_json::from_str(meta)?)
}
