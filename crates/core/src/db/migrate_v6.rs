use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params_from_iter, types::ValueRef, Connection};

use super::{normalize_sync_timestamp, Database};

/// Create a one-time `<db_path>.v5.bak` copy before running the v5 -> v6 migration.
/// Skips silently if the path does not exist or the backup file is already present.
pub(super) fn backup_db_before_v6(conn: &Connection, db_path: &Path) -> Result<()> {
    if db_path.as_os_str().is_empty() || !db_path.exists() {
        return Ok(());
    }
    let mut backup_os = db_path.as_os_str().to_os_string();
    backup_os.push(".v5.bak");
    let backup_path = PathBuf::from(backup_os);
    if backup_path.exists() {
        return Ok(());
    }

    // Ensure pending WAL pages are flushed into the main DB file before copying.
    let (busy, _log, _checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .context("Failed to run PRAGMA wal_checkpoint(TRUNCATE) before v6 backup")?;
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
                "Failed to copy database {:?} to temporary backup {:?} before v6 migration",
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
                "Failed to fsync temporary backup {:?} before v6 migration",
                tmp_path
            )
        });
    }
    if let Err(err) = std::fs::rename(&tmp_path, &backup_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to finalize pre-v6 database backup from {:?} to {:?}",
                tmp_path, backup_path
            )
        });
    }
    Ok(())
}

const SYNC_CONFLICTS_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS sync_conflicts (
    table_name TEXT NOT NULL,
    record_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    incoming_updated_at TEXT NOT NULL,
    existing_updated_at TEXT NOT NULL DEFAULT '',
    quarantined_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
    PRIMARY KEY (table_name, record_id)
);
"#;

const REBUILD_TABLES: &[(&str, &str, &str)] = &[
    (
        "pipeline_stages",
        "id, job_id, name, position, stage_type, created_at, updated_at, deleted_at, sync_seq",
        r#"
        CREATE TABLE pipeline_stages_v6_new (
            id TEXT PRIMARY KEY NOT NULL,
            job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            position INTEGER NOT NULL,
            stage_type TEXT NOT NULL DEFAULT 'screening',
            created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            deleted_at DATETIME,
            sync_seq INTEGER NOT NULL DEFAULT 0
        );
        "#,
    ),
    (
        "job_applications",
        "id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status, applied_at, updated_at, deleted_at, sync_seq",
        r#"
        CREATE TABLE job_applications_v6_new (
            id TEXT PRIMARY KEY NOT NULL,
            job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
            candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
            current_stage_id TEXT REFERENCES pipeline_stages(id) ON DELETE SET NULL,
            stage_position INTEGER NOT NULL DEFAULT 0,
            rating INTEGER,
            status TEXT NOT NULL DEFAULT 'active',
            applied_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            deleted_at DATETIME,
            sync_seq INTEGER NOT NULL DEFAULT 0
        );
        "#,
    ),
    (
        "candidate_sources",
        "id, key, label, is_default, created_at, updated_at, deleted_at, sync_seq",
        r#"
        CREATE TABLE candidate_sources_v6_new (
            id TEXT PRIMARY KEY NOT NULL,
            key TEXT NOT NULL,
            label TEXT NOT NULL,
            is_default INTEGER NOT NULL DEFAULT 0,
            created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            deleted_at DATETIME,
            sync_seq INTEGER NOT NULL DEFAULT 0
        );
        "#,
    ),
    (
        "tags",
        "id, name, created_at, updated_at, deleted_at, sync_seq",
        r#"
        CREATE TABLE tags_v6_new (
            id TEXT PRIMARY KEY NOT NULL,
            name TEXT NOT NULL COLLATE NOCASE,
            created_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            updated_at DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')),
            deleted_at DATETIME,
            sync_seq INTEGER NOT NULL DEFAULT 0
        );
        "#,
    ),
];

struct SyncedTableTimestamps {
    table: &'static str,
    pk_cols: &'static [&'static str],
    ts_cols: &'static [&'static str],
}

