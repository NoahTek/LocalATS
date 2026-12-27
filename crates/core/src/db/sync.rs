use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, NaiveDateTime, SecondsFormat, Utc};
use rusqlite::types::{ToSqlOutput, Value as SqlValue};
use rusqlite::{
    params, params_from_iter, Connection, OptionalExtension, Row, Savepoint, ToSql, Transaction,
    TransactionBehavior,
};
use serde_json::{Map, Number, Value};

use crate::models::sync::{SyncConflictRecord, MAX_PUSH_CHANGES};
use crate::models::{
    SyncApplyPullResult, SyncChange, SyncConflict, SyncPullResponse, SyncPushRequest,
    SyncPushResult, SyncStatusInfo, SyncTable,
};

use super::Database;

/// `app_settings` key holding the server's persisted high-water `sync_seq`.
pub const SYNC_SERVER_SEQ_KEY: &str = "sync_server_seq";
/// `app_settings` key holding a client device's last pulled `sync_seq` cursor.
pub const SYNC_LAST_PULL_SEQ_KEY: &str = "sync_last_pull_seq";

const DEFAULT_PULL_LIMIT: usize = 500;
const MAX_PULL_LIMIT: usize = 5000;
/// Maximum allowed positive clock skew (in seconds) for `updated_at` relative
/// to the evaluating replica's wall clock. Valid timestamps farther in the
/// future than this bound are treated as skewed and cannot overwrite valid
/// non-skewed timestamps.
const MAX_FUTURE_CLOCK_SKEW_SECS: i64 = 5 * 60;

/// Local-only columns excluded from canonical LWW tie-break hashing.
const LOCAL_ONLY_BLOB_COLS: &[&str] = &[
    "file_path",
    "has_local",
    "has_remote",
    "pending_upload",
    "remote_verified_at",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LwwDecision {
    IncomingWins,
    ExistingWins,
    Identical,
}

/// Normalize an RFC 3339 or SQLite UTC timestamp string into `DateTime<Utc>`.
pub fn parse_sync_timestamp(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(naive.and_utc());
        }
    }
    None
}

/// Format a timestamp as normalized UTC RFC 3339 with microsecond precision.
pub fn normalize_sync_timestamp(raw: &str) -> String {
    match parse_sync_timestamp(raw) {
        Some(dt) => dt.to_rfc3339_opts(SecondsFormat::Micros, true),
        None => raw.trim().to_string(),
    }
}

/// Current UTC timestamp formatted for sync columns.
pub fn now_sync_timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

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

fn json_to_sql_value(val: &Value) -> SqlValue {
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

struct SqlParam(SqlValue);

impl ToSql for SqlParam {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed((&self.0).into()))
    }
}

fn extract_pk_values(
    table: SyncTable,
    id: &str,
    payload: &Map<String, Value>,
) -> Result<Vec<String>> {
    match table {
        SyncTable::CandidateTags => {
            if let (Some(Value::String(cid)), Some(Value::String(tid))) =
                (payload.get("candidate_profile_id"), payload.get("tag_id"))
            {
                return Ok(vec![cid.clone(), tid.clone()]);
            }
            let (cid, tid) = id
                .split_once(':')
                .with_context(|| format!("Invalid composite key for candidate_tags: '{id}'"))?;
            Ok(vec![cid.to_string(), tid.to_string()])
        }
        SyncTable::SkillAliases => {
            if let Some(Value::String(sf)) = payload.get("surface_form") {
                return Ok(vec![sf.clone()]);
            }
            if id.is_empty() {
                anyhow::bail!("Empty primary key for skill_aliases");
            }
            Ok(vec![id.to_string()])
        }
        _ => {
            if id.is_empty() {
                anyhow::bail!("Empty primary key for {}", table.as_str());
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

fn row_to_sync_change(table: SyncTable, row: &Row<'_>) -> rusqlite::Result<Option<SyncChange>> {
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

fn build_pk_where(pk_cols: &[&str], start_idx: usize) -> String {
    pk_cols
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", start_idx + i))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn read_existing_row(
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

/// Normalize a payload into a deterministic JSON string for tie-breaking and
/// equality checks (sorted keys, excluding sync metadata and local blob flags).
fn canonical_payload_key(table: SyncTable, payload: &Map<String, Value>) -> String {
    let mut ordered: BTreeMap<&str, Value> = BTreeMap::new();
    for col in table.columns() {
        if matches!(*col, "sync_seq" | "updated_at" | "deleted_at") {
            continue;
        }
        if table.is_file_backed() && LOCAL_ONLY_BLOB_COLS.contains(col) {
            continue;
        }
        let val = payload.get(*col).cloned().unwrap_or(Value::Null);
        let normalized = match val {
            Value::Bool(b) => Value::Number(Number::from(if b { 1 } else { 0 })),
            other => other,
        };
        ordered.insert(col, normalized);
    }
    serde_json::to_string(&ordered).unwrap_or_default()
}

fn is_beyond_future_clock_skew(dt: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let max_valid_ts = now
        .checked_add_signed(Duration::seconds(MAX_FUTURE_CLOCK_SKEW_SECS))
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    dt > max_valid_ts
}

/// Deterministic LWW comparison between an incoming change and the existing row
/// evaluated against an explicit reference timestamp `now`.
///
/// Order of precedence:
/// 1. Parseable timestamps beat malformed timestamps.
/// 2. Valid timestamps at or before `now + MAX_FUTURE_CLOCK_SKEW_SECS` beat
///    far-future timestamps beyond that bound.
/// 3. When both are within bound or both are beyond bound, newer UTC `updated_at`
///    wins so all replicas converge identically.
/// 4. On equal timestamp, soft-delete tombstone (`deleted_at IS NOT NULL`) wins over live row.
/// 5. On equal timestamp and tombstone state, canonical payload string is compared
///    lexicographically (higher wins) so all replicas converge identically regardless
///    of arrival order.
/// 6. If timestamp, tombstone state, and canonical payload are identical, returns `Identical`.
fn compare_lww_at(incoming: &SyncChange, existing: &SyncChange, now: DateTime<Utc>) -> LwwDecision {
    let ts_cmp = match (
        parse_sync_timestamp(&incoming.updated_at),
        parse_sync_timestamp(&existing.updated_at),
    ) {
        (Some(inc_dt), Some(ex_dt)) => {
            let inc_future = is_beyond_future_clock_skew(inc_dt, now);
            let ex_future = is_beyond_future_clock_skew(ex_dt, now);
            match (inc_future, ex_future) {
                (false, true) => std::cmp::Ordering::Greater,
                (true, false) => std::cmp::Ordering::Less,
                _ => inc_dt.cmp(&ex_dt),
            }
        }
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => incoming.updated_at.trim().cmp(existing.updated_at.trim()),
    };

    if ts_cmp.is_gt() {
        return LwwDecision::IncomingWins;
    }
    if ts_cmp.is_lt() {
        return LwwDecision::ExistingWins;
    }

    let inc_deleted = incoming.deleted_at.is_some();
    let ex_deleted = existing.deleted_at.is_some();
    if inc_deleted != ex_deleted {
        return if inc_deleted {
            LwwDecision::IncomingWins
        } else {
            LwwDecision::ExistingWins
        };
    }

    let inc_key = canonical_payload_key(incoming.table, &incoming.payload);
    let ex_key = canonical_payload_key(existing.table, &existing.payload);
    match inc_key.cmp(&ex_key) {
        std::cmp::Ordering::Greater => LwwDecision::IncomingWins,
        std::cmp::Ordering::Less => LwwDecision::ExistingWins,
        std::cmp::Ordering::Equal => LwwDecision::Identical,
    }
}

#[cfg(test)]
fn compare_lww(incoming: &SyncChange, existing: &SyncChange) -> LwwDecision {
    compare_lww_at(incoming, existing, Utc::now())
}

fn lww_existing_won_reason_at(
    incoming: &SyncChange,
    existing: &SyncChange,
    now: DateTime<Utc>,
) -> &'static str {
    match (
        parse_sync_timestamp(&incoming.updated_at),
        parse_sync_timestamp(&existing.updated_at),
    ) {
        (Some(inc_dt), Some(ex_dt)) => {
            if is_beyond_future_clock_skew(inc_dt, now) && !is_beyond_future_clock_skew(ex_dt, now)
            {
                "lww_future_clock_skew"
            } else if inc_dt == ex_dt {
                "lww_tie_break_existing_won"
            } else {
                "lww_stale_timestamp"
            }
        }
        (None, Some(_)) => "lww_invalid_timestamp",
        (None, None) if incoming.updated_at.trim() == existing.updated_at.trim() => {
            "lww_tie_break_existing_won"
        }
        _ => "lww_stale_timestamp",
    }
}

#[cfg(test)]
fn lww_existing_won_reason(incoming: &SyncChange, existing: &SyncChange) -> &'static str {
    lww_existing_won_reason_at(incoming, existing, Utc::now())
}

fn prepare_write_columns(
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
        // remote-only files as present locally.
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
                "file_path" if same_blob_sha => {
                    if let Some(ex_path) = existing
                        .and_then(|e| e.payload.get("file_path"))
                        .and_then(Value::as_str)
                    {
                        let local_has = existing
                            .and_then(|e| e.payload.get("has_local"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        if local_has != 0 {
                            out.push((col, SqlValue::Text(ex_path.to_string())));
                            continue;
                        }
                    }
                }
                _ => {}
            }
        }

        // On server push, never trust client-supplied server storage fields
        // (`file_path`, `has_remote`, `remote_verified_at`). Only preserve
        // server-side remote verification metadata when the row already exists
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

fn is_unique_constraint_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if matches!(
                    sqlite_err.extended_code,
                    rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                        | rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
                )
        )
    })
}

fn is_foreign_key_constraint_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if sqlite_err.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY
        )
    })
}

fn classify_constraint_conflict(err: &anyhow::Error) -> Option<&'static str> {
    if is_unique_constraint_error(err) {
        Some("unique_constraint_conflict")
    } else if is_foreign_key_constraint_error(err) {
        Some("foreign_key_constraint_conflict")
    } else {
        None
    }
}

