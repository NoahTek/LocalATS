use std::collections::{BTreeMap, HashSet};

use anyhow::{Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::models::sync::SyncConflictRecord;
use crate::models::{SyncApplyPullResult, SyncChange, SyncConflict, SyncTable};

use super::super::Database;
use super::lww::{compare_lww, normalize_sync_timestamp, now_sync_timestamp, LwwDecision};
use super::{
    build_pk_where, canonical_row_id, extract_pk_values, insert_row, prepare_write_columns,
    read_existing_row, read_setting_i64_conn, record_affected_candidate,
    run_row_write_with_savepoint, sort_changes_topologically, update_row, upsert_row_origin_conn,
    RowWriteOutcome, SqlParam, SqlValue, MAX_PULL_FK_RETRIES, MAX_REPLAY_PASSES,
    SYNC_LAST_PULL_SEQ_KEY,
};

fn is_unique_constraint_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if matches!(
                    sqlite_err.extended_code.get(),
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
                if sqlite_err.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY
        )
    })
}

fn is_not_null_constraint_error(err: &anyhow::Error) -> bool {
    err.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<rusqlite::Error>(),
            Some(rusqlite::Error::SqliteFailure(sqlite_err, _))
                if sqlite_err.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_NOTNULL
        )
    })
}

pub(super) fn classify_constraint_conflict(err: &anyhow::Error) -> Option<&'static str> {
    if is_unique_constraint_error(err) {
        Some("unique_constraint_conflict")
    } else if is_foreign_key_constraint_error(err) {
        Some("foreign_key_constraint_conflict")
    } else if is_not_null_constraint_error(err) {
        Some("not_null_constraint_conflict")
    } else {
        None
    }
}

/// Look up the live row's `updated_at` when an insert/update with a distinct
/// primary key collides on a natural-key partial unique index.
///
/// Natural-key collisions on `tags`, `candidate_sources`, `candidate_profiles`,
/// `job_applications`, and `pipeline_stages` are intentionally quarantined as
/// `unique_constraint_conflict` rather than auto-merged: merging rows with
/// distinct UUIDs would silently rewrite cross-table foreign keys and risk
/// conflating distinct entities.
pub(super) fn lookup_natural_key_conflict_updated_at(
    conn: &Connection,
    change: &SyncChange,
) -> Option<String> {
    let (sql, query_params): (&str, Vec<SqlParam>) = match change.table {
        SyncTable::Tags => (
            "SELECT updated_at FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL LIMIT 1",
            vec![SqlParam(SqlValue::Text(
                change.payload.get("name").and_then(Value::as_str)?.to_string(),
            ))],
        ),
        SyncTable::CandidateSources => (
            "SELECT updated_at FROM candidate_sources WHERE key = ?1 AND deleted_at IS NULL LIMIT 1",
            vec![SqlParam(SqlValue::Text(
                change.payload.get("key").and_then(Value::as_str)?.to_string(),
            ))],
        ),
        SyncTable::CandidateProfiles => (
            "SELECT updated_at FROM candidate_profiles WHERE lower(email) = lower(?1) AND email IS NOT NULL AND deleted_at IS NULL LIMIT 1",
            vec![SqlParam(SqlValue::Text(
                change
                    .payload
                    .get("email")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?
                    .to_string(),
            ))],
        ),
        SyncTable::JobApplications => (
            "SELECT updated_at FROM job_applications WHERE job_id = ?1 AND candidate_profile_id = ?2 AND deleted_at IS NULL LIMIT 1",
            vec![
                SqlParam(SqlValue::Text(
                    change
                        .payload
                        .get("job_id")
                        .and_then(Value::as_str)?
                        .to_string(),
                )),
                SqlParam(SqlValue::Text(
                    change
                        .payload
                        .get("candidate_profile_id")
                        .and_then(Value::as_str)?
                        .to_string(),
                )),
            ],
        ),
        SyncTable::PipelineStages => (
            "SELECT updated_at FROM pipeline_stages WHERE job_id = ?1 AND position = ?2 AND deleted_at IS NULL LIMIT 1",
            vec![
                SqlParam(SqlValue::Text(
                    change
                        .payload
                        .get("job_id")
                        .and_then(Value::as_str)?
                        .to_string(),
                )),
                SqlParam(SqlValue::Integer(
                    change.payload.get("position").and_then(Value::as_i64)?,
                )),
            ],
        ),
        _ => return None,
    };
    conn.query_row(sql, params_from_iter(query_params.iter()), |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
    .map(|ts| normalize_sync_timestamp(&ts))
}

pub(super) fn delete_sync_conflict_conn(
    conn: &Connection,
    table: SyncTable,
    record_id: &str,
) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
        params![table.as_str(), record_id],
    )?;
    Ok(())
}

