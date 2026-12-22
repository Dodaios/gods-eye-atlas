//! Smaller tables that hold one JSON document per row next to the columns that are searched.

use crate::{Db, Result, StorageError, ms, ts};
use atlas_domain::*;
use rusqlite::{OptionalExtension, ToSql, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct HealthRow {
    pub source_id: String,
    pub enabled: bool,
    pub last_attempt: Option<Timestamp>,
    pub last_success: Option<Timestamp>,
    pub data_timestamp: Option<Timestamp>,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
    pub suspended_until: Option<Timestamp>,
}

fn tag<T: Serialize>(v: &T) -> Result<String> {
    Ok(serde_json::to_value(v)?.as_str().unwrap_or_default().to_owned())
}

/// Parts of one change; everything is optional.
#[derive(Default)]
pub struct BoardChange<'a> {
    pub board_id: &'a str,
    pub delete_nodes: &'a [String],
    pub delete_edges: &'a [String],
    pub nodes: &'a [BoardNode],
    pub edges: &'a [BoardEdge],
}

/// A time as it is written inside a document.
fn iso(t: Timestamp) -> Result<String> {
    Ok(serde_json::from_value(serde_json::to_value(t)?)?)
}

impl Db {
    fn docs<T: DeserializeOwned>(&self, sql: &str, args: &[&dyn ToSql]) -> Result<Vec<T>> {
        let conn = self.read();
        let mut st = conn.prepare_cached(sql)?;
        let rows = st.query_map(args, |r| r.get::<_, String>(0))?;
        rows.map(|p| Ok(serde_json::from_str(&p?)?)).collect()
    }

    fn doc<T: DeserializeOwned>(&self, what: &str, sql: &str, args: &[&dyn ToSql]) -> Result<T> {
        self.docs(sql, args)?.pop().ok_or_else(|| StorageError::NotFound(what.to_owned()))
    }

    fn exec(&self, what: &str, sql: &str, args: &[&dyn ToSql]) -> Result<()> {
        match self.write().execute(sql, args)? {
            0 => Err(StorageError::NotFound(what.to_owned())),
            _ => Ok(()),
        }
    }

