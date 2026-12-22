use crate::{Db, Result, StorageError, ms, ts};
use atlas_domain::{Point, Series, SeriesBatch, Timestamp};
use rusqlite::{OptionalExtension, params};

#[derive(Debug, Clone, Default)]
pub struct PointQuery {
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    pub as_of: Option<Timestamp>,
    /// For forecasts: only the newest issue known (at `as_of`). Otherwise all issues are returned.
    pub latest_issue: bool,
}

/// Observations have no issue time; the column is part of the key and must not be null.
const NO_ISSUE: i64 = i64::MIN;

impl Db {
    /// Adds new points and keeps replaced values as revisions. Returns the number of points that
    /// were new or changed.
    pub fn ingest_series(&self, batches: &[SeriesBatch], now: Timestamp) -> Result<usize> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        let mut changed = 0;
        for b in batches {
            let s = &b.series;
            let sid: i64 = tx
                .prepare_cached("INSERT INTO series (id, source_id, payload) VALUES (?1, ?2, ?3) ON CONFLICT (id) DO UPDATE SET payload = ?3 RETURNING sid")?
                .query_row(params![s.id, s.source_id, serde_json::to_string(s)?], |r| r.get(0))?;
            let mut find = tx.prepare_cached("SELECT value, p10, p90, known_from FROM points WHERE sid = ? AND issued = ? AND at = ?")?;
            let mut keep = tx.prepare_cached("INSERT OR REPLACE INTO point_revisions (sid, issued, at, known_from, known_to, value, p10, p90) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")?;
            let mut put = tx.prepare_cached(
                "INSERT OR REPLACE INTO points (sid, issued, at, value, p10, p90, known_from) VALUES (?, ?, ?, ?, ?, ?, ?)",
            )?;
            for p in b.points.iter().filter(|p| p.value.is_finite()) {
                let (issued, at) = (p.issued.map_or(NO_ISSUE, ms), ms(p.at));
                let old = find
                    .query_row(params![sid, issued, at], |r| {
                        Ok((r.get::<_, f64>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, Option<f64>>(2)?, r.get::<_, i64>(3)?))
                    })
                    .optional()?;
                if let Some((value, p10, p90, known_from)) = old {
                    if (value, p10, p90) == (p.value, p.p10, p.p90) {
                        continue;
                    }
                    keep.execute(params![sid, issued, at, known_from, ms(now).max(known_from + 1), value, p10, p90])?;
                }
                put.execute(params![sid, issued, at, p.value, p.p10, p.p90, ms(now)])?;
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn list_series(&self) -> Result<Vec<Series>> {
        let conn = self.read();
        let mut st = conn.prepare_cached("SELECT payload FROM series ORDER BY id")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|p| Ok(serde_json::from_str(&p?)?)).collect()
    }

    pub fn series(&self, id: &str) -> Result<Series> {
        let p: Option<String> = self.read().query_row("SELECT payload FROM series WHERE id = ?", [id], |r| r.get(0)).optional()?;
        Ok(serde_json::from_str(&p.ok_or_else(|| StorageError::NotFound(format!("series {id}")))?)?)
    }

    /// Points in order of issue, then target time.
    pub fn points(&self, series_id: &str, q: &PointQuery) -> Result<Vec<Point>> {
        let conn = self.read();
        let known = q.as_of.map_or(i64::MAX, ms);
        let mut st = conn.prepare_cached(
            "WITH s AS (SELECT sid FROM series WHERE id = ?1),
             p AS (SELECT issued, at, value, p10, p90 FROM points WHERE sid = (SELECT sid FROM s) AND at BETWEEN ?2 AND ?3 AND known_from <= ?4
                   UNION ALL
                   SELECT issued, at, value, p10, p90 FROM point_revisions
                   WHERE sid = (SELECT sid FROM s) AND at BETWEEN ?2 AND ?3 AND known_from <= ?4 AND known_to > ?4)
             SELECT * FROM p WHERE NOT ?5 OR issued = (SELECT max(issued) FROM p) ORDER BY issued, at",
        )?;
        let args = params![series_id, q.from.map_or(i64::MIN, ms), q.to.map_or(i64::MAX, ms), known, q.latest_issue];
        let rows = st.query_map(args, |r| {
            let issued: i64 = r.get(0)?;
            Ok(Point {
                at: ts(r.get(1)?),
                issued: (issued != NO_ISSUE).then(|| ts(issued)),
                value: r.get(2)?,
                p10: r.get(3)?,
                p90: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
