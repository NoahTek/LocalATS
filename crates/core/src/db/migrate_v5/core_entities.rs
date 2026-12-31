use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension, Transaction};

use crate::db::{new_uuid_v7, Database};

use super::helpers::{
    col_or_default, col_or_null, deterministic_source_uuid, opt_str, timestamp_pair_exprs,
    warn_dropped_orphans,
};

pub(super) fn migrate_app_settings(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO app_settings (key, value) SELECT key, value FROM app_settings_v4_legacy",
        [],
    )?;
    Ok(())
}

pub(super) fn migrate_skill_aliases(tx: &Transaction<'_>) -> Result<()> {
    let cols = Database::get_table_columns(tx, "skill_aliases_v4_legacy")?;
    let cat = col_or_default(&cols, "category", "'hard_skill'");
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let sql = format!(
        "INSERT OR IGNORE INTO skill_aliases (surface_form, canonical_name, category, created_at, updated_at, deleted_at, sync_seq)
         SELECT surface_form, canonical_name, {cat}, {created}, {updated}, NULL, 0
         FROM skill_aliases_v4_legacy"
    );
    tx.execute(&sql, [])?;
    Ok(())
}

pub(super) fn migrate_clients(
    tx: &Transaction<'_>,
    client_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "clients_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT id, name, {website}, {contact_name}, {contact_email}, {contact_phone}, {fee}, {notes}, {dps}, {status}, {created}, {updated}
         FROM clients_v4_legacy",
        website = col_or_null(&cols, "website"),
        contact_name = col_or_null(&cols, "contact_name"),
        contact_email = col_or_null(&cols, "contact_email"),
        contact_phone = col_or_null(&cols, "contact_phone"),
        fee = col_or_null(&cols, "fee_percentage"),
        notes = col_or_null(&cols, "notes"),
        dps = col_or_null(&cols, "default_pipeline_stages"),
        status = col_or_default(&cols, "status", "'active'"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO clients (id, name, website, contact_name, contact_email, contact_phone, fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, 0)",
    )?;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let new_id = new_uuid_v7();
        insert_stmt.execute(params![
            &new_id,
            r.get::<_, String>(1)?,
            opt_str(r, 2)?,
            opt_str(r, 3)?,
            opt_str(r, 4)?,
            opt_str(r, 5)?,
            r.get::<_, Option<f64>>(6)?,
            opt_str(r, 7)?,
            opt_str(r, 8)?,
            r.get::<_, String>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, String>(11)?,
        ])?;
        client_map.insert(old_id, new_id);
    }
    Ok(())
}

pub(super) fn migrate_candidate_sources(
    tx: &Transaction<'_>,
    source_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "candidate_sources_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT id, key, label, {is_default}, {created}, {updated} FROM candidate_sources_v4_legacy",
        is_default = col_or_default(&cols, "is_default", "0"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT OR IGNORE INTO candidate_sources (id, key, label, is_default, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)",
    )?;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let key: String = r.get(1)?;
        let label: String = r.get(2)?;
        let is_default: i64 = r.get(3)?;
        let created_at: String = r.get(4)?;
        let updated_at: String = r.get(5)?;

        let new_id = if let Some(det) = deterministic_source_uuid(&key) {
            det.to_string()
        } else {
            new_uuid_v7()
        };
        insert_stmt.execute(params![
            &new_id,
            &key,
            &label,
            is_default,
            &created_at,
            &updated_at,
        ])?;
        // Ensure we map to the actual stored id in case of pre-seeded row.
        let stored_id: String = tx.query_row(
            "SELECT id FROM candidate_sources WHERE key = ?1",
            params![&key],
            |row| row.get(0),
        )?;
        source_map.insert(old_id, stored_id);
    }
    Ok(())
}

pub(super) fn migrate_tags(tx: &Transaction<'_>, tag_map: &mut HashMap<i64, String>) -> Result<()> {
    let cols = Database::get_table_columns(tx, "tags_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!("SELECT id, name, {created}, {updated} FROM tags_v4_legacy");
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT OR IGNORE INTO tags (id, name, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, NULL, 0)",
    )?;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let name: String = r.get(1)?;
        let created_at: String = r.get(2)?;
        let updated_at: String = r.get(3)?;
        let new_id = new_uuid_v7();
        insert_stmt.execute(params![&new_id, &name, &created_at, &updated_at])?;
        let stored_id: String = tx.query_row(
            "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE",
            params![&name],
            |row| row.get(0),
        )?;
        tag_map.insert(old_id, stored_id);
    }
    Ok(())
}

pub(super) fn migrate_jobs(
    tx: &Transaction<'_>,
    client_map: &HashMap<i64, String>,
    job_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "jobs_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT id, client_id, title, {dept}, {loc}, {emp}, {smin}, {smax}, {curr}, {fee}, {status}, {desc}, {created}, {updated}
         FROM jobs_v4_legacy",
        dept = col_or_null(&cols, "department"),
        loc = col_or_null(&cols, "location"),
        emp = col_or_default(&cols, "employment_type", "'full_time'"),
        smin = col_or_null(&cols, "salary_min"),
        smax = col_or_null(&cols, "salary_max"),
        curr = col_or_default(&cols, "currency", "'INR'"),
        fee = col_or_null(&cols, "fee_percentage"),
        status = col_or_default(&cols, "status", "'open'"),
        desc = col_or_null(&cols, "description"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO jobs (id, client_id, title, department, location, employment_type, salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at, deleted_at, sync_seq)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, NULL, 0)",
    )?;
    let mut dropped = 0usize;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let old_client_id: i64 = r.get(1)?;
        let Some(new_client_id) = client_map.get(&old_client_id) else {
            dropped += 1;
            continue;
        };
        let new_id = new_uuid_v7();
        insert_stmt.execute(params![
            &new_id,
            new_client_id,
            r.get::<_, String>(2)?,
            opt_str(r, 3)?,
            opt_str(r, 4)?,
            r.get::<_, String>(5)?,
            r.get::<_, Option<f64>>(6)?,
            r.get::<_, Option<f64>>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, Option<f64>>(9)?,
            r.get::<_, String>(10)?,
            opt_str(r, 11)?,
            r.get::<_, String>(12)?,
            r.get::<_, String>(13)?,
        ])?;
        job_map.insert(old_id, new_id);
    }
    warn_dropped_orphans("jobs", "client_id", dropped);
    Ok(())
}

