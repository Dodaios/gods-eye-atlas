use crate::{Atlas, Result};
use atlas_domain::{Duration, Keeps, Timestamp};
use std::path::{Path, PathBuf};

const JOURNAL_DAYS: i64 = 90;
/// As long can the removal of a card be undone.
const REMOVED_CARDS_DAYS: i64 = 30;

impl Atlas {
    pub(crate) async fn maintain_if_due(&self) {
        let now = self.now();
        {
            let mut last = self.0.last_maintenance.lock().expect("maintenance lock");
            if last.is_some_and(|t| now - t < Duration::hours(1)) {
                return;
            }
            *last = Some(now);
        }
        if let Err(e) = self.blocking(move |a| a.apply_retention(now)).await {
            tracing::error!("maintenance: {e}");
        }
    }

    /// Deletes what each source's policy no longer allows to be kept. Records pinned on a board stay
    /// there as a copy.
    pub fn apply_retention(&self, now: Timestamp) -> Result<usize> {
        let mut removed = 0;
        for e in self.entries() {
            let d = e.connector.descriptor();
            if let Some(days) = d.policy.retention_days {
                let before = now - Duration::days(i64::from(days));
                let n = self.0.db.delete_records_before(&d.id, before)? + self.0.db.delete_grids_before(&d.id, before)?;
                if n > 0 {
                    self.log_system("maintenance", "retention", &format!("{}: {n} records older than {days} days deleted", d.name));
                }
                removed += n;
            }
        }
        for e in self.entries().iter().filter(|e| e.connector.descriptor().keeps == Keeps::Latest) {
            // A station that nobody has heard of for a day is not there any more.
            let d = e.connector.descriptor();
            let silent = Duration::seconds(d.freshness.stale_after_secs.max(86_400) as i64);
            // Counted from the last answer of the provider: while it is down or the network is off,
            // nobody can say which station is gone, and what is stored stays.
            if let Some(heard) = self.health(&d.id)?.last_success {
                removed += self.0.db.forget(&d.id, None, Some(heard - silent))?;
            }
        }
        self.trim_tiles(now);
        self.0.db.trim_activity(now - Duration::days(JOURNAL_DAYS))?;
        self.0.db.forget_removed_cards(now - Duration::days(REMOVED_CARDS_DAYS))?;
        Ok(removed)
    }

    /// Writes a consistent copy while the application keeps running.
    pub fn backup(&self, target: Option<&Path>, actor: &str) -> Result<PathBuf> {
        let path = match target {
            Some(p) => p.to_owned(),
            None => {
                let dir = self.0.data_dir.join("backups");
                atlas_storage::private_dir(&dir).map_err(|e| crate::AtlasError::Internal(format!("{}: {e}", dir.display())))?;
                dir.join(format!("atlas-{}.db", self.now().format("%Y%m%d-%H%M%S")))
            }
        };
        self.0.db.backup_to(&path)?;
        self.log_system(actor, "backup", &format!("Backup written to {}", path.display()));
        Ok(path)
    }
}