    // --- settings

    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        Ok(self.docs("SELECT value FROM settings WHERE key = ?", &[&key])?.pop())
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.write().execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)", params![key, serde_json::to_string(value)?])?;
        Ok(())
    }

    // --- source health

    pub fn health(&self, source_id: &str) -> Result<Option<HealthRow>> {
        let row = self
            .read()
            .prepare_cached("SELECT enabled, last_attempt, last_success, data_timestamp, consecutive_failures, last_error, suspended_until FROM source_health WHERE source_id = ?")?
            .query_row([source_id], |r| {
                let time = |i| Ok::<_, rusqlite::Error>(r.get::<_, Option<i64>>(i)?.map(ts));
                Ok(HealthRow {
                    source_id: source_id.to_owned(),
                    enabled: r.get(0)?,
                    last_attempt: time(1)?,
                    last_success: time(2)?,
                    data_timestamp: time(3)?,
                    consecutive_failures: r.get(4)?,
                    last_error: r.get(5)?,
                    suspended_until: time(6)?,
                })
            })
            .optional()?;
        Ok(row)
    }

    /// Stores how a refresh went. Whether the source is switched on is not its business: somebody
    /// may have switched it off while the answer was on its way.
    pub fn note_refresh(&self, h: &HealthRow) -> Result<()> {
        self.write().execute(
            "INSERT INTO source_health (source_id, enabled, last_attempt, last_success, data_timestamp, consecutive_failures, last_error, suspended_until)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (source_id) DO UPDATE SET last_attempt = ?3, last_success = ?4, data_timestamp = ?5, consecutive_failures = ?6, last_error = ?7, suspended_until = ?8",
            params![h.source_id, h.enabled, h.last_attempt.map(ms), h.last_success.map(ms), h.data_timestamp.map(ms), h.consecutive_failures, h.last_error, h.suspended_until.map(ms)],
        )?;
        Ok(())
    }

    pub fn set_health(&self, h: &HealthRow) -> Result<()> {
        self.write().execute(
            "INSERT OR REPLACE INTO source_health (source_id, enabled, last_attempt, last_success, data_timestamp, consecutive_failures, last_error, suspended_until) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            params![h.source_id, h.enabled, h.last_attempt.map(ms), h.last_success.map(ms), h.data_timestamp.map(ms), h.consecutive_failures, h.last_error, h.suspended_until.map(ms)],
        )?;
        Ok(())
    }

    // --- activity journal

    pub fn add_activity(&self, entries: &mut [Activity]) -> Result<()> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        for a in entries {
            // The id is assigned by the table and also belongs into the document.
            a.id = tx.query_row("SELECT coalesce(max(seq), 0) + 1 FROM sqlite_sequence WHERE name = 'activity'", [], |r| r.get(0))?;
            tx.prepare_cached("INSERT INTO activity (id, at, stream, source_id, project_id, payload) VALUES (?, ?, ?, ?, ?, ?)")?
                .execute(params![a.id, ms(a.at), tag(&a.stream)?, a.source_id, a.project_id, serde_json::to_string(a)?])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Newest first; `before` is the id to continue from.
    pub fn activity(
        &self,
        stream: Option<Stream>,
        project_id: Option<&str>,
        until: Option<Timestamp>,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Activity>> {
        let stream = stream.map(|s| tag(&s)).transpose()?;
        self.docs(
            "SELECT payload FROM activity WHERE (?1 IS NULL OR stream = ?1) AND (?2 IS NULL OR project_id = ?2) AND at <= ?3 AND id < ?4 ORDER BY id DESC LIMIT ?5",
            &[&stream, &project_id, &until.map_or(i64::MAX, ms), &before.unwrap_or(i64::MAX), &(limit.min(1000) as i64)],
        )
    }

    pub fn trim_activity(&self, before: Timestamp) -> Result<usize> {
        Ok(self.write().execute("DELETE FROM activity WHERE at < ?", [ms(before)])?)
    }

    // --- boards

    pub fn boards(&self) -> Result<Vec<Board>> {
        self.docs("SELECT payload FROM boards ORDER BY updated_at DESC", &[])
    }

    pub fn put_board(&self, b: &Board) -> Result<()> {
        self.write().execute(
            "INSERT INTO boards (id, updated_at, payload) VALUES (?1, ?2, ?3) ON CONFLICT (id) DO UPDATE SET updated_at = ?2, payload = ?3",
            params![b.id, ms(b.updated_at), serde_json::to_string(b)?],
        )?;
        Ok(())
    }

    pub fn delete_board(&self, id: &str) -> Result<()> {
        self.exec("board", "DELETE FROM boards WHERE id = ?", &[&id])
    }

    pub fn board(&self, id: &str) -> Result<BoardContent> {
        Ok(BoardContent {
            board: self.doc("board", "SELECT payload FROM boards WHERE id = ?", &[&id])?,
            nodes: self.docs("SELECT payload FROM board_nodes WHERE board_id = ? ORDER BY rowid", &[&id])?,
            edges: self.docs("SELECT payload FROM board_edges WHERE board_id = ? ORDER BY rowid", &[&id])?,
        })
    }

    /// Writes nodes and edges together, so a calculation and its input links appear at once.
    pub fn put_board_items(&self, nodes: &[BoardNode], edges: &[BoardEdge], now: Timestamp) -> Result<()> {
        self.change_board(&BoardChange { nodes, edges, ..Default::default() }, now)
    }

    /// Applies one change of a board completely or not at all.
    pub fn change_board(&self, change: &BoardChange, now: Timestamp) -> Result<()> {
        let BoardChange { board_id, delete_nodes, delete_edges, nodes, edges } = change;
        let mut conn = self.write();
        let tx = conn.transaction()?;
        let keep = "INSERT OR REPLACE INTO board_removed (id, board_id, is_node, at, payload)";
        for id in *delete_edges {
            let copy = format!("{keep} SELECT id, board_id, 0, ?3, payload FROM board_edges WHERE board_id = ?1 AND id = ?2");
            tx.execute(&copy, params![board_id, id, ms(now)])?;
            tx.execute("DELETE FROM board_edges WHERE board_id = ? AND id = ?", params![board_id, id])?;
        }
        for id in *delete_nodes {
            // The connections of a card disappear together with it.
            let edges =
                format!("{keep} SELECT id, board_id, 0, ?3, payload FROM board_edges WHERE board_id = ?1 AND ?2 IN (from_node, to_node)");
            tx.execute(&edges, params![board_id, id, ms(now)])?;
            let copy = format!("{keep} SELECT id, board_id, 1, ?3, payload FROM board_nodes WHERE board_id = ?1 AND id = ?2");
            tx.execute(&copy, params![board_id, id, ms(now)])?;
            tx.execute("DELETE FROM board_nodes WHERE board_id = ? AND id = ?", params![board_id, id])?;
        }
        for n in *nodes {
            // An id that another board uses is not taken over from there.
            let written = tx
                .prepare_cached("INSERT INTO board_nodes (id, board_id, source_id, payload) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (id) DO UPDATE SET source_id = ?3, payload = ?4 WHERE board_id = ?2")?
                .execute(params![n.id, n.board_id, n.source_id, serde_json::to_string(n)?])
                .map_err(|e| missing(e, "board"))?;
            if written == 0 {
                return Err(StorageError::Conflict("this card belongs to another board".into()));
            }
        }
        for e in *edges {
            let written = tx
                .prepare_cached(
                    "INSERT INTO board_edges (id, board_id, from_node, to_node, payload)
                     SELECT ?1, ?2, ?3, ?4, ?5 WHERE (SELECT count(*) FROM board_nodes WHERE board_id = ?2 AND id IN (?3, ?4)) = 2
                     ON CONFLICT (id) DO UPDATE SET from_node = ?3, to_node = ?4, payload = ?5 WHERE board_id = ?2",
                )?
                .execute(params![e.id, e.board_id, e.from, e.to, serde_json::to_string(e)?])
                .map_err(|e| missing(e, "a linked card"))?;
            if written == 0 {
                return Err(StorageError::NotFound("a linked card".into()));
            }
        }
        let named = (!board_id.is_empty()).then_some(*board_id);
        let touched = nodes.iter().map(|n| n.board_id.as_str()).chain(edges.iter().map(|e| e.board_id.as_str())).chain(named);
        for id in touched.collect::<std::collections::BTreeSet<_>>() {
            let payload: String = tx.query_row("SELECT payload FROM boards WHERE id = ?", [id], |r| r.get(0))?;
            let b = Board { updated_at: now, ..serde_json::from_str(&payload)? };
            tx.execute("UPDATE boards SET updated_at = ?, payload = ? WHERE id = ?", params![ms(now), serde_json::to_string(&b)?, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// What was taken away from a board and can still be brought back.
    pub fn removed_from_board(&self, board_id: &str) -> Result<(Vec<BoardNode>, Vec<BoardEdge>)> {
        Ok((
            self.docs("SELECT payload FROM board_removed WHERE board_id = ? AND is_node = 1", &[&board_id])?,
            self.docs("SELECT payload FROM board_removed WHERE board_id = ? AND is_node = 0", &[&board_id])?,
        ))
    }

    pub fn forget_removed_cards(&self, before: Timestamp) -> Result<usize> {
        Ok(self.write().execute("DELETE FROM board_removed WHERE at < ?", [ms(before)])?)
    }

    // --- missions

    pub fn missions(&self) -> Result<Vec<Mission>> {
        self.docs("SELECT payload FROM missions ORDER BY rowid DESC", &[])
    }

    pub fn mission(&self, id: &str) -> Result<Mission> {
        self.doc("mission", "SELECT payload FROM missions WHERE id = ?", &[&id])
    }

    pub fn create_mission(&self, m: &Mission) -> Result<()> {
        self.write().execute(
            "INSERT INTO missions (id, state, next_run_at, payload) VALUES (?, ?, ?, ?)",
            params![m.id, tag(&m.state)?, m.next_run_at.map(ms), serde_json::to_string(m)?],
        )?;
        Ok(())
    }

    /// Changes a mission under the write lock. A mission in a final state is never changed again,
    /// so a cancelled mission cannot come back through a late update from a running step.
    pub fn update_mission(&self, id: &str, change: impl FnOnce(&mut Mission)) -> Result<Mission> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        let payload: Option<String> = tx.query_row("SELECT payload FROM missions WHERE id = ?", [id], |r| r.get(0)).optional()?;
        let mut m: Mission = serde_json::from_str(&payload.ok_or_else(|| StorageError::NotFound("mission".into()))?)?;
        if m.state.is_final() {
            return Err(StorageError::Conflict(format!("the mission is already {}", tag(&m.state)?.to_lowercase())));
        }
        change(&mut m);
        tx.execute(
            "UPDATE missions SET state = ?, next_run_at = ?, payload = ? WHERE id = ?",
            params![tag(&m.state)?, m.next_run_at.map(ms), serde_json::to_string(&m)?, id],
        )?;
        tx.commit()?;
        Ok(m)
    }

    pub fn steps(&self, mission_id: &str) -> Result<Vec<MissionStep>> {
        self.docs("SELECT payload FROM mission_steps WHERE mission_id = ? ORDER BY rowid", &[&mission_id])
    }

    pub fn step(&self, mission_id: &str, cycle: u32, key: &str) -> Result<Option<MissionStep>> {
        Ok(self
            .docs("SELECT payload FROM mission_steps WHERE mission_id = ? AND cycle = ? AND key = ?", &[&mission_id, &cycle, &key])?
            .pop())
    }

    pub fn put_step(&self, s: &MissionStep) -> Result<()> {
        self.write().execute(
            "INSERT INTO mission_steps (mission_id, cycle, key, status, payload) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (mission_id, cycle, key) DO UPDATE SET status = ?4, payload = ?5",
            params![s.mission_id, s.cycle, s.key, tag(&s.status)?, serde_json::to_string(s)?],
        )?;
        Ok(())
    }

    pub fn add_finding(&self, f: &Finding) -> Result<()> {
        self.write().execute(
            "INSERT OR REPLACE INTO findings (id, mission_id, at, payload) VALUES (?, ?, ?, ?)",
            params![f.id, f.mission_id, ms(f.at), serde_json::to_string(f)?],
        )?;
        Ok(())
    }

    pub fn findings(&self, mission_id: &str) -> Result<Vec<Finding>> {
        self.docs("SELECT payload FROM findings WHERE mission_id = ? ORDER BY at, rowid", &[&mission_id])
    }

    // --- API keys, users, sessions

    pub fn api_keys(&self) -> Result<Vec<ApiKey>> {
        self.docs("SELECT payload FROM api_keys ORDER BY rowid DESC", &[])
    }

    pub fn api_key(&self, id: &str) -> Result<ApiKey> {
        self.doc("API key", "SELECT payload FROM api_keys WHERE id = ?", &[&id])
    }

    pub fn api_key_by_hash(&self, secret_hash: &str) -> Result<Option<ApiKey>> {
        Ok(self.docs("SELECT payload FROM api_keys WHERE secret_hash = ?", &[&secret_hash])?.pop())
    }

    pub fn create_api_key(&self, k: &ApiKey, secret_hash: &str) -> Result<()> {
        self.write().execute(
            "INSERT INTO api_keys (id, secret_hash, payload) VALUES (?, ?, ?)",
            params![k.id, secret_hash, serde_json::to_string(k)?],
        )?;
        Ok(())
    }

    /// Ends a key and puts its successor in its place, also as the owner of missions.
    pub fn rotate_api_key(&self, old: &str, next: &ApiKey, secret_hash: &str, now: Timestamp) -> Result<()> {
        let mut conn = self.write();
        let tx = conn.transaction()?;
        let ended = tx.execute(
            "UPDATE api_keys SET payload = json_set(payload, '$.revoked_at', ?) WHERE id = ? AND payload ->> '$.revoked_at' IS NULL",
            params![iso(now)?, old],
        )?;
        if ended == 0 {
            return Err(StorageError::Conflict("the key was revoked meanwhile".into()));
        }
        tx.execute(
            "INSERT INTO api_keys (id, secret_hash, payload) VALUES (?, ?, ?)",
            params![next.id, secret_hash, serde_json::to_string(next)?],
        )?;
        tx.execute(
            "UPDATE missions SET payload = json_set(payload, '$.owner.id', ?) WHERE payload ->> '$.owner.type' = 'key' AND payload ->> '$.owner.id' = ?",
            params![next.id, old],
        )?;
        tx.execute("UPDATE settings SET key = 'preferences/' || ? WHERE key = 'preferences/' || ?", params![next.id, old])?;
        Ok(tx.commit()?)
    }

    /// Notes the time of use and nothing else, so it can never undo a revocation made meanwhile.
    pub fn touch_api_key(&self, id: &str, now: Timestamp) -> Result<()> {
        self.write()
            .execute("UPDATE api_keys SET payload = json_set(payload, '$.last_used_at', ?) WHERE id = ?", params![iso(now)?, id])?;
        Ok(())
    }

    /// Ends a key for good. Returns whether it was still valid.
    pub fn revoke_api_key(&self, id: &str, now: Timestamp) -> Result<bool> {
        let n = self.write().execute(
            "UPDATE api_keys SET payload = json_set(payload, '$.revoked_at', ?) WHERE id = ? AND payload ->> '$.revoked_at' IS NULL",
            params![iso(now)?, id],
        )?;
        Ok(n > 0)
    }

    pub fn log_api_access(&self, a: &ApiAccess) -> Result<()> {
        let conn = self.write();
        conn.execute(
            "INSERT INTO api_access (at, key_id, payload) VALUES (?, ?, ?)",
            params![ms(a.at), a.key_id, serde_json::to_string(a)?],
        )?;
        // Bounded: the newest 10 000 entries over all keys.
        conn.execute("DELETE FROM api_access WHERE id <= (SELECT max(id) - 10000 FROM api_access)", [])?;
        Ok(())
    }

    pub fn api_access(&self, key_id: &str, limit: usize) -> Result<Vec<ApiAccess>> {
        self.docs("SELECT payload FROM api_access WHERE key_id = ? ORDER BY id DESC LIMIT ?", &[&key_id, &(limit.min(1000) as i64)])
    }

    pub fn users(&self) -> Result<Vec<User>> {
        self.docs("SELECT payload FROM users ORDER BY name", &[])
    }

    pub fn user_with_hash(&self, name: &str) -> Result<Option<(User, String)>> {
        let row: Option<(String, String)> = self
            .read()
            .query_row("SELECT payload, password_hash FROM users WHERE name = ?", [name], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        row.map(|(p, h)| Ok((serde_json::from_str(&p)?, h))).transpose()
    }

    pub fn put_user(&self, u: &User, password_hash: &str) -> Result<()> {
        let conn = self.write();
        conn.execute(
            "INSERT INTO users (id, name, password_hash, payload) VALUES (?1, ?2, ?3, ?4) ON CONFLICT (id) DO UPDATE SET name = ?2, password_hash = ?3, payload = ?4",
            params![u.id, u.name, password_hash, serde_json::to_string(u)?],
        )
        .map_err(|e| if is_constraint(&e) { StorageError::Conflict(format!("a user named {} exists", u.name)) } else { e.into() })?;
        // A changed password or role ends existing sessions.
        conn.execute("DELETE FROM sessions WHERE user_id = ?", [&u.id])?;
        Ok(())
    }

    pub fn delete_user(&self, id: &str) -> Result<()> {
        self.exec("user", "DELETE FROM users WHERE id = ?", &[&id])?;
        self.write().execute("DELETE FROM settings WHERE key = 'preferences/' || ?", [id])?;
        Ok(())
    }

    pub fn create_session(&self, token_hash: &str, user_id: &str, expires_at: Timestamp, now: Timestamp) -> Result<()> {
        let conn = self.write();
        conn.execute("DELETE FROM sessions WHERE expires_at < ?", [ms(now)])?;
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, expires_at) VALUES (?, ?, ?)",
            params![token_hash, user_id, ms(expires_at)],
        )?;
        Ok(())
    }

    pub fn session_user(&self, token_hash: &str, now: Timestamp) -> Result<Option<User>> {
        Ok(self
            .docs(
                "SELECT u.payload FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = ? AND s.expires_at > ?",
                &[&token_hash, &ms(now)],
            )?
            .pop())
    }

    pub fn delete_session(&self, token_hash: &str) -> Result<()> {
        self.write().execute("DELETE FROM sessions WHERE token_hash = ?", [token_hash])?;
        Ok(())
    }

    // --- integrations

    pub fn integrations(&self) -> Result<Vec<Integration>> {
        self.docs("SELECT payload FROM integrations ORDER BY id", &[])
    }

    pub fn integration(&self, id: &str) -> Result<Integration> {
        self.doc("integration", "SELECT payload FROM integrations WHERE id = ?", &[&id])
    }

    pub fn put_integration(&self, i: &Integration) -> Result<()> {
        self.write()
            .execute("INSERT OR REPLACE INTO integrations (id, payload) VALUES (?, ?)", params![i.id, serde_json::to_string(i)?])?;
        Ok(())
    }

    pub fn delete_integration(&self, id: &str) -> Result<()> {
        self.exec("integration", "DELETE FROM integrations WHERE id = ?", &[&id])
    }
}

fn is_constraint(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation)
}

fn missing(e: rusqlite::Error, what: &str) -> StorageError {
    if is_constraint(&e) { StorageError::NotFound(what.to_owned()) } else { e.into() }
}
