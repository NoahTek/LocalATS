use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, types::ValueRef, Connection};

use super::{normalize_sync_timestamp, Database};

/// Create a one-time `<db_path>.v6.bak` copy before running the v6 -> v7 migration.
/// Skips silently if the path does not exist or the backup file is already present.
pub(super) fn backup_db_before_v7(conn: &Connection, db_path: &Path) -> Result<()> {
    if db_path.as_os_str().is_empty() || !db_path.exists() {
        return Ok(());
    }
    let mut backup_os = db_path.as_os_str().to_os_string();
    backup_os.push(".v6.bak");
    let backup_path = PathBuf::from(backup_os);
    if backup_path.exists() {
        return Ok(());
    }

    // Ensure pending WAL pages are flushed into the main DB file before copying.
    let (busy, _log, _checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .context("Failed to run PRAGMA wal_checkpoint(TRUNCATE) before v7 backup")?;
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
                "Failed to copy database {:?} to temporary backup {:?} before v7 migration",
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
                "Failed to fsync temporary backup {:?} before v7 migration",
                tmp_path
            )
        });
    }
    if let Err(err) = std::fs::rename(&tmp_path, &backup_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to finalize pre-v7 database backup from {:?} to {:?}",
                tmp_path, backup_path
            )
        });
    }
    Ok(())
}

const CANDIDATE_PROFILES_V7_COLS: &str = "id, first_name, last_name, email, phone, linkedin_url, current_company, current_title, location, highest_education, educations_json, total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, source, source_id, tags, notes, status, created_at, updated_at, deleted_at, sync_seq";

const CANDIDATE_PROFILES_V7_DDL: &str = r#"
CREATE TABLE candidate_profiles_v7_new (
    id TEXT PRIMARY KEY NOT NULL,
    first_name TEXT NOT NULL,
    last_name TEXT NOT NULL,
    email TEXT,
    phone TEXT,
    linkedin_url TEXT,
    current_company TEXT,
    current_title TEXT,
    location TEXT,
    highest_education TEXT,
    educations_json TEXT,
    total_experience_years REAL,
    experiences_json TEXT,
    additional_links_json TEXT,
    certifications_json TEXT,
    languages_json TEXT,
    source TEXT NOT NULL DEFAULT 'direct',
    source_id TEXT REFERENCES candidate_sources(id) ON DELETE SET NULL,
    tags TEXT,
    notes TEXT,
    status TEXT NOT NULL DEFAULT 'active',
    created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    deleted_at DATETIME,
    sync_seq INTEGER NOT NULL DEFAULT 0
);
"#;

const TRG_CANDIDATE_PROFILES_DELETE_DDL: &str = r#"
CREATE TRIGGER IF NOT EXISTS trg_candidate_profiles_delete AFTER DELETE ON candidate_profiles
BEGIN
    DELETE FROM candidate_search_fts WHERE candidate_profile_id = old.id;
END;
"#;

fn candidate_profiles_source_id_on_delete_is_set_null(tx: &Connection) -> Result<bool> {
    let mut stmt = tx
        .prepare("PRAGMA foreign_key_list('candidate_profiles')")
        .context("Failed to inspect foreign keys on candidate_profiles")?;
    let mut rows = stmt.query([])?;
    let mut found = false;
    while let Some(row) = rows.next()? {
        let from_col: String = row.get(3)?;
        let on_delete: String = row.get(6)?;
        if from_col.eq_ignore_ascii_case("source_id") {
            found = true;
            if !on_delete.eq_ignore_ascii_case("SET NULL") {
                return Ok(false);
            }
        }
    }
    Ok(found)
}

fn rebuild_candidate_profiles_with_set_null(tx: &Connection) -> Result<()> {
    let existing_cols = Database::get_table_columns(tx, "candidate_profiles")?;
    let copy_cols: Vec<&str> = CANDIDATE_PROFILES_V7_COLS
        .split(',')
        .map(str::trim)
        .filter(|col| existing_cols.contains(&col.to_ascii_lowercase()))
        .collect();
    let copy_col_list = copy_cols.join(", ");

    tx.execute_batch(CANDIDATE_PROFILES_V7_DDL)
        .context("Failed to create candidate_profiles_v7_new during v7 migration")?;

    let copy_sql = format!(
        "INSERT INTO candidate_profiles_v7_new ({copy_col_list}) SELECT {copy_col_list} FROM candidate_profiles"
    );
    tx.execute(&copy_sql, [])
        .context("Failed to copy rows from candidate_profiles into candidate_profiles_v7_new")?;

    tx.execute_batch(
        "DROP TABLE candidate_profiles; ALTER TABLE candidate_profiles_v7_new RENAME TO candidate_profiles;",
    )
    .context("Failed to swap candidate_profiles_v7_new into candidate_profiles")?;

    tx.execute_batch(TRG_CANDIDATE_PROFILES_DELETE_DDL)
        .context("Failed to recreate trg_candidate_profiles_delete after v7 table rebuild")?;

    Ok(())
}

