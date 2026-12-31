use std::collections::HashSet;

use anyhow::{bail, Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use serde_json::Map;

use crate::models::sync::SyncConflictResolution;
use crate::models::SyncTable;

use super::super::Database;
use super::conflicts::delete_sync_conflict_conn;
use super::lww::now_sync_timestamp;
use super::{build_pk_where, canonical_row_id, extract_pk_values, SqlParam, SqlValue};

fn find_merge_target(
    conn: &Connection,
    table: SyncTable,
    src_id: &str,
    explicit_target: Option<&str>,
) -> Result<String> {
    if let Some(raw_target) = explicit_target.map(str::trim).filter(|s| !s.is_empty()) {
        if raw_target == src_id {
            bail!("Merge target id cannot be the same as the duplicate record id");
        }
        let exists: Option<String> = conn
            .query_row(
                &format!(
                    "SELECT id FROM {} WHERE id = ?1 AND deleted_at IS NULL",
                    table.as_str()
                ),
                params![raw_target],
                |r| r.get(0),
            )
            .optional()?;
        return exists.with_context(|| {
            format!(
                "Merge target {}:{} does not exist or is deleted",
                table.as_str(),
                raw_target
            )
        });
    }

    let target: Option<String> = match table {
        SyncTable::Tags => {
            let name: String = conn
                .query_row(
                    "SELECT name FROM tags WHERE id = ?1 AND deleted_at IS NULL",
                    params![src_id],
                    |r| r.get(0),
                )
                .with_context(|| format!("Tag {} not found", src_id))?;
            conn.query_row(
                "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE AND id != ?2 AND deleted_at IS NULL LIMIT 1",
                params![name, src_id],
                |r| r.get(0),
            )
            .optional()?
        }
        SyncTable::CandidateSources => {
            let key: String = conn
                .query_row(
                    "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
                    params![src_id],
                    |r| r.get(0),
                )
                .with_context(|| format!("Candidate source {} not found", src_id))?;
            conn.query_row(
                "SELECT id FROM candidate_sources WHERE key = ?1 AND id != ?2 AND deleted_at IS NULL LIMIT 1",
                params![key, src_id],
                |r| r.get(0),
            )
            .optional()?
        }
        SyncTable::CandidateProfiles => {
            let email: Option<String> = conn
                .query_row(
                    "SELECT email FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                    params![src_id],
                    |r| r.get(0),
                )
                .with_context(|| format!("Candidate profile {} not found", src_id))?;
            let email = email
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .with_context(|| {
                    format!(
                        "Candidate profile {} has no email; pass target_id explicitly to merge",
                        src_id
                    )
                })?;
            conn.query_row(
                "SELECT id FROM candidate_profiles WHERE lower(email) = lower(?1) AND email IS NOT NULL AND id != ?2 AND deleted_at IS NULL LIMIT 1",
                params![email, src_id],
                |r| r.get(0),
            )
            .optional()?
        }
        SyncTable::JobApplications => {
            let (job_id, candidate_id): (String, String) = conn
                .query_row(
                    "SELECT job_id, candidate_profile_id FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
                    params![src_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .with_context(|| format!("Job application {} not found", src_id))?;
            conn.query_row(
                "SELECT id FROM job_applications WHERE job_id = ?1 AND candidate_profile_id = ?2 AND id != ?3 AND deleted_at IS NULL LIMIT 1",
                params![job_id, candidate_id, src_id],
                |r| r.get(0),
            )
            .optional()?
        }
        _ => bail!(
            "Merge resolution is not supported for table '{}'",
            table.as_str()
        ),
    };

    target.with_context(|| {
        format!(
            "No existing live {} row matching the natural key of {} found locally; sync first or specify target_id",
            table.as_str(),
            src_id
        )
    })
}

fn merge_tag_conn(conn: &Connection, src_id: &str, dst_id: &str, now: &str) -> Result<()> {
    let candidate_ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1 AND deleted_at IS NULL",
        )?;
        let rows = stmt.query_map(params![src_id], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    // Clear conflicts on source tag links before tombstoning them.
    conn.execute(
        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE tag_id = ?2 AND deleted_at IS NULL)",
        params![SyncTable::CandidateTags.as_str(), src_id],
    )?;

    for cid in &candidate_ids {
        conn.execute(
            "INSERT INTO candidate_tags (candidate_profile_id, tag_id, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, ?3, NULL, 0)
             ON CONFLICT(candidate_profile_id, tag_id) DO UPDATE SET
                 deleted_at = NULL,
                 updated_at = excluded.updated_at,
                 sync_seq = 0",
            params![cid, dst_id, now],
        )?;
        delete_sync_conflict_conn(conn, SyncTable::CandidateTags, &format!("{cid}:{dst_id}"))?;
    }

    conn.execute(
        "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE tag_id = ?2 AND deleted_at IS NULL",
        params![now, src_id],
    )?;
    conn.execute(
        "UPDATE tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
        params![now, src_id],
    )?;
    delete_sync_conflict_conn(conn, SyncTable::Tags, src_id)?;
    Database::rebuild_candidate_tags_csv_batch_conn(conn, &candidate_ids, now)?;
    Ok(())
}

fn merge_source_conn(conn: &Connection, src_id: &str, dst_id: &str, now: &str) -> Result<()> {
    let src_key: String = conn
        .query_row(
            "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
            params![src_id],
            |r| r.get(0),
        )
        .with_context(|| format!("Candidate source {} not found", src_id))?;
    if src_key == "direct" {
        bail!("The default 'Direct' source cannot be merged away or discarded");
    }
    let dst_key: String = conn
        .query_row(
            "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
            params![dst_id],
            |r| r.get(0),
        )
        .with_context(|| format!("Target candidate source {} not found", dst_id))?;

    conn.execute(
        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_profiles WHERE (source_id = ?2 OR source = ?3) AND deleted_at IS NULL)",
        params![SyncTable::CandidateProfiles.as_str(), src_id, &src_key],
    )?;
    conn.execute(
        "UPDATE candidate_profiles
         SET source_id = ?1, source = ?2, updated_at = ?3, sync_seq = 0
         WHERE (source_id = ?4 OR source = ?5) AND deleted_at IS NULL",
        params![dst_id, &dst_key, now, src_id, &src_key],
    )?;
    conn.execute(
        "UPDATE candidate_sources SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
        params![now, src_id],
    )?;
    delete_sync_conflict_conn(conn, SyncTable::CandidateSources, src_id)?;
    Ok(())
}

fn merge_job_application_conn(
    conn: &Connection,
    src_id: &str,
    dst_id: &str,
    now: &str,
) -> Result<()> {
    let src_job_id: String = conn
        .query_row(
            "SELECT job_id FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
            params![src_id],
            |r| r.get(0),
        )
        .with_context(|| format!("Job application {} not found", src_id))?;
    let dst_job_id: String = conn
        .query_row(
            "SELECT job_id FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
            params![dst_id],
            |r| r.get(0),
        )
        .with_context(|| format!("Target job application {} not found", dst_id))?;
    if src_job_id != dst_job_id {
        bail!(
            "Cannot merge job applications belonging to different jobs ({} vs {})",
            src_job_id,
            dst_job_id
        );
    }

    conn.execute(
        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_notes WHERE job_application_id = ?2 AND deleted_at IS NULL)",
        params![SyncTable::CandidateNotes.as_str(), src_id],
    )?;
    conn.execute(
        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM calendar_events WHERE job_application_id = ?2 AND deleted_at IS NULL)",
        params![SyncTable::CalendarEvents.as_str(), src_id],
    )?;
    conn.execute(
        "UPDATE candidate_notes SET job_application_id = ?1, updated_at = ?2, sync_seq = 0 WHERE job_application_id = ?3 AND deleted_at IS NULL",
        params![dst_id, now, src_id],
    )?;
    conn.execute(
        "UPDATE calendar_events SET job_application_id = ?1, updated_at = ?2, sync_seq = 0 WHERE job_application_id = ?3 AND deleted_at IS NULL",
        params![dst_id, now, src_id],
    )?;
    conn.execute(
        "UPDATE job_applications SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
        params![now, src_id],
    )?;
    delete_sync_conflict_conn(conn, SyncTable::JobApplications, src_id)?;
    Ok(())
}

