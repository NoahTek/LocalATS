mod conflicts;
mod lww;
mod pull;
mod push;
mod resolve;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::types::{ToSqlOutput, Value as SqlValue};
use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, Row, Savepoint, ToSql, Transaction,
    TransactionBehavior,
};
use serde_json::{Map, Number, Value};

use crate::models::{SyncChange, SyncConflict, SyncStatusInfo, SyncTable};

use super::Database;
use conflicts::{classify_constraint_conflict, lookup_natural_key_conflict_updated_at};
use lww::{compare_lww, lww_existing_won_reason, LwwDecision};

pub(crate) use conflicts::clear_sync_conflict_for_row;
pub use conflicts::is_terminal_conflict_reason;
pub use lww::{normalize_sync_timestamp, now_sync_timestamp, parse_sync_timestamp};

/// `app_settings` key holding the server's persisted high-water `sync_seq`.
pub const SYNC_SERVER_SEQ_KEY: &str = "sync_server_seq";
/// `app_settings` key holding a client device's last pulled `sync_seq` cursor.
pub const SYNC_LAST_PULL_SEQ_KEY: &str = "sync_last_pull_seq";

const DEFAULT_PULL_LIMIT: usize = 500;
const MAX_PULL_LIMIT: usize = 5000;
const MAX_PULL_FK_RETRIES: u32 = 5;
const MAX_REPLAY_PASSES: usize = 3;

/// Local-only columns excluded from canonical LWW tie-break hashing.
const LOCAL_ONLY_BLOB_COLS: &[&str] = &[
    "file_path",
    "has_local",
    "has_remote",
    "pending_upload",
    "remote_verified_at",
];

fn sql_value_to_json(val: SqlValue) -> Value {
    match val {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => Value::Number(Number::from(i)),
        SqlValue::Real(f) => Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        SqlValue::Text(s) => Value::String(s),
        SqlValue::Blob(_) => Value::Null,
    }
}

pub(super) fn json_to_sql_value(val: &Value) -> SqlValue {
    match val {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u)
                    .map(SqlValue::Integer)
                    .unwrap_or_else(|_| SqlValue::Real(u as f64))
            } else {
                SqlValue::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => {
            SqlValue::Text(serde_json::to_string(val).unwrap_or_default())
        }
    }
}

pub(super) struct SqlParam(SqlValue);

impl ToSql for SqlParam {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed((&self.0).into()))
    }
}

pub(super) fn pk_expr_for(table: SyncTable) -> &'static str {
    match table {
        SyncTable::CandidateTags => "t.candidate_profile_id || ':' || t.tag_id",
        SyncTable::SkillAliases => "t.surface_form",
        _ => "t.id",
    }
}

pub(super) fn canonical_row_id(table: SyncTable, pk_vals: &[String]) -> String {
    match table {
        SyncTable::CandidateTags => format!("{}:{}", pk_vals[0], pk_vals[1]),
        SyncTable::SkillAliases => pk_vals[0].trim().to_lowercase(),
        _ => pk_vals[0].clone(),
    }
}

