use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::{params, Transaction};

use crate::db::{new_uuid_v7, Database};

const NOW_EXPR: &str = "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')";

/// ID translation maps from legacy integer PKs to v5 UUIDv7 TEXT PKs.
#[derive(Default)]
pub(super) struct IdMaps {
    pub(super) clients: HashMap<i64, String>,
    pub(super) sources: HashMap<i64, String>,
    pub(super) tags: HashMap<i64, String>,
    pub(super) jobs: HashMap<i64, String>,
    pub(super) stages: HashMap<i64, String>,
    pub(super) candidates: HashMap<i64, String>,
    pub(super) apps: HashMap<i64, String>,
    pub(super) events: HashMap<i64, String>,
}

pub(super) fn deterministic_source_uuid(key: &str) -> Option<&'static str> {
    match key {
        "naukri" => Some("00000000-0000-7000-8000-000000000001"),
        "linkedin" => Some("00000000-0000-7000-8000-000000000002"),
        "direct" => Some("00000000-0000-7000-8000-000000000003"),
        "bulk_sourcing" => Some("00000000-0000-7000-8000-000000000004"),
        "resume_ingestion" => Some("00000000-0000-7000-8000-000000000005"),
        _ => None,
    }
}

pub(super) fn col_or_null(cols: &HashSet<String>, name: &str) -> String {
    if cols.contains(&name.to_ascii_lowercase()) {
        name.to_string()
    } else {
        "NULL".to_string()
    }
}

pub(super) fn col_or_default(cols: &HashSet<String>, name: &str, default_expr: &str) -> String {
    if cols.contains(&name.to_ascii_lowercase()) {
        format!("COALESCE({name}, {default_expr})")
    } else {
        default_expr.to_string()
    }
}

pub(super) fn timestamp_pair_exprs(cols: &HashSet<String>, base_col: &str) -> (String, String) {
    let base = col_or_default(cols, base_col, NOW_EXPR);
    let updated = if cols.contains("updated_at") {
        format!("COALESCE(updated_at, {base})")
    } else {
        base.clone()
    };
    (base, updated)
}

pub(super) fn opt_str(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    row.get(idx)
}

pub(super) fn warn_dropped_orphans(table: &'static str, parent: &'static str, dropped: usize) {
    if dropped > 0 {
        tracing::warn!(
            table,
            parent,
            dropped,
            "Dropped orphan rows during v5 migration"
        );
    }
}

pub(super) fn migrate_simple_notes(
    tx: &Transaction<'_>,
    table: &'static str,
    parent_col: &'static str,
    parent_map: &HashMap<i64, String>,
) -> Result<()> {
    let legacy_table = format!("{table}_v4_legacy");
    let cols = Database::get_table_columns(tx, &legacy_table)?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT {parent_col}, content, {pinned}, {created}, {updated} FROM {legacy_table}",
        pinned = col_or_default(&cols, "pinned", "0"),
    );
    let insert_sql = format!(
        "INSERT INTO {table} (id, {parent_col}, content, pinned, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)"
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(&insert_sql)?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_parent_id: i64 = r.get(0)?;
        let Some(new_parent_id) = parent_map.get(&old_parent_id) else {
            dropped += 1;
            continue;
        };
        insert_stmt.execute(params![
            new_uuid_v7(),
            new_parent_id,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ])?;
    }
    warn_dropped_orphans(table, parent_col, dropped);
    Ok(())
}