const SYNCED_TABLE_TIMESTAMPS: &[SyncedTableTimestamps] = &[
    SyncedTableTimestamps {
        table: "clients",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "jobs",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "pipeline_stages",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "candidate_profiles",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "job_applications",
        pk_cols: &["id"],
        ts_cols: &["applied_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "candidate_resumes",
        pk_cols: &["id"],
        ts_cols: &[
            "uploaded_at",
            "updated_at",
            "deleted_at",
            "remote_verified_at",
        ],
    },
    SyncedTableTimestamps {
        table: "candidate_notes",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "client_notes",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "job_notes",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "job_attachments",
        pk_cols: &["id"],
        ts_cols: &[
            "uploaded_at",
            "updated_at",
            "deleted_at",
            "remote_verified_at",
        ],
    },
    SyncedTableTimestamps {
        table: "skill_aliases",
        pk_cols: &["surface_form"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "candidate_sources",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "tags",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "candidate_tags",
        pk_cols: &["candidate_profile_id", "tag_id"],
        ts_cols: &["updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "calendar_events",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
    SyncedTableTimestamps {
        table: "event_notes",
        pk_cols: &["id"],
        ts_cols: &["created_at", "updated_at", "deleted_at"],
    },
];

/// Returns true if `table` has a SQLite autoindex created by an inline `UNIQUE` constraint (`origin == 'u'`).
fn has_unique_autoindex(conn: &Connection, table: &str) -> Result<bool> {
    let sql = format!("PRAGMA index_list(\"{table}\")");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let origin: String = row.get(3)?;
        if origin == "u" {
            return Ok(true);
        }
    }
    Ok(false)
}

fn rebuild_table_without_inline_unique(
    tx: &Connection,
    table: &str,
    cols: &str,
    create_new_sql: &str,
) -> Result<()> {
    let existing_cols = Database::get_table_columns(tx, table)?;
    let copy_cols: Vec<&str> = cols
        .split(',')
        .map(str::trim)
        .filter(|col| existing_cols.contains(&col.to_ascii_lowercase()))
        .collect();
    let copy_col_list = copy_cols.join(", ");
    let tmp_table = format!("{table}_v6_new");

    tx.execute_batch(create_new_sql)
        .with_context(|| format!("Failed to create {tmp_table} during v6 migration"))?;

    let copy_sql =
        format!("INSERT INTO {tmp_table} ({copy_col_list}) SELECT {copy_col_list} FROM {table}");
    tx.execute(&copy_sql, [])
        .with_context(|| format!("Failed to copy rows from {table} into {tmp_table}"))?;

    tx.execute_batch(&format!(
        "DROP TABLE {table}; ALTER TABLE {tmp_table} RENAME TO {table};"
    ))
    .with_context(|| format!("Failed to swap {tmp_table} into {table}"))?;

    Ok(())
}

fn normalize_table_timestamps(tx: &Connection, spec: &SyncedTableTimestamps) -> Result<()> {
    let existing_cols = Database::get_table_columns(tx, spec.table)?;
    for &col in spec.ts_cols {
        if !existing_cols.contains(&col.to_ascii_lowercase()) {
            continue;
        }

        // Fast SQL pass for legacy SQLite CURRENT_TIMESTAMP strings: 'YYYY-MM-DD HH:MM:SS'
        let sql_fast = format!(
            "UPDATE {table} \
             SET {col} = substr({col}, 1, 10) || 'T' || substr({col}, 12, 8) || '.000000Z' \
             WHERE {col} IS NOT NULL AND {col} GLOB '????-??-?? ??:??:??'",
            table = spec.table,
        );
        tx.execute(&sql_fast, []).with_context(|| {
            format!(
                "Failed to normalize legacy CURRENT_TIMESTAMP values in {}.{}",
                spec.table, col
            )
        })?;

        // Fallback Rust pass for any other non-canonical non-null values (without altering sync_seq)
        let pk_select = spec.pk_cols.join(", ");
        let select_sql = format!(
            "SELECT {pk_select}, {col} FROM {table} \
             WHERE {col} IS NOT NULL AND {col} NOT GLOB '????-??-??T??:??:??.??????Z'",
            table = spec.table,
        );
        let pk_count = spec.pk_cols.len();
        let rows_to_fix: Vec<(Vec<String>, String)> = {
            let mut stmt = tx.prepare(&select_sql)?;
            let rows = stmt.query_map([], |row| {
                let mut pks = Vec::with_capacity(pk_count);
                for i in 0..pk_count {
                    pks.push(row.get::<_, String>(i)?);
                }
                let raw: Option<String> = match row.get_ref(pk_count)? {
                    ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
                    ValueRef::Integer(v) => Some(v.to_string()),
                    ValueRef::Real(v) => Some(v.to_string()),
                    ValueRef::Null | ValueRef::Blob(_) => None,
                };
                Ok((pks, raw))
            })?;
            let mut updates = Vec::new();
            for row in rows {
                let (pks, Some(raw)) = row? else {
                    continue;
                };
                let normalized = normalize_sync_timestamp(&raw);
                if normalized != raw {
                    updates.push((pks, normalized));
                }
            }
            updates
        };

        if !rows_to_fix.is_empty() {
            let where_clause = spec
                .pk_cols
                .iter()
                .enumerate()
                .map(|(idx, pk)| format!("{pk} = ?{}", idx + 2))
                .collect::<Vec<_>>()
                .join(" AND ");
            let update_sql = format!(
                "UPDATE {table} SET {col} = ?1 WHERE {where_clause}",
                table = spec.table,
            );
            let mut stmt = tx.prepare(&update_sql)?;
            for (pks, normalized) in rows_to_fix {
                let mut params_vec: Vec<String> = Vec::with_capacity(pk_count + 1);
                params_vec.push(normalized);
                params_vec.extend(pks);
                stmt.execute(params_from_iter(params_vec.iter()))?;
            }
        }
    }
    Ok(())
}

/// Migrate a v5 (or intermediate pre-v6) SQLite database to schema v6.
pub(super) fn migrate_to_v6(conn: &mut Connection) -> Result<()> {
    conn.execute("PRAGMA foreign_keys = OFF", [])
        .context("Failed to disable foreign keys for v6 migration")?;

    let result = (|| -> Result<()> {
        let tx = conn
            .transaction()
            .context("Failed to begin schema v6 migration transaction")?;

        tx.execute_batch(SYNC_CONFLICTS_DDL)
            .context("Failed to create sync_conflicts table")?;

        for &(table, cols, create_new_sql) in REBUILD_TABLES {
            if has_unique_autoindex(&tx, table)? {
                rebuild_table_without_inline_unique(&tx, table, cols, create_new_sql)?;
            }
        }

        for spec in SYNCED_TABLE_TIMESTAMPS {
            normalize_table_timestamps(&tx, spec)?;
        }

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
                "Foreign key check failed during v6 migration: {}",
                fk_violations.join("; ")
            );
        }

        tx.execute_batch("PRAGMA user_version = 6;")
            .context("Failed to set PRAGMA user_version = 6")?;
        tx.commit()
            .context("Failed to commit schema v6 migration transaction")?;
        Ok(())
    })();

    let _ = conn.execute("PRAGMA foreign_keys = ON", []);
    result
}