pub(super) fn extract_pk_values(
    table: SyncTable,
    id: &str,
    payload: &Map<String, Value>,
) -> Result<Vec<String>> {
    match table {
        SyncTable::CandidateTags => {
            let has_cid = payload.contains_key("candidate_profile_id");
            let has_tid = payload.contains_key("tag_id");
            if has_cid || has_tid {
                let cid = payload
                    .get("candidate_profile_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .context("Missing or invalid candidate_profile_id in candidate_tags payload")?;
                let tid = payload
                    .get("tag_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .context("Missing or invalid tag_id in candidate_tags payload")?;
                if !id.is_empty() {
                    let (id_cid, id_tid) = id.split_once(':').with_context(|| {
                        format!("Invalid composite key for candidate_tags: '{id}'")
                    })?;
                    if id_cid != cid || id_tid != tid {
                        anyhow::bail!(
                            "PK mismatch for candidate_tags: id '{id}' does not match payload '{cid}:{tid}'"
                        );
                    }
                }
                return Ok(vec![cid.to_string(), tid.to_string()]);
            }
            let (cid, tid) = id
                .split_once(':')
                .with_context(|| format!("Invalid composite key for candidate_tags: '{id}'"))?;
            if cid.is_empty() || tid.is_empty() {
                anyhow::bail!("Invalid composite key for candidate_tags: '{id}'");
            }
            Ok(vec![cid.to_string(), tid.to_string()])
        }
        SyncTable::SkillAliases => {
            let norm_id = id.trim().to_lowercase();
            let norm_payload = match payload.get("surface_form") {
                None | Some(Value::Null) => None,
                Some(Value::String(sf)) => {
                    let norm = sf.trim().to_lowercase();
                    if norm.is_empty() {
                        anyhow::bail!("Empty primary key for skill_aliases");
                    }
                    Some(norm)
                }
                Some(_) => {
                    anyhow::bail!("Invalid surface_form in skill_aliases payload");
                }
            };
            match (norm_id.is_empty(), norm_payload) {
                (false, Some(sf)) if norm_id != sf => {
                    anyhow::bail!(
                        "PK mismatch for skill_aliases: id '{norm_id}' does not match payload surface_form '{sf}'"
                    );
                }
                (_, Some(sf)) => Ok(vec![sf]),
                (false, None) => Ok(vec![norm_id]),
                (true, None) => anyhow::bail!("Empty primary key for skill_aliases"),
            }
        }
        _ => {
            if id.is_empty() {
                anyhow::bail!("Empty primary key for {}", table.as_str());
            }
            if let Some(val) = payload.get("id") {
                if !val.is_null() {
                    let pid = val.as_str().with_context(|| {
                        format!(
                            "PK mismatch for {}: payload id is not a string",
                            table.as_str()
                        )
                    })?;
                    if pid != id {
                        anyhow::bail!(
                            "PK mismatch for {}: id '{id}' does not match payload id '{pid}'",
                            table.as_str()
                        );
                    }
                }
            }
            Ok(vec![id.to_string()])
        }
    }
}

fn format_pk_id(table: SyncTable, row_map: &Map<String, Value>) -> Result<String> {
    match table {
        SyncTable::CandidateTags => {
            let cid = row_map
                .get("candidate_profile_id")
                .and_then(Value::as_str)
                .context("Missing candidate_profile_id in candidate_tags row")?;
            let tid = row_map
                .get("tag_id")
                .and_then(Value::as_str)
                .context("Missing tag_id in candidate_tags row")?;
            Ok(format!("{cid}:{tid}"))
        }
        SyncTable::SkillAliases => row_map
            .get("surface_form")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .context("Missing surface_form in skill_aliases row"),
        _ => row_map
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .with_context(|| format!("Missing id in {} row", table.as_str())),
    }
}

pub(super) fn row_to_sync_change(
    table: SyncTable,
    row: &Row<'_>,
) -> rusqlite::Result<Option<SyncChange>> {
    let cols = table.columns();
    let mut payload = Map::with_capacity(cols.len());
    for (idx, col) in cols.iter().enumerate() {
        let val: SqlValue = row.get(idx)?;
        payload.insert((*col).to_string(), sql_value_to_json(val));
    }

    let id = match format_pk_id(table, &payload) {
        Ok(id) => id,
        Err(_) => return Ok(None),
    };
    let updated_at = payload
        .get("updated_at")
        .and_then(Value::as_str)
        .map(normalize_sync_timestamp)
        .unwrap_or_default();
    let deleted_at = payload
        .get("deleted_at")
        .and_then(Value::as_str)
        .map(normalize_sync_timestamp);
    let sync_seq = payload.get("sync_seq").and_then(Value::as_i64).unwrap_or(0);

    Ok(Some(SyncChange {
        table,
        id,
        payload,
        updated_at,
        deleted_at,
        sync_seq,
        // `origin_device_id` is request-envelope metadata and is not stored in row tables.
        origin_device_id: None,
    }))
}

pub(super) fn build_pk_where(pk_cols: &[&str], start_idx: usize) -> String {
    pk_cols
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", start_idx + i))
        .collect::<Vec<_>>()
        .join(" AND ")
}

pub(super) fn read_existing_row(
    conn: &Connection,
    table: SyncTable,
    pk_vals: &[String],
) -> Result<Option<SyncChange>> {
    let cols = table.columns().join(", ");
    let pk_cols = table.pk_columns();
    let where_clause = build_pk_where(pk_cols, 1);
    let sql = format!("SELECT {cols} FROM {} WHERE {where_clause}", table.as_str());
    let params_vec: Vec<SqlParam> = pk_vals
        .iter()
        .map(|s| SqlParam(SqlValue::Text(s.clone())))
        .collect();
    let result = conn
        .query_row(&sql, params_from_iter(params_vec.iter()), |row| {
            row_to_sync_change(table, row)
        })
        .optional()?
        .flatten();
    Ok(result)
}

pub(super) fn prepare_write_columns(
    table: SyncTable,
    pk_vals: &[String],
    change: &SyncChange,
    assigned_seq: i64,
    is_client_pull: bool,
    existing: Option<&SyncChange>,
) -> Vec<(&'static str, SqlValue)> {
    let pk_cols = table.pk_columns();
    let mut out: Vec<(&'static str, SqlValue)> = Vec::with_capacity(table.columns().len());

    let norm_updated = normalize_sync_timestamp(&change.updated_at);
    let norm_deleted = change.deleted_at.as_deref().map(normalize_sync_timestamp);

    let same_blob_sha = if table.is_file_backed() {
        let has_incoming_sha_key = change.payload.contains_key("sha256");
        match (
            existing,
            has_incoming_sha_key,
            existing
                .and_then(|e| e.payload.get("sha256"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty()),
            change
                .payload
                .get("sha256")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty()),
        ) {
            // Sparse updates omitting `sha256` leave the stored column unchanged,
            // so preserve existing blob metadata instead of treating it as a sha change.
            (Some(_), false, _, _) => true,
            (Some(_), true, Some(ex_sha), Some(inc_sha)) => ex_sha == inc_sha,
            // Legacy v4->v5 migrated rows have sha256 = NULL on both client and server;
            // echoing or updating metadata must not clobber has_local/pending_upload/file_path.
            (Some(_), true, None, None) => true,
            _ => false,
        }
    } else {
        false
    };

    for &col in table.columns() {
        if let Some(pk_idx) = pk_cols.iter().position(|c| *c == col) {
            out.push((col, SqlValue::Text(pk_vals[pk_idx].clone())));
            continue;
        }
        if col == "updated_at" {
            out.push((col, SqlValue::Text(norm_updated.clone())));
            continue;
        }
        if col == "deleted_at" {
            let v = match &norm_deleted {
                Some(ts) => SqlValue::Text(ts.clone()),
                None => SqlValue::Null,
            };
            out.push((col, v));
            continue;
        }
        if col == "sync_seq" {
            out.push((col, SqlValue::Integer(assigned_seq)));
            continue;
        }
        if table == SyncTable::CalendarEvents && matches!(col, "starts_at" | "ends_at") {
            if let Some(val) = change.payload.get(col) {
                let v = match val {
                    Value::String(s) => {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            SqlValue::Null
                        } else {
                            SqlValue::Text(normalize_sync_timestamp(trimmed))
                        }
                    }
                    Value::Null => SqlValue::Null,
                    other => json_to_sql_value(other),
                };
                out.push((col, v));
            }
            continue;
        }
        if table == SyncTable::CandidateProfiles && col == "email" {
            if let Some(val) = change.payload.get(col) {
                let v = match val {
                    Value::String(s) => {
                        let trimmed = s.trim().to_lowercase();
                        if trimmed.is_empty() {
                            SqlValue::Null
                        } else {
                            SqlValue::Text(trimmed)
                        }
                    }
                    Value::Null => SqlValue::Null,
                    other => json_to_sql_value(other),
                };
                out.push((col, v));
            }
            continue;
        }

        // Preserve local blob state on client pull instead of falsely marking
        // remote-only files as present locally or copying the server's `file_path`.
        if is_client_pull && table.is_file_backed() {
            match col {
                "has_local" | "pending_upload" => {
                    let preserved = if same_blob_sha {
                        existing
                            .and_then(|e| e.payload.get(col))
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    out.push((col, SqlValue::Integer(preserved)));
                    continue;
                }
                "file_path" => {
                    let preserved = if same_blob_sha {
                        let local_has = existing
                            .and_then(|e| e.payload.get("has_local"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        if local_has != 0 {
                            existing
                                .and_then(|e| e.payload.get("file_path"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                        } else {
                            ""
                        }
                    } else {
                        ""
                    };
                    out.push((col, SqlValue::Text(preserved.to_string())));
                    continue;
                }
                _ => {}
            }
        }

        // On server push, never trust client-supplied storage fields
        // (`file_path`, `has_local`, `pending_upload`, `has_remote`, `remote_verified_at`).
        // Only preserve server-side remote verification metadata when the row already exists
        // with the same sha256 and `has_remote = 1`; new or sha-changed rows
        // default to `has_remote = 0`, `remote_verified_at = NULL`, and the
        // existing server `file_path` (or empty placeholder if new).
        if !is_client_pull && table.is_file_backed() {
            let server_has_remote = same_blob_sha
                && existing
                    .and_then(|e| e.payload.get("has_remote"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    != 0;
            match col {
                "has_local" | "pending_upload" => {
                    let preserved = existing
                        .and_then(|e| e.payload.get(col))
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    out.push((col, SqlValue::Integer(preserved)));
                    continue;
                }
                "has_remote" => {
                    out.push((
                        col,
                        SqlValue::Integer(if server_has_remote { 1 } else { 0 }),
                    ));
                    continue;
                }
                "remote_verified_at" => {
                    let preserved = if server_has_remote {
                        existing
                            .and_then(|e| e.payload.get(col))
                            .map(json_to_sql_value)
                            .unwrap_or(SqlValue::Null)
                    } else {
                        SqlValue::Null
                    };
                    out.push((col, preserved));
                    continue;
                }
                "file_path" => {
                    let preserved = existing
                        .and_then(|e| e.payload.get("file_path"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    out.push((col, SqlValue::Text(preserved.to_string())));
                    continue;
                }
                _ => {}
            }
        }

        if let Some(val) = change.payload.get(col) {
            out.push((col, json_to_sql_value(val)));
        }
    }

    out
}

pub(super) enum RowWriteOutcome {
    Applied,
    Conflict(SyncConflict),
}

pub(super) fn run_row_write_with_savepoint<F>(
    tx: &mut Transaction<'_>,
    change: &SyncChange,
    row_id: &str,
    existing_updated_at: &str,
    conflicts: &mut Vec<SyncConflict>,
    op: F,
) -> Result<RowWriteOutcome>
where
    F: FnOnce(&Savepoint<'_>) -> Result<()>,
{
    let mut sp = tx.savepoint_with_name("sp_sync_row")?;
    match op(&sp) {
        Ok(()) => {
            sp.commit()?;
            Ok(RowWriteOutcome::Applied)
        }
        Err(err) => {
            if let Some(reason) = classify_constraint_conflict(&err) {
                sp.rollback()?;
                drop(sp);
                let existing_ts = if matches!(
                    reason,
                    "foreign_key_constraint_conflict" | "not_null_constraint_conflict"
                ) || !existing_updated_at.is_empty()
                {
                    existing_updated_at.to_string()
                } else {
                    lookup_natural_key_conflict_updated_at(tx, change).unwrap_or_default()
                };
                let conflict = SyncConflict {
                    table: change.table,
                    id: row_id.to_string(),
                    incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                    existing_updated_at: existing_ts,
                    reason: reason.to_string(),
                };
                conflicts.push(conflict.clone());
                Ok(RowWriteOutcome::Conflict(conflict))
            } else {
                Err(err)
            }
        }
    }
}

pub(super) fn delete_row_origin_conn(
    conn: &Connection,
    table: SyncTable,
    row_id: &str,
) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_row_origins WHERE table_name = ?1 AND row_id = ?2",
        params![table.as_str(), row_id],
    )?;
    Ok(())
}

pub(super) fn upsert_row_origin_conn(
    conn: &Connection,
    table: SyncTable,
    row_id: &str,
    origin_device_id: Option<&str>,
) -> Result<()> {
    let Some(device_id) = origin_device_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO sync_row_origins (table_name, row_id, origin_device_id)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(table_name, row_id) DO UPDATE SET
             origin_device_id = excluded.origin_device_id",
        params![table.as_str(), row_id, device_id],
    )?;
    Ok(())
}

pub(super) fn effective_push_origin<'a>(
    change: &'a SyncChange,
    request_device_id: Option<&'a str>,
) -> Option<&'a str> {
    change
        .origin_device_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| request_device_id.map(str::trim).filter(|s| !s.is_empty()))
}

pub(super) fn dedup_live_stages<'a>(
    job_changes: Vec<&'a SyncChange>,
    is_pull: bool,
    skipped: &mut usize,
    conflicts: &mut Vec<SyncConflict>,
) -> Vec<&'a SyncChange> {
    let mut deduped: Vec<&'a SyncChange> = Vec::with_capacity(job_changes.len());
    let mut index_by_id: HashMap<&'a str, usize> = HashMap::with_capacity(job_changes.len());

    for change in job_changes {
        if let Some(&idx) = index_by_id.get(change.id.as_str()) {
            let prev = deduped[idx];
            if is_pull && change.sync_seq != prev.sync_seq {
                if change.sync_seq > prev.sync_seq {
                    deduped[idx] = change;
                }
                *skipped += 1;
                continue;
            }
            match compare_lww(change, prev) {
                LwwDecision::IncomingWins => {
                    conflicts.push(SyncConflict {
                        table: prev.table,
                        id: prev.id.clone(),
                        incoming_updated_at: normalize_sync_timestamp(&prev.updated_at),
                        existing_updated_at: normalize_sync_timestamp(&change.updated_at),
                        reason: lww_existing_won_reason(prev, change).to_string(),
                    });
                    deduped[idx] = change;
                    *skipped += 1;
                }
                LwwDecision::ExistingWins => {
                    conflicts.push(SyncConflict {
                        table: change.table,
                        id: change.id.clone(),
                        incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                        existing_updated_at: normalize_sync_timestamp(&prev.updated_at),
                        reason: lww_existing_won_reason(change, prev).to_string(),
                    });
                    *skipped += 1;
                }
                LwwDecision::Identical => {
                    *skipped += 1;
                }
            }
        } else {
            index_by_id.insert(change.id.as_str(), deduped.len());
            deduped.push(change);
        }
    }

    deduped
}

pub(super) struct PlannedStageWrite<'a> {
    change: &'a SyncChange,
    pk_vals: Vec<String>,
    row_id: String,
    existing: Option<SyncChange>,
    clear_conflict: bool,
}

pub(super) fn park_active_stages_for_job(
    conn: &Connection,
    job_id: &str,
    winners: &[PlannedStageWrite<'_>],
) -> Result<()> {
    let active_stages: Vec<(String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT id, position FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC, id ASC",
        )?;
        let rows = stmt
            .query_map(params![job_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    let winner_ids: HashSet<&str> = winners.iter().map(|w| w.change.id.as_str()).collect();
    let min_active_pos = active_stages.iter().map(|(_, pos)| *pos).min().unwrap_or(0);
    let min_incoming_pos = winners
        .iter()
        .filter_map(|w| w.change.payload.get("position").and_then(Value::as_i64))
        .min()
        .unwrap_or(0);
    let temp_base = min_active_pos
        .min(min_incoming_pos)
        .min(0)
        .saturating_sub(1);

    // Park only active rows that are being overwritten in this batch so untouched
    // rows never remain at temporary negative positions. Do not touch updated_at/sync_seq.
    let mut idx = 0_i64;
    for (stage_id, _) in &active_stages {
        if !winner_ids.contains(stage_id.as_str()) {
            continue;
        }
        let temp_pos = temp_base.saturating_sub(idx);
        conn.execute(
            "UPDATE pipeline_stages SET position = ?1 WHERE id = ?2 AND job_id = ?3 AND deleted_at IS NULL",
            params![temp_pos, stage_id, job_id],
        )?;
        idx += 1;
    }
    Ok(())
}

pub(super) fn insert_row(
    conn: &Connection,
    table: SyncTable,
    cols: &[(&'static str, SqlValue)],
) -> Result<()> {
    let col_names = cols.iter().map(|(c, _)| *c).collect::<Vec<_>>().join(", ");
    let placeholders = (1..=cols.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO {} ({col_names}) VALUES ({placeholders})",
        table.as_str()
    );
    let params_vec: Vec<SqlParam> = cols.iter().map(|(_, v)| SqlParam(v.clone())).collect();
    conn.execute(&sql, params_from_iter(params_vec.iter()))
        .with_context(|| format!("Failed to insert synced row into {}", table.as_str()))?;
    Ok(())
}

pub(super) fn update_row(
    conn: &Connection,
    table: SyncTable,
    pk_vals: &[String],
    cols: &[(&'static str, SqlValue)],
) -> Result<()> {
    let pk_cols = table.pk_columns();
    let mut set_parts = Vec::new();
    let mut params_vec: Vec<SqlParam> = Vec::new();

    for (col, val) in cols {
        if pk_cols.contains(col) {
            continue;
        }
        params_vec.push(SqlParam(val.clone()));
        set_parts.push(format!("{col} = ?{}", params_vec.len()));
    }

    let mut where_parts = Vec::new();
    for (pk_col, pk_val) in pk_cols.iter().zip(pk_vals.iter()) {
        params_vec.push(SqlParam(SqlValue::Text(pk_val.clone())));
        where_parts.push(format!("{pk_col} = ?{}", params_vec.len()));
    }

    let sql = format!(
        "UPDATE {} SET {} WHERE {}",
        table.as_str(),
        set_parts.join(", "),
        where_parts.join(" AND ")
    );
    conn.execute(&sql, params_from_iter(params_vec.iter()))
        .with_context(|| format!("Failed to update synced row in {}", table.as_str()))?;
    Ok(())
}

pub(super) fn read_setting_i64_conn(conn: &Connection, key: &str) -> Result<i64> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val.and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0))
}

pub(super) fn set_setting_i64_conn(conn: &Connection, key: &str, value: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value.to_string()],
    )?;
    Ok(())
}

fn read_max_table_seq_conn(conn: &Connection) -> Result<i64> {
    static SQL: OnceLock<String> = OnceLock::new();
    let sql = SQL.get_or_init(|| {
        let parts: Vec<String> = SyncTable::ALL
            .iter()
            .map(|t| format!("COALESCE((SELECT MAX(sync_seq) FROM {}), 0)", t.as_str()))
            .collect();
        format!("SELECT MAX({})", parts.join(", "))
    });
    let max_seq: i64 = conn.query_row(sql.as_str(), [], |r| r.get(0))?;
    Ok(max_seq)
}

pub(super) fn read_server_seq_conn(conn: &Connection) -> Result<i64> {
    let persisted = read_setting_i64_conn(conn, SYNC_SERVER_SEQ_KEY)?;
    let table_max = read_max_table_seq_conn(conn)?;
    Ok(persisted.max(table_max))
}

pub(super) fn record_affected_candidate(
    affected: &mut HashSet<String>,
    change: &SyncChange,
    existing: Option<&SyncChange>,
) {
    match change.table {
        SyncTable::CandidateProfiles => {
            affected.insert(change.id.clone());
        }
        SyncTable::CandidateResumes => {
            if let Some(cid) = change
                .payload
                .get("candidate_profile_id")
                .and_then(Value::as_str)
            {
                affected.insert(cid.to_string());
            }
            if let Some(old_cid) = existing
                .and_then(|e| e.payload.get("candidate_profile_id"))
                .and_then(Value::as_str)
            {
                affected.insert(old_cid.to_string());
            }
        }
        _ => {}
    }
}

pub(super) fn sort_changes_topologically(changes: &[SyncChange]) -> Vec<&SyncChange> {
    let mut decorated: Vec<(Option<DateTime<Utc>>, &SyncChange)> = changes
        .iter()
        .map(|c| (parse_sync_timestamp(&c.updated_at), c))
        .collect();
    decorated.sort_by(|(a_dt, a), (b_dt, b)| {
        a.table
            .topo_rank()
            .cmp(&b.table.topo_rank())
            .then_with(|| {
                if a.table == SyncTable::PipelineStages {
                    // Apply tombstones before live rows so freed positions are available.
                    b.deleted_at.is_some().cmp(&a.deleted_at.is_some())
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| match (a_dt, b_dt) {
                (Some(at), Some(bt)) => at.cmp(bt),
                // Malformed timestamps sort before valid ones so valid applies last (matching compare_lww).
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (None, None) => a.updated_at.trim().cmp(b.updated_at.trim()),
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    decorated.into_iter().map(|(_, c)| c).collect()
}

pub(super) fn dirty_tables_union_sql() -> &'static str {
    static SQL: OnceLock<String> = OnceLock::new();
    SQL.get_or_init(|| {
        SyncTable::ALL
            .iter()
            .map(|t| {
                format!(
                    "SELECT '{name}' WHERE EXISTS (SELECT 1 FROM {name} WHERE sync_seq = 0)",
                    name = t.as_str()
                )
            })
            .collect::<Vec<_>>()
            .join(" UNION ALL ")
    })
    .as_str()
}

impl Database {
    /// Return the current monotonic `server_seq` across persisted metadata and all synced tables.
    pub fn get_server_seq(&self) -> Result<i64> {
        let conn = self.read_conn();
        read_server_seq_conn(&conn)
    }

    /// Return the client device's persisted `sync_last_pull_seq` cursor.
    pub fn get_last_pull_seq(&self) -> Result<i64> {
        let conn = self.read_conn();
        read_setting_i64_conn(&conn, SYNC_LAST_PULL_SEQ_KEY)
    }

    /// Persist the client device's `sync_last_pull_seq` cursor.
    pub fn set_last_pull_seq(&self, seq: i64) -> Result<()> {
        let conn = self.write_conn();
        set_setting_i64_conn(&conn, SYNC_LAST_PULL_SEQ_KEY, seq)
    }

    /// Count rows with `sync_seq = 0` (local mutations not yet acknowledged by the server)
    /// from a single atomic WAL snapshot.
    pub fn count_pending_local_changes(&self) -> Result<usize> {
        let mut conn = self.read_conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .context("Failed to start pending local changes snapshot transaction")?;
        let mut total = 0_usize;
        for &table in SyncTable::ALL {
            let sql = format!("SELECT COUNT(*) FROM {} WHERE sync_seq = 0", table.as_str());
            let count: i64 = tx.query_row(&sql, [], |r| r.get(0))?;
            total += count as usize;
        }
        tx.commit()
            .context("Failed to end pending local changes snapshot transaction")?;
        Ok(total)
    }

    /// Return a summary of sync status (`server_seq`, `pending_local_changes`,
    /// and `quarantined_conflicts`) from a single atomic WAL snapshot.
    pub fn get_sync_status(&self) -> Result<SyncStatusInfo> {
        let mut conn = self.read_conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .context("Failed to start sync status snapshot transaction")?;
        let server_seq = read_server_seq_conn(&tx)?;
        let mut pending_local_changes = 0_usize;
        for &table in SyncTable::ALL {
            let sql = format!("SELECT COUNT(*) FROM {} WHERE sync_seq = 0", table.as_str());
            let count: i64 = tx.query_row(&sql, [], |r| r.get(0))?;
            pending_local_changes += count as usize;
        }
        let quarantined_conflicts: i64 =
            tx.query_row("SELECT COUNT(*) FROM sync_conflicts", [], |r| r.get(0))?;
        tx.commit()
            .context("Failed to end sync status snapshot transaction")?;
        Ok(SyncStatusInfo {
            server_seq,
            pending_local_changes,
            quarantined_conflicts: quarantined_conflicts as usize,
        })
    }
}
