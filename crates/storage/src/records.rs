use crate::{Db, Result, StorageError, ms, ts};
use atlas_domain::{BBox, Record, RecordStatus, Revision, Timestamp};
use rusqlite::types::Value as Sql;
use rusqlite::{OptionalExtension, Transaction, params, params_from_iter};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Filters for records. Empty lists mean "no restriction".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordQuery {
    pub kinds: Vec<String>,
    /// `None` is unrestricted; `Some(vec![])` matches nothing. Permission checks rely on that.
    pub source_ids: Option<Vec<String>>,
    pub bbox: Option<BBox>,
    pub from: Option<Timestamp>,
    pub to: Option<Timestamp>,
    /// Only records whose validity period contains this time; records without one always match.
    pub valid_at: Option<Timestamp>,
    /// Reconstructs what this installation knew at that time.
    pub as_of: Option<Timestamp>,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub text: Option<String>,
    pub include_withdrawn: bool,
    pub limit: Option<usize>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordHit {
    pub record: Record,
    pub revision: u32,
    pub known_from: Timestamp,
    /// When the provider last confirmed this content.
    pub verified_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub items: Vec<RecordHit>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    New,
    Revised,
    Withdrawn,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub kind: ChangeKind,
    pub record: Record,
    pub revision: u32,
    pub changed: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IngestReport {
    pub unchanged: usize,
    /// Older statements that arrived after newer ones and were ignored.
    pub out_of_order: usize,
    pub changes: Vec<Change>,
}

/// Aggregate of one map cell.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Bin {
    pub lon: f64,
    pub lat: f64,
    pub count: u64,
    pub max_value: Option<f64>,
}

const MAX_LIMIT: usize = 50_000;

impl Db {
    /// Stores a refresh. Content that did not change only updates `verified_at`; changed content
    /// becomes a new revision and the old one stays readable.
    pub fn ingest_records(&self, records: &[Record], now: Timestamp) -> Result<IngestReport> {
        self.ingest(records, now, true)
    }

    /// Like [`Db::ingest_records`], but what was there before is overwritten and forgotten.
    pub fn ingest_latest(&self, records: &[Record], now: Timestamp) -> Result<IngestReport> {
        self.ingest(records, now, false)
    }

    fn ingest(&self, records: &[Record], now: Timestamp, versions: bool) -> Result<IngestReport> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        let mut report = IngestReport::default();
        for r in records {
            ingest_one(&tx, r, now, versions, &mut report)?;
        }
        tx.commit()?;
        Ok(report)
    }

    pub fn query_records(&self, q: &RecordQuery) -> Result<Page> {
        let limit = q.limit.unwrap_or(1000).clamp(1, MAX_LIMIT);
        let (sql, args) = page(q, limit + 1)?;
        let conn = self.read();
        let mut st = conn.prepare_cached(&sql)?;
        let mut rows = st.query(params_from_iter(args))?;
        let mut items = Vec::new();
        let mut last = None;
        let mut next = None;
        while let Some(row) = rows.next()? {
            if items.len() == limit {
                next = last.map(|(t, rid): (i64, i64)| format!("{t}.{rid}"));
                break;
            }
            last = Some((row.get(5)?, row.get(4)?));
            items.push(RecordHit {
                record: serde_json::from_str(row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?)?,
                revision: row.get(1)?,
                known_from: ts(row.get(2)?),
                verified_at: ts(row.get(3)?),
            });
        }
        Ok(Page { items, next })
    }

    pub fn count_records(&self, q: &RecordQuery) -> Result<u64> {
        if let Some(ids) = &q.source_ids
            && *q == (RecordQuery { source_ids: q.source_ids.clone(), ..Default::default() })
        {
            let sql = format!("SELECT coalesce(sum(n), 0) FROM record_counts WHERE source_id IN ({})", marks(ids.len()));
            return Ok(self.read().prepare_cached(&sql)?.query_row(params_from_iter(ids), |r| r.get(0))?);
        }
        let Parts { from, filter, args } = parts(q)?;
        let sql = format!("SELECT count(*) FROM {from} WHERE {filter}");
        Ok(self.read().prepare_cached(&sql)?.query_row(params_from_iter(args), |r| r.get(0))?)
    }

    /// Counts per map cell, for densities that would be too many single markers.
    pub fn bin_records(&self, q: &RecordQuery, cell_deg: f64) -> Result<Vec<Bin>> {
        let cell = cell_deg.clamp(0.05, 45.0);
        let Parts { from, filter, mut args } = parts(&RecordQuery { cursor: None, ..q.clone() })?;
        args.extend([cell.into(), cell.into()]);
        let sql = format!(
            "SELECT avg(t.lon), avg(t.lat), count(*), max(t.value) FROM {from} WHERE {filter} AND t.lon IS NOT NULL
             GROUP BY CAST((t.lon + 180) / ? AS INTEGER), CAST((t.lat + 90) / ? AS INTEGER)"
        );
        let conn = self.read();
        let mut st = conn.prepare_cached(&sql)?;
        let rows =
            st.query_map(params_from_iter(args), |r| Ok(Bin { lon: r.get(0)?, lat: r.get(1)?, count: r.get(2)?, max_value: r.get(3)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn record(&self, id: &str) -> Result<RecordHit> {
        self.read()
            .prepare_cached("SELECT payload, revision, known_from, verified_at FROM records WHERE id = ?")?
            .query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .optional()?
            .map(|(p, revision, k, v)| Ok(RecordHit { record: serde_json::from_str(&p)?, revision, known_from: ts(k), verified_at: ts(v) }))
            .unwrap_or_else(|| Err(StorageError::NotFound(format!("record {id}"))))
    }

    /// All revisions, oldest first.
    pub fn revisions(&self, id: &str) -> Result<Vec<Revision>> {
        let conn = self.read();
        let mut st = conn.prepare_cached(
            "SELECT v.revision, v.known_from, v.known_to, v.payload, v.changed FROM record_revisions v JOIN records r USING (rid) WHERE r.id = ?1
             UNION ALL SELECT revision, known_from, NULL, payload, changed FROM records WHERE id = ?1 ORDER BY 1",
        )?;
        let rows = st.query_map([id], |r| {
            Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (revision, from, to, payload, changed) = row?;
            out.push(Revision {
                revision,
                known_from: ts(from),
                known_to: to.map(ts),
                record: serde_json::from_str(&payload)?,
                changed: serde_json::from_str(&changed)?,
            });
        }
        if out.is_empty() { Err(StorageError::NotFound(format!("record {id}"))) } else { Ok(out) }
    }

    /// The moment from which `as_of` can say something about each of these sources. Sources that
    /// never stored anything are missing.
    pub fn since(&self, source_ids: &[String]) -> Result<Vec<(String, Timestamp)>> {
        let sql =
            format!("SELECT source_id, since FROM record_counts WHERE since IS NOT NULL AND source_id IN ({})", marks(source_ids.len()));
        let conn = self.read();
        let mut st = conn.prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(source_ids), |r| Ok((r.get(0)?, ts(r.get(1)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The first moment about which anything is known.
    pub fn knowledge_since(&self) -> Result<Option<Timestamp>> {
        Ok(self.read().prepare_cached("SELECT min(since) FROM record_counts")?.query_row([], |r| r.get::<_, Option<i64>>(0))?.map(ts))
    }

    /// Marks everything of a source as withdrawn that a complete new list no longer has.
    pub fn withdraw_missing(&self, source_id: &str, listed: &HashSet<&str>, now: Timestamp) -> Result<IngestReport> {
        let gone = {
            let conn = self.read();
            let mut st = conn.prepare_cached("SELECT payload FROM records WHERE source_id = ? AND withdrawn = 0")?;
            let rows = st.query_map([source_id], |r| r.get::<_, String>(0))?;
            let mut gone = Vec::new();
            for payload in rows {
                let r: Record = serde_json::from_str(&payload?)?;
                if !listed.contains(r.id.as_str()) {
                    // The provider says nothing more about it, so there is no newer publication time.
                    gone.push(Record { status: RecordStatus::Withdrawn, retrieved_at: now, published_at: None, ..r });
                }
            }
            gone
        };
        self.ingest_records(&gone, now)
    }

    /// Notes that a provider has confirmed everything of a source without sending it again.
    pub fn confirm(&self, source_id: &str, now: Timestamp) -> Result<usize> {
        Ok(self.write().execute("UPDATE records SET verified_at = ?2 WHERE source_id = ?1", rusqlite::params![source_id, ms(now)])?)
    }

    /// Permanently removes everything of a source that a complete new list no longer has, or that
    /// nothing has confirmed since `since`. For sources of which only the newest state is kept.
    pub fn forget(&self, source_id: &str, listed: Option<&HashSet<&str>>, since: Option<Timestamp>) -> Result<usize> {
        let mut n = 0;
        if let Some(t) = since {
            n += self.delete_where("source_id = ?1 AND verified_at < ?2", &[&source_id, &ms(t)], None)?;
        }
        if let Some(listed) = listed {
            let gone: Vec<i64> = {
                let conn = self.read();
                let mut st = conn.prepare_cached("SELECT id, rid FROM records WHERE source_id = ?")?;
                let rows = st.query_map([source_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
                let all = rows.collect::<rusqlite::Result<Vec<_>>>()?;
                all.into_iter().filter(|(id, _)| !listed.contains(id.as_str())).map(|(_, rid)| rid).collect()
            };
            for some in gone.chunks(500) {
                let list = some.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
                n += self.delete_where(&format!("rid IN ({list})"), &[], None)?;
            }
        }
        Ok(n)
    }

    /// Permanently removes everything one source delivered.
    pub fn delete_source_data(&self, source_id: &str) -> Result<usize> {
        self.delete_where("source_id = ?1", &[&source_id], Some(source_id))
    }

    /// Applies a retention period; counts by event time.
    pub fn delete_records_before(&self, source_id: &str, before: Timestamp) -> Result<usize> {
        self.delete_where("source_id = ?1 AND event_time < ?2", &[&source_id, &ms(before)], None)
    }

    fn delete_where(&self, condition: &str, args: &[&dyn rusqlite::ToSql], series_of: Option<&str>) -> Result<usize> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        for table in ["record_box", "record_text"] {
            let key = if table == "record_text" { "rowid" } else { "rid" };
            tx.execute(&format!("DELETE FROM {table} WHERE {key} IN (SELECT rid FROM records WHERE {condition})"), args)?;
        }
        let n = tx.execute(&format!("DELETE FROM records WHERE {condition}"), args)?;
        if let Some(source) = series_of {
            tx.execute("DELETE FROM record_counts WHERE source_id = ?", [source])?;
            tx.execute("DELETE FROM series WHERE source_id = ?", [source])?;
            tx.execute("DELETE FROM grids WHERE source_id = ?", [source])?;
            tx.execute("DELETE FROM activity WHERE source_id = ? AND stream = 'event'", [source])?;
        }
        tx.commit()?;
        Ok(n)
    }
}

/// Everything a search can find in a record, apart from its title.
fn searchable(r: &Record) -> String {
    let mut out = String::new();
    for s in r.attributes.values().filter_map(|v| v.as_str()).chain(r.summary.as_deref()).chain([r.kind.as_str()]) {
        out.push_str(s);
        out.push(' ');
    }
    out
}

fn ingest_one(tx: &Transaction, r: &Record, now: Timestamp, versions: bool, report: &mut IngestReport) -> Result<()> {
    let hash = r.content_hash();
    let current = tx
        .prepare_cached("SELECT rid, revision, hash, known_from, payload, changed FROM records WHERE id = ?")?
        .query_row([&r.id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
            ))
        })
        .optional()?;
    let withdrawn = r.status == RecordStatus::Withdrawn;
    let payload = serde_json::to_string(r)?;
    let bbox = r.geometry.as_ref().map(|g| g.bbox());
    let middle = bbox.map(|b| [(b.west + b.east) / 2.0, (b.south + b.north) / 2.0]);
    let row = |rid: Option<i64>, revision: u32, changed: &str| -> Result<i64> {
        tx.prepare_cached(
            "INSERT INTO records (rid, id, source_id, kind, event_time, valid_from, valid_to, value, withdrawn, revision, known_from, verified_at, hash, payload, changed, lon, lat)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT (rid) DO UPDATE SET kind = ?4, event_time = ?5, valid_from = ?6, valid_to = ?7, value = ?8, withdrawn = ?9, revision = ?10,
                 known_from = ?11, verified_at = ?11, hash = ?12, payload = ?13, changed = ?14, lon = ?15, lat = ?16",
        )?
        .execute(params![
            rid, r.id, r.source_id, r.kind, ms(r.event_time), r.valid_from.map(ms), r.valid_to.map(ms), r.value, withdrawn, revision, ms(now), hash, payload, changed,
            middle.map(|m| m[0]), middle.map(|m| m[1])
        ])?;
        Ok(rid.unwrap_or_else(|| tx.last_insert_rowid()))
    };
    let (rid, change) = match current {
        None => (row(None, 1, "[]")?, Change { kind: ChangeKind::New, record: r.clone(), revision: 1, changed: vec![] }),
        Some((rid, _, old_hash, ..)) if old_hash == hash => {
            tx.prepare_cached("UPDATE records SET verified_at = ? WHERE rid = ?")?.execute(params![ms(now), rid])?;
            report.unchanged += 1;
            return Ok(());
        }
        Some((rid, revision, _, known_from, old_payload, old_changed)) => {
            let old: Record = serde_json::from_str(&old_payload)?;
            if let (Some(new), Some(prev)) = (r.published_at, old.published_at)
                && new < prev
            {
                report.out_of_order += 1;
                return Ok(());
            }
            let changed = old.changed_fields(r);
            if !versions {
                row(Some(rid), 1, "[]")?;
                report.changes.push(Change { kind: ChangeKind::Revised, record: r.clone(), revision: 1, changed });
                // Thousands of stations report new values at the same place and with the same words.
                if old.geometry == r.geometry && old.title == r.title && searchable(&old) == searchable(r) {
                    return Ok(());
                }
                tx.prepare_cached("DELETE FROM record_text WHERE rowid = ?")?.execute([rid])?;
                tx.prepare_cached("DELETE FROM record_box WHERE rid = ?")?.execute([rid])?;
                return index(tx, rid, r);
            }
            // Two revisions within one millisecond still need distinct, ordered periods.
            let known_to = ms(now).max(known_from + 1);
            tx.prepare_cached(
                "INSERT INTO record_revisions (rid, revision, known_from, known_to, payload, changed) VALUES (?, ?, ?, ?, ?, ?)",
            )?
            .execute(params![rid, revision, known_from, known_to, old_payload, old_changed])?;
            row(Some(rid), revision + 1, &serde_json::to_string(&changed)?)?;
            let kind = if withdrawn && old.status == RecordStatus::Active { ChangeKind::Withdrawn } else { ChangeKind::Revised };
            tx.prepare_cached("DELETE FROM record_text WHERE rowid = ?")?.execute([rid])?;
            tx.prepare_cached("DELETE FROM record_box WHERE rid = ?")?.execute([rid])?;
            (rid, Change { kind, record: r.clone(), revision: revision + 1, changed })
        }
    };
    index(tx, rid, r)?;
    report.changes.push(change);
    Ok(())
}

/// Makes a record findable by place and by words.
fn index(tx: &Transaction, rid: i64, r: &Record) -> Result<()> {
    if let Some(b) = r.geometry.as_ref().map(|g| g.bbox()) {
        tx.prepare_cached("INSERT INTO record_box (rid, west, east, south, north) VALUES (?, ?, ?, ?, ?)")?
            .execute(params![rid, b.west, b.east, b.south, b.north])?;
    }
    tx.prepare_cached("INSERT INTO record_text (rowid, title, body) VALUES (?, ?, ?)")?.execute(params![rid, r.title, searchable(r)])?;
    Ok(())
}

struct Parts {
    from: String,
    filter: String,
    args: Vec<Sql>,
}

fn marks(n: usize) -> String {
    vec!["?"; n].join(",")
}

/// The records of a page, newest first. Output columns: payload, revision, known_from, verified_at,
/// rid, event_time, value.
///
/// A list of kinds or sources is asked for one by one, each in the order of an index and none
/// further than the page reaches. Otherwise everything would be read and sorted for every page.
fn page(q: &RecordQuery, limit: usize) -> Result<(String, Vec<Sql>)> {
    const COLUMNS: &str = "t.payload, t.revision, t.known_from, t.verified_at, t.rid, t.event_time, t.value";
    const ORDER: &str = "ORDER BY t.event_time DESC, t.rid DESC LIMIT ?";
    let simple = q.as_of.is_none() && q.text.is_none() && q.bbox.is_none_or(|b| b == BBox::WORLD);
    let single: Vec<(RecordQuery, &str)> = match &q.source_ids {
        _ if !simple => vec![],
        _ if !q.kinds.is_empty() => {
            q.kinds.iter().map(|k| (RecordQuery { kinds: vec![k.clone()], ..q.clone() }, "records_kind_time")).collect()
        }
        Some(ids) => ids.iter().map(|s| (RecordQuery { source_ids: Some(vec![s.clone()]), ..q.clone() }, "records_source_time")).collect(),
        None => vec![],
    };
    if single.is_empty() {
        let Parts { from, filter, mut args } = parts(q)?;
        args.push((limit as i64).into());
        return Ok((format!("SELECT {COLUMNS} FROM {from} WHERE {filter} {ORDER}"), args));
    }
    let (mut selects, mut all) = (Vec::new(), Vec::new());
    for (one, index) in single {
        let Parts { filter, args, .. } = parts(&one)?;
        all.extend(args);
        all.push((limit as i64).into());
        selects.push(format!("SELECT * FROM (SELECT {COLUMNS} FROM records t INDEXED BY {index} WHERE {filter} {ORDER})"));
    }
    all.push((limit as i64).into());
    Ok((format!("SELECT * FROM ({}) t {ORDER}", selects.join(" UNION ALL ")), all))
}

fn parts(q: &RecordQuery) -> Result<Parts> {
    let mut args: Vec<Sql> = Vec::new();
    let mut cond: Vec<String> = Vec::new();
    let from = if let Some(t) = q.as_of {
        args.extend([ms(t).into(), ms(t).into(), ms(t).into()]);
        // Columns are read from the payload because the outer row describes the newest revision.
        "(SELECT payload, revision, known_from, verified_at, rid, id, source_id, kind, event_time, valid_from, valid_to, value, withdrawn, lon, lat
            FROM records WHERE known_from <= ?
          UNION ALL
          SELECT v.payload, v.revision, v.known_from, v.known_from, v.rid, r.id, r.source_id, r.kind,
                 CAST(unixepoch(v.payload ->> '$.event_time', 'subsec') * 1000 AS INTEGER),
                 CAST(unixepoch(v.payload ->> '$.valid_from', 'subsec') * 1000 AS INTEGER),
                 CAST(unixepoch(v.payload ->> '$.valid_to', 'subsec') * 1000 AS INTEGER),
                 v.payload ->> '$.value', v.payload ->> '$.status' = 'withdrawn', r.lon, r.lat
            FROM record_revisions v JOIN records r USING (rid) WHERE v.known_from <= ? AND v.known_to > ?) t"
    } else {
        "records t"
    };
    let mut list = |column: &str, values: &[String], args: &mut Vec<Sql>| {
        cond.push(format!("t.{column} IN ({})", marks(values.len())));
        args.extend(values.iter().cloned().map(Sql::from));
    };
    if !q.kinds.is_empty() {
        list("kind", &q.kinds, &mut args);
    }
    if let Some(ids) = &q.source_ids {
        list("source_id", ids, &mut args);
    }
    for (value, sql) in [(q.from, "t.event_time >= ?"), (q.to, "t.event_time <= ?")] {
        if let Some(t) = value {
            cond.push(sql.into());
            args.push(ms(t).into());
        }
    }
    if let Some(t) = q.valid_at {
        cond.push("(t.valid_from IS NULL OR t.valid_from <= ?) AND (t.valid_to IS NULL OR t.valid_to > ?)".into());
        args.extend([ms(t).into(), ms(t).into()]);
    }
    for (value, sql) in [(q.min_value, "t.value >= ?"), (q.max_value, "t.value <= ?")] {
        if let Some(v) = value {
            cond.push(sql.into());
            args.push(v.into());
        }
    }
    if !q.include_withdrawn {
        cond.push("t.withdrawn = 0".into());
    }
    if let Some(b) = q.bbox.filter(|b| *b != BBox::WORLD) {
        let boxes = b.split();
        let one = "(west <= ? AND east >= ? AND south <= ? AND north >= ?)";
        cond.push(format!("t.rid IN (SELECT rid FROM record_box WHERE {})", vec![one; boxes.len()].join(" OR ")));
        for b in boxes {
            args.extend([b.east.into(), b.west.into(), b.north.into(), b.south.into()]);
        }
    }
    if let Some(m) = q.text.as_deref().map(fts_query) {
        if m.is_empty() {
            cond.push("0".into());
        } else {
            cond.push("t.rid IN (SELECT rowid FROM record_text WHERE record_text MATCH ?)".into());
            args.push(m.into());
        }
    }
    if let Some(c) = &q.cursor {
        let (t, rid) = c
            .split_once('.')
            .and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?)))
            .ok_or_else(|| StorageError::Conflict("invalid cursor".into()))?;
        cond.push("(t.event_time, t.rid) < (?, ?)".into());
        args.extend([t.into(), rid.into()]);
    }
    let filter = if cond.is_empty() { "1".to_owned() } else { cond.join(" AND ") };
    Ok(Parts { from: from.into(), filter, args })
}

/// Turns free text into a prefix query; every term is quoted, so no input is query syntax.
fn fts_query(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).take(8).map(|t| format!("\"{t}\"*")).collect::<Vec<_>>().join(" ")
}