fn normalize_calendar_event_timestamps(tx: &Connection) -> Result<()> {
    let existing_cols = Database::get_table_columns(tx, "calendar_events")?;
    for col in ["starts_at", "ends_at"] {
        if !existing_cols.contains(col) {
            continue;
        }

        // Fast SQL pass for legacy SQLite CURRENT_TIMESTAMP strings: 'YYYY-MM-DD HH:MM:SS'
        let sql_fast = format!(
            "UPDATE calendar_events \
             SET {col} = substr({col}, 1, 10) || 'T' || substr({col}, 12, 8) || '.000000Z' \
             WHERE {col} IS NOT NULL AND {col} GLOB '????-??-?? ??:??:??'"
        );
        tx.execute(&sql_fast, []).with_context(|| {
            format!("Failed to normalize legacy timestamps in calendar_events.{col}")
        })?;

        // Fallback Rust pass for any other non-canonical non-null values (without altering sync_seq)
        let select_sql = format!(
            "SELECT id, {col} FROM calendar_events \
             WHERE {col} IS NOT NULL AND {col} NOT GLOB '????-??-??T??:??:??.??????Z'"
        );
        let rows_to_fix: Vec<(String, String)> = {
            let mut stmt = tx.prepare(&select_sql)?;
            let rows = stmt.query_map([], |row| {
                let id: String = row.get(0)?;
                let raw: Option<String> = match row.get_ref(1)? {
                    ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
                    ValueRef::Integer(v) => Some(v.to_string()),
                    ValueRef::Real(v) => Some(v.to_string()),
                    ValueRef::Null | ValueRef::Blob(_) => None,
                };
                Ok((id, raw))
            })?;
            let mut updates = Vec::new();
            for row in rows {
                let (id, Some(raw)) = row? else {
                    continue;
                };
                let normalized = normalize_sync_timestamp(&raw);
                if normalized != raw {
                    updates.push((id, normalized));
                }
            }
            updates
        };

        if !rows_to_fix.is_empty() {
            let update_sql = format!("UPDATE calendar_events SET {col} = ?1 WHERE id = ?2");
            let mut stmt = tx.prepare(&update_sql)?;
            for (id, normalized) in rows_to_fix {
                stmt.execute(params![normalized, id])?;
            }
        }
    }
    Ok(())
}

/// Migrate a v6 SQLite database to schema v7.
pub(super) fn migrate_to_v7(conn: &mut Connection) -> Result<()> {
    conn.execute("PRAGMA foreign_keys = OFF", [])
        .context("Failed to disable foreign keys for v7 migration")?;

    let result = (|| -> Result<()> {
        let tx = conn
            .transaction()
            .context("Failed to begin schema v7 migration transaction")?;

        // 2.1 Rebuild candidate_profiles only if source_id FK is not ON DELETE SET NULL
        if !candidate_profiles_source_id_on_delete_is_set_null(&tx)? {
            rebuild_candidate_profiles_with_set_null(&tx)?;
        }

        // 2.2 Add nullable job_applications.stage_entered_at and backfill (without touching sync_seq)
        let app_cols = Database::get_table_columns(&tx, "job_applications")?;
        if !app_cols.contains("stage_entered_at") {
            tx.execute(
                "ALTER TABLE job_applications ADD COLUMN stage_entered_at DATETIME",
                [],
            )
            .context("Failed to add job_applications.stage_entered_at")?;
        }
        tx.execute(
            "UPDATE job_applications SET stage_entered_at = COALESCE(updated_at, applied_at) WHERE stage_entered_at IS NULL",
            [],
        )
        .context("Failed to backfill job_applications.stage_entered_at")?;

        // 2.4 Add sync_conflicts v7 columns idempotently
        let sc_cols = Database::get_table_columns(&tx, "sync_conflicts")?;
        if !sc_cols.contains("direction") {
            tx.execute(
                "ALTER TABLE sync_conflicts ADD COLUMN direction TEXT NOT NULL DEFAULT 'push'",
                [],
            )
            .context("Failed to add sync_conflicts.direction")?;
        }
        if !sc_cols.contains("change_json") {
            tx.execute("ALTER TABLE sync_conflicts ADD COLUMN change_json TEXT", [])
                .context("Failed to add sync_conflicts.change_json")?;
        }
        if !sc_cols.contains("retry_count") {
            tx.execute(
                "ALTER TABLE sync_conflicts ADD COLUMN retry_count INTEGER NOT NULL DEFAULT 0",
                [],
            )
            .context("Failed to add sync_conflicts.retry_count")?;
        }

        // 2.3 Normalize calendar_events.starts_at / ends_at to fixed-width UTC RFC 3339 (without touching sync_seq)
        normalize_calendar_event_timestamps(&tx)?;

        Database::ensure_schema_indexes(&tx)?;

        let mut fk_stmt = tx
            .prepare("PRAGMA foreign_key_check")
            .context("Failed to prepare PRAGMA foreign_key_check")?;
        let fk_violations: Vec<String> = fk_stmt
            .query_map([], |row| {
                let table: String = row.get(0)?;
                let rowid: i64 = row.get(1)?;
                let parent: String = row.get(2)?;
                let fkid: i64 = row.get(3)?;
                Ok(format!("{table}(rowid={rowid}) -> {parent} (fkid={fkid})"))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(fk_stmt);

        if !fk_violations.is_empty() {
            anyhow::bail!(
                "Foreign key check failed during v7 migration: {}",
                fk_violations.join("; ")
            );
        }

        tx.execute_batch("PRAGMA user_version = 7;")
            .context("Failed to set PRAGMA user_version = 7")?;
        tx.commit()
            .context("Failed to commit schema v7 migration transaction")?;
        Ok(())
    })();

    let _ = conn.execute("PRAGMA foreign_keys = ON", []);
    result
}
