use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use rusqlite::{Connection, Transaction};

use crate::db::{Database, DEFAULT_SCHEMA};

const LEGACY_TABLES: &[&str] = &[
    "event_notes",
    "calendar_events",
    "candidate_notes",
    "job_applications",
    "candidate_tags",
    "candidate_resumes",
    "job_attachments",
    "job_notes",
    "pipeline_stages",
    "client_notes",
    "candidate_profiles",
    "jobs",
    "tags",
    "candidate_sources",
    "skill_aliases",
    "app_settings",
    "clients",
];

/// Returns true if the database has legacy integer-keyed entity tables that need v4 -> v5 migration.
pub(in crate::db) fn needs_v5_migration(conn: &Connection) -> Result<bool> {
    for table in [
        "clients",
        "jobs",
        "candidate_profiles",
        "calendar_events",
        "tags",
        "candidate_sources",
    ] {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let col_name: String = row.get(1)?;
            let col_type: String = row.get(2)?;
            if col_name.eq_ignore_ascii_case("id") {
                if col_type.trim().eq_ignore_ascii_case("INTEGER") {
                    return Ok(true);
                }
                break;
            }
        }
    }
    Ok(false)
}

pub(super) fn existing_tables(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = HashSet::new();
    for r in rows {
        out.insert(r?);
    }
    Ok(out)
}

pub(super) fn prepare_v5_tables(
    tx: &Transaction<'_>,
    tables_before: &HashSet<String>,
) -> Result<HashSet<&'static str>> {
    // Drop all triggers so legacy FTS triggers don't interfere.
    let trigger_names: Vec<String> = {
        let mut stmt = tx.prepare("SELECT name FROM sqlite_master WHERE type = 'trigger'")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for trig in trigger_names {
        tx.execute(&format!("DROP TRIGGER IF EXISTS \"{trig}\""), [])?;
    }

    // Drop legacy FTS virtual table before recreating with TEXT candidate_profile_id.
    tx.execute_batch("DROP TABLE IF EXISTS candidate_search_fts;")
        .context("Failed to drop legacy candidate_search_fts")?;

    // Rename existing legacy tables.
    let mut renamed: HashSet<&'static str> = HashSet::new();
    for &table in LEGACY_TABLES {
        if tables_before.contains(table) {
            let legacy_name = format!("{table}_v4_legacy");
            tx.execute(
                &format!("ALTER TABLE \"{table}\" RENAME TO \"{legacy_name}\""),
                [],
            )
            .with_context(|| format!("Failed to rename {table} to {legacy_name}"))?;
            renamed.insert(table);
        }
    }

    // Create v5 tables + built-in candidate_sources from DEFAULT_SCHEMA.
    let (tables_sql, _indexes_sql) = DEFAULT_SCHEMA
        .split_once("-- [INDEXES]")
        .unwrap_or((DEFAULT_SCHEMA, ""));
    tx.execute_batch(tables_sql)
        .context("Failed to create v5 schema tables")?;

    Ok(renamed)
}

pub(super) fn drop_legacy_tables(
    tx: &Transaction<'_>,
    renamed: HashSet<&'static str>,
) -> Result<()> {
    for table in renamed {
        let legacy_name = format!("{table}_v4_legacy");
        tx.execute(&format!("DROP TABLE IF EXISTS \"{legacy_name}\""), [])?;
    }
    Ok(())
}

pub(super) fn finalize_v5_migration(
    tx: &Transaction<'_>,
    user_version: i64,
    tables_before: &HashSet<String>,
    candidate_map: &HashMap<i64, String>,
) -> Result<()> {
    // Apply indexes from DEFAULT_SCHEMA + INDEX_MIGRATIONS.
    Database::ensure_schema_indexes(tx)?;

    // Rebuild FTS5 (and candidate_tags for pre-v1 / missing candidate_tags tables).
    let should_backfill_tags = user_version < 1 || !tables_before.contains("candidate_tags");
    for new_cid in candidate_map.values() {
        if should_backfill_tags {
            Database::sync_candidate_tags_from_profile_conn(tx, new_cid)?;
        }
        Database::sync_candidate_fts_conn(tx, new_cid)?;
    }

    // Verify referential integrity inside the transaction before committing so any
    // violation rolls back instead of committing user_version = 5 on a corrupt DB.
    let fk_violations: i64 =
        tx.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })?;
    if fk_violations > 0 {
        anyhow::bail!(
            "Foreign key check failed with {fk_violations} violation(s) during v5 migration"
        );
    }

    tx.execute_batch("PRAGMA user_version = 5;")
        .context("Failed to bump PRAGMA user_version to 5")?;
    Ok(())
}
