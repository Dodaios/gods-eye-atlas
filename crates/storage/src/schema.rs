/// Applied in order; `PRAGMA user_version` holds the number already applied. Never edit a
/// released entry, append a new one.
pub const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE records (
    rid         INTEGER PRIMARY KEY,
    id          TEXT NOT NULL UNIQUE,
    source_id   TEXT NOT NULL,
    kind        TEXT NOT NULL,
    event_time  INTEGER NOT NULL,
    valid_from  INTEGER,
    valid_to    INTEGER,
    value       REAL,
    withdrawn   INTEGER NOT NULL,
    revision    INTEGER NOT NULL,
    known_from  INTEGER NOT NULL,
    verified_at INTEGER NOT NULL,
    hash        TEXT NOT NULL,
    payload     TEXT NOT NULL,
    changed     TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX records_kind_time ON records (kind, event_time DESC, rid DESC);
CREATE INDEX records_source_time ON records (source_id, event_time DESC);
CREATE INDEX records_time ON records (event_time DESC, rid DESC);

-- Superseded revisions only; the current one lives in `records`.
CREATE TABLE record_revisions (
    rid        INTEGER NOT NULL REFERENCES records (rid) ON DELETE CASCADE,
    revision   INTEGER NOT NULL,
    known_from INTEGER NOT NULL,
    known_to   INTEGER NOT NULL,
    payload    TEXT NOT NULL,
    changed    TEXT NOT NULL,
    PRIMARY KEY (rid, revision)
) WITHOUT ROWID;
CREATE INDEX record_revisions_known ON record_revisions (known_from, known_to);

CREATE VIRTUAL TABLE record_box USING rtree (rid, west, east, south, north);
CREATE VIRTUAL TABLE record_text USING fts5 (title, body, content='', contentless_delete=1, tokenize='unicode61 remove_diacritics 2');

CREATE TABLE series (
    sid       INTEGER PRIMARY KEY,
    id        TEXT NOT NULL UNIQUE,
    source_id TEXT NOT NULL,
    payload   TEXT NOT NULL
);
CREATE TABLE points (
    sid        INTEGER NOT NULL REFERENCES series (sid) ON DELETE CASCADE,
    issued     INTEGER NOT NULL,
    at         INTEGER NOT NULL,
    value      REAL NOT NULL,
    p10        REAL,
    p90        REAL,
    known_from INTEGER NOT NULL,
    PRIMARY KEY (sid, issued, at)
) WITHOUT ROWID;
CREATE TABLE point_revisions (
    sid        INTEGER NOT NULL REFERENCES series (sid) ON DELETE CASCADE,
    issued     INTEGER NOT NULL,
    at         INTEGER NOT NULL,
    known_from INTEGER NOT NULL,
    known_to   INTEGER NOT NULL,
    value      REAL NOT NULL,
    p10        REAL,
    p90        REAL,
    PRIMARY KEY (sid, issued, at, known_from)
) WITHOUT ROWID;

CREATE TABLE grids (
    id        TEXT PRIMARY KEY,
    source_id TEXT NOT NULL,
    metric    TEXT NOT NULL,
    valid_at  INTEGER NOT NULL,
    issued    INTEGER NOT NULL,
    meta      TEXT NOT NULL,
    data      BLOB NOT NULL
);

CREATE TABLE source_health (
    source_id            TEXT PRIMARY KEY,
    enabled              INTEGER NOT NULL,
    last_attempt         INTEGER,
    last_success         INTEGER,
    data_timestamp       INTEGER,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    last_error           TEXT,
    suspended_until      INTEGER
);

CREATE TABLE activity (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    at         INTEGER NOT NULL,
    stream     TEXT NOT NULL,
    source_id  TEXT,
    project_id TEXT,
    payload    TEXT NOT NULL
);
CREATE INDEX activity_stream ON activity (stream, id DESC);
CREATE INDEX activity_project ON activity (project_id, id DESC) WHERE project_id IS NOT NULL;

CREATE TABLE boards (id TEXT PRIMARY KEY, updated_at INTEGER NOT NULL, payload TEXT NOT NULL);
CREATE TABLE board_nodes (
    id        TEXT PRIMARY KEY,
    board_id  TEXT NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    source_id TEXT,
    payload   TEXT NOT NULL
);
CREATE INDEX board_nodes_board ON board_nodes (board_id);
CREATE TABLE board_edges (
    id        TEXT PRIMARY KEY,
    board_id  TEXT NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    from_node TEXT NOT NULL REFERENCES board_nodes (id) ON DELETE CASCADE,
    to_node   TEXT NOT NULL REFERENCES board_nodes (id) ON DELETE CASCADE,
    payload   TEXT NOT NULL
);
CREATE INDEX board_edges_board ON board_edges (board_id);
CREATE INDEX board_edges_from ON board_edges (from_node);
CREATE INDEX board_edges_to ON board_edges (to_node);

CREATE TABLE missions (id TEXT PRIMARY KEY, state TEXT NOT NULL, next_run_at INTEGER, payload TEXT NOT NULL);
CREATE TABLE mission_steps (
    mission_id TEXT NOT NULL REFERENCES missions (id) ON DELETE CASCADE,
    cycle      INTEGER NOT NULL,
    key        TEXT NOT NULL,
    status     TEXT NOT NULL,
    payload    TEXT NOT NULL,
    PRIMARY KEY (mission_id, cycle, key)
);
CREATE TABLE findings (id TEXT PRIMARY KEY, mission_id TEXT NOT NULL REFERENCES missions (id) ON DELETE CASCADE, at INTEGER NOT NULL, payload TEXT NOT NULL);
CREATE INDEX findings_mission ON findings (mission_id, at);

CREATE TABLE api_keys (id TEXT PRIMARY KEY, secret_hash TEXT NOT NULL UNIQUE, payload TEXT NOT NULL);
CREATE TABLE api_access (id INTEGER PRIMARY KEY, at INTEGER NOT NULL, key_id TEXT NOT NULL, payload TEXT NOT NULL);
CREATE INDEX api_access_key ON api_access (key_id, id DESC);
CREATE TABLE users (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, password_hash TEXT NOT NULL, payload TEXT NOT NULL);
CREATE TABLE sessions (token_hash TEXT PRIMARY KEY, user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE, expires_at INTEGER NOT NULL);
CREATE TABLE integrations (id TEXT PRIMARY KEY, payload TEXT NOT NULL);
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
"#,
    r#"
-- The middle of a record, so that densities need no second lookup per record.
ALTER TABLE records ADD COLUMN lon REAL;
ALTER TABLE records ADD COLUMN lat REAL;
UPDATE records SET (lon, lat) = (SELECT (b.west + b.east) / 2, (b.south + b.north) / 2 FROM record_box b WHERE b.rid = records.rid);

-- With all columns that lists are counted, filtered and ordered by.
DROP INDEX records_kind_time;
CREATE INDEX records_kind_time ON records (kind, event_time DESC, rid DESC, source_id, withdrawn, value, lon, lat);
DROP INDEX records_source_time;
CREATE INDEX records_source_time ON records (source_id, event_time DESC, rid DESC, kind, withdrawn, value);

-- Every page asks how much each source has; counting a million rows each time would be slow.
CREATE TABLE record_counts (
    source_id TEXT PRIMARY KEY,
    n         INTEGER NOT NULL
) WITHOUT ROWID;
INSERT INTO record_counts SELECT source_id, sum(withdrawn = 0) FROM records GROUP BY source_id;
CREATE TRIGGER records_added AFTER INSERT ON records BEGIN
    INSERT INTO record_counts VALUES (new.source_id, new.withdrawn = 0) ON CONFLICT DO UPDATE SET n = n + excluded.n;
END;
CREATE TRIGGER records_removed AFTER DELETE ON records BEGIN
    UPDATE record_counts SET n = n - (old.withdrawn = 0) WHERE source_id = old.source_id;
END;
CREATE TRIGGER records_withdrawn AFTER UPDATE OF withdrawn ON records WHEN old.withdrawn <> new.withdrawn BEGIN
    UPDATE record_counts SET n = n + (new.withdrawn = 0) - (old.withdrawn = 0) WHERE source_id = new.source_id;
END;
"#,
    r#"
-- Cards and connections that were taken away. Undoing that brings back what the application had
-- written, which nobody could claim again.
CREATE TABLE board_removed (
    id       TEXT PRIMARY KEY,
    board_id TEXT NOT NULL REFERENCES boards (id) ON DELETE CASCADE,
    is_node  INTEGER NOT NULL,
    at       INTEGER NOT NULL,
    payload  TEXT NOT NULL
);

-- When the first record of a source was stored: before that, nothing is known about it.
ALTER TABLE record_counts ADD COLUMN since INTEGER;
UPDATE record_counts SET since = (SELECT min(known_from) FROM (
    SELECT known_from FROM records r WHERE r.source_id = record_counts.source_id
    UNION ALL
    SELECT v.known_from FROM record_revisions v JOIN records r USING (rid) WHERE r.source_id = record_counts.source_id));
DROP TRIGGER records_added;
CREATE TRIGGER records_added AFTER INSERT ON records BEGIN
    INSERT INTO record_counts VALUES (new.source_id, new.withdrawn = 0, new.known_from)
    ON CONFLICT DO UPDATE SET n = n + excluded.n, since = min(coalesce(since, excluded.since), excluded.since);
END;

-- Tells a backup of this installation from one of another.
INSERT INTO settings VALUES ('installation', json_quote(lower(hex(randomblob(16)))));
"#,
    r#"
-- Written before copies carried their sources. Calculations still know their records; everything
-- else gets '?', a source that does not exist, so that only the operator sees it.
UPDATE board_nodes SET payload = json_set(payload, '$.derived_from', json(CASE
    WHEN (SELECT count(*) FROM records r WHERE r.id IN (board_nodes.payload ->> '$.data.left.record_id', board_nodes.payload ->> '$.data.right.record_id')) = 2
    THEN (SELECT json_group_array(DISTINCT r.source_id) FROM records r
          WHERE r.id IN (board_nodes.payload ->> '$.data.left.record_id', board_nodes.payload ->> '$.data.right.record_id'))
    ELSE '["?"]' END))
 WHERE coalesce(json_array_length(payload, '$.derived_from'), 0) = 0 AND payload ->> '$.record_id' IS NULL
   AND (payload ->> '$.node_type' = 'calculation'
        OR payload ->> '$.created_by' LIKE 'agent:%' AND payload ->> '$.node_type' NOT IN ('data_source', 'document'));
UPDATE board_removed SET payload = json_set(payload, '$.derived_from', json('["?"]'))
 WHERE is_node AND coalesce(json_array_length(payload, '$.derived_from'), 0) = 0 AND payload ->> '$.record_id' IS NULL
   AND (payload ->> '$.node_type' = 'calculation'
        OR payload ->> '$.created_by' LIKE 'agent:%' AND payload ->> '$.node_type' NOT IN ('data_source', 'document'));
UPDATE activity SET payload = json_set(payload, '$.derived_from', json('["?"]'))
 WHERE coalesce(json_array_length(payload, '$.derived_from'), 0) = 0 AND project_id IS NOT NULL AND stream IN ('agent', 'research');

-- Nobody knows any more who started these missions, so they do not go on with the rights of the operator.
UPDATE missions SET payload = json_set(payload, '$.read_from', json('["?"]'))
 WHERE payload -> '$.owner' IS NULL OR coalesce(json_array_length(payload, '$.read_from'), 0) = 0 AND payload ->> '$.cycle' > 0;
UPDATE missions SET state = 'PAUSED', next_run_at = NULL,
    payload = json_set(payload, '$.state', 'PAUSED', '$.next_run_at', NULL, '$.state_reason', 'started before an update; an administrator can resume it')
 WHERE payload -> '$.owner' IS NULL AND state NOT IN ('CANCELLED', 'COMPLETED', 'FAILED', 'PAUSED');
"#,
    r#"
-- Saved views belong to an account, not to its name.
-- Somebody may have both, or one for each way to write the name: what is stored under the id wins,
-- then the exact name. What is left belonged to accounts that no longer exist.
UPDATE OR IGNORE settings SET key = 'preferences/' || (SELECT id FROM users WHERE 'preferences/user:' || name = settings.key COLLATE BINARY)
 WHERE EXISTS (SELECT 1 FROM users WHERE 'preferences/user:' || name = settings.key COLLATE BINARY);
UPDATE OR IGNORE settings SET key = 'preferences/' || (SELECT id FROM users WHERE 'preferences/user:' || name = settings.key COLLATE NOCASE)
 WHERE EXISTS (SELECT 1 FROM users WHERE 'preferences/user:' || name = settings.key COLLATE NOCASE);
DELETE FROM settings WHERE key LIKE 'preferences/user:%';
"#,
];