/// Delete a stored conflict entry unless it is a pull conflict for a strictly
/// newer `sync_seq` revision than the row currently being applied.
pub(super) fn delete_sync_conflict_if_not_newer_pull_conn(
    conn: &Connection,
    table: SyncTable,
    record_id: &str,
    applied_sync_seq: i64,
) -> Result<()> {
    let existing: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT direction, change_json FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
            params![table.as_str(), record_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((direction, change_json)) = existing else {
        return Ok(());
    };
    if direction == "pull" {
        if let Some(stored_seq) = change_json
            .as_deref()
            .and_then(|j| serde_json::from_str::<SyncChange>(j).ok())
            .map(|c| c.sync_seq)
        {
            if stored_seq > applied_sync_seq {
                return Ok(());
            }
        }
    }
    delete_sync_conflict_conn(conn, table, record_id)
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

fn upsert_sync_conflict_conn(
    conn: &Connection,
    conflict: &SyncConflict,
    quarantined_at: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_conflicts (
             table_name, record_id, reason, incoming_updated_at, existing_updated_at,
             quarantined_at, direction, change_json, retry_count
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'push', NULL, 0)
         ON CONFLICT(table_name, record_id) DO UPDATE SET
             reason = excluded.reason,
             incoming_updated_at = excluded.incoming_updated_at,
             existing_updated_at = excluded.existing_updated_at,
             quarantined_at = excluded.quarantined_at,
             direction = 'push',
             change_json = NULL,
             retry_count = 0",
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

pub(super) fn upsert_pull_conflict_conn(
    conn: &Connection,
    conflict: &SyncConflict,
    change: &SyncChange,
    quarantined_at: &str,
) -> Result<()> {
    let change_json =
        serde_json::to_string(change).context("Failed to serialize pull conflict change_json")?;
    let existing: Option<(String, String, Option<String>, u32)> = conn
        .query_row(
            "SELECT direction, incoming_updated_at, change_json, retry_count
             FROM sync_conflicts
             WHERE table_name = ?1 AND record_id = ?2",
            params![conflict.table.as_str(), &conflict.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;

    let retry_count = match existing {
        Some((direction, existing_inc_ts, existing_json, prev_retries))
            if direction == "pull"
                && existing_inc_ts == conflict.incoming_updated_at
                && existing_json
                    .as_deref()
                    .and_then(|j| serde_json::from_str::<SyncChange>(j).ok())
                    .map(|c| c.sync_seq)
                    == Some(change.sync_seq) =>
        {
            prev_retries.saturating_add(1)
        }
        _ => 0,
    };

    conn.execute(
        "INSERT INTO sync_conflicts (
             table_name, record_id, reason, incoming_updated_at, existing_updated_at,
             quarantined_at, direction, change_json, retry_count
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pull', ?7, ?8)
         ON CONFLICT(table_name, record_id) DO UPDATE SET
             reason = excluded.reason,
             incoming_updated_at = excluded.incoming_updated_at,
             existing_updated_at = excluded.existing_updated_at,
             quarantined_at = excluded.quarantined_at,
             direction = 'pull',
             change_json = excluded.change_json,
             retry_count = excluded.retry_count",
        params![
            conflict.table.as_str(),
            &conflict.id,
            &conflict.reason,
            &conflict.incoming_updated_at,
            &conflict.existing_updated_at,
            quarantined_at,
            change_json,
            retry_count,
        ],
    )?;
    Ok(())
}

pub fn is_terminal_conflict_reason(reason: &str) -> bool {
    matches!(
        reason,
        "unique_constraint_conflict"
            | "foreign_key_constraint_conflict"
            | "not_null_constraint_conflict"
    )
}

impl Database {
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

        let mut conn = self.try_write_conn()?;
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
            let row_id = canonical_row_id(conflict.table, &pk_vals);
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
                let normalized_conflict = SyncConflict {
                    id: row_id,
                    ..conflict.clone()
                };
                upsert_sync_conflict_conn(&tx, &normalized_conflict, &now)?;
                quarantined += 1;
            }
        }

        tx.commit()
            .context("Failed to commit quarantine sync conflicts transaction")?;
        Ok(quarantined)
    }

    /// List all quarantined sync conflicts ordered by most recently quarantined first.
    pub fn list_sync_conflicts(&self) -> Result<Vec<SyncConflictRecord>> {
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT table_name, record_id, reason, incoming_updated_at, existing_updated_at,
                    quarantined_at, direction, retry_count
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
                    row.get::<_, String>(6)?,
                    row.get::<_, u32>(7)?,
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
            direction,
            retry_count,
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
                    direction,
                    retry_count,
                });
            }
        }
        Ok(records)
    }

    /// Re-queue a quarantined conflict row for push (`sync_seq = -1 -> 0`) or
    /// immediately retry a quarantined pull conflict once (ignoring `retry_count`
    /// and without advancing `SYNC_LAST_PULL_SEQ_KEY`).
    pub fn retry_sync_conflict(&self, table: SyncTable, record_id: &str) -> Result<bool> {
        let pk_vals = extract_pk_values(table, record_id, &Map::new())?;
        let row_id = canonical_row_id(table, &pk_vals);
        let mut conn = self.try_write_conn()?;
        let mut tx = conn
            .transaction()
            .context("Failed to start retry sync conflict transaction")?;

        let stored: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT direction, change_json FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
                params![table.as_str(), &row_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        if let Some((direction, change_json)) = stored {
            if direction == "pull" {
                let raw_json = change_json.with_context(|| {
                    format!(
                        "Pull conflict {}:{} is missing change_json",
                        table.as_str(),
                        row_id
                    )
                })?;
                let change: SyncChange = serde_json::from_str(&raw_json).with_context(|| {
                    format!(
                        "Failed to deserialize change_json for pull conflict {}:{}",
                        table.as_str(),
                        row_id
                    )
                })?;
                if change.sync_seq <= 0 {
                    anyhow::bail!(
                        "Invalid pull conflict sync_seq ({}) for {}:{}",
                        change.sync_seq,
                        table.as_str(),
                        row_id
                    );
                }
                let change_pk = extract_pk_values(change.table, &change.id, &change.payload)?;
                let change_row_id = canonical_row_id(change.table, &change_pk);
                let existing = read_existing_row(&tx, change.table, &change_pk)?;

                if existing
                    .as_ref()
                    .is_some_and(|ex| ex.sync_seq >= change.sync_seq)
                {
                    delete_sync_conflict_conn(&tx, table, &row_id)?;
                    tx.commit()
                        .context("Failed to commit retry pull conflict transaction")?;
                    return Ok(true);
                }
                if existing.as_ref().is_some_and(|ex| {
                    ex.sync_seq == 0 && compare_lww(&change, ex) == LwwDecision::ExistingWins
                }) {
                    tx.commit()
                        .context("Failed to commit retry pull conflict transaction")?;
                    return Ok(false);
                }

                let cols = prepare_write_columns(
                    change.table,
                    &change_pk,
                    &change,
                    change.sync_seq,
                    true,
                    existing.as_ref(),
                );
                let existing_updated_at = existing
                    .as_ref()
                    .map(|e| e.updated_at.as_str())
                    .unwrap_or("");
                let mut conflicts = Vec::new();
                let outcome = run_row_write_with_savepoint(
                    &mut tx,
                    &change,
                    &change_row_id,
                    existing_updated_at,
                    &mut conflicts,
                    |sp| {
                        match existing.as_ref() {
                            None => insert_row(sp, change.table, &cols)?,
                            Some(_) => update_row(sp, change.table, &change_pk, &cols)?,
                        }
                        upsert_row_origin_conn(
                            sp,
                            change.table,
                            &change_row_id,
                            change.origin_device_id.as_deref(),
                        )?;
                        delete_sync_conflict_if_not_newer_pull_conn(
                            sp,
                            change.table,
                            &change_row_id,
                            change.sync_seq,
                        )?;
                        Ok(())
                    },
                )?;
                match outcome {
                    RowWriteOutcome::Applied => {
                        let mut affected = HashSet::new();
                        record_affected_candidate(&mut affected, &change, existing.as_ref());
                        for cid in &affected {
                            Self::sync_candidate_fts_conn(&tx, cid)?;
                        }
                        delete_sync_conflict_conn(&tx, table, &row_id)?;
                        tx.commit()
                            .context("Failed to commit retry pull conflict transaction")?;
                        return Ok(true);
                    }
                    RowWriteOutcome::Conflict(conflict) => {
                        upsert_pull_conflict_conn(&tx, &conflict, &change, &now_sync_timestamp())?;
                        tx.commit()
                            .context("Failed to commit retry pull conflict transaction")?;
                        return Ok(false);
                    }
                }
            }
        }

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
            params![table.as_str(), &row_id],
        )?;
        tx.commit()
            .context("Failed to commit retry sync conflict transaction")?;
        Ok(updated > 0 || deleted > 0)
    }

    /// Bounded replay of quarantined pull foreign-key conflicts (`direction = 'pull'`,
    /// `reason = 'foreign_key_constraint_conflict'`, `retry_count < MAX_PULL_FK_RETRIES`).
    ///
    /// Runs up to `MAX_REPLAY_PASSES` passes in topological order without modifying
    /// `SYNC_LAST_PULL_SEQ_KEY`. Increments `retry_count` at most once per failing row
    /// per call.
    pub fn replay_pull_conflicts(&self) -> Result<SyncApplyPullResult> {
        let mut conn = self.try_write_conn()?;
        let mut tx = conn
            .transaction()
            .context("Failed to start replay pull conflicts transaction")?;

        let existing_cursor = read_setting_i64_conn(&tx, SYNC_LAST_PULL_SEQ_KEY)?;
        let rows: Vec<(String, String, String, u32)> = {
            let mut stmt = tx.prepare(
                "SELECT table_name, record_id, change_json, retry_count
                 FROM sync_conflicts
                 WHERE direction = 'pull'
                   AND reason = 'foreign_key_constraint_conflict'
                   AND retry_count < ?1
                   AND change_json IS NOT NULL",
            )?;
            let collected = stmt
                .query_map(params![MAX_PULL_FK_RETRIES], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            collected
        };

        if rows.is_empty() {
            tx.commit()
                .context("Failed to commit empty replay pull conflicts transaction")?;
            return Ok(SyncApplyPullResult {
                applied: 0,
                skipped: 0,
                cursor_seq: existing_cursor,
                conflicts: Vec::new(),
            });
        }

        let mut pending: Vec<SyncChange> = Vec::with_capacity(rows.len());
        let mut skipped = 0_usize;
        for (table_name, record_id, change_json, _) in rows {
            match serde_json::from_str::<SyncChange>(&change_json) {
                Ok(change) if change.sync_seq > 0 => pending.push(change),
                _ => {
                    tracing::warn!(
                        %table_name,
                        %record_id,
                        "Quarantining invalid pull conflict payload during replay"
                    );
                    tx.execute(
                        "UPDATE sync_conflicts SET retry_count = ?1 WHERE table_name = ?2 AND record_id = ?3",
                        params![MAX_PULL_FK_RETRIES, &table_name, &record_id],
                    )?;
                    skipped += 1;
                }
            }
        }

        let mut applied = 0_usize;
        let mut affected_candidates: HashSet<String> = HashSet::new();
        let mut final_conflicts: Vec<SyncConflict> = Vec::new();
        let mut failed_rows: BTreeMap<(SyncTable, String), (SyncChange, SyncConflict)> =
            BTreeMap::new();

        for _pass in 0..MAX_REPLAY_PASSES {
            if pending.is_empty() {
                break;
            }
            let ordered: Vec<SyncChange> = sort_changes_topologically(&pending)
                .into_iter()
                .cloned()
                .collect();
            let mut next_pending: Vec<SyncChange> = Vec::new();
            let mut pass_progress = false;
            failed_rows.clear();

            for change in ordered {
                let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
                let row_id = canonical_row_id(change.table, &pk_vals);
                let existing = read_existing_row(&tx, change.table, &pk_vals)?;

                if existing
                    .as_ref()
                    .is_some_and(|ex| ex.sync_seq >= change.sync_seq)
                {
                    delete_sync_conflict_conn(&tx, change.table, &row_id)?;
                    skipped += 1;
                    pass_progress = true;
                    continue;
                }

                if existing.as_ref().is_some_and(|ex| {
                    ex.sync_seq == 0 && compare_lww(&change, ex) == LwwDecision::ExistingWins
                }) {
                    final_conflicts.push(SyncConflict {
                        table: change.table,
                        id: row_id,
                        incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                        existing_updated_at: existing
                            .as_ref()
                            .map(|e| e.updated_at.clone())
                            .unwrap_or_default(),
                        reason: "local_unsynced_edit_kept".to_string(),
                    });
                    skipped += 1;
                    continue;
                }

                let cols = prepare_write_columns(
                    change.table,
                    &pk_vals,
                    &change,
                    change.sync_seq,
                    true,
                    existing.as_ref(),
                );
                let existing_updated_at = existing
                    .as_ref()
                    .map(|e| e.updated_at.as_str())
                    .unwrap_or("");
                let mut row_conflicts = Vec::new();
                let outcome = run_row_write_with_savepoint(
                    &mut tx,
                    &change,
                    &row_id,
                    existing_updated_at,
                    &mut row_conflicts,
                    |sp| {
                        match existing.as_ref() {
                            None => insert_row(sp, change.table, &cols)?,
                            Some(_) => update_row(sp, change.table, &pk_vals, &cols)?,
                        }
                        upsert_row_origin_conn(
                            sp,
                            change.table,
                            &row_id,
                            change.origin_device_id.as_deref(),
                        )?;
                        delete_sync_conflict_if_not_newer_pull_conn(
                            sp,
                            change.table,
                            &row_id,
                            change.sync_seq,
                        )?;
                        Ok(())
                    },
                )?;
                match outcome {
                    RowWriteOutcome::Applied => {
                        record_affected_candidate(
                            &mut affected_candidates,
                            &change,
                            existing.as_ref(),
                        );
                        delete_sync_conflict_if_not_newer_pull_conn(
                            &tx,
                            change.table,
                            &row_id,
                            change.sync_seq,
                        )?;
                        applied += 1;
                        pass_progress = true;
                    }
                    RowWriteOutcome::Conflict(conflict) => {
                        let key = (change.table, row_id);
                        failed_rows.insert(key, (change.clone(), conflict));
                        next_pending.push(change);
                    }
                }
            }

            pending = next_pending;
            if !pass_progress {
                break;
            }
        }

        let now = now_sync_timestamp();
        for (_key, (change, conflict)) in failed_rows {
            upsert_pull_conflict_conn(&tx, &conflict, &change, &now)?;
            final_conflicts.push(conflict);
            skipped += 1;
        }

        for cid in &affected_candidates {
            Self::sync_candidate_fts_conn(&tx, cid)?;
        }

        tx.commit()
            .context("Failed to commit replay pull conflicts transaction")?;

        Ok(SyncApplyPullResult {
            applied,
            skipped,
            cursor_seq: existing_cursor,
            conflicts: final_conflicts,
        })
    }
}
