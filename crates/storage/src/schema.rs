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
];