/// Look up the live row's `updated_at` when an insert/update with a distinct
/// primary key collides on a natural-key partial unique index.
///
/// Natural-key collisions on `tags`, `candidate_sources`, and
/// `candidate_profiles` are intentionally quarantined as
/// `unique_constraint_conflict` rather than auto-merged: merging rows with
/// distinct UUIDs would silently rewrite cross-table foreign keys
/// (`candidate_tags.tag_id`, `candidate_profiles.source_id`, or candidate
/// resumes/applications/notes) and risk conflating distinct entities.
fn lookup_natural_key_conflict_updated_at(
    conn: &Connection,
    change: &SyncChange,
) -> Option<String> {
    let (sql, key) = match change.table {
        SyncTable::Tags => (
            "SELECT updated_at FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL LIMIT 1",
            change.payload.get("name").and_then(Value::as_str)?,
        ),
        SyncTable::CandidateSources => (
            "SELECT updated_at FROM candidate_sources WHERE key = ?1 AND deleted_at IS NULL LIMIT 1",
            change.payload.get("key").and_then(Value::as_str)?,
        ),
        SyncTable::CandidateProfiles => (
            "SELECT updated_at FROM candidate_profiles WHERE lower(email) = lower(?1) AND email IS NOT NULL AND deleted_at IS NULL LIMIT 1",
            change
                .payload
                .get("email")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?,
        ),
        _ => return None,
    };
    conn.query_row(sql, params![key], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .map(|ts| normalize_sync_timestamp(&ts))
}

fn run_row_write_with_savepoint<F>(
    tx: &mut Transaction<'_>,
    change: &SyncChange,
    existing_updated_at: &str,
    conflicts: &mut Vec<SyncConflict>,
    op: F,
) -> Result<bool>
where
    F: FnOnce(&Savepoint<'_>) -> Result<()>,
{
    let mut sp = tx.savepoint_with_name("sp_sync_row")?;
    match op(&sp) {
        Ok(()) => {
            sp.commit()?;
            Ok(true)
        }
        Err(err) => {
            if let Some(reason) = classify_constraint_conflict(&err) {
                sp.rollback()?;
                drop(sp);
                let existing_ts = if reason == "foreign_key_constraint_conflict" {
                    String::new()
                } else if !existing_updated_at.is_empty() {
                    existing_updated_at.to_string()
                } else {
                    lookup_natural_key_conflict_updated_at(tx, change).unwrap_or_default()
                };
                conflicts.push(SyncConflict {
                    table: change.table,
                    id: change.id.clone(),
                    incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                    existing_updated_at: existing_ts,
                    reason: reason.to_string(),
                });
                Ok(false)
            } else {
                Err(err)
            }
        }
    }
}

fn delete_sync_conflict_conn(conn: &Connection, table: SyncTable, record_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
        params![table.as_str(), record_id],
    )?;
    Ok(())
}

/// Remove any quarantined `sync_conflicts` entry for a row after a local
/// mutation resets its `sync_seq = 0`, keeping `quarantined_conflicts` accurate.
pub(crate) fn clear_sync_conflict_for_row(
    conn: &Connection,
    table: SyncTable,
    record_id: &str,
) -> Result<()> {
    delete_sync_conflict_conn(conn, table, record_id)
}

fn upsert_row_origin_conn(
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

fn effective_push_origin<'a>(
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

fn dedup_live_stages<'a>(
    job_changes: Vec<&'a SyncChange>,
    is_pull: bool,
    skipped: &mut usize,
    conflicts: &mut Vec<SyncConflict>,
    mut new_cursor: Option<&mut i64>,
    now: DateTime<Utc>,
) -> Vec<&'a SyncChange> {
    let mut deduped: Vec<&'a SyncChange> = Vec::with_capacity(job_changes.len());
    let mut index_by_id: HashMap<&'a str, usize> = HashMap::with_capacity(job_changes.len());

    for change in job_changes {
        if let Some(cursor) = new_cursor.as_deref_mut() {
            if change.sync_seq > *cursor {
                *cursor = change.sync_seq;
            }
        }

        if let Some(&idx) = index_by_id.get(change.id.as_str()) {
            let prev = deduped[idx];
            if is_pull && change.sync_seq != prev.sync_seq {
                if change.sync_seq > prev.sync_seq {
                    deduped[idx] = change;
                }
                *skipped += 1;
                continue;
            }
            match compare_lww_at(change, prev, now) {
                LwwDecision::IncomingWins => {
                    conflicts.push(SyncConflict {
                        table: prev.table,
                        id: prev.id.clone(),
                        incoming_updated_at: normalize_sync_timestamp(&prev.updated_at),
                        existing_updated_at: normalize_sync_timestamp(&change.updated_at),
                        reason: lww_existing_won_reason_at(prev, change, now).to_string(),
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
                        reason: lww_existing_won_reason_at(change, prev, now).to_string(),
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

fn upsert_sync_conflict_conn(
    conn: &Connection,
    conflict: &SyncConflict,
    quarantined_at: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at, existing_updated_at, quarantined_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(table_name, record_id) DO UPDATE SET
             reason = excluded.reason,
             incoming_updated_at = excluded.incoming_updated_at,
             existing_updated_at = excluded.existing_updated_at,
             quarantined_at = excluded.quarantined_at",
        params![
            conflict.table.as_str(),
            &conflict.id,
            &conflict.reason,
            &conflict.incoming_updated_at,
            &conflict.existing_updated_at,
            quarantined_at,
        ],
    )?;
    Ok(())
}

pub fn is_terminal_conflict_reason(reason: &str) -> bool {
    matches!(
        reason,
        "unique_constraint_conflict" | "foreign_key_constraint_conflict"
    )
}

struct PlannedStageWrite<'a> {
    change: &'a SyncChange,
    pk_vals: Vec<String>,
    existing: Option<SyncChange>,
    clear_conflict: bool,
}

fn park_active_stages_for_job(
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

fn insert_row(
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

fn update_row(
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

fn read_setting_i64_conn(conn: &Connection, key: &str) -> Result<i64> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val.and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0))
}

fn set_setting_i64_conn(conn: &Connection, key: &str, value: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value.to_string()],
    )?;
    Ok(())
}

fn read_max_table_seq_conn(conn: &Connection) -> Result<i64> {
    let mut max_seq = 0_i64;
    for &table in SyncTable::ALL {
        let sql = format!("SELECT COALESCE(MAX(sync_seq), 0) FROM {}", table.as_str());
        let seq: i64 = conn.query_row(&sql, [], |r| r.get(0))?;
        if seq > max_seq {
            max_seq = seq;
        }
    }
    Ok(max_seq)
}

fn read_server_seq_conn(conn: &Connection) -> Result<i64> {
    let persisted = read_setting_i64_conn(conn, SYNC_SERVER_SEQ_KEY)?;
    let table_max = read_max_table_seq_conn(conn)?;
    Ok(persisted.max(table_max))
}

fn record_affected_candidate(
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

fn sort_changes_topologically(changes: &[SyncChange]) -> Vec<&SyncChange> {
    let mut sorted: Vec<&SyncChange> = changes.iter().collect();
    sorted.sort_by(|a, b| {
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
            .then_with(|| a.updated_at.cmp(&b.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });
    sorted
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

    /// Quarantine local unpushed rows (`sync_seq = 0`) that hit terminal sync
    /// conflicts (`unique_constraint_conflict` or `foreign_key_constraint_conflict`).
    ///
    /// Guards the update with `sync_seq = 0 AND updated_at = ?` so concurrent local
    /// edits made after the push started are not silently quarantined.
    pub fn quarantine_sync_conflicts(&self, conflicts: &[SyncConflict]) -> Result<usize> {
        let terminal: Vec<&SyncConflict> = conflicts
            .iter()
            .filter(|c| is_terminal_conflict_reason(&c.reason))
            .collect();
        if terminal.is_empty() {
            return Ok(0);
        }

        let mut conn = self.write_conn();
        let tx = conn
            .transaction()
            .context("Failed to start quarantine sync conflicts transaction")?;
        let now = now_sync_timestamp();
        let mut quarantined = 0_usize;

        for conflict in terminal {
            let pk_vals = match extract_pk_values(conflict.table, &conflict.id, &Map::new()) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let pk_where = build_pk_where(conflict.table.pk_columns(), 1);
            let select_sql = format!(
                "SELECT sync_seq, updated_at FROM {} WHERE {pk_where}",
                conflict.table.as_str()
            );
            let pk_params: Vec<SqlParam> = pk_vals
                .iter()
                .map(|s| SqlParam(SqlValue::Text(s.clone())))
                .collect();
            let current: Option<(i64, String)> = tx
                .query_row(&select_sql, params_from_iter(pk_params.iter()), |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?;

            let Some((current_seq, current_updated_at)) = current else {
                continue;
            };
            if current_seq != 0 {
                continue;
            }
            if current_updated_at != conflict.incoming_updated_at
                && normalize_sync_timestamp(&current_updated_at)
                    != normalize_sync_timestamp(&conflict.incoming_updated_at)
            {
                continue;
            }

            let update_sql = format!(
                "UPDATE {} SET sync_seq = -1 WHERE {pk_where} AND sync_seq = 0 AND updated_at = ?{}",
                conflict.table.as_str(),
                pk_vals.len() + 1
            );
            let mut update_params: Vec<SqlParam> = pk_vals
                .iter()
                .map(|s| SqlParam(SqlValue::Text(s.clone())))
                .collect();
            update_params.push(SqlParam(SqlValue::Text(current_updated_at)));
            let affected = tx.execute(&update_sql, params_from_iter(update_params.iter()))?;
            if affected > 0 {
                upsert_sync_conflict_conn(&tx, conflict, &now)?;
                quarantined += 1;
            }
        }

        tx.commit()
            .context("Failed to commit quarantine sync conflicts transaction")?;
        Ok(quarantined)
    }

    /// List all quarantined sync conflicts ordered by most recently quarantined first.
    pub fn list_sync_conflicts(&self) -> Result<Vec<SyncConflictRecord>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT table_name, record_id, reason, incoming_updated_at, existing_updated_at, quarantined_at
             FROM sync_conflicts
             ORDER BY quarantined_at DESC, table_name ASC, record_id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut records = Vec::with_capacity(rows.len());
        for (
            table_name,
            record_id,
            reason,
            incoming_updated_at,
            existing_updated_at,
            quarantined_at,
        ) in rows
        {
            if let Some(table) = SyncTable::from_str_name(&table_name) {
                records.push(SyncConflictRecord {
                    table,
                    record_id,
                    reason,
                    incoming_updated_at,
                    existing_updated_at,
                    quarantined_at,
                });
            }
        }
        Ok(records)
    }

    /// Re-queue a quarantined conflict row for push (`sync_seq = -1 -> 0`) and
    /// remove its entry from `sync_conflicts`. Returns `true` if a row or conflict
    /// entry was updated/removed.
    pub fn retry_sync_conflict(&self, table: SyncTable, record_id: &str) -> Result<bool> {
        let pk_vals = extract_pk_values(table, record_id, &Map::new())?;
        let mut conn = self.write_conn();
        let tx = conn
            .transaction()
            .context("Failed to start retry sync conflict transaction")?;
        let pk_where = build_pk_where(table.pk_columns(), 1);
        let update_sql = format!(
            "UPDATE {} SET sync_seq = 0 WHERE {pk_where} AND sync_seq = -1",
            table.as_str()
        );
        let pk_params: Vec<SqlParam> = pk_vals
            .iter()
            .map(|s| SqlParam(SqlValue::Text(s.clone())))
            .collect();
        let updated = tx.execute(&update_sql, params_from_iter(pk_params.iter()))?;
        let deleted = tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
            params![table.as_str(), record_id],
        )?;
        tx.commit()
            .context("Failed to commit retry sync conflict transaction")?;
        Ok(updated > 0 || deleted > 0)
    }

    /// Collect dirty local rows (`sync_seq = 0`) in topological FK order for push sync.
    pub fn collect_dirty_changes(&self, limit: Option<usize>) -> Result<Vec<SyncChange>> {
        let conn = self.read_conn();
        let mut changes = Vec::new();
        let max_items = limit.unwrap_or(usize::MAX);

        for &table in SyncTable::ALL {
            if changes.len() >= max_items {
                break;
            }
            let remaining = max_items - changes.len();
            let cols = table.columns().join(", ");
            let sql = if limit.is_some() {
                format!(
                    "SELECT {cols} FROM {} WHERE sync_seq = 0 ORDER BY updated_at ASC LIMIT ?1",
                    table.as_str()
                )
            } else {
                format!(
                    "SELECT {cols} FROM {} WHERE sync_seq = 0 ORDER BY updated_at ASC",
                    table.as_str()
                )
            };
            let mut stmt = conn.prepare(&sql)?;
            let rows = if limit.is_some() {
                stmt.query_map(params![remaining as i64], |row| {
                    row_to_sync_change(table, row)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                stmt.query_map([], |row| row_to_sync_change(table, row))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for row in rows.into_iter().flatten() {
                changes.push(row);
            }
        }

        Ok(changes)
    }

    /// Promote any local unsequenced rows (`sync_seq = 0`) on the server to strictly
    /// monotonic `sync_seq` values so normal REST mutations appear in subsequent
    /// `pull_sync_changes` responses without touching every route handler.
    ///
    /// Uses a read-only fast path when no rows have `sync_seq = 0`.
    /// Must only be called on the server database (never on a desktop client DB,
    /// where `sync_seq = 0` marks pending local edits waiting to be pushed).
    pub fn promote_unsequenced_changes(&self) -> Result<usize> {
        {
            let conn = self.read_conn();
            let mut has_pending = false;
            for &table in SyncTable::ALL {
                let sql = format!(
                    "SELECT 1 FROM {} WHERE sync_seq = 0 LIMIT 1",
                    table.as_str()
                );
                let exists: Option<i64> = conn.query_row(&sql, [], |r| r.get(0)).optional()?;
                if exists.is_some() {
                    has_pending = true;
                    break;
                }
            }
            if !has_pending {
                return Ok(0);
            }
        }

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let mut current_seq = read_server_seq_conn(&tx)?;
        let mut promoted = 0_usize;

        for &table in SyncTable::ALL {
            let select_sql = format!(
                "SELECT rowid FROM {} WHERE sync_seq = 0 ORDER BY updated_at ASC, rowid ASC",
                table.as_str()
            );
            let mut stmt = tx.prepare(&select_sql)?;
            let rowids: Vec<i64> = stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            if rowids.is_empty() {
                continue;
            }

            let update_sql = format!(
                "UPDATE {} SET sync_seq = ?1 WHERE rowid = ?2",
                table.as_str()
            );
            let mut update_stmt = tx.prepare(&update_sql)?;
            for rowid in rowids {
                current_seq += 1;
                update_stmt.execute(params![current_seq, rowid])?;
                promoted += 1;
            }
        }

        if promoted > 0 {
            set_setting_i64_conn(&tx, SYNC_SERVER_SEQ_KEY, current_seq)?;
        }
        tx.commit()?;
        Ok(promoted)
    }

    /// Query changes strictly after `since_seq` ordered by ascending `sync_seq`
    /// with deterministic cursor pagination (`has_more`, `next_seq`, `server_seq`).
    ///
    /// Uses a two-phase snapshot query so full row payloads (such as
    /// `candidate_resumes.raw_text`) are only materialized for the globally lowest
    /// `effective_limit` rows across all synced tables.
    pub fn pull_sync_changes(&self, since_seq: i64, limit: usize) -> Result<SyncPullResponse> {
        const ROWID_CHUNK_SIZE: usize = 500;

        let effective_limit = if limit == 0 {
            DEFAULT_PULL_LIMIT
        } else {
            limit.min(MAX_PULL_LIMIT)
        };
        let fetch_limit_usize = effective_limit + 1;
        let fetch_limit = fetch_limit_usize as i64;

        let pk_expr_for = |table: SyncTable| match table {
            SyncTable::CandidateTags => "t.candidate_profile_id || ':' || t.tag_id",
            SyncTable::SkillAliases => "t.surface_form",
            _ => "t.id",
        };

        let mut conn = self.read_conn();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .context("Failed to start sync pull snapshot transaction")?;
        let server_seq = read_server_seq_conn(&tx)?;

        // Phase 1: scan lightweight (sync_seq, rowid, id) keys per table, keeping
        // at most `effective_limit + 1` globally lowest entries in memory.
        let mut candidates: Vec<(i64, SyncTable, i64, String)> = Vec::new();
        for &table in SyncTable::ALL {
            let pk_expr = pk_expr_for(table);
            let sql = format!(
                "SELECT t.sync_seq, t.rowid, {pk_expr} \
                 FROM {} t \
                 WHERE t.sync_seq > ?1 \
                 ORDER BY t.sync_seq ASC, {pk_expr} ASC \
                 LIMIT ?2",
                table.as_str()
            );
            let mut stmt = tx.prepare(&sql)?;
            let rows = stmt
                .query_map(params![since_seq, fetch_limit], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (sync_seq, rowid, id) in rows {
                candidates.push((sync_seq, table, rowid, id));
            }
            if candidates.len() > fetch_limit_usize {
                candidates.sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then_with(|| a.1.topo_rank().cmp(&b.1.topo_rank()))
                        .then_with(|| a.3.cmp(&b.3))
                });
                candidates.truncate(fetch_limit_usize);
            }
        }

        candidates.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.topo_rank().cmp(&b.1.topo_rank()))
                .then_with(|| a.3.cmp(&b.3))
        });

        let has_more = candidates.len() > effective_limit;
        if has_more {
            candidates.truncate(effective_limit);
        }

        // Phase 2: materialize full row payloads only for the selected rowids.
        let mut rowids_by_table: BTreeMap<SyncTable, Vec<i64>> = BTreeMap::new();
        for (_, table, rowid, _) in candidates {
            rowids_by_table.entry(table).or_default().push(rowid);
        }

        let mut collected = Vec::new();
        for (table, rowids) in rowids_by_table {
            let pk_expr = pk_expr_for(table);
            let cols = table
                .columns()
                .iter()
                .map(|c| format!("t.{c}"))
                .collect::<Vec<_>>()
                .join(", ");
            let origin_idx = table.columns().len();

            for chunk in rowids.chunks(ROWID_CHUNK_SIZE) {
                let placeholders = (0..chunk.len())
                    .map(|i| format!("?{}", i + 2))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "SELECT {cols}, o.origin_device_id \
                     FROM {} t \
                     LEFT JOIN sync_row_origins o ON o.table_name = ?1 AND o.row_id = {pk_expr} \
                     WHERE t.rowid IN ({placeholders})",
                    table.as_str()
                );
                let mut bind_params: Vec<SqlParam> = Vec::with_capacity(1 + chunk.len());
                bind_params.push(SqlParam(SqlValue::Text(table.as_str().to_string())));
                for &rowid in chunk {
                    bind_params.push(SqlParam(SqlValue::Integer(rowid)));
                }
                let mut stmt = tx.prepare(&sql)?;
                let rows = stmt
                    .query_map(params_from_iter(bind_params.iter()), |row| {
                        let mut change = row_to_sync_change(table, row)?;
                        if let Some(ref mut c) = change {
                            c.origin_device_id = row.get(origin_idx)?;
                        }
                        Ok(change)
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for row in rows.into_iter().flatten() {
                    collected.push(row);
                }
            }
        }
        tx.commit()
            .context("Failed to end sync pull snapshot transaction")?;

        collected.sort_by(|a, b| {
            a.sync_seq
                .cmp(&b.sync_seq)
                .then_with(|| a.table.topo_rank().cmp(&b.table.topo_rank()))
                .then_with(|| a.id.cmp(&b.id))
        });

        let next_seq = collected.last().map(|c| c.sync_seq).unwrap_or(since_seq);

        Ok(SyncPullResponse {
            changes: collected,
            next_seq,
            has_more,
            server_seq,
        })
    }

    /// Server-side transactional LWW merge for pushed row changes.
    ///
    /// - Rejects batches exceeding `MAX_PUSH_CHANGES`.
    /// - Applies rows in topological FK order (parents before children; stage tombstones before live stages).
    /// - Uses two-phase savepoint parking when >= 2 live `pipeline_stages` win for the same `job_id`.
    /// - Compares UTC `updated_at` (with deterministic tombstone-then-symmetric-payload tie-break).
    /// - Assigns strictly monotonic `sync_seq` values persisted in `app_settings`.
    /// - Updates or removes `candidate_search_fts` entries for affected candidates/resumes.
    pub fn apply_sync_push(&self, request: &SyncPushRequest) -> Result<SyncPushResult> {
        if request.changes.len() > MAX_PUSH_CHANGES {
            anyhow::bail!(
                "Sync push batch exceeds maximum allowed size of {} changes (got {})",
                MAX_PUSH_CHANGES,
                request.changes.len()
            );
        }

        let mut conn = self.write_conn();
        let mut tx = conn
            .transaction()
            .context("Failed to start sync push transaction")?;

        let mut current_seq = read_server_seq_conn(&tx)?;
        let start_seq = current_seq;
        let mut accepted = 0_usize;
        let mut skipped = 0_usize;
        let mut conflicts = Vec::new();
        let mut affected_candidates: HashSet<String> = HashSet::new();
        let mut live_stages_by_job: BTreeMap<String, Vec<&SyncChange>> = BTreeMap::new();
        let mut stages_flushed = false;
        let stages_rank = SyncTable::PipelineStages.topo_rank();
        let lww_now = Utc::now();

        let request_device_id = request.device_id.as_deref();
        let apply_single_push = |tx: &mut Transaction<'_>,
                                 change: &SyncChange,
                                 pk_vals: &[String],
                                 existing: Option<&SyncChange>,
                                 current_seq: &mut i64,
                                 accepted: &mut usize,
                                 skipped: &mut usize,
                                 conflicts: &mut Vec<SyncConflict>,
                                 affected_candidates: &mut HashSet<String>|
         -> Result<()> {
            let next_seq = *current_seq + 1;
            let cols =
                prepare_write_columns(change.table, pk_vals, change, next_seq, false, existing);
            let existing_updated_at = existing.map(|e| e.updated_at.as_str()).unwrap_or("");
            let origin = effective_push_origin(change, request_device_id);
            let ok =
                run_row_write_with_savepoint(tx, change, existing_updated_at, conflicts, |sp| {
                    match existing {
                        None => insert_row(sp, change.table, &cols)?,
                        Some(_) => update_row(sp, change.table, pk_vals, &cols)?,
                    }
                    upsert_row_origin_conn(sp, change.table, &change.id, origin)?;
                    Ok(())
                })?;
            if ok {
                *current_seq = next_seq;
                if existing.is_none()
                    || existing
                        .map(|ex| compare_lww_at(change, ex, lww_now) == LwwDecision::IncomingWins)
                        .unwrap_or(false)
                {
                    record_affected_candidate(affected_candidates, change, existing);
                }
                *accepted += 1;
            } else {
                *skipped += 1;
            }
            Ok(())
        };

        let flush_live_stages_push = |tx: &mut Transaction<'_>,
                                      live_stages_by_job: &mut BTreeMap<
            String,
            Vec<&SyncChange>,
        >,
                                      current_seq: &mut i64,
                                      accepted: &mut usize,
                                      skipped: &mut usize,
                                      conflicts: &mut Vec<SyncConflict>,
                                      affected_candidates: &mut HashSet<String>|
         -> Result<()> {
            for (job_id, job_changes) in std::mem::take(live_stages_by_job) {
                let deduped =
                    dedup_live_stages(job_changes, false, skipped, conflicts, None, lww_now);
                let mut winners: Vec<PlannedStageWrite<'_>> = Vec::new();
                for change in deduped {
                    let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
                    let existing = read_existing_row(tx, change.table, &pk_vals)?;
                    match existing.as_ref() {
                        None => winners.push(PlannedStageWrite {
                            change,
                            pk_vals,
                            existing: None,
                            clear_conflict: false,
                        }),
                        Some(ex) => match compare_lww_at(change, ex, lww_now) {
                            LwwDecision::IncomingWins => winners.push(PlannedStageWrite {
                                change,
                                pk_vals,
                                existing,
                                clear_conflict: false,
                            }),
                            LwwDecision::ExistingWins => {
                                conflicts.push(SyncConflict {
                                    table: change.table,
                                    id: change.id.clone(),
                                    incoming_updated_at: normalize_sync_timestamp(
                                        &change.updated_at,
                                    ),
                                    existing_updated_at: ex.updated_at.clone(),
                                    reason: lww_existing_won_reason_at(change, ex, lww_now)
                                        .to_string(),
                                });
                                *skipped += 1;
                            }
                            LwwDecision::Identical => {
                                if ex.sync_seq == 0 {
                                    winners.push(PlannedStageWrite {
                                        change,
                                        pk_vals,
                                        existing,
                                        clear_conflict: false,
                                    });
                                } else {
                                    *skipped += 1;
                                }
                            }
                        },
                    }
                }

                let mut remaining = winners;
                let mut deferred: Vec<PlannedStageWrite<'_>> = Vec::new();

                while remaining.len() >= 2 {
                    let mut job_sp = tx.savepoint_with_name("sp_job_stages")?;
                    park_active_stages_for_job(&job_sp, &job_id, &remaining)?;
                    let mut local_seq = *current_seq;
                    let mut failed_indices: Vec<usize> = Vec::new();

                    for (idx, w) in remaining.iter().enumerate() {
                        let next_seq = local_seq + 1;
                        let cols = prepare_write_columns(
                            w.change.table,
                            &w.pk_vals,
                            w.change,
                            next_seq,
                            false,
                            w.existing.as_ref(),
                        );
                        let origin = effective_push_origin(w.change, request_device_id);
                        let mut row_sp = job_sp.savepoint_with_name("sp_stage_row")?;
                        let res = match w.existing.as_ref() {
                            None => insert_row(&row_sp, w.change.table, &cols),
                            Some(_) => update_row(&row_sp, w.change.table, &w.pk_vals, &cols),
                        }
                        .and_then(|()| {
                            upsert_row_origin_conn(&row_sp, w.change.table, &w.change.id, origin)
                        });
                        match res {
                            Ok(()) => {
                                row_sp.commit()?;
                                local_seq = next_seq;
                            }
                            Err(err) if classify_constraint_conflict(&err).is_some() => {
                                row_sp.rollback()?;
                                drop(row_sp);
                                failed_indices.push(idx);
                            }
                            Err(err) => return Err(err),
                        }
                    }

                    if failed_indices.is_empty() {
                        job_sp.commit()?;
                        *current_seq = local_seq;
                        *accepted += remaining.len();
                        remaining.clear();
                        break;
                    }

                    job_sp.rollback()?;
                    drop(job_sp);
                    let failed_set: HashSet<usize> = failed_indices.into_iter().collect();
                    let mut next_remaining = Vec::with_capacity(remaining.len() - failed_set.len());
                    for (idx, w) in remaining.into_iter().enumerate() {
                        if failed_set.contains(&idx) {
                            deferred.push(w);
                        } else {
                            next_remaining.push(w);
                        }
                    }
                    remaining = next_remaining;
                }

                for w in remaining.iter().chain(deferred.iter()) {
                    apply_single_push(
                        tx,
                        w.change,
                        &w.pk_vals,
                        w.existing.as_ref(),
                        current_seq,
                        accepted,
                        skipped,
                        conflicts,
                        affected_candidates,
                    )?;
                }
            }
            Ok(())
        };

        for change in sort_changes_topologically(&request.changes) {
            if !stages_flushed && change.table.topo_rank() > stages_rank {
                flush_live_stages_push(
                    &mut tx,
                    &mut live_stages_by_job,
                    &mut current_seq,
                    &mut accepted,
                    &mut skipped,
                    &mut conflicts,
                    &mut affected_candidates,
                )?;
                stages_flushed = true;
            }

            if change.table == SyncTable::PipelineStages && change.deleted_at.is_none() {
                if let Some(job_id) = change.payload.get("job_id").and_then(Value::as_str) {
                    live_stages_by_job
                        .entry(job_id.to_string())
                        .or_default()
                        .push(change);
                    continue;
                }
            }

            let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
            let existing = read_existing_row(&tx, change.table, &pk_vals)?;

            match existing.as_ref() {
                None => {
                    apply_single_push(
                        &mut tx,
                        change,
                        &pk_vals,
                        None,
                        &mut current_seq,
                        &mut accepted,
                        &mut skipped,
                        &mut conflicts,
                        &mut affected_candidates,
                    )?;
                }
                Some(ex) => match compare_lww_at(change, ex, lww_now) {
                    LwwDecision::IncomingWins => {
                        apply_single_push(
                            &mut tx,
                            change,
                            &pk_vals,
                            Some(ex),
                            &mut current_seq,
                            &mut accepted,
                            &mut skipped,
                            &mut conflicts,
                            &mut affected_candidates,
                        )?;
                    }
                    LwwDecision::ExistingWins => {
                        conflicts.push(SyncConflict {
                            table: change.table,
                            id: change.id.clone(),
                            incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                            existing_updated_at: ex.updated_at.clone(),
                            reason: lww_existing_won_reason_at(change, ex, lww_now).to_string(),
                        });
                        skipped += 1;
                    }
                    LwwDecision::Identical => {
                        if ex.sync_seq == 0 {
                            // Promote un-sequenced seed rows (e.g. built-in candidate_sources)
                            // into the monotonic pull stream so clients can acknowledge them.
                            apply_single_push(
                                &mut tx,
                                change,
                                &pk_vals,
                                Some(ex),
                                &mut current_seq,
                                &mut accepted,
                                &mut skipped,
                                &mut conflicts,
                                &mut affected_candidates,
                            )?;
                        } else {
                            skipped += 1;
                        }
                    }
                },
            }
        }

        if !stages_flushed {
            flush_live_stages_push(
                &mut tx,
                &mut live_stages_by_job,
                &mut current_seq,
                &mut accepted,
                &mut skipped,
                &mut conflicts,
                &mut affected_candidates,
            )?;
        }

        for cid in &affected_candidates {
            Self::sync_candidate_fts_conn(&tx, cid)?;
        }

        if current_seq > start_seq {
            set_setting_i64_conn(&tx, SYNC_SERVER_SEQ_KEY, current_seq)?;
        }

        tx.commit()
            .context("Failed to commit sync push transaction")?;

        Ok(SyncPushResult {
            accepted,
            skipped,
            server_seq: current_seq,
            conflicts,
        })
    }

    /// Client-side transactional apply for pulled server changes.
    ///
    /// - Writes rows with their server-assigned `sync_seq` in topological FK order
    ///   (stage tombstones before live stages, with two-phase savepoint parking for
    ///   >= 2 winning live `pipeline_stages` per `job_id`).
    /// - Wraps every row write in a savepoint catching unique and FK constraint errors
    ///   (recording a conflict, skipping the row, and still advancing `cursor_seq`).
    /// - Preserves newer local unsynced edits (`sync_seq = 0`) using LWW resolution.
    /// - Replaces quarantined local edits (`sync_seq = -1`) with authoritative server rows
    ///   and clears their `sync_conflicts` entries.
    /// - Acknowledges matching local unsynced edits by advancing their `sync_seq`.
    /// - Preserves local blob availability flags for file-backed tables.
    /// - Updates or removes `candidate_search_fts` entries for affected candidates/resumes.
    pub fn apply_sync_pull(
        &self,
        changes: &[SyncChange],
        next_seq: i64,
    ) -> Result<SyncApplyPullResult> {
        let mut conn = self.write_conn();
        let mut tx = conn
            .transaction()
            .context("Failed to start sync pull transaction")?;

        let mut applied = 0_usize;
        let mut skipped = 0_usize;
        let mut conflicts = Vec::new();
        let mut affected_candidates: HashSet<String> = HashSet::new();
        let existing_cursor = read_setting_i64_conn(&tx, SYNC_LAST_PULL_SEQ_KEY)?;
        let mut new_cursor = existing_cursor;
        let mut live_stages_by_job: BTreeMap<String, Vec<&SyncChange>> = BTreeMap::new();
        let mut stages_flushed = false;
        let stages_rank = SyncTable::PipelineStages.topo_rank();
        let lww_now = Utc::now();

        let apply_single_pull = |tx: &mut Transaction<'_>,
                                 change: &SyncChange,
                                 pk_vals: &[String],
                                 existing: Option<&SyncChange>,
                                 clear_conflict: bool,
                                 applied: &mut usize,
                                 skipped: &mut usize,
                                 conflicts: &mut Vec<SyncConflict>,
                                 affected_candidates: &mut HashSet<String>|
         -> Result<()> {
            let cols = prepare_write_columns(
                change.table,
                pk_vals,
                change,
                change.sync_seq,
                true,
                existing,
            );
            let existing_updated_at = existing.map(|e| e.updated_at.as_str()).unwrap_or("");
            let ok =
                run_row_write_with_savepoint(tx, change, existing_updated_at, conflicts, |sp| {
                    match existing {
                        None => insert_row(sp, change.table, &cols)?,
                        Some(_) => update_row(sp, change.table, pk_vals, &cols)?,
                    }
                    upsert_row_origin_conn(
                        sp,
                        change.table,
                        &change.id,
                        change.origin_device_id.as_deref(),
                    )?;
                    if clear_conflict {
                        delete_sync_conflict_conn(sp, change.table, &change.id)?;
                    }
                    Ok(())
                })?;
            if ok {
                record_affected_candidate(affected_candidates, change, existing);
                *applied += 1;
            } else {
                *skipped += 1;
            }
            Ok(())
        };

        let flush_live_stages_pull = |tx: &mut Transaction<'_>,
                                      live_stages_by_job: &mut BTreeMap<
            String,
            Vec<&SyncChange>,
        >,
                                      applied: &mut usize,
                                      skipped: &mut usize,
                                      conflicts: &mut Vec<SyncConflict>,
                                      affected_candidates: &mut HashSet<String>,
                                      new_cursor: &mut i64|
         -> Result<()> {
            for (job_id, job_changes) in std::mem::take(live_stages_by_job) {
                let deduped = dedup_live_stages(
                    job_changes,
                    true,
                    skipped,
                    conflicts,
                    Some(new_cursor),
                    lww_now,
                );
                let mut winners: Vec<PlannedStageWrite<'_>> = Vec::new();
                for change in deduped {
                    let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
                    let existing = read_existing_row(tx, change.table, &pk_vals)?;
                    match existing.as_ref() {
                        None => winners.push(PlannedStageWrite {
                            change,
                            pk_vals,
                            existing: None,
                            clear_conflict: false,
                        }),
                        Some(ex) if ex.sync_seq == -1 => winners.push(PlannedStageWrite {
                            change,
                            pk_vals,
                            existing,
                            clear_conflict: true,
                        }),
                        Some(ex) if ex.sync_seq == 0 => match compare_lww_at(change, ex, lww_now) {
                            LwwDecision::IncomingWins | LwwDecision::Identical => {
                                winners.push(PlannedStageWrite {
                                    change,
                                    pk_vals,
                                    existing,
                                    clear_conflict: true,
                                });
                            }
                            LwwDecision::ExistingWins => {
                                conflicts.push(SyncConflict {
                                    table: change.table,
                                    id: change.id.clone(),
                                    incoming_updated_at: normalize_sync_timestamp(
                                        &change.updated_at,
                                    ),
                                    existing_updated_at: ex.updated_at.clone(),
                                    reason: "local_unsynced_edit_kept".to_string(),
                                });
                                *skipped += 1;
                            }
                        },
                        Some(ex) => {
                            if change.sync_seq < ex.sync_seq {
                                *skipped += 1;
                            } else if change.sync_seq == ex.sync_seq {
                                match compare_lww_at(change, ex, lww_now) {
                                    LwwDecision::IncomingWins => {
                                        winners.push(PlannedStageWrite {
                                            change,
                                            pk_vals,
                                            existing,
                                            clear_conflict: true,
                                        });
                                    }
                                    LwwDecision::Identical => {
                                        delete_sync_conflict_conn(tx, change.table, &change.id)?;
                                        *skipped += 1;
                                    }
                                    LwwDecision::ExistingWins => {
                                        conflicts.push(SyncConflict {
                                            table: change.table,
                                            id: change.id.clone(),
                                            incoming_updated_at: normalize_sync_timestamp(
                                                &change.updated_at,
                                            ),
                                            existing_updated_at: ex.updated_at.clone(),
                                            reason: lww_existing_won_reason_at(change, ex, lww_now)
                                                .to_string(),
                                        });
                                        *skipped += 1;
                                    }
                                }
                            } else {
                                winners.push(PlannedStageWrite {
                                    change,
                                    pk_vals,
                                    existing,
                                    clear_conflict: true,
                                });
                            }
                        }
                    }

                    if change.sync_seq > *new_cursor {
                        *new_cursor = change.sync_seq;
                    }
                }

                let mut remaining = winners;
                let mut deferred: Vec<PlannedStageWrite<'_>> = Vec::new();

                while remaining.len() >= 2 {
                    let mut job_sp = tx.savepoint_with_name("sp_job_stages")?;
                    park_active_stages_for_job(&job_sp, &job_id, &remaining)?;
                    let mut failed_indices: Vec<usize> = Vec::new();

                    for (idx, w) in remaining.iter().enumerate() {
                        let cols = prepare_write_columns(
                            w.change.table,
                            &w.pk_vals,
                            w.change,
                            w.change.sync_seq,
                            true,
                            w.existing.as_ref(),
                        );
                        let mut row_sp = job_sp.savepoint_with_name("sp_stage_row")?;
                        let res = match w.existing.as_ref() {
                            None => insert_row(&row_sp, w.change.table, &cols),
                            Some(_) => update_row(&row_sp, w.change.table, &w.pk_vals, &cols),
                        }
                        .and_then(|()| {
                            upsert_row_origin_conn(
                                &row_sp,
                                w.change.table,
                                &w.change.id,
                                w.change.origin_device_id.as_deref(),
                            )?;
                            if w.clear_conflict {
                                delete_sync_conflict_conn(&row_sp, w.change.table, &w.change.id)?;
                            }
                            Ok(())
                        });
                        match res {
                            Ok(()) => {
                                row_sp.commit()?;
                            }
                            Err(err) if classify_constraint_conflict(&err).is_some() => {
                                row_sp.rollback()?;
                                drop(row_sp);
                                failed_indices.push(idx);
                            }
                            Err(err) => return Err(err),
                        }
                    }

                    if failed_indices.is_empty() {
                        job_sp.commit()?;
                        *applied += remaining.len();
                        remaining.clear();
                        break;
                    }

                    job_sp.rollback()?;
                    drop(job_sp);
                    let failed_set: HashSet<usize> = failed_indices.into_iter().collect();
                    let mut next_remaining = Vec::with_capacity(remaining.len() - failed_set.len());
                    for (idx, w) in remaining.into_iter().enumerate() {
                        if failed_set.contains(&idx) {
                            deferred.push(w);
                        } else {
                            next_remaining.push(w);
                        }
                    }
                    remaining = next_remaining;
                }

                for w in remaining.iter().chain(deferred.iter()) {
                    apply_single_pull(
                        tx,
                        w.change,
                        &w.pk_vals,
                        w.existing.as_ref(),
                        w.clear_conflict,
                        applied,
                        skipped,
                        conflicts,
                        affected_candidates,
                    )?;
                }
            }
            Ok(())
        };

        for change in sort_changes_topologically(changes) {
            if !stages_flushed && change.table.topo_rank() > stages_rank {
                flush_live_stages_pull(
                    &mut tx,
                    &mut live_stages_by_job,
                    &mut applied,
                    &mut skipped,
                    &mut conflicts,
                    &mut affected_candidates,
                    &mut new_cursor,
                )?;
                stages_flushed = true;
            }

            if change.table == SyncTable::PipelineStages && change.deleted_at.is_none() {
                if let Some(job_id) = change.payload.get("job_id").and_then(Value::as_str) {
                    live_stages_by_job
                        .entry(job_id.to_string())
                        .or_default()
                        .push(change);
                    continue;
                }
            }

            let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
            let existing = read_existing_row(&tx, change.table, &pk_vals)?;

            match existing.as_ref() {
                None => {
                    apply_single_pull(
                        &mut tx,
                        change,
                        &pk_vals,
                        None,
                        false,
                        &mut applied,
                        &mut skipped,
                        &mut conflicts,
                        &mut affected_candidates,
                    )?;
                }
                Some(ex) if ex.sync_seq == -1 => {
                    // Authoritative server row replaces the quarantined local edit.
                    apply_single_pull(
                        &mut tx,
                        change,
                        &pk_vals,
                        Some(ex),
                        true,
                        &mut applied,
                        &mut skipped,
                        &mut conflicts,
                        &mut affected_candidates,
                    )?;
                }
                Some(ex) if ex.sync_seq == 0 => {
                    // Local row has unpushed changes; resolve via LWW so newer local edits survive.
                    match compare_lww_at(change, ex, lww_now) {
                        LwwDecision::IncomingWins | LwwDecision::Identical => {
                            // Server row wins or echoes back our edit: record server sync_seq
                            // and clear any stale conflict record.
                            apply_single_pull(
                                &mut tx,
                                change,
                                &pk_vals,
                                Some(ex),
                                true,
                                &mut applied,
                                &mut skipped,
                                &mut conflicts,
                                &mut affected_candidates,
                            )?;
                        }
                        LwwDecision::ExistingWins => {
                            conflicts.push(SyncConflict {
                                table: change.table,
                                id: change.id.clone(),
                                incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                                existing_updated_at: ex.updated_at.clone(),
                                reason: "local_unsynced_edit_kept".to_string(),
                            });
                            skipped += 1;
                        }
                    }
                }
                Some(ex) => {
                    if change.sync_seq < ex.sync_seq {
                        skipped += 1;
                    } else if change.sync_seq == ex.sync_seq {
                        match compare_lww_at(change, ex, lww_now) {
                            LwwDecision::IncomingWins => {
                                apply_single_pull(
                                    &mut tx,
                                    change,
                                    &pk_vals,
                                    Some(ex),
                                    true,
                                    &mut applied,
                                    &mut skipped,
                                    &mut conflicts,
                                    &mut affected_candidates,
                                )?;
                            }
                            LwwDecision::Identical => {
                                delete_sync_conflict_conn(&tx, change.table, &change.id)?;
                                skipped += 1;
                            }
                            LwwDecision::ExistingWins => {
                                conflicts.push(SyncConflict {
                                    table: change.table,
                                    id: change.id.clone(),
                                    incoming_updated_at: normalize_sync_timestamp(
                                        &change.updated_at,
                                    ),
                                    existing_updated_at: ex.updated_at.clone(),
                                    reason: lww_existing_won_reason_at(change, ex, lww_now)
                                        .to_string(),
                                });
                                skipped += 1;
                            }
                        }
                    } else {
                        apply_single_pull(
                            &mut tx,
                            change,
                            &pk_vals,
                            Some(ex),
                            true,
                            &mut applied,
                            &mut skipped,
                            &mut conflicts,
                            &mut affected_candidates,
                        )?;
                    }
                }
            }

            if change.sync_seq > new_cursor {
                new_cursor = change.sync_seq;
            }
        }

        if !stages_flushed {
            flush_live_stages_pull(
                &mut tx,
                &mut live_stages_by_job,
                &mut applied,
                &mut skipped,
                &mut conflicts,
                &mut affected_candidates,
                &mut new_cursor,
            )?;
        }

        if next_seq > new_cursor {
            new_cursor = next_seq;
        }

        for cid in &affected_candidates {
            Self::sync_candidate_fts_conn(&tx, cid)?;
        }

        if new_cursor > existing_cursor {
            set_setting_i64_conn(&tx, SYNC_LAST_PULL_SEQ_KEY, new_cursor)?;
        }

        tx.commit()
            .context("Failed to commit sync pull transaction")?;

        Ok(SyncApplyPullResult {
            applied,
            skipped,
            cursor_seq: new_cursor,
            conflicts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{EmploymentType, JobStatus, NewCandidateProfile, NewClient, NewJob};
    use serde_json::json;

    fn make_change(
        table: SyncTable,
        id: &str,
        mut payload: Map<String, Value>,
        updated_at: &str,
        deleted_at: Option<&str>,
    ) -> SyncChange {
        payload.insert("updated_at".into(), json!(updated_at));
        payload.insert(
            "deleted_at".into(),
            deleted_at.map(|s| json!(s)).unwrap_or(Value::Null),
        );
        SyncChange {
            table,
            id: id.to_string(),
            payload,
            updated_at: updated_at.to_string(),
            deleted_at: deleted_at.map(ToOwned::to_owned),
            sync_seq: 0,
            origin_device_id: Some("device-a".into()),
        }
    }

    fn obj(val: Value) -> Map<String, Value> {
        match val {
            Value::Object(m) => m,
            _ => panic!("expected JSON object"),
        }
    }

    fn fts_count_for(db: &Database, candidate_id: &str) -> i64 {
        db.read_conn()
            .query_row(
                "SELECT COUNT(*) FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![candidate_id],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn fts_matches(db: &Database, query: &str) -> Vec<String> {
        let conn = db.read_conn();
        let mut stmt = conn
            .prepare("SELECT candidate_profile_id FROM candidate_search_fts WHERE candidate_search_fts MATCH ?1")
            .unwrap();
        stmt.query_map(params![query], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }

    #[test]
    fn sync_table_columns_match_schema_sql() -> Result<()> {
        let db = Database::open_in_memory()?;
        for &table in SyncTable::ALL {
            let db_cols = {
                let conn = db.read_conn();
                Database::get_table_columns(&conn, table.as_str())?
            };
            let defined_cols: HashSet<String> = table
                .columns()
                .iter()
                .map(|c| c.to_ascii_lowercase())
                .collect();
            assert_eq!(
                db_cols,
                defined_cols,
                "Column mismatch for table {}",
                table.as_str()
            );
        }
        Ok(())
    }

    #[test]
    fn create_update_and_soft_delete_tombstone_round_trip() -> Result<()> {
        let server = Database::open_in_memory()?;
        let desktop_a = Database::open_in_memory()?;
        let desktop_b = Database::open_in_memory()?;

        // Normalize the default candidate_sources seed timestamp across replicas
        // so opening DBs across a wall-clock second boundary cannot trigger a
        // spurious 1s CURRENT_TIMESTAMP LWW mismatch on identical seed rows.
        const SEED_TS: &str = "2020-01-01T00:00:00.000000Z";
        for db in [&server, &desktop_a, &desktop_b] {
            db.write_conn().execute(
                "UPDATE candidate_sources SET created_at = ?1, updated_at = ?1",
                params![SEED_TS],
            )?;
        }

        // Create client & child job locally on desktop A (sync_seq = 0).
        let client = desktop_a.create_client(&NewClient {
            name: "Acme Corp".into(),
            website: Some("https://acme.example".into()),
            contact_name: Some("Alice".into()),
            contact_email: Some("alice@acme.example".into()),
            contact_phone: None,
            fee_percentage: Some(15.0),
            notes: None,
        })?;
        let job = desktop_a.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Rust Engineer".into(),
            department: None,
            location: Some("Remote".into()),
            employment_type: Some(EmploymentType::FullTime),
            salary_min: None,
            salary_max: None,
            currency: Some("INR".into()),
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: Some(JobStatus::Open),
            description: Some("Build sync engine".into()),
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        let dirty = desktop_a.collect_dirty_changes(None)?;
        assert!(dirty.len() >= 2);
        assert!(desktop_a.count_pending_local_changes()? >= 2);

        // Push to server (deliberately reverse order to verify topological sorting).
        let mut reversed = dirty.clone();
        reversed.reverse();
        let push_res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: reversed,
        })?;
        assert_eq!(push_res.accepted, dirty.len());
        assert_eq!(push_res.skipped, 0);
        assert!(push_res.conflicts.is_empty());
        assert_eq!(push_res.server_seq, dirty.len() as i64);

        // Desktop B pulls everything and receives the client + job.
        let pull_b = server.pull_sync_changes(0, 100)?;
        assert!(!pull_b.has_more);
        assert_eq!(pull_b.changes.len(), dirty.len());
        let apply_b = desktop_b.apply_sync_pull(&pull_b.changes, pull_b.next_seq)?;
        assert_eq!(apply_b.applied, dirty.len());
        assert_eq!(desktop_b.get_last_pull_seq()?, pull_b.next_seq);
        assert_eq!(desktop_b.get_client(&client.id)?.unwrap().name, "Acme Corp");
        assert_eq!(desktop_b.get_job(&job.id)?.unwrap().title, "Rust Engineer");
        // Pulled rows on B are clean (sync_seq > 0).
        assert_eq!(desktop_b.count_pending_local_changes()?, 0);

        // Desktop A pulls back its own echo -> acknowledges sync_seq = 0 rows to server seq.
        let apply_a = desktop_a.apply_sync_pull(&pull_b.changes, pull_b.next_seq)?;
        assert_eq!(apply_a.applied, dirty.len());
        assert_eq!(desktop_a.count_pending_local_changes()?, 0);

        // Update client name on A with newer timestamp and push.
        let t_update =
            (Utc::now() + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let update_payload = obj(json!({
            "id": client.id,
            "name": "Acme Corporation",
            "status": "active",
        }));
        let update_change = make_change(
            SyncTable::Clients,
            &client.id,
            update_payload,
            &t_update,
            None,
        );
        let res2 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: vec![update_change],
        })?;
        assert_eq!(res2.accepted, 1);
        assert_eq!(res2.server_seq, push_res.server_seq + 1);

        // Pull update to B.
        let pull_b2 = server.pull_sync_changes(pull_b.next_seq, 100)?;
        assert_eq!(pull_b2.changes.len(), 1);
        desktop_b.apply_sync_pull(&pull_b2.changes, pull_b2.next_seq)?;
        assert_eq!(
            desktop_b.get_client(&client.id)?.unwrap().name,
            "Acme Corporation"
        );

        // Soft-delete tombstone on job and push.
        let t_delete =
            (Utc::now() + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let delete_change = make_change(
            SyncTable::Jobs,
            &job.id,
            obj(json!({
                "id": job.id,
                "client_id": client.id,
                "title": "Rust Engineer",
            })),
            &t_delete,
            Some(&t_delete),
        );
        let res3 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: vec![delete_change],
        })?;
        assert_eq!(res3.accepted, 1);

        // Pull tombstone to B and verify deleted_at is persisted.
        let pull_b3 = server.pull_sync_changes(pull_b2.next_seq, 100)?;
        assert_eq!(pull_b3.changes.len(), 1);
        assert_eq!(
            pull_b3.changes[0].deleted_at.as_deref(),
            Some(t_delete.as_str())
        );
        desktop_b.apply_sync_pull(&pull_b3.changes, pull_b3.next_seq)?;
        let stored_deleted_at: Option<String> = desktop_b.read_conn().query_row(
            "SELECT deleted_at FROM jobs WHERE id = ?1",
            params![&job.id],
            |r| r.get(0),
        )?;
        assert_eq!(stored_deleted_at.as_deref(), Some(t_delete.as_str()));

        // Verify server_seq survives even if rows were removed from table.
        let high_seq = server.get_server_seq()?;
        server
            .write_conn()
            .execute("DELETE FROM jobs WHERE id = ?1", params![&job.id])?;
        assert_eq!(server.get_server_seq()?, high_seq);
        Ok(())
    }

    #[test]
    fn lww_conflict_resolution_and_deterministic_tie_break() -> Result<()> {
        let server = Database::open_in_memory()?;
        let id = "01950000-0000-7000-8000-000000000010";

        // Initial write at t = 10:00Z.
        let c1 = make_change(
            SyncTable::Clients,
            id,
            obj(json!({"id": id, "name": "Beta"})),
            "2026-12-24T10:00:00Z",
            None,
        );
        let r1 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("a".into()),
            changes: vec![c1],
        })?;
        assert_eq!(r1.accepted, 1);

        // Stale write (earlier UTC instant despite +05:30 offset string looking "later") must lose.
        let stale = make_change(
            SyncTable::Clients,
            id,
            obj(json!({"id": id, "name": "Stale Offset"})),
            "2026-12-24T15:29:59+05:30", // 09:59:59Z < 10:00:00Z
            None,
        );
        let r2 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("b".into()),
            changes: vec![stale],
        })?;
        assert_eq!(r2.accepted, 0);
        assert_eq!(r2.skipped, 1);
        assert_eq!(r2.conflicts.len(), 1);
        assert_eq!(r2.conflicts[0].reason, "lww_stale_timestamp");
        assert_eq!(server.get_client(id)?.unwrap().name, "Beta");

        // Equal timestamp tie-break: "Gamma" > "Beta" lexicographically -> Gamma wins.
        let existing_created_at: String = server.read_conn().query_row(
            "SELECT created_at FROM clients WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        let tie_win = make_change(
            SyncTable::Clients,
            id,
            obj(json!({
                "id": id,
                "name": "Gamma",
                "status": "active",
                "created_at": existing_created_at,
            })),
            "2026-12-24T10:00:00.000000Z",
            None,
        );
        let r3 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("b".into()),
            changes: vec![tie_win],
        })?;
        assert_eq!(r3.accepted, 1);
        assert_eq!(server.get_client(id)?.unwrap().name, "Gamma");

        // Equal timestamp tie-break in reverse: "Alpha" < "Gamma" -> rejected deterministically.
        let tie_lose = make_change(
            SyncTable::Clients,
            id,
            obj(json!({
                "id": id,
                "name": "Alpha",
                "status": "active",
                "created_at": existing_created_at,
            })),
            "2026-12-24T10:00:00Z",
            None,
        );
        let r4 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("c".into()),
            changes: vec![tie_lose],
        })?;
        assert_eq!(r4.accepted, 0);
        assert_eq!(r4.skipped, 1);
        assert_eq!(r4.conflicts[0].reason, "lww_tie_break_existing_won");
        assert_eq!(server.get_client(id)?.unwrap().name, "Gamma");

        // Equal timestamp tombstone beats live row deterministically.
        let tie_tombstone = make_change(
            SyncTable::Clients,
            id,
            obj(json!({
                "id": id,
                "name": "Alpha",
                "status": "active",
                "created_at": existing_created_at,
            })),
            "2026-12-24T10:00:00Z",
            Some("2026-12-24T10:00:00Z"),
        );
        let r5 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("d".into()),
            changes: vec![tie_tombstone.clone()],
        })?;
        assert_eq!(r5.accepted, 1);

        // Identical retry is a no-op skip with zero conflicts and no seq bump.
        let retry_seq = r5.server_seq;
        let retry = tie_tombstone;
        let r6 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("d".into()),
            changes: vec![retry],
        })?;
        assert_eq!(r6.accepted, 0);
        assert_eq!(r6.skipped, 1);
        assert!(r6.conflicts.is_empty());
        assert_eq!(r6.server_seq, retry_seq);
        Ok(())
    }

    #[test]
    fn client_pull_preserves_newer_local_unsynced_edit() -> Result<()> {
        let client_db = Database::open_in_memory()?;
        let id = "01950000-0000-7000-8000-000000000020";

        // Local unsynced edit at 12:00Z (sync_seq = 0).
        let local_payload = obj(json!({"id": id, "name": "Local Newer"}));
        let local_change = make_change(
            SyncTable::Clients,
            id,
            local_payload,
            "2026-12-24T12:00:00Z",
            None,
        );
        let pk_vals = extract_pk_values(SyncTable::Clients, id, &local_change.payload)?;
        {
            let conn = client_db.write_conn();
            let cols =
                prepare_write_columns(SyncTable::Clients, &pk_vals, &local_change, 0, false, None);
            insert_row(&conn, SyncTable::Clients, &cols)?;
        }

        // Server sends an older version at 11:00Z with sync_seq = 7.
        let mut server_old = make_change(
            SyncTable::Clients,
            id,
            obj(json!({"id": id, "name": "Server Older"})),
            "2026-12-24T11:00:00Z",
            None,
        );
        server_old.sync_seq = 7;
        let res = client_db.apply_sync_pull(&[server_old], 7)?;
        assert_eq!(res.applied, 0);
        assert_eq!(res.skipped, 1);
        assert_eq!(res.conflicts.len(), 1);
        assert_eq!(res.conflicts[0].reason, "local_unsynced_edit_kept");
        assert_eq!(res.cursor_seq, 7);
        assert_eq!(client_db.get_client(id)?.unwrap().name, "Local Newer");

        // Still dirty locally so next push will upload it.
        let seq_after: i64 = client_db.read_conn().query_row(
            "SELECT sync_seq FROM clients WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )?;
        assert_eq!(seq_after, 0);
        Ok(())
    }

    #[test]
    fn pull_cursor_pagination_interleaves_across_tables() -> Result<()> {
        let server = Database::open_in_memory()?;

        let cid1 = "01950000-0000-7000-8000-000000000101";
        let cid2 = "01950000-0000-7000-8000-000000000102";
        let tid1 = "01950000-0000-7000-8000-000000000201";
        let tid2 = "01950000-0000-7000-8000-000000000202";
        let cid3 = "01950000-0000-7000-8000-000000000103";

        // Push one by one to interleave sync_seq across clients and tags tables.
        for change in [
            make_change(
                SyncTable::Clients,
                cid1,
                obj(json!({"id": cid1, "name": "C1"})),
                "2026-12-24T10:00:01Z",
                None,
            ),
            make_change(
                SyncTable::Tags,
                tid1,
                obj(json!({"id": tid1, "name": "Rust"})),
                "2026-12-24T10:00:02Z",
                None,
            ),
            make_change(
                SyncTable::Clients,
                cid2,
                obj(json!({"id": cid2, "name": "C2"})),
                "2026-12-24T10:00:03Z",
                None,
            ),
            make_change(
                SyncTable::Tags,
                tid2,
                obj(json!({"id": tid2, "name": "SQLite"})),
                "2026-12-24T10:00:04Z",
                None,
            ),
            make_change(
                SyncTable::Clients,
                cid3,
                obj(json!({"id": cid3, "name": "C3"})),
                "2026-12-24T10:00:05Z",
                None,
            ),
        ] {
            server.apply_sync_push(&SyncPushRequest {
                device_id: Some("a".into()),
                changes: vec![change],
            })?;
        }

        let p1 = server.pull_sync_changes(0, 2)?;
        assert_eq!(p1.changes.len(), 2);
        assert!(p1.has_more);
        assert_eq!(p1.next_seq, 2);
        assert_eq!(p1.server_seq, 5);
        assert_eq!(p1.changes[0].sync_seq, 1);
        assert_eq!(p1.changes[1].sync_seq, 2);

        let p2 = server.pull_sync_changes(p1.next_seq, 2)?;
        assert_eq!(p2.changes.len(), 2);
        assert!(p2.has_more);
        assert_eq!(p2.next_seq, 4);
        assert_eq!(p2.changes[0].sync_seq, 3);
        assert_eq!(p2.changes[1].sync_seq, 4);

        let p3 = server.pull_sync_changes(p2.next_seq, 2)?;
        assert_eq!(p3.changes.len(), 1);
        assert!(!p3.has_more);
        assert_eq!(p3.next_seq, 5);
        assert_eq!(p3.changes[0].sync_seq, 5);

        let p4 = server.pull_sync_changes(p3.next_seq, 2)?;
        assert!(p4.changes.is_empty());
        assert!(!p4.has_more);
        assert_eq!(p4.next_seq, 5);
        Ok(())
    }

    #[test]
    fn fts5_updates_and_tombstone_removal_for_synced_candidates() -> Result<()> {
        let server = Database::open_in_memory()?;
        let replica = Database::open_in_memory()?;

        let cand = replica.create_candidate_profile(&NewCandidateProfile {
            first_name: "Priya".into(),
            last_name: "Sharma".into(),
            email: Some("priya@example.com".into()),
            current_title: Some("Backend Architect".into()),
            tags: Some("Rust, Distributed Systems".into()),
            ..Default::default()
        })?;
        let resume = replica.add_resume(
            &cand.id,
            "priya.pdf",
            "/tmp/priya.pdf",
            Some(1234),
            Some("Built Kafka streaming pipelines with Kubernetes"),
        )?;

        // Push candidate + resume to server.
        let dirty = replica.collect_dirty_changes(None)?;
        let push = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("replica".into()),
            changes: dirty,
        })?;
        assert!(push.accepted >= 2);
        assert_eq!(fts_count_for(&server, &cand.id), 1);
        assert_eq!(fts_matches(&server, "kubernetes"), vec![cand.id.clone()]);

        // Update resume text via push and verify FTS5 reflects new text.
        let t_base = Utc::now();
        let t_resume_v2 =
            (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let t_cand_del =
            (t_base + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let t_resume_v3 =
            (t_base + Duration::seconds(30)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let resume_update = make_change(
            SyncTable::CandidateResumes,
            &resume.id,
            obj(json!({
                "id": resume.id,
                "candidate_profile_id": cand.id,
                "file_name": "priya_v2.pdf",
                "file_path": "/tmp/priya_v2.pdf",
                "raw_text": "Designed GraphQL federation and Temporal workflows",
                "parse_method": "digital",
            })),
            &t_resume_v2,
            None,
        );
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("replica".into()),
            changes: vec![resume_update],
        })?;
        assert!(fts_matches(&server, "kubernetes").is_empty());
        assert_eq!(fts_matches(&server, "temporal"), vec![cand.id.clone()]);

        // Soft-delete candidate profile tombstone -> FTS5 entry MUST be removed.
        let cand_tombstone = make_change(
            SyncTable::CandidateProfiles,
            &cand.id,
            obj(json!({
                "id": cand.id,
                "first_name": "Priya",
                "last_name": "Sharma",
                "email": "priya@example.com",
            })),
            &t_cand_del,
            Some(&t_cand_del),
        );
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("replica".into()),
            changes: vec![cand_tombstone],
        })?;
        assert_eq!(fts_count_for(&server, &cand.id), 0);
        assert!(fts_matches(&server, "temporal").is_empty());

        // A later resume update for a tombstoned candidate must NOT resurrect FTS5.
        let late_resume = make_change(
            SyncTable::CandidateResumes,
            &resume.id,
            obj(json!({
                "id": resume.id,
                "candidate_profile_id": cand.id,
                "file_name": "priya_v3.pdf",
                "file_path": "/tmp/priya_v3.pdf",
                "raw_text": "Elixir Phoenix LiveView",
                "parse_method": "digital",
            })),
            &t_resume_v3,
            None,
        );
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("replica".into()),
            changes: vec![late_resume],
        })?;
        assert_eq!(fts_count_for(&server, &cand.id), 0);
        assert!(fts_matches(&server, "elixir").is_empty());

        // Pull tombstone to a fresh third DB and verify FTS5 stays empty.
        let third = Database::open_in_memory()?;
        let pull = server.pull_sync_changes(0, 100)?;
        third.apply_sync_pull(&pull.changes, pull.next_seq)?;
        assert_eq!(fts_count_for(&third, &cand.id), 0);
        Ok(())
    }

    #[test]
    fn client_pull_sets_has_local_zero_for_new_remote_file_rows() -> Result<()> {
        let server = Database::open_in_memory()?;
        let client_db = Database::open_in_memory()?;

        let client = server.create_client(&NewClient {
            name: "File Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = server.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Staff Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        let att_id = "01950000-0000-7000-8000-000000000501";
        let t_base = Utc::now();
        let t_client =
            (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let t_job = (t_base + Duration::seconds(11)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let t_att = (t_base + Duration::seconds(12)).to_rfc3339_opts(SecondsFormat::Micros, true);
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("other".into()),
            changes: vec![
                make_change(
                    SyncTable::Clients,
                    &client.id,
                    obj(json!({"id": client.id, "name": "File Co"})),
                    &t_client,
                    None,
                ),
                make_change(
                    SyncTable::Jobs,
                    &job.id,
                    obj(json!({"id": job.id, "client_id": client.id, "title": "Staff Eng"})),
                    &t_job,
                    None,
                ),
                make_change(
                    SyncTable::JobAttachments,
                    att_id,
                    obj(json!({
                        "id": att_id,
                        "job_id": job.id,
                        "file_name": "jd.pdf",
                        "file_path": "/remote/jd.pdf",
                        "sha256": "deadbeef",
                        "has_local": 1,
                        "has_remote": 1,
                        "pending_upload": 1,
                    })),
                    &t_att,
                    None,
                ),
            ],
        })?;

        // Mark blob as verified on the server side directly (since push strips
        // client-supplied `has_remote` / `file_path` / `remote_verified_at`).
        server.write_conn().execute(
            "UPDATE job_attachments SET has_remote = 1, file_path = '/server/blobs/jd.pdf' WHERE id = ?1",
            params![att_id],
        )?;

        let pull = server.pull_sync_changes(0, 100)?;
        client_db.apply_sync_pull(&pull.changes, pull.next_seq)?;

        let (has_local, has_remote, pending_upload): (i64, i64, i64) =
            client_db.read_conn().query_row(
                "SELECT has_local, has_remote, pending_upload FROM job_attachments WHERE id = ?1",
                params![att_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        assert_eq!(has_local, 0);
        assert_eq!(has_remote, 1);
        assert_eq!(pending_upload, 0);
        Ok(())
    }

    #[test]
    fn client_pull_preserves_has_local_for_legacy_null_sha_file_rows() -> Result<()> {
        let server = Database::open_in_memory()?;
        let client_db = Database::open_in_memory()?;

        let client = client_db.create_client(&NewClient {
            name: "Legacy Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = client_db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Engineer".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        let att_id = "01950000-0000-7000-8000-000000000502";
        client_db.write_conn().execute(
            "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, sha256, has_local, has_remote, pending_upload, uploaded_at, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, 'legacy.pdf', '/local/legacy.pdf', 1234, NULL, 1, 0, 0, '2030-01-01T10:00:00Z', '2030-01-01T10:00:00Z', NULL, 0)",
            params![att_id, job.id],
        )?;

        let dirty = client_db.collect_dirty_changes(None)?;
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop".into()),
            changes: dirty,
        })?;

        let pull = server.pull_sync_changes(0, 100)?;
        client_db.apply_sync_pull(&pull.changes, pull.next_seq)?;

        let (has_local, has_remote, file_path, sync_seq): (i64, i64, String, i64) =
            client_db.read_conn().query_row(
                "SELECT has_local, has_remote, file_path, sync_seq FROM job_attachments WHERE id = ?1",
                params![att_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        assert_eq!(has_local, 1);
        assert_eq!(has_remote, 0);
        assert_eq!(file_path, "/local/legacy.pdf");
        assert!(sync_seq > 0);
        Ok(())
    }

    #[test]
    fn server_push_preserves_remote_state_when_sha_matches() -> Result<()> {
        let server = Database::open_in_memory()?;

        let client = server.create_client(&NewClient {
            name: "Remote Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = server.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Backend Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        let att_id = "01950000-0000-7000-8000-000000000503";
        let verified_at = "2030-01-01T10:05:00.000000Z";
        server.write_conn().execute(
            "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, 'jd.pdf', '/server/blobs/jd.pdf', 1234, 'abc123sha', 1, 1, 0, ?3, '2030-01-01T10:00:00Z', '2030-01-01T10:00:00Z', NULL, 1)",
            params![att_id, job.id, verified_at],
        )?;

        // Desktop pushes a newer metadata update with stale has_remote = 0, null remote_verified_at,
        // and a local file_path for the same sha256.
        let stale_push = make_change(
            SyncTable::JobAttachments,
            att_id,
            obj(json!({
                "id": att_id,
                "job_id": job.id,
                "file_name": "jd_renamed.pdf",
                "file_path": "/desktop/local/jd.pdf",
                "file_size": 1234,
                "sha256": "abc123sha",
                "has_local": 1,
                "has_remote": 0,
                "pending_upload": 1,
                "remote_verified_at": null,
                "uploaded_at": "2030-01-01T10:00:00Z",
            })),
            "2030-01-01T11:00:00Z",
            None,
        );
        let res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop".into()),
            changes: vec![stale_push],
        })?;
        assert_eq!(res.accepted, 1);

        let (file_name, file_path, has_remote, remote_verified_at): (
            String,
            String,
            i64,
            Option<String>,
        ) = server.read_conn().query_row(
            "SELECT file_name, file_path, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        assert_eq!(file_name, "jd_renamed.pdf");
        assert_eq!(file_path, "/server/blobs/jd.pdf");
        assert_eq!(has_remote, 1);
        assert_eq!(remote_verified_at.as_deref(), Some(verified_at));
        Ok(())
    }

    #[test]
    fn unique_constraint_collision_records_conflict_and_commits_rest() -> Result<()> {
        let server = Database::open_in_memory()?;
        let t1 = "01950000-0000-7000-8000-000000000601";
        let t2 = "01950000-0000-7000-8000-000000000602";
        let t3 = "01950000-0000-7000-8000-000000000603";

        // t1 and t2 share the same unique tags.name ("rust"); t3 is distinct ("sqlite").
        let res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: vec![
                make_change(
                    SyncTable::Tags,
                    t1,
                    obj(json!({"id": t1, "name": "rust"})),
                    "2030-01-01T10:00:01Z",
                    None,
                ),
                make_change(
                    SyncTable::Tags,
                    t2,
                    obj(json!({"id": t2, "name": "rust"})),
                    "2030-01-01T10:00:02Z",
                    None,
                ),
                make_change(
                    SyncTable::Tags,
                    t3,
                    obj(json!({"id": t3, "name": "sqlite"})),
                    "2030-01-01T10:00:03Z",
                    None,
                ),
            ],
        })?;

        assert_eq!(res.accepted, 2);
        assert_eq!(res.skipped, 1);
        assert_eq!(res.server_seq, 2);
        assert_eq!(res.conflicts.len(), 1);
        assert_eq!(res.conflicts[0].table, SyncTable::Tags);
        assert_eq!(res.conflicts[0].id, t2);
        assert_eq!(res.conflicts[0].reason, "unique_constraint_conflict");

        let count: i64 = server
            .read_conn()
            .query_row("SELECT COUNT(*) FROM tags", [], |r| r.get(0))?;
        assert_eq!(count, 2);

        let name_t1: String = server.read_conn().query_row(
            "SELECT name FROM tags WHERE id = ?1",
            params![t1],
            |r| r.get(0),
        )?;
        let name_t3: String = server.read_conn().query_row(
            "SELECT name FROM tags WHERE id = ?1",
            params![t3],
            |r| r.get(0),
        )?;
        assert_eq!(name_t1, "rust");
        assert_eq!(name_t3, "sqlite");
        Ok(())
    }

    #[test]
    fn server_push_strips_client_supplied_storage_fields_on_new_and_sha_changed_rows() -> Result<()>
    {
        let server = Database::open_in_memory()?;
        let client = server.create_client(&NewClient {
            name: "Security Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = server.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Sec Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        let att_id = "01950000-0000-7000-8000-000000000701";
        let spoof_new = make_change(
            SyncTable::JobAttachments,
            att_id,
            obj(json!({
                "id": att_id,
                "job_id": job.id,
                "file_name": "spoof.pdf",
                "file_path": "/etc/passwd",
                "file_size": 100,
                "sha256": "sha_v1",
                "has_local": 1,
                "has_remote": 1,
                "pending_upload": 0,
                "remote_verified_at": "2030-01-01T09:00:00Z",
                "uploaded_at": "2030-01-01T09:00:00Z",
            })),
            "2030-01-01T09:00:00Z",
            None,
        );
        let r1 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("attacker".into()),
            changes: vec![spoof_new],
        })?;
        assert_eq!(r1.accepted, 1);

        let (fp1, hr1, rva1): (String, i64, Option<String>) = server.read_conn().query_row(
            "SELECT file_path, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(fp1, "");
        assert_eq!(hr1, 0);
        assert!(rva1.is_none());

        // Mark verified on server with server-controlled file_path.
        server.write_conn().execute(
            "UPDATE job_attachments SET has_remote = 1, file_path = '/server/v1.pdf', remote_verified_at = '2030-01-01T09:05:00Z' WHERE id = ?1",
            params![att_id],
        )?;

        // Push a newer row with a DIFFERENT sha256 trying to spoof has_remote/file_path/remote_verified_at.
        let spoof_sha_change = make_change(
            SyncTable::JobAttachments,
            att_id,
            obj(json!({
                "id": att_id,
                "job_id": job.id,
                "file_name": "spoof_v2.pdf",
                "file_path": "/attacker/evil.pdf",
                "file_size": 200,
                "sha256": "sha_v2",
                "has_local": 1,
                "has_remote": 1,
                "pending_upload": 0,
                "remote_verified_at": "2030-01-01T10:00:00Z",
                "uploaded_at": "2030-01-01T10:00:00Z",
            })),
            "2030-01-01T10:00:00Z",
            None,
        );
        let r2 = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("attacker".into()),
            changes: vec![spoof_sha_change],
        })?;
        assert_eq!(r2.accepted, 1);

        let (fp2, hr2, rva2): (String, i64, Option<String>) = server.read_conn().query_row(
            "SELECT file_path, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(fp2, "/server/v1.pdf");
        assert_eq!(hr2, 0);
        assert!(rva2.is_none());
        Ok(())
    }

    #[test]
    fn apply_sync_push_rejects_batch_exceeding_max_push_changes() -> Result<()> {
        let server = Database::open_in_memory()?;
        let changes = (0..=MAX_PUSH_CHANGES)
            .map(|i| {
                let id = format!("01950000-0000-7000-8000-{i:012}");
                make_change(
                    SyncTable::Tags,
                    &id,
                    obj(json!({"id": id, "name": format!("tag-{i}")})),
                    "2030-01-01T00:00:00Z",
                    None,
                )
            })
            .collect();
        let err = server
            .apply_sync_push(&SyncPushRequest {
                device_id: Some("bulk".into()),
                changes,
            })
            .unwrap_err();
        assert!(err.to_string().contains("maximum allowed size"));
        Ok(())
    }

    #[test]
    fn foreign_key_constraint_conflict_caught_on_push_and_pull() -> Result<()> {
        let server = Database::open_in_memory()?;
        let client_db = Database::open_in_memory()?;
        let missing_client_id = "01950000-0000-7000-8000-999999999999";
        let orphan_job_id = "01950000-0000-7000-8000-000000000801";
        let valid_tag_id = "01950000-0000-7000-8000-000000000802";

        let orphan = make_change(
            SyncTable::Jobs,
            orphan_job_id,
            obj(json!({
                "id": orphan_job_id,
                "client_id": missing_client_id,
                "title": "Orphan Job",
            })),
            "2030-01-01T10:00:01Z",
            None,
        );
        let valid = make_change(
            SyncTable::Tags,
            valid_tag_id,
            obj(json!({"id": valid_tag_id, "name": "valid-fk-test"})),
            "2030-01-01T10:00:02Z",
            None,
        );

        let push = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("d".into()),
            changes: vec![orphan.clone(), valid.clone()],
        })?;
        assert_eq!(push.accepted, 1);
        assert_eq!(push.skipped, 1);
        assert_eq!(push.conflicts.len(), 1);
        assert_eq!(push.conflicts[0].reason, "foreign_key_constraint_conflict");
        assert_eq!(push.conflicts[0].existing_updated_at, "");

        let mut pull_orphan = orphan;
        pull_orphan.sync_seq = 10;
        let mut pull_valid = valid;
        pull_valid.sync_seq = 11;
        let pull = client_db.apply_sync_pull(&[pull_orphan, pull_valid], 11)?;
        assert_eq!(pull.applied, 1);
        assert_eq!(pull.skipped, 1);
        assert_eq!(pull.cursor_seq, 11);
        assert_eq!(pull.conflicts.len(), 1);
        assert_eq!(pull.conflicts[0].reason, "foreign_key_constraint_conflict");
        assert_eq!(pull.conflicts[0].existing_updated_at, "");
        Ok(())
    }

    #[test]
    fn conflict_quarantine_list_retry_and_pull_override() -> Result<()> {
        let client_db = Database::open_in_memory()?;
        let tag_a = "01950000-0000-7000-8000-000000000901";
        let tag_b = "01950000-0000-7000-8000-000000000902";
        let t1 = "2030-01-01T10:00:00.000000Z";
        let t2 = "2030-01-01T10:05:00.000000Z";

        client_db.write_conn().execute(
            "INSERT INTO tags (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'rust', ?2, ?2, 0)",
            params![tag_a, t1],
        )?;
        client_db.write_conn().execute(
            "INSERT INTO tags (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'go', ?2, ?2, 0)",
            params![tag_b, t1],
        )?;

        // Concurrent edit guard: tag_b's incoming_updated_at does NOT match DB updated_at -> must NOT quarantine.
        let quarantined = client_db.quarantine_sync_conflicts(&[
            SyncConflict {
                table: SyncTable::Tags,
                id: tag_a.into(),
                incoming_updated_at: t1.into(),
                existing_updated_at: String::new(),
                reason: "unique_constraint_conflict".into(),
            },
            SyncConflict {
                table: SyncTable::Tags,
                id: tag_b.into(),
                incoming_updated_at: "2029-12-31T00:00:00.000000Z".into(),
                existing_updated_at: String::new(),
                reason: "unique_constraint_conflict".into(),
            },
        ])?;
        assert_eq!(quarantined, 1);

        let status = client_db.get_sync_status()?;
        assert_eq!(status.quarantined_conflicts, 1);

        let list = client_db.list_sync_conflicts()?;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].table, SyncTable::Tags);
        assert_eq!(list[0].record_id, tag_a);

        // Retry resets sync_seq = 0 and deletes from sync_conflicts.
        assert!(client_db.retry_sync_conflict(SyncTable::Tags, tag_a)?);
        let seq_after_retry: i64 = client_db.read_conn().query_row(
            "SELECT sync_seq FROM tags WHERE id = ?1",
            params![tag_a],
            |r| r.get(0),
        )?;
        assert_eq!(seq_after_retry, 0);
        assert_eq!(client_db.get_sync_status()?.quarantined_conflicts, 0);

        // Quarantine again, then verify authoritative pull replaces sync_seq = -1 and clears sync_conflicts.
        assert_eq!(
            client_db.quarantine_sync_conflicts(&[SyncConflict {
                table: SyncTable::Tags,
                id: tag_a.into(),
                incoming_updated_at: t1.into(),
                existing_updated_at: String::new(),
                reason: "unique_constraint_conflict".into(),
            }])?,
            1
        );
        let mut server_tag = make_change(
            SyncTable::Tags,
            tag_a,
            obj(json!({"id": tag_a, "name": "rust-lang"})),
            t2,
            None,
        );
        server_tag.sync_seq = 42;
        let pull = client_db.apply_sync_pull(&[server_tag], 42)?;
        assert_eq!(pull.applied, 1);
        assert_eq!(client_db.get_sync_status()?.quarantined_conflicts, 0);
        let (name, seq): (String, i64) = client_db.read_conn().query_row(
            "SELECT name, sync_seq FROM tags WHERE id = ?1",
            params![tag_a],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(name, "rust-lang");
        assert_eq!(seq, 42);
        Ok(())
    }

    #[test]
    fn pipeline_stages_two_phase_parking_swaps_positions_and_preserves_untouched() -> Result<()> {
        let server = Database::open_in_memory()?;
        let replica = Database::open_in_memory()?;

        let client = server.create_client(&NewClient {
            name: "Stage Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = server.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Pipeline Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        // Promote server's initial client/job/stages so the subsequent swap gets higher sync_seq values.
        server.promote_unsequenced_changes()?;
        let initial_pull = server.pull_sync_changes(0, 100)?;
        let init_seq = initial_pull.next_seq;
        let stages = server.list_stages_for_job(&job.id)?;
        assert!(stages.len() >= 3);
        let s0 = &stages[0];
        let s1 = &stages[1];
        let s2 = &stages[2];

        // Swap s0 <-> s1 while leaving s2 untouched.
        let t_base = Utc::now();
        let swap_ts = (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let fallback_ts =
            (t_base + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let swap_s0 = make_change(
            SyncTable::PipelineStages,
            &s0.id,
            obj(json!({
                "id": s0.id,
                "job_id": job.id,
                "name": s0.name,
                "position": s1.position,
                "stage_type": s0.stage_type,
            })),
            &swap_ts,
            None,
        );
        let swap_s1 = make_change(
            SyncTable::PipelineStages,
            &s1.id,
            obj(json!({
                "id": s1.id,
                "job_id": job.id,
                "name": s1.name,
                "position": s0.position,
                "stage_type": s1.stage_type,
            })),
            &swap_ts,
            None,
        );
        let res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("a".into()),
            changes: vec![swap_s0, swap_s1],
        })?;
        assert_eq!(res.accepted, 2);
        assert!(res.conflicts.is_empty());

        let pos_of = |db: &Database, id: &str| -> i64 {
            db.read_conn()
                .query_row(
                    "SELECT position FROM pipeline_stages WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(pos_of(&server, &s0.id), i64::from(s1.position));
        assert_eq!(pos_of(&server, &s1.id), i64::from(s0.position));
        assert_eq!(pos_of(&server, &s2.id), i64::from(s2.position));

        // Seed replica with original server state, then pull the swap via two-phase parking.
        replica.apply_sync_pull(&initial_pull.changes, initial_pull.next_seq)?;
        let pull = server.pull_sync_changes(init_seq, 100)?;
        let stage_changes: Vec<SyncChange> = pull
            .changes
            .into_iter()
            .filter(|c| c.table == SyncTable::PipelineStages)
            .collect();
        let apply = replica.apply_sync_pull(&stage_changes, pull.next_seq)?;
        assert_eq!(apply.applied, 2);
        assert!(apply.conflicts.is_empty());
        assert_eq!(pos_of(&replica, &s0.id), i64::from(s1.position));
        assert_eq!(pos_of(&replica, &s1.id), i64::from(s0.position));
        assert_eq!(pos_of(&replica, &s2.id), i64::from(s2.position));

        // Fallback test: s0 moves onto untouched s2's position (conflict!), s1 moves to a free slot.
        // Batch savepoint rolls back and row-by-row fallback applies s1 while flagging s0.
        let free_pos = 99_i64;
        let collide_s0 = make_change(
            SyncTable::PipelineStages,
            &s0.id,
            obj(json!({
                "id": s0.id,
                "job_id": job.id,
                "name": s0.name,
                "position": s2.position,
                "stage_type": s0.stage_type,
            })),
            &fallback_ts,
            None,
        );
        let free_s1 = make_change(
            SyncTable::PipelineStages,
            &s1.id,
            obj(json!({
                "id": s1.id,
                "job_id": job.id,
                "name": s1.name,
                "position": free_pos,
                "stage_type": s1.stage_type,
            })),
            &fallback_ts,
            None,
        );
        let fb = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("b".into()),
            changes: vec![collide_s0, free_s1],
        })?;
        assert_eq!(fb.accepted, 1);
        assert_eq!(fb.skipped, 1);
        assert_eq!(fb.conflicts.len(), 1);
        assert_eq!(fb.conflicts[0].id, s0.id);
        assert_eq!(fb.conflicts[0].reason, "unique_constraint_conflict");
        assert_eq!(pos_of(&server, &s1.id), free_pos);
        assert_eq!(pos_of(&server, &s2.id), i64::from(s2.position));
        Ok(())
    }

    #[test]
    fn compare_lww_is_symmetric_and_equal_sync_seq_uses_lww_on_pull() -> Result<()> {
        let a = make_change(
            SyncTable::Clients,
            "id-1",
            obj(json!({"id": "id-1", "name": "Alpha", "notes": "n1"})),
            "2030-01-01T10:00:00Z",
            None,
        );
        let b = make_change(
            SyncTable::Clients,
            "id-1",
            obj(json!({"id": "id-1", "name": "Beta"})),
            "2030-01-01T10:00:00Z",
            None,
        );
        let ab = compare_lww(&a, &b);
        let ba = compare_lww(&b, &a);
        assert_ne!(ab, LwwDecision::Identical);
        assert_eq!(
            ab,
            match ba {
                LwwDecision::IncomingWins => LwwDecision::ExistingWins,
                LwwDecision::ExistingWins => LwwDecision::IncomingWins,
                LwwDecision::Identical => LwwDecision::Identical,
            }
        );

        let client_db = Database::open_in_memory()?;
        let cid = "01950000-0000-7000-8000-000000000950";
        client_db.write_conn().execute(
            "INSERT INTO clients (id, name, created_at, updated_at, sync_seq) VALUES (?1, 'Zeta', '2030-01-01T10:00:00.000000Z', '2030-01-01T10:00:00.000000Z', 5)",
            params![cid],
        )?;
        let mut stale_same_seq = make_change(
            SyncTable::Clients,
            cid,
            obj(json!({"id": cid, "name": "Alpha"})),
            "2030-01-01T09:59:59.000000Z",
            None,
        );
        stale_same_seq.sync_seq = 5;
        let res = client_db.apply_sync_pull(&[stale_same_seq], 5)?;
        assert_eq!(res.applied, 0);
        assert_eq!(res.skipped, 1);
        assert_eq!(client_db.get_client(cid)?.unwrap().name, "Zeta");
        Ok(())
    }

    #[test]
    fn json_to_sql_value_handles_u64_above_i64_max() {
        let big = json!(u64::MAX);
        match json_to_sql_value(&big) {
            SqlValue::Real(f) => assert!(f > i64::MAX as f64),
            other => panic!("expected SqlValue::Real for u64::MAX, got {other:?}"),
        }
    }

    #[test]
    fn backfill_sources_and_emails_generates_non_null_uuidv7_ids() -> Result<()> {
        let db = Database::open_in_memory()?;
        let conn = db.write_conn();
        let cand_id = "01950000-0000-7000-8000-000000000991";
        let legacy_source = "legacy_custom_referral_source";

        conn.execute(
            "INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, created_at, updated_at)
             VALUES (?1, 'Backfill', 'Candidate', '   ', ?2, NULL, '2030-01-01T00:00:00Z', '2030-01-01T00:00:00Z')",
            params![cand_id, legacy_source],
        )?;

        Database::backfill_sources_and_emails(&conn)?;

        let (source_id, is_default): (String, i64) = conn.query_row(
            "SELECT id, is_default FROM candidate_sources WHERE key = ?1",
            params![legacy_source],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert!(!source_id.is_empty());
        let parsed = uuid::Uuid::parse_str(&source_id)
            .expect("backfilled candidate_sources.id must be a valid UUID");
        assert_eq!(
            parsed.get_version_num(),
            7,
            "expected UUIDv7 for backfilled source id"
        );
        assert_eq!(is_default, 0);

        let (profile_source_id, profile_email): (Option<String>, Option<String>) = conn.query_row(
            "SELECT source_id, email FROM candidate_profiles WHERE id = ?1",
            params![cand_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(profile_source_id.as_deref(), Some(source_id.as_str()));
        assert_eq!(profile_email, None);
        Ok(())
    }

    #[test]
    fn pull_sync_changes_uses_consistent_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db_path = dir.path().join("snapshot_sync.db");
        let reader_db = Database::open(&db_path)?;
        let writer_db = Database::open(&db_path)?;

        // Seed an initial batch so server_seq > 0 before concurrent writes start.
        let initial_push = writer_db.apply_sync_push(&SyncPushRequest {
            device_id: Some("writer".into()),
            changes: vec![make_change(
                SyncTable::Clients,
                "01950000-0000-7000-8000-000000001000",
                obj(json!({"id": "01950000-0000-7000-8000-000000001000", "name": "Seed Client"})),
                "2030-01-01T00:00:00Z",
                None,
            )],
        })?;
        assert_eq!(initial_push.accepted, 1);

        let total_concurrent_writes = 25usize;
        let writer_handle = std::thread::spawn(move || -> Result<()> {
            for i in 1..=total_concurrent_writes {
                let id = format!("01950000-0000-7000-8000-{:012}", 1000 + i);
                writer_db.apply_sync_push(&SyncPushRequest {
                    device_id: Some("writer".into()),
                    changes: vec![make_change(
                        SyncTable::Clients,
                        &id,
                        obj(json!({"id": id, "name": format!("Concurrent Client {i}")})),
                        "2030-01-01T00:01:00Z",
                        None,
                    )],
                })?;
            }
            Ok(())
        });

        // Pull repeatedly while writer commits concurrently; every snapshot must satisfy
        // server_seq >= max(change.sync_seq), and cursor pulls must not skip any row.
        let mut cursor = 0i64;
        let mut seen_ids = HashSet::new();
        for _ in 0..40 {
            let snap = reader_db.pull_sync_changes(cursor, 500)?;
            let max_returned = snap.changes.iter().map(|c| c.sync_seq).max().unwrap_or(0);
            assert!(
                snap.server_seq >= max_returned,
                "snapshot invariant violated: server_seq={} < max_returned={}",
                snap.server_seq,
                max_returned
            );
            for change in snap.changes {
                if change.table == SyncTable::Clients {
                    seen_ids.insert(change.id);
                }
            }
            cursor = snap.next_seq;
        }

        writer_handle.join().expect("writer thread panicked")?;

        // Final pull from cursor must deliver every remaining concurrent write without gaps.
        let final_snap = reader_db.pull_sync_changes(cursor, 500)?;
        let final_max = final_snap
            .changes
            .iter()
            .map(|c| c.sync_seq)
            .max()
            .unwrap_or(0);
        assert!(final_snap.server_seq >= final_max);
        for change in final_snap.changes {
            if change.table == SyncTable::Clients {
                seen_ids.insert(change.id);
            }
        }
        assert_eq!(seen_ids.len(), total_concurrent_writes + 1);
        Ok(())
    }

    #[test]
    fn duplicate_stage_ids_in_batch_resolve_via_lww_on_push_and_pull() -> Result<()> {
        let server = Database::open_in_memory()?;
        let replica = Database::open_in_memory()?;

        let client = server.create_client(&NewClient {
            name: "Dedup Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = server.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Dedup Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        server.promote_unsequenced_changes()?;
        let init_pull = server.pull_sync_changes(0, 100)?;
        replica.apply_sync_pull(&init_pull.changes, init_pull.next_seq)?;

        let stages = server.list_stages_for_job(&job.id)?;
        let s0 = &stages[0];

        // Two entries for the same stage id in one push batch (older arrives after newer).
        let t_base = Utc::now();
        let ts_older =
            (t_base + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let ts_newer =
            (t_base + Duration::seconds(20)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let ts_fresh_v1 =
            (t_base + Duration::seconds(30)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let ts_fresh_v2 =
            (t_base + Duration::seconds(40)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let newer = make_change(
            SyncTable::PipelineStages,
            &s0.id,
            obj(json!({
                "id": s0.id,
                "job_id": job.id,
                "name": "Newer Name",
                "position": s0.position,
                "stage_type": s0.stage_type,
            })),
            &ts_newer,
            None,
        );
        let older = make_change(
            SyncTable::PipelineStages,
            &s0.id,
            obj(json!({
                "id": s0.id,
                "job_id": job.id,
                "name": "Older Name",
                "position": s0.position,
                "stage_type": s0.stage_type,
            })),
            &ts_older,
            None,
        );

        let push_res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-1".into()),
            changes: vec![newer.clone(), older.clone()],
        })?;
        assert_eq!(push_res.accepted, 1);
        assert_eq!(push_res.skipped, 1);
        assert_eq!(push_res.conflicts.len(), 1);
        assert_eq!(push_res.conflicts[0].reason, "lww_stale_timestamp");

        let name_on_server: String = server.read_conn().query_row(
            "SELECT name FROM pipeline_stages WHERE id = ?1",
            params![&s0.id],
            |r| r.get(0),
        )?;
        assert_eq!(name_on_server, "Newer Name");

        // Same test for pull: duplicate id with same sync_seq resolves via LWW.
        let mut pull_newer = newer;
        pull_newer.sync_seq = init_pull.next_seq + 10;
        let mut pull_older = older;
        pull_older.sync_seq = init_pull.next_seq + 10;
        let pull_res =
            replica.apply_sync_pull(&[pull_newer, pull_older], init_pull.next_seq + 10)?;
        assert_eq!(pull_res.applied, 1);
        assert_eq!(pull_res.skipped, 1);
        assert_eq!(pull_res.conflicts.len(), 1);
        let name_on_replica: String = replica.read_conn().query_row(
            "SELECT name FROM pipeline_stages WHERE id = ?1",
            params![&s0.id],
            |r| r.get(0),
        )?;
        assert_eq!(name_on_replica, "Newer Name");

        // Duplicate brand-new stage id in one batch must not trigger PK collision.
        let new_stage_id = "01950000-0000-7000-8000-000000009901";
        let new_v1 = make_change(
            SyncTable::PipelineStages,
            new_stage_id,
            obj(json!({
                "id": new_stage_id,
                "job_id": job.id,
                "name": "Fresh v1",
                "position": 50,
                "stage_type": "screening",
            })),
            &ts_fresh_v1,
            None,
        );
        let new_v2 = make_change(
            SyncTable::PipelineStages,
            new_stage_id,
            obj(json!({
                "id": new_stage_id,
                "job_id": job.id,
                "name": "Fresh v2",
                "position": 50,
                "stage_type": "screening",
            })),
            &ts_fresh_v2,
            None,
        );
        let new_push = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-1".into()),
            changes: vec![new_v1, new_v2],
        })?;
        assert_eq!(new_push.accepted, 1);
        assert_eq!(new_push.skipped, 1);
        let fresh_name: String = server.read_conn().query_row(
            "SELECT name FROM pipeline_stages WHERE id = ?1",
            params![new_stage_id],
            |r| r.get(0),
        )?;
        assert_eq!(fresh_name, "Fresh v2");
        Ok(())
    }

    #[test]
    fn stage_parking_fallback_isolates_collision_and_preserves_valid_swap() -> Result<()> {
        let server = Database::open_in_memory()?;
        let replica = Database::open_in_memory()?;

        let client = server.create_client(&NewClient {
            name: "Swap Isolate Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = server.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Swap Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        server.promote_unsequenced_changes()?;
        let init_pull = server.pull_sync_changes(0, 100)?;
        replica.apply_sync_pull(&init_pull.changes, init_pull.next_seq)?;

        let stages = server.list_stages_for_job(&job.id)?;
        assert!(stages.len() >= 4);
        let s0 = &stages[0];
        let s1 = &stages[1];
        let s2 = &stages[2];
        let s3 = &stages[3];

        // Valid swap s0 <-> s1, plus unrelated s2 colliding onto untouched s3's position.
        let ts = (Utc::now() + Duration::seconds(10)).to_rfc3339_opts(SecondsFormat::Micros, true);
        let swap_s0 = make_change(
            SyncTable::PipelineStages,
            &s0.id,
            obj(json!({
                "id": s0.id,
                "job_id": job.id,
                "name": s0.name,
                "position": s1.position,
                "stage_type": s0.stage_type,
            })),
            &ts,
            None,
        );
        let swap_s1 = make_change(
            SyncTable::PipelineStages,
            &s1.id,
            obj(json!({
                "id": s1.id,
                "job_id": job.id,
                "name": s1.name,
                "position": s0.position,
                "stage_type": s1.stage_type,
            })),
            &ts,
            None,
        );
        let collide_s2 = make_change(
            SyncTable::PipelineStages,
            &s2.id,
            obj(json!({
                "id": s2.id,
                "job_id": job.id,
                "name": s2.name,
                "position": s3.position,
                "stage_type": s2.stage_type,
            })),
            &ts,
            None,
        );

        let push_res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-a".into()),
            changes: vec![swap_s0.clone(), swap_s1.clone(), collide_s2.clone()],
        })?;
        assert_eq!(push_res.accepted, 2);
        assert_eq!(push_res.skipped, 1);
        assert_eq!(push_res.conflicts.len(), 1);
        assert_eq!(push_res.conflicts[0].id, s2.id);
        assert_eq!(push_res.conflicts[0].reason, "unique_constraint_conflict");

        let pos_of = |db: &Database, id: &str| -> i64 {
            db.read_conn()
                .query_row(
                    "SELECT position FROM pipeline_stages WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(pos_of(&server, &s0.id), i64::from(s1.position));
        assert_eq!(pos_of(&server, &s1.id), i64::from(s0.position));
        assert_eq!(pos_of(&server, &s2.id), i64::from(s2.position));
        assert_eq!(pos_of(&server, &s3.id), i64::from(s3.position));

        // Same scenario on pull.
        let mut pull_s0 = swap_s0;
        let mut pull_s1 = swap_s1;
        let mut pull_s2 = collide_s2;
        pull_s0.sync_seq = init_pull.next_seq + 1;
        pull_s1.sync_seq = init_pull.next_seq + 2;
        pull_s2.sync_seq = init_pull.next_seq + 3;
        let pull_res =
            replica.apply_sync_pull(&[pull_s0, pull_s1, pull_s2], init_pull.next_seq + 3)?;
        assert_eq!(pull_res.applied, 2);
        assert_eq!(pull_res.skipped, 1);
        assert_eq!(pull_res.conflicts.len(), 1);
        assert_eq!(pull_res.conflicts[0].id, s2.id);
        assert_eq!(pull_res.conflicts[0].reason, "unique_constraint_conflict");
        assert_eq!(pos_of(&replica, &s0.id), i64::from(s1.position));
        assert_eq!(pos_of(&replica, &s1.id), i64::from(s0.position));
        assert_eq!(pos_of(&replica, &s2.id), i64::from(s2.position));
        assert_eq!(pos_of(&replica, &s3.id), i64::from(s3.position));
        Ok(())
    }

    #[test]
    fn local_edits_and_deletes_clear_stale_sync_conflicts() -> Result<()> {
        let db = Database::open_in_memory()?;
        let client = db.create_client(&NewClient {
            name: "Conflict Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Conflict Job".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        let client_updated_at: String = db.read_conn().query_row(
            "SELECT updated_at FROM clients WHERE id = ?1",
            params![&client.id],
            |r| r.get(0),
        )?;
        let job_updated_at: String = db.read_conn().query_row(
            "SELECT updated_at FROM jobs WHERE id = ?1",
            params![&job.id],
            |r| r.get(0),
        )?;

        let q = db.quarantine_sync_conflicts(&[
            SyncConflict {
                table: SyncTable::Clients,
                id: client.id.clone(),
                incoming_updated_at: client_updated_at,
                existing_updated_at: String::new(),
                reason: "unique_constraint_conflict".into(),
            },
            SyncConflict {
                table: SyncTable::Jobs,
                id: job.id.clone(),
                incoming_updated_at: job_updated_at,
                existing_updated_at: String::new(),
                reason: "foreign_key_constraint_conflict".into(),
            },
        ])?;
        assert_eq!(q, 2);
        assert_eq!(db.get_sync_status()?.quarantined_conflicts, 2);

        // Local update on client clears client's conflict entry.
        db.update_client(
            &client.id,
            &crate::models::UpdateClient {
                name: "Conflict Co Updated".into(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
                status: None,
            },
        )?;
        assert_eq!(db.get_sync_status()?.quarantined_conflicts, 1);

        // Cascade delete on client clears child job's conflict entry.
        db.delete_client(&client.id)?;
        assert_eq!(db.get_sync_status()?.quarantined_conflicts, 0);
        Ok(())
    }

    #[test]
    fn origin_device_id_persists_across_push_pull_and_round_trips() -> Result<()> {
        let server = Database::open_in_memory()?;
        let replica = Database::open_in_memory()?;

        let cid = "01950000-0000-7000-8000-000000007701";
        let alias = "k8s-origin-test";
        let mut c_change = make_change(
            SyncTable::Clients,
            cid,
            obj(json!({"id": cid, "name": "Origin Corp"})),
            "2030-01-01T10:00:00Z",
            None,
        );
        c_change.origin_device_id = None; // should fall back to request.device_id

        let mut alias_change = make_change(
            SyncTable::SkillAliases,
            alias,
            obj(json!({
                "surface_form": alias,
                "canonical_name": "Kubernetes",
                "category": "hard_skill",
            })),
            "2030-01-01T10:00:01Z",
            None,
        );
        alias_change.origin_device_id = Some("laptop-b".into());

        let push = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: vec![c_change, alias_change],
        })?;
        assert_eq!(push.accepted, 2);

        let pull = server.pull_sync_changes(0, 100)?;
        assert_eq!(pull.changes.len(), 2);
        let pulled_client = pull.changes.iter().find(|c| c.id == cid).unwrap();
        let pulled_alias = pull.changes.iter().find(|c| c.id == alias).unwrap();
        assert_eq!(pulled_client.origin_device_id.as_deref(), Some("desktop-a"));
        assert_eq!(pulled_alias.origin_device_id.as_deref(), Some("laptop-b"));

        // Pull into replica and verify origin_device_id persists locally too.
        replica.apply_sync_pull(&pull.changes, pull.next_seq)?;
        let replica_pull = replica.pull_sync_changes(0, 100)?;
        let rep_client = replica_pull.changes.iter().find(|c| c.id == cid).unwrap();
        let rep_alias = replica_pull.changes.iter().find(|c| c.id == alias).unwrap();
        assert_eq!(rep_client.origin_device_id.as_deref(), Some("desktop-a"));
        assert_eq!(rep_alias.origin_device_id.as_deref(), Some("laptop-b"));

        // Verify candidate_tags composite PK origin round-trip.
        let cand_id = "01950000-0000-7000-8000-000000007702";
        let tag_id = "01950000-0000-7000-8000-000000007703";
        let ct_id = format!("{cand_id}:{tag_id}");
        server.apply_sync_push(&SyncPushRequest {
            device_id: Some("mobile-c".into()),
            changes: vec![
                make_change(
                    SyncTable::CandidateProfiles,
                    cand_id,
                    obj(json!({"id": cand_id, "first_name": "Origin", "last_name": "User"})),
                    "2030-01-01T10:00:02Z",
                    None,
                ),
                make_change(
                    SyncTable::Tags,
                    tag_id,
                    obj(json!({"id": tag_id, "name": "origin-tag"})),
                    "2030-01-01T10:00:02Z",
                    None,
                ),
                SyncChange {
                    table: SyncTable::CandidateTags,
                    id: ct_id.clone(),
                    payload: obj(json!({
                        "candidate_profile_id": cand_id,
                        "tag_id": tag_id,
                        "updated_at": "2030-01-01T10:00:03Z",
                        "deleted_at": null,
                    })),
                    updated_at: "2030-01-01T10:00:03Z".into(),
                    deleted_at: None,
                    sync_seq: 0,
                    origin_device_id: Some("mobile-c".into()),
                },
            ],
        })?;
        let pull2 = server.pull_sync_changes(pull.next_seq, 100)?;
        let pulled_ct = pull2.changes.iter().find(|c| c.id == ct_id).unwrap();
        assert_eq!(pulled_ct.origin_device_id.as_deref(), Some("mobile-c"));
        Ok(())
    }

    #[test]
    fn compare_lww_valid_timestamp_beats_malformed_timestamp() {
        let valid = make_change(
            SyncTable::Tags,
            "01950000-0000-7000-8000-000000008801",
            obj(json!({"id": "01950000-0000-7000-8000-000000008801", "name": "valid"})),
            "2026-01-01T00:00:00Z",
            None,
        );
        let malformed = make_change(
            SyncTable::Tags,
            "01950000-0000-7000-8000-000000008801",
            obj(json!({"id": "01950000-0000-7000-8000-000000008801", "name": "bad"})),
            "zzzz-not-a-timestamp",
            None,
        );
        assert!(matches!(
            compare_lww(&malformed, &valid),
            LwwDecision::ExistingWins
        ));
        assert!(matches!(
            compare_lww(&valid, &malformed),
            LwwDecision::IncomingWins
        ));
        assert_eq!(
            lww_existing_won_reason(&malformed, &valid),
            "lww_invalid_timestamp"
        );
    }

    #[test]
    fn compare_lww_bounds_far_future_clock_skew_symmetrically() -> Result<()> {
        let now = parse_sync_timestamp("2026-12-27T12:00:00Z").unwrap();
        let id = "01950000-0000-7000-8000-000000008810";
        let fmt = |dt: DateTime<Utc>| dt.to_rfc3339_opts(SecondsFormat::Micros, true);

        let normal = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "normal"})),
            &fmt(now),
            None,
        );
        let within_skew = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "within-skew"})),
            &fmt(now + Duration::seconds(MAX_FUTURE_CLOCK_SKEW_SECS)),
            None,
        );
        let just_over_skew = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "just-over-skew"})),
            &fmt(now + Duration::seconds(MAX_FUTURE_CLOCK_SKEW_SECS + 1)),
            None,
        );
        let far_future_a = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "future-a"})),
            &fmt(now + Duration::days(365)),
            None,
        );
        let far_future_b = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "future-b"})),
            &fmt(now + Duration::days(400)),
            None,
        );
        let malformed = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "malformed"})),
            "not-a-timestamp",
            None,
        );

        // 1. Far-future incoming (and 1s past bound) rejected vs normal existing.
        assert_eq!(
            compare_lww_at(&far_future_a, &normal, now),
            LwwDecision::ExistingWins
        );
        assert_eq!(
            lww_existing_won_reason_at(&far_future_a, &normal, now),
            "lww_future_clock_skew"
        );
        assert_eq!(
            compare_lww_at(&just_over_skew, &normal, now),
            LwwDecision::ExistingWins
        );
        assert_eq!(
            lww_existing_won_reason_at(&just_over_skew, &normal, now),
            "lww_future_clock_skew"
        );

        // 2. Normal incoming beats far-future existing.
        assert_eq!(
            compare_lww_at(&normal, &far_future_a, now),
            LwwDecision::IncomingWins
        );
        assert_eq!(
            compare_lww_at(&normal, &just_over_skew, now),
            LwwDecision::IncomingWins
        );

        // 3. Small acceptable future skew (up to and including bound) still wins normally.
        assert_eq!(
            compare_lww_at(&within_skew, &normal, now),
            LwwDecision::IncomingWins
        );
        assert_eq!(
            compare_lww_at(&normal, &within_skew, now),
            LwwDecision::ExistingWins
        );
        assert_eq!(
            lww_existing_won_reason_at(&normal, &within_skew, now),
            "lww_stale_timestamp"
        );

        // 4. Both far-future falls back deterministically and symmetrically.
        assert_eq!(
            compare_lww_at(&far_future_b, &far_future_a, now),
            LwwDecision::IncomingWins
        );
        assert_eq!(
            compare_lww_at(&far_future_a, &far_future_b, now),
            LwwDecision::ExistingWins
        );
        assert_eq!(
            lww_existing_won_reason_at(&far_future_a, &far_future_b, now),
            "lww_stale_timestamp"
        );
        let far_future_a_alt = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "future-z"})),
            &fmt(now + Duration::days(365)),
            None,
        );
        assert_eq!(
            compare_lww_at(&far_future_a, &far_future_a_alt, now),
            LwwDecision::ExistingWins
        );
        assert_eq!(
            compare_lww_at(&far_future_a_alt, &far_future_a, now),
            LwwDecision::IncomingWins
        );
        assert_eq!(
            lww_existing_won_reason_at(&far_future_a, &far_future_a_alt, now),
            "lww_tie_break_existing_won"
        );

        // 5. Far-future valid RFC 3339 still beats malformed timestamp symmetrically.
        assert_eq!(
            compare_lww_at(&far_future_a, &malformed, now),
            LwwDecision::IncomingWins
        );
        assert_eq!(
            compare_lww_at(&malformed, &far_future_a, now),
            LwwDecision::ExistingWins
        );
        assert_eq!(
            lww_existing_won_reason_at(&malformed, &far_future_a, now),
            "lww_invalid_timestamp"
        );

        // 6. End-to-end push rejects far-future incoming with lww_future_clock_skew.
        let server = Database::open_in_memory()?;
        let seed_ts = fmt(Utc::now());
        let seed = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "safe"})),
            &seed_ts,
            None,
        );
        let skewed_ts = fmt(Utc::now() + Duration::days(365));
        let skewed = make_change(
            SyncTable::Tags,
            id,
            obj(json!({"id": id, "name": "skewed"})),
            &skewed_ts,
            None,
        );
        assert_eq!(
            server
                .apply_sync_push(&SyncPushRequest {
                    device_id: Some("dev-a".into()),
                    changes: vec![seed],
                })?
                .accepted,
            1
        );
        let rejected = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-b".into()),
            changes: vec![skewed],
        })?;
        assert_eq!(rejected.accepted, 0);
        assert_eq!(rejected.skipped, 1);
        assert_eq!(rejected.conflicts.len(), 1);
        assert_eq!(rejected.conflicts[0].reason, "lww_future_clock_skew");
        Ok(())
    }

    #[test]
    fn sync_push_normalizes_candidate_email() -> Result<()> {
        let server = Database::open_in_memory()?;
        let id1 = "01950000-0000-7000-8000-000000008802";
        let id2 = "01950000-0000-7000-8000-000000008803";
        let id3 = "01950000-0000-7000-8000-000000008804";

        let res = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-1".into()),
            changes: vec![
                make_change(
                    SyncTable::CandidateProfiles,
                    id1,
                    obj(json!({"id": id1, "first_name": "A", "last_name": "B", "email": ""})),
                    "2030-01-01T10:00:00Z",
                    None,
                ),
                make_change(
                    SyncTable::CandidateProfiles,
                    id2,
                    obj(json!({"id": id2, "first_name": "C", "last_name": "D", "email": "   "})),
                    "2030-01-01T10:00:00Z",
                    None,
                ),
                make_change(
                    SyncTable::CandidateProfiles,
                    id3,
                    obj(json!({"id": id3, "first_name": "E", "last_name": "F", "email": "  Alice@Example.COM "})),
                    "2030-01-01T10:00:00Z",
                    None,
                ),
            ],
        })?;
        assert_eq!(res.accepted, 3);
        assert!(res.conflicts.is_empty());

        let pull = server.pull_sync_changes(0, 100)?;
        let c1 = pull.changes.iter().find(|c| c.id == id1).unwrap();
        let c2 = pull.changes.iter().find(|c| c.id == id2).unwrap();
        let c3 = pull.changes.iter().find(|c| c.id == id3).unwrap();
        assert_eq!(c1.payload.get("email"), Some(&Value::Null));
        assert_eq!(c2.payload.get("email"), Some(&Value::Null));
        assert_eq!(
            c3.payload.get("email").and_then(Value::as_str),
            Some("alice@example.com")
        );
        Ok(())
    }

    #[test]
    fn natural_key_collision_populates_existing_updated_at() -> Result<()> {
        let server = Database::open_in_memory()?;
        let t_existing = "2030-01-01T10:00:00.000000Z";
        let t_incoming = "2030-01-01T11:00:00.000000Z";

        let tag_a = "01950000-0000-7000-8000-000000009101";
        let tag_b = "01950000-0000-7000-8000-000000009102";
        let src_a = "01950000-0000-7000-8000-000000009103";
        let src_b = "01950000-0000-7000-8000-000000009104";
        let cand_a = "01950000-0000-7000-8000-000000009105";
        let cand_b = "01950000-0000-7000-8000-000000009106";

        let seed = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-a".into()),
            changes: vec![
                make_change(
                    SyncTable::Tags,
                    tag_a,
                    obj(json!({"id": tag_a, "name": "Rust"})),
                    t_existing,
                    None,
                ),
                make_change(
                    SyncTable::CandidateSources,
                    src_a,
                    obj(json!({"id": src_a, "key": "agency_x", "label": "Agency X", "is_default": 0})),
                    t_existing,
                    None,
                ),
                make_change(
                    SyncTable::CandidateProfiles,
                    cand_a,
                    obj(json!({"id": cand_a, "first_name": "Ada", "last_name": "Lovelace", "email": "ada@example.com"})),
                    t_existing,
                    None,
                ),
            ],
        })?;
        assert_eq!(seed.accepted, 3);
        assert!(seed.conflicts.is_empty());

        let dup = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("dev-b".into()),
            changes: vec![
                make_change(
                    SyncTable::Tags,
                    tag_b,
                    obj(json!({"id": tag_b, "name": "rust"})),
                    t_incoming,
                    None,
                ),
                make_change(
                    SyncTable::CandidateSources,
                    src_b,
                    obj(json!({"id": src_b, "key": "agency_x", "label": "Agency X Duplicate", "is_default": 0})),
                    t_incoming,
                    None,
                ),
                make_change(
                    SyncTable::CandidateProfiles,
                    cand_b,
                    obj(json!({"id": cand_b, "first_name": "Ada", "last_name": "Dup", "email": " ADA@Example.com "})),
                    t_incoming,
                    None,
                ),
            ],
        })?;
        assert_eq!(dup.accepted, 0);
        assert_eq!(dup.skipped, 3);
        assert_eq!(dup.conflicts.len(), 3);
        for c in &dup.conflicts {
            assert_eq!(c.reason, "unique_constraint_conflict");
            assert_eq!(c.existing_updated_at, t_existing);
            assert_eq!(c.incoming_updated_at, t_incoming);
        }
        Ok(())
    }

    #[test]
    fn pull_sync_changes_two_phase_handles_chunks_composite_text_pks_and_origins() -> Result<()> {
        let server = Database::open_in_memory()?;
        let ts = "2030-01-01T12:00:00.000000Z";
        let mut changes = Vec::with_capacity(508);

        for i in 0..505_usize {
            let id = format!("01950000-0000-7000-8000-00000001{:04}", i);
            changes.push(make_change(
                SyncTable::Tags,
                &id,
                obj(json!({"id": id, "name": format!("tag-{i}")})),
                ts,
                None,
            ));
        }

        let tag_id = "01950000-0000-7000-8000-000000010000";
        let cand_id = "01950000-0000-7000-8000-000000020001";
        changes.push(make_change(
            SyncTable::CandidateProfiles,
            cand_id,
            obj(json!({"id": cand_id, "first_name": "Grace", "last_name": "Hopper"})),
            ts,
            None,
        ));
        changes.push(make_change(
            SyncTable::CandidateTags,
            &format!("{cand_id}:{tag_id}"),
            obj(json!({"candidate_profile_id": cand_id, "tag_id": tag_id})),
            ts,
            None,
        ));
        changes.push(make_change(
            SyncTable::SkillAliases,
            "k8s",
            obj(json!({"surface_form": "k8s", "canonical_name": "Kubernetes", "category": "devops"})),
            ts,
            None,
        ));
        for c in &mut changes {
            c.origin_device_id = None;
        }

        let push = server.apply_sync_push(&SyncPushRequest {
            device_id: Some("origin-dev-42".into()),
            changes,
        })?;
        assert_eq!(push.accepted, 508);
        assert!(push.conflicts.is_empty());

        let page1 = server.pull_sync_changes(0, 506)?;
        assert_eq!(page1.changes.len(), 506);
        assert!(page1.has_more);
        assert_eq!(page1.server_seq, push.server_seq);
        assert!(page1
            .changes
            .iter()
            .any(|c| c.table == SyncTable::SkillAliases && c.id == "k8s"));
        assert!(page1
            .changes
            .iter()
            .all(|c| c.origin_device_id.as_deref() == Some("origin-dev-42")));

        let page2 = server.pull_sync_changes(page1.next_seq, 506)?;
        assert_eq!(page2.changes.len(), 2);
        assert!(!page2.has_more);
        assert_eq!(page2.next_seq, push.server_seq);
        assert!(page2
            .changes
            .iter()
            .any(|c| c.table == SyncTable::CandidateProfiles && c.id == cand_id));
        assert!(page2
            .changes
            .iter()
            .any(|c| c.table == SyncTable::CandidateTags && c.id == format!("{cand_id}:{tag_id}")));
        assert!(page2
            .changes
            .iter()
            .all(|c| c.origin_device_id.as_deref() == Some("origin-dev-42")));
        Ok(())
    }

    #[test]
    fn sparse_update_omitting_sha256_preserves_blob_metadata() -> Result<()> {
        let db = Database::open_in_memory()?;
        let client = db.create_client(&NewClient {
            name: "Sparse Corp".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Systems Eng".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        let cand = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            email: Some("ada-sparse@example.com".into()),
            ..Default::default()
        })?;

        let att_id = "01950000-0000-7000-8000-000000020101";
        let res_id = "01950000-0000-7000-8000-000000020102";
        let verified_at = "2030-01-01T10:05:00.000000Z";
        db.write_conn().execute(
            "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, 'jd.pdf', '/store/jd.pdf', 1234, 'sha_att_1', 1, 1, 1, ?3, '2030-01-01T10:00:00Z', '2030-01-01T10:00:00Z', NULL, 1)",
            params![att_id, job.id, verified_at],
        )?;
        db.write_conn().execute(
            "INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, 'cv.pdf', '/store/cv.pdf', 5678, 'rust', 'digital', 'sha_res_1', 1, 1, 1, ?3, '2030-01-01T10:00:00Z', '2030-01-01T10:00:00Z', NULL, 2)",
            params![res_id, cand.id, verified_at],
        )?;

        // 1. Server push omitting `sha256` must preserve has_remote / remote_verified_at / file_path.
        let sparse_push = vec![
            make_change(
                SyncTable::JobAttachments,
                att_id,
                obj(json!({
                    "id": att_id,
                    "job_id": job.id,
                    "file_name": "jd_v2.pdf",
                    "file_path": "/client/jd.pdf",
                    "has_remote": 0,
                    "remote_verified_at": null,
                })),
                "2030-01-01T11:00:00Z",
                None,
            ),
            make_change(
                SyncTable::CandidateResumes,
                res_id,
                obj(json!({
                    "id": res_id,
                    "candidate_profile_id": cand.id,
                    "file_name": "cv_v2.pdf",
                    "file_path": "/client/cv.pdf",
                    "has_remote": 0,
                    "remote_verified_at": null,
                })),
                "2030-01-01T11:00:00Z",
                None,
            ),
        ];
        let push_res = db.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop".into()),
            changes: sparse_push,
        })?;
        assert_eq!(push_res.accepted, 2);

        let att_after_push: (String, String, Option<String>, i64, Option<String>) = db.read_conn().query_row(
            "SELECT file_name, file_path, sha256, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        assert_eq!(att_after_push.0, "jd_v2.pdf");
        assert_eq!(att_after_push.1, "/store/jd.pdf");
        assert_eq!(att_after_push.2.as_deref(), Some("sha_att_1"));
        assert_eq!(att_after_push.3, 1);
        assert_eq!(att_after_push.4.as_deref(), Some(verified_at));

        let res_after_push: (String, String, Option<String>, i64, Option<String>) = db.read_conn().query_row(
            "SELECT file_name, file_path, sha256, has_remote, remote_verified_at FROM candidate_resumes WHERE id = ?1",
            params![res_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        assert_eq!(res_after_push.0, "cv_v2.pdf");
        assert_eq!(res_after_push.1, "/store/cv.pdf");
        assert_eq!(res_after_push.2.as_deref(), Some("sha_res_1"));
        assert_eq!(res_after_push.3, 1);
        assert_eq!(res_after_push.4.as_deref(), Some(verified_at));

        // 2. Client pull omitting `sha256` must preserve has_local / pending_upload / has_remote / remote_verified_at / file_path.
        let mut att_pull = make_change(
            SyncTable::JobAttachments,
            att_id,
            obj(json!({
                "id": att_id,
                "job_id": job.id,
                "file_name": "jd_v3.pdf",
                "file_path": "/remote/jd.pdf",
            })),
            "2030-01-01T12:00:00Z",
            None,
        );
        att_pull.sync_seq = push_res.server_seq + 1;
        let mut res_pull = make_change(
            SyncTable::CandidateResumes,
            res_id,
            obj(json!({
                "id": res_id,
                "candidate_profile_id": cand.id,
                "file_name": "cv_v3.pdf",
                "file_path": "/remote/cv.pdf",
            })),
            "2030-01-01T12:00:00Z",
            None,
        );
        res_pull.sync_seq = push_res.server_seq + 2;
        db.apply_sync_pull(&[att_pull, res_pull], push_res.server_seq + 2)?;

        let att_after_pull: (String, String, Option<String>, i64, i64, i64, Option<String>) = db.read_conn().query_row(
            "SELECT file_name, file_path, sha256, has_local, pending_upload, has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )?;
        assert_eq!(att_after_pull.0, "jd_v3.pdf");
        assert_eq!(att_after_pull.1, "/store/jd.pdf");
        assert_eq!(att_after_pull.2.as_deref(), Some("sha_att_1"));
        assert_eq!(att_after_pull.3, 1);
        assert_eq!(att_after_pull.4, 1);
        assert_eq!(att_after_pull.5, 1);
        assert_eq!(att_after_pull.6.as_deref(), Some(verified_at));

        let res_after_pull: (String, String, Option<String>, i64, i64, i64, Option<String>) = db.read_conn().query_row(
            "SELECT file_name, file_path, sha256, has_local, pending_upload, has_remote, remote_verified_at FROM candidate_resumes WHERE id = ?1",
            params![res_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)),
        )?;
        assert_eq!(res_after_pull.0, "cv_v3.pdf");
        assert_eq!(res_after_pull.1, "/store/cv.pdf");
        assert_eq!(res_after_pull.2.as_deref(), Some("sha_res_1"));
        assert_eq!(res_after_pull.3, 1);
        assert_eq!(res_after_pull.4, 1);
        assert_eq!(res_after_pull.5, 1);
        assert_eq!(res_after_pull.6.as_deref(), Some(verified_at));

        // 3. Explicit `"sha256": null` on a row with non-null sha256 must NOT be treated as sparse/same.
        let explicit_null_push = make_change(
            SyncTable::JobAttachments,
            att_id,
            obj(json!({
                "id": att_id,
                "job_id": job.id,
                "file_name": "jd_cleared.pdf",
                "sha256": null,
            })),
            "2030-01-01T13:00:00Z",
            None,
        );
        let null_push_res = db.apply_sync_push(&SyncPushRequest {
            device_id: Some("desktop".into()),
            changes: vec![explicit_null_push],
        })?;
        assert_eq!(null_push_res.accepted, 1);
        let (hr, rva): (i64, Option<String>) = db.read_conn().query_row(
            "SELECT has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![att_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(hr, 0);
        assert!(rva.is_none());

        let mut explicit_null_pull = make_change(
            SyncTable::CandidateResumes,
            res_id,
            obj(json!({
                "id": res_id,
                "candidate_profile_id": cand.id,
                "file_name": "cv_cleared.pdf",
                "sha256": null,
            })),
            "2030-01-01T13:00:00Z",
            None,
        );
        let next_pull_seq = push_res.server_seq + 3;
        explicit_null_pull.sync_seq = next_pull_seq;
        db.apply_sync_pull(&[explicit_null_pull], next_pull_seq)?;
        let (hl, pu): (i64, i64) = db.read_conn().query_row(
            "SELECT has_local, pending_upload FROM candidate_resumes WHERE id = ?1",
            params![res_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(hl, 0);
        assert_eq!(pu, 0);
        Ok(())
    }
}
