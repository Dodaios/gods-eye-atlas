//! Local persistence in one SQLite file.
//!
//! One connection writes, a small pool reads; WAL mode lets both proceed at once. All calls are
//! synchronous and short: async callers go through `spawn_blocking`.

mod docs;
mod grids;
mod records;
mod schema;
mod series;

pub use docs::HealthRow;
pub use records::{Bin, Change, ChangeKind, IngestReport, Page, RecordHit, RecordQuery};
#[doc(hidden)]
pub use schema::MIGRATIONS;
pub use series::PointQuery;

use atlas_domain::{DateTime, Timestamp};
use rusqlite::{Connection, OpenFlags};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored data could not be read: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0} was not found")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("this database was written by a newer version (schema {found}, this version knows {known})")]
    TooNew { found: usize, known: usize },
    #[error("the backup is damaged: {0}")]
    Damaged(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = StorageError> = std::result::Result<T, E>;

const READERS: usize = 4;

pub struct Db {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
    returned: Condvar,
}

/// A pooled read connection; it goes back to the pool when dropped.
struct Reader<'a> {
    db: &'a Db,
    conn: Option<Connection>,
}

impl Deref for Reader<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.conn.as_ref().expect("present until dropped")
    }
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        if let Some(c) = self.conn.take() {
            self.db.readers.lock().expect("reader pool").push(c);
            self.db.returned.notify_one();
        }
    }
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            private_dir(dir)?;
        }
        // Before the first connection: SQLite gives its companion files the rights of the main file.
        private_file(path)?;
        for suffix in ["-wal", "-shm"] {
            let companion = PathBuf::from(format!("{}{suffix}", path.display()));
            if companion.exists() {
                private_file(&companion)?;
            }
        }
        let mut writer = Connection::open(path)?;
        configure(&writer)?;
        writer.pragma_update(None, "journal_mode", "WAL")?;
        writer.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut writer)?;
        let readers = (0..READERS)
            .map(|_| {
                let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
                configure(&c)?;
                Ok(c)
            })
            .collect::<Result<_>>()?;
        Ok(Db { path: path.to_owned(), writer: Mutex::new(writer), readers: Mutex::new(readers), returned: Condvar::new() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self) -> Reader<'_> {
        let mut pool = self.readers.lock().expect("reader pool");
        loop {
            if let Some(c) = pool.pop() {
                return Reader { db: self, conn: Some(c) };
            }
            pool = self.returned.wait(pool).expect("reader pool");
        }
    }

    fn write(&self) -> MutexGuard<'_, Connection> {
        self.writer.lock().expect("writer")
    }

    /// Writes a consistent copy while the application keeps running.
    pub fn backup_to(&self, target: &Path) -> Result<()> {
        if target.exists() {
            return Err(StorageError::Conflict(format!("{} already exists", target.display())));
        }
        let source = self.read();
        private_file(target)?;
        let mut copy = Connection::open(target)?;
        rusqlite::backup::Backup::new(&source, &mut copy)?.run_to_completion(512, Duration::from_millis(1), None)?;
        // A plain single file, so it can be copied without its WAL companions.
        copy.pragma_update(None, "journal_mode", "DELETE")?;
        Ok(())
    }

    pub fn size_bytes(&self) -> u64 {
        std::fs::metadata(&self.path).map_or(0, |m| m.len())
    }
}

/// Checks a backup and puts it in place of `target`. The application must not be running. The
/// previous database, if there is one, is kept next to it; its new name is returned.
pub fn restore(backup: &Path, target: &Path) -> Result<Option<PathBuf>> {
    let check = Connection::open_with_flags(backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let verdict: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(|e| StorageError::Damaged(e.to_string()))?;
    if verdict != "ok" {
        return Err(StorageError::Damaged(verdict));
    }
    let version: usize = check.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 0 {
        return Err(StorageError::Damaged("this is not an Atlas database".into()));
    }
    if version > schema::MIGRATIONS.len() {
        return Err(StorageError::TooNew { found: version, known: schema::MIGRATIONS.len() });
    }
    drop(check);
    let companion = |suffix: &str| PathBuf::from(format!("{}{suffix}", target.display()));
    let staged = companion(".restoring");
    private_file(&staged)?;
    std::io::copy(&mut std::fs::File::open(backup)?, &mut std::fs::File::create(&staged)?)?;
    let kept = target.exists().then(|| companion(".before-restore"));
    if let Some(kept) = &kept {
        // Fold the WAL into the main file so that the kept copy is complete.
        Connection::open(target)?.pragma_update(None, "journal_mode", "DELETE")?;
        std::fs::rename(target, kept)?;
    }
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(companion(suffix));
    }
    std::fs::rename(staged, target)?;
    Ok(kept)
}

fn configure(c: &Connection) -> Result<()> {
    c.busy_timeout(Duration::from_secs(10))?;
    c.pragma_update(None, "foreign_keys", true)?;
    c.pragma_update(None, "cache_size", -32_000)?;
    c.pragma_update(None, "mmap_size", 268_435_456)?;
    c.set_prepared_statement_cache_capacity(64);
    Ok(())
}

fn migrate(c: &mut Connection) -> Result<()> {
    // Two processes may open a new file at once (desktop and MCP server); the lock makes the
    // second one see the finished schema.
    let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let done: usize = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if done > schema::MIGRATIONS.len() {
        return Err(StorageError::TooNew { found: done, known: schema::MIGRATIONS.len() });
    }
    for (i, sql) in schema::MIGRATIONS.iter().enumerate().skip(done) {
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i + 1)?;
    }
    tx.commit()?;
    Ok(())
}

/// Creates a folder that only its owner can enter. An existing folder keeps its rights.
pub fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Makes sure that a file exists and that only its owner can read it.
fn private_file(path: &Path) -> std::io::Result<()> {
    let mut options = std::fs::File::options();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let _file = options.open(path)?;
    #[cfg(unix)]
    _file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(())
}

fn ms(t: Timestamp) -> i64 {
    t.timestamp_millis()
}

fn ts(ms: i64) -> Timestamp {
    DateTime::from_timestamp_millis(ms).unwrap_or_default()
}
