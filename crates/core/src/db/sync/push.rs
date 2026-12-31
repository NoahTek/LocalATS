use std::collections::{BTreeMap, HashSet};

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{params, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::models::sync::{DirtyChangeCursor, MAX_PUSH_CHANGES};
use crate::models::{SyncChange, SyncConflict, SyncPushRequest, SyncPushResult, SyncTable};

use super::super::Database;
use super::conflicts::classify_constraint_conflict;
use super::lww::{
    compare_lww, is_beyond_future_clock_skew, lww_existing_won_reason, normalize_sync_timestamp,
    parse_sync_timestamp, LwwDecision,
};
use super::{
    canonical_row_id, dedup_live_stages, delete_row_origin_conn, dirty_tables_union_sql,
    effective_push_origin, extract_pk_values, insert_row, park_active_stages_for_job, pk_expr_for,
    prepare_write_columns, read_existing_row, read_server_seq_conn, record_affected_candidate,
    row_to_sync_change, run_row_write_with_savepoint, set_setting_i64_conn,
    sort_changes_topologically, update_row, upsert_row_origin_conn, PlannedStageWrite,
    RowWriteOutcome, SYNC_SERVER_SEQ_KEY,
};

impl Database {
    /// Collect dirty local rows (`sync_seq = 0`) in topological FK order for push sync
    /// from a single atomic WAL snapshot.
    pub fn collect_dirty_changes(&self, limit: Option<usize>) -> Result<Vec<SyncChange>> {
        let mut conn = self.try_read_conn()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .context("Failed to start collect dirty changes snapshot transaction")?;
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
            let mut stmt = tx.prepare(&sql)?;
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

        tx.commit()
            .context("Failed to end collect dirty changes snapshot transaction")?;
        Ok(changes)
    }

    /// Collect one keyset-paginated slice of dirty local rows (`sync_seq = 0`) in
    /// topological FK order from an atomic WAL snapshot.
    ///
    /// Uses `(table_index, rowid)` rather than `LIMIT`/`OFFSET` because pushed rows
    /// remain `sync_seq = 0` until echoed back by the server during pull sync.
    pub fn collect_dirty_changes_page(
        &self,
        cursor: Option<&DirtyChangeCursor>,
        limit: usize,
    ) -> Result<(Vec<SyncChange>, Option<DirtyChangeCursor>)> {
        if limit == 0 {
            return Ok((Vec::new(), None));
        }

        let start_table_index = cursor.map(|c| c.table_index).unwrap_or(0);
        if start_table_index >= SyncTable::ALL.len() {
            return Ok((Vec::new(), None));
        }

        let mut conn = self.try_read_conn()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .context("Failed to start collect dirty changes page snapshot transaction")?;

        let mut changes = Vec::new();
        let mut next_cursor: Option<DirtyChangeCursor> = None;

        for (table_index, &table) in SyncTable::ALL.iter().enumerate().skip(start_table_index) {
            let after_rowid = if table_index == start_table_index {
                cursor.and_then(|c| c.last_rowid)
            } else {
                None
            };
            let remaining = limit - changes.len();
            let fetch_limit = remaining.saturating_add(1) as i64;
            let cols = table.columns();
            let rowid_col_idx = cols.len();
            let cols_sql = cols.join(", ");

            let rows: Vec<(i64, Option<SyncChange>)> = match after_rowid {
                Some(rowid) => {
                    let sql = format!(
                        "SELECT {cols_sql}, rowid FROM {} WHERE sync_seq = 0 AND rowid > ?1 ORDER BY rowid ASC LIMIT ?2",
                        table.as_str()
                    );
                    let mut stmt = tx.prepare(&sql)?;
                    let mapped = stmt
                        .query_map(params![rowid, fetch_limit], |row| {
                            let rowid: i64 = row.get(rowid_col_idx)?;
                            let change = row_to_sync_change(table, row)?;
                            Ok((rowid, change))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    mapped
                }
                None => {
                    let sql = format!(
                        "SELECT {cols_sql}, rowid FROM {} WHERE sync_seq = 0 ORDER BY rowid ASC LIMIT ?1",
                        table.as_str()
                    );
                    let mut stmt = tx.prepare(&sql)?;
                    let mapped = stmt
                        .query_map(params![fetch_limit], |row| {
                            let rowid: i64 = row.get(rowid_col_idx)?;
                            let change = row_to_sync_change(table, row)?;
                            Ok((rowid, change))
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()?;
                    mapped
                }
            };

            let has_more_in_table = rows.len() > remaining;
            if remaining == 0 {
                if has_more_in_table {
                    next_cursor = Some(DirtyChangeCursor {
                        table_index,
                        last_rowid: after_rowid,
                    });
                    break;
                }
                continue;
            }

            let mut last_consumed_rowid = after_rowid;
            for (rowid, change) in rows.into_iter().take(remaining) {
                last_consumed_rowid = Some(rowid);
                if let Some(change) = change {
                    changes.push(change);
                }
            }

            if has_more_in_table {
                next_cursor = Some(DirtyChangeCursor {
                    table_index,
                    last_rowid: last_consumed_rowid,
                });
                break;
            }
        }

        tx.commit()
            .context("Failed to end collect dirty changes page snapshot transaction")?;
        Ok((changes, next_cursor))
    }

    /// Promote any local unsequenced rows (`sync_seq = 0`) on the server to strictly
    /// monotonic `sync_seq` values so normal REST mutations appear in subsequent
    /// `pull_sync_changes` responses without touching every route handler.
    ///
    /// Uses a single-query read-only fast path when no rows have `sync_seq = 0`,
    /// and clears stale `sync_row_origins` entries on promoted rows so local server
    /// REST edits are not misattributed to a previous client device.
    /// Must only be called on the server database (never on a desktop client DB,
    /// where `sync_seq = 0` marks pending local edits waiting to be pushed).
    pub fn promote_unsequenced_changes(&self) -> Result<usize> {
        let union_sql = dirty_tables_union_sql();
        {
            let conn = self.try_read_conn()?;
            let mut stmt = conn.prepare(union_sql)?;
            let has_pending = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .next()
                .is_some();
            if !has_pending {
                return Ok(0);
            }
        }

        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let dirty_tables: HashSet<String> = {
            let mut stmt = tx.prepare(union_sql)?;
            let mapped = stmt.query_map([], |r| r.get::<_, String>(0))?;
            mapped.collect::<rusqlite::Result<HashSet<_>>>()?
        };
        if dirty_tables.is_empty() {
            return Ok(0);
        }

        let mut current_seq = read_server_seq_conn(&tx)?;
        let mut promoted = 0_usize;

        for &table in SyncTable::ALL {
            if !dirty_tables.contains(table.as_str()) {
                continue;
            }
            let pk_expr = pk_expr_for(table);
            let select_sql = format!(
                "SELECT t.rowid, {pk_expr} FROM {} t WHERE t.sync_seq = 0 ORDER BY t.updated_at ASC, t.rowid ASC",
                table.as_str()
            );
            let mut stmt = tx.prepare(&select_sql)?;
            let rows: Vec<(i64, String)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);

            if rows.is_empty() {
                continue;
            }

            let update_sql = format!(
                "UPDATE {} SET sync_seq = ?1 WHERE rowid = ?2",
                table.as_str()
            );
            let mut update_stmt = tx.prepare(&update_sql)?;
            for (rowid, raw_row_id) in rows {
                current_seq += 1;
                update_stmt.execute(params![current_seq, rowid])?;
                let row_id = if table == SyncTable::SkillAliases {
                    raw_row_id.trim().to_lowercase()
                } else {
                    raw_row_id
                };
                delete_row_origin_conn(&tx, table, &row_id)?;
                promoted += 1;
            }
        }

        if promoted > 0 {
            set_setting_i64_conn(&tx, SYNC_SERVER_SEQ_KEY, current_seq)?;
        }
        tx.commit()?;
        Ok(promoted)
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
        for change in &request.changes {
            if change.sync_seq < 0 {
                anyhow::bail!(
                    "Invalid sync_seq ({}) for {}:{}: sync_seq must be >= 0 on push",
                    change.sync_seq,
                    change.table.as_str(),
                    change.id
                );
            }
        }

        let mut conn = self.try_write_conn()?;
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
                                 row_id: &str,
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
            let outcome = run_row_write_with_savepoint(
                tx,
                change,
                row_id,
                existing_updated_at,
                conflicts,
                |sp| {
                    match existing {
                        None => insert_row(sp, change.table, &cols)?,
                        Some(_) => update_row(sp, change.table, pk_vals, &cols)?,
                    }
                    if origin.is_some() {
                        upsert_row_origin_conn(sp, change.table, row_id, origin)?;
                    } else if existing.is_some() {
                        delete_row_origin_conn(sp, change.table, row_id)?;
                    }
                    Ok(())
                },
            )?;
            if matches!(outcome, RowWriteOutcome::Applied) {
                *current_seq = next_seq;
                if existing.is_none()
                    || existing
                        .map(|ex| compare_lww(change, ex) == LwwDecision::IncomingWins)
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
                let deduped = dedup_live_stages(job_changes, false, skipped, conflicts);
                let mut winners: Vec<PlannedStageWrite<'_>> = Vec::new();
                for change in deduped {
                    let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
                    let row_id = canonical_row_id(change.table, &pk_vals);
                    let existing = read_existing_row(tx, change.table, &pk_vals)?;
                    match existing.as_ref() {
                        None => winners.push(PlannedStageWrite {
                            change,
                            pk_vals,
                            row_id,
                            existing: None,
                            clear_conflict: false,
                        }),
                        Some(ex) => match compare_lww(change, ex) {
                            LwwDecision::IncomingWins => winners.push(PlannedStageWrite {
                                change,
                                pk_vals,
                                row_id,
                                existing,
                                clear_conflict: false,
                            }),
                            LwwDecision::ExistingWins => {
                                conflicts.push(SyncConflict {
                                    table: change.table,
                                    id: row_id,
                                    incoming_updated_at: normalize_sync_timestamp(
                                        &change.updated_at,
                                    ),
                                    existing_updated_at: ex.updated_at.clone(),
                                    reason: lww_existing_won_reason(change, ex).to_string(),
                                });
                                *skipped += 1;
                            }
                            LwwDecision::Identical => {
                                if ex.sync_seq == 0 {
                                    winners.push(PlannedStageWrite {
                                        change,
                                        pk_vals,
                                        row_id,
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
                            if origin.is_some() {
                                upsert_row_origin_conn(&row_sp, w.change.table, &w.row_id, origin)
                            } else if w.existing.is_some() {
                                delete_row_origin_conn(&row_sp, w.change.table, &w.row_id)
                            } else {
                                Ok(())
                            }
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
                        &w.row_id,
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

            let pk_vals = extract_pk_values(change.table, &change.id, &change.payload)?;
            let row_id = canonical_row_id(change.table, &pk_vals);

            // Push ingress clock-skew guard (never applied inside compare_lww or on pull).
            if parse_sync_timestamp(&change.updated_at)
                .is_some_and(|inc_dt| is_beyond_future_clock_skew(inc_dt, lww_now))
            {
                let existing = read_existing_row(&tx, change.table, &pk_vals)?;
                conflicts.push(SyncConflict {
                    table: change.table,
                    id: row_id,
                    incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                    existing_updated_at: existing.map(|e| e.updated_at).unwrap_or_default(),
                    reason: "lww_future_clock_skew".to_string(),
                });
                skipped += 1;
                continue;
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

            let existing = read_existing_row(&tx, change.table, &pk_vals)?;

            match existing.as_ref() {
                None => {
                    apply_single_push(
                        &mut tx,
                        change,
                        &pk_vals,
                        &row_id,
                        None,
                        &mut current_seq,
                        &mut accepted,
                        &mut skipped,
                        &mut conflicts,
                        &mut affected_candidates,
                    )?;
                }
                Some(ex) => match compare_lww(change, ex) {
                    LwwDecision::IncomingWins => {
                        apply_single_push(
                            &mut tx,
                            change,
                            &pk_vals,
                            &row_id,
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
                            id: row_id,
                            incoming_updated_at: normalize_sync_timestamp(&change.updated_at),
                            existing_updated_at: ex.updated_at.clone(),
                            reason: lww_existing_won_reason(change, ex).to_string(),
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
                                &row_id,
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
}
