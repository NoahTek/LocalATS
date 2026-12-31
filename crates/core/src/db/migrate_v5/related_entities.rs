use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{params, Transaction};

use crate::db::{new_uuid_v7, Database};

use super::helpers::{
    col_or_default, col_or_null, opt_str, timestamp_pair_exprs, warn_dropped_orphans,
};

pub(super) fn migrate_pipeline_stages(
    tx: &Transaction<'_>,
    job_map: &HashMap<i64, String>,
    stage_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "pipeline_stages_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT id, job_id, name, position, {stage_type}, {created}, {updated} FROM pipeline_stages_v4_legacy",
        stage_type = col_or_default(&cols, "stage_type", "'screening'"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let old_job_id: i64 = r.get(1)?;
        let Some(new_job_id) = job_map.get(&old_job_id) else {
            dropped += 1;
            continue;
        };
        let new_id = new_uuid_v7();
        insert_stmt.execute(params![
            &new_id,
            new_job_id,
            r.get::<_, String>(2)?,
            r.get::<_, i32>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ])?;
        stage_map.insert(old_id, new_id);
    }
    warn_dropped_orphans("pipeline_stages", "job_id", dropped);
    Ok(())
}

pub(super) fn migrate_job_attachments(
    tx: &Transaction<'_>,
    job_map: &HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "job_attachments_v4_legacy")?;
    let (uploaded, updated) = timestamp_pair_exprs(&cols, "uploaded_at");
    let select_sql = format!(
        "SELECT job_id, file_name, file_path, {file_size}, {mime_type}, {uploaded}, {updated} FROM job_attachments_v4_legacy",
        file_size = col_or_null(&cols, "file_size"),
        mime_type = col_or_null(&cols, "mime_type"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, mime_type, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 1, 0, 0, NULL, ?7, ?8, NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_job_id: i64 = r.get(0)?;
        let Some(new_job_id) = job_map.get(&old_job_id) else {
            dropped += 1;
            continue;
        };
        insert_stmt.execute(params![
            new_uuid_v7(),
            new_job_id,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<i64>>(3)?,
            opt_str(r, 4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
        ])?;
    }
    warn_dropped_orphans("job_attachments", "job_id", dropped);
    Ok(())
}

pub(super) fn migrate_candidate_resumes(
    tx: &Transaction<'_>,
    candidate_map: &HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "candidate_resumes_v4_legacy")?;
    let (uploaded, updated) = timestamp_pair_exprs(&cols, "uploaded_at");
    let select_sql = format!(
        "SELECT candidate_profile_id, file_name, file_path, {file_size}, {raw_text}, {parse_method}, {uploaded}, {updated}
         FROM candidate_resumes_v4_legacy",
        file_size = col_or_null(&cols, "file_size"),
        raw_text = col_or_null(&cols, "raw_text"),
        parse_method = col_or_default(&cols, "parse_method", "'digital'"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, sha256, has_local, has_remote, pending_upload, remote_verified_at, uploaded_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 1, 0, 0, NULL, ?8, ?9, NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_cand_id: i64 = r.get(0)?;
        let Some(new_cand_id) = candidate_map.get(&old_cand_id) else {
            dropped += 1;
            continue;
        };
        insert_stmt.execute(params![
            new_uuid_v7(),
            new_cand_id,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<i64>>(3)?,
            opt_str(r, 4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
        ])?;
    }
    warn_dropped_orphans("candidate_resumes", "candidate_profile_id", dropped);
    Ok(())
}

pub(super) fn migrate_candidate_tags(
    tx: &Transaction<'_>,
    candidate_map: &HashMap<i64, String>,
    tag_map: &HashMap<i64, String>,
) -> Result<()> {
    let mut stmt =
        tx.prepare("SELECT candidate_profile_id, tag_id FROM candidate_tags_v4_legacy")?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT OR IGNORE INTO candidate_tags (candidate_profile_id, tag_id, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%f000Z', 'now'), NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_cand_id: i64 = r.get(0)?;
        let old_tag_id: i64 = r.get(1)?;
        if let (Some(new_cand_id), Some(new_tag_id)) =
            (candidate_map.get(&old_cand_id), tag_map.get(&old_tag_id))
        {
            insert_stmt.execute(params![new_cand_id, new_tag_id])?;
        } else {
            dropped += 1;
        }
    }
    warn_dropped_orphans("candidate_tags", "candidate_profile_id or tag_id", dropped);
    Ok(())
}

pub(super) fn migrate_job_applications(
    tx: &Transaction<'_>,
    job_map: &HashMap<i64, String>,
    candidate_map: &HashMap<i64, String>,
    stage_map: &HashMap<i64, String>,
    app_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "job_applications_v4_legacy")?;
    if !cols.contains("job_id") || !cols.contains("candidate_profile_id") {
        return Ok(());
    }
    let (applied, updated) = timestamp_pair_exprs(&cols, "applied_at");
    let select_sql = format!(
        "SELECT id, job_id, candidate_profile_id, {stage_id}, {pos}, {rating}, {status}, {applied}, {updated}
         FROM job_applications_v4_legacy",
        stage_id = col_or_null(&cols, "current_stage_id"),
        pos = col_or_default(&cols, "stage_position", "0"),
        rating = col_or_null(&cols, "rating"),
        status = col_or_default(&cols, "status", "'active'"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status, applied_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let old_job_id: i64 = r.get(1)?;
        let old_cand_id: i64 = r.get(2)?;
        let (Some(new_job_id), Some(new_cand_id)) =
            (job_map.get(&old_job_id), candidate_map.get(&old_cand_id))
        else {
            dropped += 1;
            continue;
        };
        let old_stage_id: Option<i64> = r.get(3)?;
        let new_stage_id: Option<&str> =
            old_stage_id.and_then(|sid| stage_map.get(&sid).map(String::as_str));
        let new_id = new_uuid_v7();
        insert_stmt.execute(params![
            &new_id,
            new_job_id,
            new_cand_id,
            new_stage_id,
            r.get::<_, i32>(4)?,
            r.get::<_, Option<i32>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ])?;
        app_map.insert(old_id, new_id);
    }
    warn_dropped_orphans(
        "job_applications",
        "job_id or candidate_profile_id",
        dropped,
    );
    Ok(())
}

pub(super) fn migrate_candidate_notes(
    tx: &Transaction<'_>,
    candidate_map: &HashMap<i64, String>,
    app_map: &HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "candidate_notes_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT candidate_profile_id, {app_id}, content, {pinned}, {created}, {updated}
         FROM candidate_notes_v4_legacy",
        app_id = col_or_null(&cols, "job_application_id"),
        pinned = col_or_default(&cols, "pinned", "0"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO candidate_notes (id, candidate_profile_id, job_application_id, content, pinned, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_cand_id: i64 = r.get(0)?;
        let Some(new_cand_id) = candidate_map.get(&old_cand_id) else {
            dropped += 1;
            continue;
        };
        let old_app_id: Option<i64> = r.get(1)?;
        let new_app_id: Option<&str> =
            old_app_id.and_then(|aid| app_map.get(&aid).map(String::as_str));
        insert_stmt.execute(params![
            new_uuid_v7(),
            new_cand_id,
            new_app_id,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
        ])?;
    }
    warn_dropped_orphans("candidate_notes", "candidate_profile_id", dropped);
    Ok(())
}

pub(super) fn migrate_calendar_events(
    tx: &Transaction<'_>,
    candidate_map: &HashMap<i64, String>,
    job_map: &HashMap<i64, String>,
    app_map: &HashMap<i64, String>,
    client_map: &HashMap<i64, String>,
    event_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "calendar_events_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let desc_expr = if cols.contains("description") {
        "description".to_string()
    } else if cols.contains("notes") {
        "notes".to_string()
    } else {
        "NULL".to_string()
    };
    let select_sql = format!(
        "SELECT id, title, {etype}, {status}, {starts}, {ends}, {all_day}, {loc}, {desc_expr},
                {cand_id}, {job_id}, {app_id}, {client_id}, {created}, {updated}
         FROM calendar_events_v4_legacy",
        etype = col_or_default(&cols, "event_type", "'interview'"),
        status = col_or_default(&cols, "status", "'scheduled'"),
        starts = col_or_null(&cols, "starts_at"),
        ends = col_or_null(&cols, "ends_at"),
        all_day = col_or_default(&cols, "all_day", "0"),
        loc = col_or_null(&cols, "location"),
        cand_id = col_or_null(&cols, "candidate_profile_id"),
        job_id = col_or_null(&cols, "job_id"),
        app_id = col_or_null(&cols, "job_application_id"),
        client_id = col_or_null(&cols, "client_id"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO calendar_events (
            id, title, event_type, status, starts_at, ends_at, all_day, location, description,
            candidate_profile_id, job_id, job_application_id, client_id,
            created_at, updated_at, deleted_at, sync_seq
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
            ?10, ?11, ?12, ?13,
            ?14, ?15, NULL, 0
         )",
    )?;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let new_id = new_uuid_v7();
        let new_cand_id: Option<&str> = r
            .get::<_, Option<i64>>(9)?
            .and_then(|id| candidate_map.get(&id).map(String::as_str));
        let new_job_id: Option<&str> = r
            .get::<_, Option<i64>>(10)?
            .and_then(|id| job_map.get(&id).map(String::as_str));
        let new_app_id: Option<&str> = r
            .get::<_, Option<i64>>(11)?
            .and_then(|id| app_map.get(&id).map(String::as_str));
        let new_client_id: Option<&str> = r
            .get::<_, Option<i64>>(12)?
            .and_then(|id| client_map.get(&id).map(String::as_str));
        insert_stmt.execute(params![
            &new_id,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            opt_str(r, 4)?,
            opt_str(r, 5)?,
            r.get::<_, i64>(6)?,
            opt_str(r, 7)?,
            opt_str(r, 8)?,
            new_cand_id,
            new_job_id,
            new_app_id,
            new_client_id,
            r.get::<_, String>(13)?,
            r.get::<_, String>(14)?,
        ])?;
        event_map.insert(old_id, new_id);
    }
    Ok(())
}
