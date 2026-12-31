use std::collections::{BTreeMap, HashSet};

use anyhow::{Context, Result};
use rusqlite::{params, params_from_iter, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::models::{SyncApplyPullResult, SyncChange, SyncConflict, SyncPullResponse, SyncTable};

use super::super::Database;
use super::conflicts::{
    classify_constraint_conflict, delete_sync_conflict_conn,
    delete_sync_conflict_if_not_newer_pull_conn, upsert_pull_conflict_conn,
};
use super::lww::{
    compare_lww, lww_existing_won_reason, normalize_sync_timestamp, now_sync_timestamp, LwwDecision,
};
use super::{
    canonical_row_id, dedup_live_stages, extract_pk_values, insert_row, park_active_stages_for_job,
    pk_expr_for, prepare_write_columns, read_existing_row, read_server_seq_conn,
    read_setting_i64_conn, record_affected_candidate, row_to_sync_change,
    run_row_write_with_savepoint, set_setting_i64_conn, sort_changes_topologically, update_row,
    upsert_row_origin_conn, PlannedStageWrite, RowWriteOutcome, SqlParam, SqlValue,
    DEFAULT_PULL_LIMIT, MAX_PULL_LIMIT, SYNC_LAST_PULL_SEQ_KEY,
};

impl Database {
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

        let mut conn = self.try_read_conn()?;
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
        if next_seq < 0 {
            anyhow::bail!("Invalid next_seq ({next_seq}) on pull: sync_seq must be >= 0");
        }
        for change in changes {
            if change.sync_seq <= 0 {
                anyhow::bail!(
                    "Invalid sync_seq ({}) for {}:{}: sync_seq must be > 0 on pull",
                    change.sync_seq,
                    change.table.as_str(),
                    change.id
                );
            }
        }

        let mut conn = self.try_write_conn()?;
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

        let apply_single_pull = |tx: &mut Transaction<'_>,
                                 change: &SyncChange,
                                 pk_vals: &[String],
                                 row_id: &str,
                                 existing: Option<&SyncChange>,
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
                    upsert_row_origin_conn(
                        sp,
                        change.table,
                        row_id,
                        change.origin_device_id.as_deref(),
                    )?;
                    delete_sync_conflict_if_not_newer_pull_conn(
                        sp,
                        change.table,
                        row_id,
                        change.sync_seq,
                    )?;
                    Ok(())
                },
            )?;
            match outcome {
                RowWriteOutcome::Applied => {
                    record_affected_candidate(affected_candidates, change, existing);
                    *applied += 1;
                }
                RowWriteOutcome::Conflict(conflict) => {
                    // Persist durably outside the rolled-back savepoint (inside outer tx).
                    upsert_pull_conflict_conn(tx, &conflict, change, &now_sync_timestamp())?;
                    *skipped += 1;
                }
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
                let job_max_seq = job_changes.iter().map(|c| c.sync_seq).max().unwrap_or(0);
                let deduped = dedup_live_stages(job_changes, true, skipped, conflicts);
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
                            clear_conflict: true,
                        }),
                        Some(ex) if ex.sync_seq == -1 => winners.push(PlannedStageWrite {
                            change,
                            pk_vals,
                            row_id,
                            existing,
                            clear_conflict: true,
                        }),
                        Some(ex) if ex.sync_seq == 0 => match compare_lww(change, ex) {
                            LwwDecision::IncomingWins | LwwDecision::Identical => {
                                winners.push(PlannedStageWrite {
                                    change,
                                    pk_vals,
                                    row_id,
                                    existing,
                                    clear_conflict: true,
                                });
                            }
                            LwwDecision::ExistingWins => {
                                conflicts.push(SyncConflict {
                                    table: change.table,
                                    id: row_id,
                                    incoming_updated_at: normalize_sync_timestamp(
                                        &change.updated_at,
                                    ),
                                    existing_updated_at: ex.updated_at.clone(),
                                    reason: "local_unsynced_edit_kept".to_string(),
                                });
                                *skipped += 1;
                                if change.sync_seq > *new_cursor {
                                    *new_cursor = change.sync_seq;
                                }
                            }
                        },
                        Some(ex) => {
                            if change.sync_seq < ex.sync_seq {
                                *skipped += 1;
                                if change.sync_seq > *new_cursor {
                                    *new_cursor = change.sync_seq;
                                }
                            } else if change.sync_seq == ex.sync_seq {
                                match compare_lww(change, ex) {
                                    LwwDecision::IncomingWins => {
                                        winners.push(PlannedStageWrite {
                                            change,
                                            pk_vals,
                                            row_id,
                                            existing,
                                            clear_conflict: true,
                                        });
                                    }
                                    LwwDecision::Identical => {
                                        delete_sync_conflict_conn(tx, change.table, &row_id)?;
                                        *skipped += 1;
                                        if change.sync_seq > *new_cursor {
                                            *new_cursor = change.sync_seq;
                                        }
                                    }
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
                                        if change.sync_seq > *new_cursor {
                                            *new_cursor = change.sync_seq;
                                        }
                                    }
                                }
                            } else {
                                winners.push(PlannedStageWrite {
                                    change,
                                    pk_vals,
                                    row_id,
                                    existing,
                                    clear_conflict: true,
                                });
                            }
                        }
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
                                &w.row_id,
                                w.change.origin_device_id.as_deref(),
                            )?;
                            if w.clear_conflict {
                                delete_sync_conflict_if_not_newer_pull_conn(
                                    &row_sp,
                                    w.change.table,
                                    &w.row_id,
                                    w.change.sync_seq,
                                )?;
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
                        for w in &remaining {
                            if w.change.sync_seq > *new_cursor {
                                *new_cursor = w.change.sync_seq;
                            }
                        }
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
                        &w.row_id,
                        w.existing.as_ref(),
                        applied,
                        skipped,
                        conflicts,
                        affected_candidates,
                    )?;
                    if w.change.sync_seq > *new_cursor {
                        *new_cursor = w.change.sync_seq;
                    }
                }

                // Deduped losers are now superseded by processed winners for this job.
                if job_max_seq > *new_cursor {
                    *new_cursor = job_max_seq;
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
            let row_id = canonical_row_id(change.table, &pk_vals);
            let existing = read_existing_row(&tx, change.table, &pk_vals)?;

            match existing.as_ref() {
                None => {
                    apply_single_pull(
                        &mut tx,
                        change,
                        &pk_vals,
                        &row_id,
                        None,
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
                        &row_id,
                        Some(ex),
                        &mut applied,
                        &mut skipped,
                        &mut conflicts,
                        &mut affected_candidates,
                    )?;
                }
                Some(ex) if ex.sync_seq == 0 => {
                    // Local row has unpushed changes; resolve via LWW so newer local edits survive.
                    match compare_lww(change, ex) {
                        LwwDecision::IncomingWins | LwwDecision::Identical => {
                            // Server row wins or echoes back our edit: record server sync_seq
                            // and clear any stale conflict record.
                            apply_single_pull(
                                &mut tx,
                                change,
                                &pk_vals,
                                &row_id,
                                Some(ex),
                                &mut applied,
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
                        match compare_lww(change, ex) {
                            LwwDecision::IncomingWins => {
                                apply_single_pull(
                                    &mut tx,
                                    change,
                                    &pk_vals,
                                    &row_id,
                                    Some(ex),
                                    &mut applied,
                                    &mut skipped,
                                    &mut conflicts,
                                    &mut affected_candidates,
                                )?;
                            }
                            LwwDecision::Identical => {
                                delete_sync_conflict_conn(&tx, change.table, &row_id)?;
                                skipped += 1;
                            }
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
                                skipped += 1;
                            }
                        }
                    } else {
                        apply_single_pull(
                            &mut tx,
                            change,
                            &pk_vals,
                            &row_id,
                            Some(ex),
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