fn resolve_candidate_source_id(
    tx: &Transaction<'_>,
    source_map: &HashMap<i64, String>,
    old_source_id: Option<i64>,
    source_key: &str,
) -> Result<Option<String>> {
    if let Some(mapped) = old_source_id.and_then(|sid| source_map.get(&sid).cloned()) {
        return Ok(Some(mapped));
    }
    if let Some(det) = deterministic_source_uuid(source_key) {
        return Ok(Some(det.to_string()));
    }
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM candidate_sources WHERE key = ?1",
            params![source_key],
            |row| row.get(0),
        )
        .optional()
        .with_context(|| format!("Failed to look up candidate_source key '{source_key}'"))?;
    if let Some(id) = existing {
        return Ok(Some(id));
    }
    let sid = new_uuid_v7();
    tx.execute(
        "INSERT OR IGNORE INTO candidate_sources (id, key, label, is_default) VALUES (?1, ?2, ?3, 0)",
        params![&sid, source_key, source_key],
    )
    .with_context(|| format!("Failed to insert missing candidate_source key '{source_key}'"))?;
    let stored_id: String = tx
        .query_row(
            "SELECT id FROM candidate_sources WHERE key = ?1",
            params![source_key],
            |row| row.get(0),
        )
        .with_context(|| {
            format!("Failed to re-select candidate_source id for key '{source_key}'")
        })?;
    Ok(Some(stored_id))
}

pub(super) fn migrate_candidate_profiles(
    tx: &Transaction<'_>,
    source_map: &HashMap<i64, String>,
    candidate_map: &mut HashMap<i64, String>,
) -> Result<()> {
    let cols = Database::get_table_columns(tx, "candidate_profiles_v4_legacy")?;
    let (created, updated) = timestamp_pair_exprs(&cols, "created_at");
    let select_sql = format!(
        "SELECT id, first_name, last_name, {email}, {phone}, {linkedin}, {company}, {title},
                {location}, {h_edu}, {edus}, {exp_yrs}, {exps}, {links}, {certs}, {langs},
                {source}, {source_id}, {tags}, {notes}, {status}, {created}, {updated}
         FROM candidate_profiles_v4_legacy",
        email = col_or_null(&cols, "email"),
        phone = col_or_null(&cols, "phone"),
        linkedin = col_or_null(&cols, "linkedin_url"),
        company = col_or_null(&cols, "current_company"),
        title = col_or_null(&cols, "current_title"),
        location = col_or_null(&cols, "location"),
        h_edu = col_or_null(&cols, "highest_education"),
        edus = col_or_null(&cols, "educations_json"),
        exp_yrs = col_or_null(&cols, "total_experience_years"),
        exps = col_or_null(&cols, "experiences_json"),
        links = col_or_null(&cols, "additional_links_json"),
        certs = col_or_null(&cols, "certifications_json"),
        langs = col_or_null(&cols, "languages_json"),
        source = col_or_default(&cols, "source", "'direct'"),
        source_id = col_or_null(&cols, "source_id"),
        tags = col_or_null(&cols, "tags"),
        notes = col_or_null(&cols, "notes"),
        status = col_or_default(&cols, "status", "'active'"),
    );
    let mut stmt = tx.prepare(&select_sql)?;
    let mut rows = stmt.query([])?;
    let mut insert_stmt = tx.prepare(
        "INSERT INTO candidate_profiles (
            id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
            location, highest_education, educations_json, total_experience_years, experiences_json,
            additional_links_json, certifications_json, languages_json, source, source_id, tags, notes,
            status, created_at, updated_at, deleted_at, sync_seq
         ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
            ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18, ?19, ?20,
            ?21, ?22, ?23, NULL, 0
         )",
    )?;
    while let Some(r) = rows.next()? {
        let old_id: i64 = r.get(0)?;
        let new_id = new_uuid_v7();
        let raw_email: Option<String> = opt_str(r, 3)?;
        let normalized_email = raw_email
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty());
        let raw_source: String = r.get(16)?;
        let source_key = if raw_source.trim().is_empty() {
            "direct".to_string()
        } else {
            raw_source.trim().to_string()
        };
        let old_source_id: Option<i64> = r.get(17)?;
        let new_source_id =
            resolve_candidate_source_id(tx, source_map, old_source_id, &source_key)?;

        insert_stmt.execute(params![
            &new_id,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            normalized_email,
            opt_str(r, 4)?,
            opt_str(r, 5)?,
            opt_str(r, 6)?,
            opt_str(r, 7)?,
            opt_str(r, 8)?,
            opt_str(r, 9)?,
            opt_str(r, 10)?,
            r.get::<_, Option<f64>>(11)?,
            opt_str(r, 12)?,
            opt_str(r, 13)?,
            opt_str(r, 14)?,
            opt_str(r, 15)?,
            source_key,
            new_source_id,
            opt_str(r, 18)?,
            opt_str(r, 19)?,
            r.get::<_, String>(20)?,
            r.get::<_, String>(21)?,
            r.get::<_, String>(22)?,
        ])?;
        candidate_map.insert(old_id, new_id);
    }
    Ok(())
}
