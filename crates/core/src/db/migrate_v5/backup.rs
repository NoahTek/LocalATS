use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::Connection;

/// Create a one-time `<db_path>.v4.bak` copy before running the destructive v4 -> v5 migration.
/// Skips silently if the path does not exist or the backup file is already present.
pub(in crate::db) fn backup_db_before_v5(conn: &Connection, db_path: &Path) -> Result<()> {
    if db_path.as_os_str().is_empty() || !db_path.exists() {
        return Ok(());
    }
    let mut backup_os = db_path.as_os_str().to_os_string();
    backup_os.push(".v4.bak");
    let backup_path = PathBuf::from(backup_os);
    if backup_path.exists() {
        return Ok(());
    }

    // Ensure pending WAL pages are flushed into the main DB file before copying.
    let (busy, _log, _checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .context("Failed to run PRAGMA wal_checkpoint(TRUNCATE) before v5 backup")?;
    if busy != 0 {
        anyhow::bail!(
            "PRAGMA wal_checkpoint(TRUNCATE) reported busy={busy}; cannot safely back up {:?}",
            db_path
        );
    }

    let mut tmp_os = backup_path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);

    if let Err(err) = std::fs::copy(db_path, &tmp_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to copy database {:?} to temporary backup {:?} before v5 migration",
                db_path, tmp_path
            )
        });
    }
    if let Err(err) = std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp_path)
        .and_then(|f| f.sync_all())
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to fsync temporary backup {:?} before v5 migration",
                tmp_path
            )
        });
    }
    if let Err(err) = std::fs::rename(&tmp_path, &backup_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to finalize pre-v5 database backup from {:?} to {:?}",
                tmp_path, backup_path
            )
        });
    }
    Ok(())
}