fn merge_candidate_profile_conn(
    conn: &Connection,
    src_id: &str,
    dst_id: &str,
    now: &str,
) -> Result<()> {
    // Clear conflicts for children being rewritten/tombstoned.
    for (tbl, query) in [
        (
            SyncTable::CandidateResumes,
            "SELECT id FROM candidate_resumes WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
        ),
        (
            SyncTable::CandidateNotes,
            "SELECT id FROM candidate_notes WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
        ),
        (
            SyncTable::CalendarEvents,
            "SELECT id FROM calendar_events WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
        ),
        (
            SyncTable::CandidateTags,
            "SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
        ),
        (
            SyncTable::JobApplications,
            "SELECT id FROM job_applications WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
        ),
    ] {
        conn.execute(
            &format!("DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN ({query})"),
            params![tbl.as_str(), src_id],
        )?;
    }

    conn.execute(
        "UPDATE candidate_resumes SET candidate_profile_id = ?1, updated_at = ?2, sync_seq = 0 WHERE candidate_profile_id = ?3 AND deleted_at IS NULL",
        params![dst_id, now, src_id],
    )?;
    conn.execute(
        "UPDATE candidate_notes SET candidate_profile_id = ?1, updated_at = ?2, sync_seq = 0 WHERE candidate_profile_id = ?3 AND deleted_at IS NULL",
        params![dst_id, now, src_id],
    )?;
    conn.execute(
        "UPDATE calendar_events SET candidate_profile_id = ?1, updated_at = ?2, sync_seq = 0 WHERE candidate_profile_id = ?3 AND deleted_at IS NULL",
        params![dst_id, now, src_id],
    )?;

    // Merge tags without hitting composite PK collisions.
    let tag_ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT tag_id FROM candidate_tags WHERE candidate_profile_id = ?1 AND deleted_at IS NULL",
        )?;
        let rows = stmt.query_map(params![src_id], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for tag_id in &tag_ids {
        conn.execute(
            "INSERT INTO candidate_tags (candidate_profile_id, tag_id, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, ?3, NULL, 0)
             ON CONFLICT(candidate_profile_id, tag_id) DO UPDATE SET
                 deleted_at = NULL,
                 updated_at = excluded.updated_at,
                 sync_seq = 0",
            params![dst_id, tag_id, now],
        )?;
        delete_sync_conflict_conn(
            conn,
            SyncTable::CandidateTags,
            &format!("{dst_id}:{tag_id}"),
        )?;
    }
    conn.execute(
        "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
        params![now, src_id],
    )?;

    // Merge job applications without violating (job_id, candidate_profile_id) uniqueness.
    let src_apps: Vec<(String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, job_id FROM job_applications WHERE candidate_profile_id = ?1 AND deleted_at IS NULL",
        )?;
        let rows = stmt.query_map(params![src_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (src_app_id, job_id) in src_apps {
        let dst_app_id: Option<String> = conn
            .query_row(
                "SELECT id FROM job_applications WHERE job_id = ?1 AND candidate_profile_id = ?2 AND deleted_at IS NULL LIMIT 1",
                params![&job_id, dst_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(dst_app_id) = dst_app_id {
            merge_job_application_conn(conn, &src_app_id, &dst_app_id, now)?;
        } else {
            conn.execute(
                "UPDATE job_applications SET candidate_profile_id = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                params![dst_id, now, &src_app_id],
            )?;
        }
    }

    conn.execute(
        "UPDATE candidate_profiles SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
        params![now, src_id],
    )?;
    delete_sync_conflict_conn(conn, SyncTable::CandidateProfiles, src_id)?;

    let mut affected = HashSet::new();
    affected.insert(src_id.to_string());
    affected.insert(dst_id.to_string());
    if !tag_ids.is_empty() {
        Database::rebuild_candidate_tags_csv_batch_conn(conn, &[dst_id.to_string()], now)?;
    }
    for cid in &affected {
        Database::sync_candidate_fts_conn(conn, cid)?;
    }
    Ok(())
}

fn discard_local_row_conn(
    conn: &Connection,
    table: SyncTable,
    pk_vals: &[String],
    row_id: &str,
    now: &str,
) -> Result<bool> {
    let updated = match table {
        SyncTable::CandidateSources => {
            let key: Option<String> = conn
                .query_row(
                    "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
                    params![row_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(key) = key else {
                return Ok(false);
            };
            if key == "direct" {
                bail!("The default 'Direct' source cannot be discarded");
            }
            let direct_id: Option<String> = conn
                .query_row(
                    "SELECT id FROM candidate_sources WHERE key = 'direct' AND deleted_at IS NULL",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            conn.execute(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_profiles WHERE (source_id = ?2 OR source = ?3) AND deleted_at IS NULL)",
                params![SyncTable::CandidateProfiles.as_str(), row_id, &key],
            )?;
            conn.execute(
                "UPDATE candidate_profiles SET source_id = ?1, source = 'direct', updated_at = ?2, sync_seq = 0 WHERE (source_id = ?3 OR source = ?4) AND deleted_at IS NULL",
                params![direct_id, now, row_id, &key],
            )?;
            conn.execute(
                "UPDATE candidate_sources SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
                params![now, row_id],
            )?
        }
        SyncTable::Tags => {
            let candidate_ids: Vec<String> = {
                let mut stmt = conn.prepare(
                    "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1 AND deleted_at IS NULL",
                )?;
                let rows = stmt.query_map(params![row_id], |r| r.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            let affected = conn.execute(
                "UPDATE tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
                params![now, row_id],
            )?;
            conn.execute(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE tag_id = ?2 AND deleted_at IS NULL)",
                params![SyncTable::CandidateTags.as_str(), row_id],
            )?;
            conn.execute(
                "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE tag_id = ?2 AND deleted_at IS NULL",
                params![now, row_id],
            )?;
            Database::rebuild_candidate_tags_csv_batch_conn(conn, &candidate_ids, now)?;
            affected
        }
        SyncTable::CandidateProfiles => {
            let affected = conn.execute(
                "UPDATE candidate_profiles SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
                params![now, row_id],
            )?;
            if affected > 0 {
                for (tbl, query) in [
                    (
                        SyncTable::CandidateResumes,
                        "SELECT id FROM candidate_resumes WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    ),
                    (
                        SyncTable::CandidateNotes,
                        "SELECT id FROM candidate_notes WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    ),
                    (
                        SyncTable::CandidateTags,
                        "SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    ),
                    (
                        SyncTable::JobApplications,
                        "SELECT id FROM job_applications WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    ),
                    (
                        SyncTable::EventNotes,
                        "SELECT id FROM event_notes WHERE calendar_event_id IN (SELECT id FROM calendar_events WHERE candidate_profile_id = ?2) AND deleted_at IS NULL",
                    ),
                    (
                        SyncTable::CalendarEvents,
                        "SELECT id FROM calendar_events WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    ),
                ] {
                    conn.execute(
                        &format!("DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN ({query})"),
                        params![tbl.as_str(), row_id],
                    )?;
                }
                conn.execute(
                    "UPDATE candidate_resumes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    params![now, row_id],
                )?;
                conn.execute(
                    "UPDATE candidate_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    params![now, row_id],
                )?;
                conn.execute(
                    "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    params![now, row_id],
                )?;
                conn.execute(
                    "UPDATE job_applications SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    params![now, row_id],
                )?;
                conn.execute(
                    "UPDATE event_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE calendar_event_id IN (SELECT id FROM calendar_events WHERE candidate_profile_id = ?2) AND deleted_at IS NULL",
                    params![now, row_id],
                )?;
                conn.execute(
                    "UPDATE calendar_events SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
                    params![now, row_id],
                )?;
                Database::sync_candidate_fts_conn(conn, row_id)?;
            }
            affected
        }
        _ => {
            let pk_where = build_pk_where(table.pk_columns(), 2);
            let sql = format!(
                "UPDATE {} SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE {pk_where} AND deleted_at IS NULL",
                table.as_str()
            );
            let mut sql_params = Vec::with_capacity(pk_vals.len() + 1);
            sql_params.push(SqlParam(SqlValue::Text(now.to_string())));
            for v in pk_vals {
                sql_params.push(SqlParam(SqlValue::Text(v.clone())));
            }
            conn.execute(&sql, params_from_iter(sql_params.iter()))?
        }
    };
    Ok(updated > 0)
}

impl Database {
    /// Resolve a quarantined sync conflict transactionally using the user's chosen strategy.
    ///
    /// - `MergeIntoExisting`: repoints child FKs from `record_id` to `target_id`
    ///   (or the matching live row by natural key when `target_id` is `None`),
    ///   tombstones `record_id`, rebuilds denormalized tags/FTS, and clears the conflict.
    /// - `KeepBothClearEmail`: clears `email` on a duplicate `candidate_profiles` row
    ///   and re-queues it (`sync_seq = 0`) so both candidates can coexist.
    /// - `DiscardLocal`: drops a queued pull conflict without modifying local data, or
    ///   soft-deletes a quarantined local push row and clears its conflict entry.
    pub fn resolve_sync_conflict(
        &self,
        table: SyncTable,
        record_id: &str,
        resolution: SyncConflictResolution,
        target_id: Option<&str>,
    ) -> Result<bool> {
        let pk_vals = extract_pk_values(table, record_id, &Map::new())?;
        let row_id = canonical_row_id(table, &pk_vals);
        let now = now_sync_timestamp();

        let mut conn = self.try_write_conn()?;
        let tx = conn
            .transaction()
            .context("Failed to start resolve sync conflict transaction")?;

        let stored_direction: Option<String> = tx
            .query_row(
                "SELECT direction FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
                params![table.as_str(), &row_id],
                |r| r.get(0),
            )
            .optional()?;

        let changed = match resolution {
            SyncConflictResolution::DiscardLocal => {
                if stored_direction.as_deref() == Some("pull") {
                    delete_sync_conflict_conn(&tx, table, &row_id)?;
                    true
                } else {
                    let deleted_row = discard_local_row_conn(&tx, table, &pk_vals, &row_id, &now)?;
                    let removed_conflict = tx.execute(
                        "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id = ?2",
                        params![table.as_str(), &row_id],
                    )?;
                    deleted_row || removed_conflict > 0
                }
            }
            SyncConflictResolution::KeepBothClearEmail => {
                if table != SyncTable::CandidateProfiles {
                    bail!(
                        "keep_both_clear_email is only supported for candidate_profiles (got '{}')",
                        table.as_str()
                    );
                }
                let updated = tx.execute(
                    "UPDATE candidate_profiles SET email = NULL, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
                    params![&now, &row_id],
                )?;
                if updated == 0 {
                    bail!("Candidate profile {} not found or already deleted", row_id);
                }
                delete_sync_conflict_conn(&tx, table, &row_id)?;
                Self::sync_candidate_fts_conn(&tx, &row_id)?;
                true
            }
            SyncConflictResolution::MergeIntoExisting => {
                if stored_direction.as_deref() == Some("pull") {
                    bail!(
                        "merge_into_existing applies to local duplicate push conflicts; use discard_local or retry for pull conflict {}:{}",
                        table.as_str(),
                        row_id
                    );
                }
                let dst_id = find_merge_target(&tx, table, &row_id, target_id)?;
                match table {
                    SyncTable::Tags => merge_tag_conn(&tx, &row_id, &dst_id, &now)?,
                    SyncTable::CandidateSources => merge_source_conn(&tx, &row_id, &dst_id, &now)?,
                    SyncTable::CandidateProfiles => {
                        merge_candidate_profile_conn(&tx, &row_id, &dst_id, &now)?
                    }
                    SyncTable::JobApplications => {
                        merge_job_application_conn(&tx, &row_id, &dst_id, &now)?
                    }
                    _ => bail!(
                        "merge_into_existing is not supported for table '{}'",
                        table.as_str()
                    ),
                }
                true
            }
        };

        tx.commit()
            .context("Failed to commit resolve sync conflict transaction")?;
        Ok(changed)
    }
}
