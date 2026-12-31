use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use super::{new_uuid_v7, Database, DEFAULT_SCHEMA};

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

fn deterministic_source_uuid(key: &str) -> Option<&'static str> {
    match key {
        "naukri" => Some("00000000-0000-7000-8000-000000000001"),
        "linkedin" => Some("00000000-0000-7000-8000-000000000002"),
        "direct" => Some("00000000-0000-7000-8000-000000000003"),
        "bulk_sourcing" => Some("00000000-0000-7000-8000-000000000004"),
        "resume_ingestion" => Some("00000000-0000-7000-8000-000000000005"),
        _ => None,
    }
}

/// Create a one-time `<db_path>.v4.bak` copy before running the destructive v4 -> v5 migration.
/// Skips silently if the path does not exist or the backup file is already present.
pub(super) fn backup_db_before_v5(conn: &Connection, db_path: &Path) -> Result<()> {
    if db_path.as_os_str().is_empty() || !db_path.exists() {
        return Ok(());
    }
    let mut backup_os = db_path.as_os_str().to_os_string();
    backup_os.push(".v4.bak");
    let backup_path = PathBuf::from(backup_os);
    if backup_path.exists() {
        return Ok(());
    }

    // Ensure pending WAL pages are flushed into the main DB file before copying.
    let (busy, _log, _checkpointed): (i64, i64, i64) = conn
        .query_row("PRAGMA wal_checkpoint(TRUNCATE);", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .context("Failed to run PRAGMA wal_checkpoint(TRUNCATE) before v5 backup")?;
    if busy != 0 {
        anyhow::bail!(
            "PRAGMA wal_checkpoint(TRUNCATE) reported busy={busy}; cannot safely back up {:?}",
            db_path
        );
    }

    let mut tmp_os = backup_path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);

    if let Err(err) = std::fs::copy(db_path, &tmp_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to copy database {:?} to temporary backup {:?} before v5 migration",
                db_path, tmp_path
            )
        });
    }
    if let Err(err) = std::fs::OpenOptions::new()
        .write(true)
        .open(&tmp_path)
        .and_then(|f| f.sync_all())
    {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to fsync temporary backup {:?} before v5 migration",
                tmp_path
            )
        });
    }
    if let Err(err) = std::fs::rename(&tmp_path, &backup_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to finalize pre-v5 database backup from {:?} to {:?}",
                tmp_path, backup_path
            )
        });
    }
    Ok(())
}

/// Returns true if the database has legacy integer-keyed entity tables that need v4 -> v5 migration.
pub(super) fn needs_v5_migration(conn: &Connection) -> Result<bool> {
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

fn existing_tables(conn: &Connection) -> Result<HashSet<String>> {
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

fn col_or_null(cols: &HashSet<String>, name: &str) -> String {
    if cols.contains(&name.to_ascii_lowercase()) {
        name.to_string()
    } else {
        "NULL".to_string()
    }
}

fn col_or_default(cols: &HashSet<String>, name: &str, default_expr: &str) -> String {
    if cols.contains(&name.to_ascii_lowercase()) {
        format!("COALESCE({name}, {default_expr})")
    } else {
        default_expr.to_string()
    }
}

fn opt_str(row: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<String>> {
    row.get(idx)
}

/// Transactionally migrate any legacy v0..v4 SQLite database to the v5 UUIDv7 schema.
pub(super) fn migrate_to_v5(conn: &mut Connection) -> Result<()> {
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let tables_before = existing_tables(conn)?;

    // Disable FK enforcement outside the transaction while swapping tables.
    conn.execute("PRAGMA foreign_keys = OFF", [])
        .context("Failed to disable foreign keys for v5 migration")?;

    let migration_result = (|| -> Result<()> {
        let tx = conn
            .transaction()
            .context("Failed to begin v4 -> v5 migration transaction")?;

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

        // ID translation maps: old integer PK -> new UUIDv7 TEXT PK
        let mut client_map: HashMap<i64, String> = HashMap::new();
        let mut source_map: HashMap<i64, String> = HashMap::new();
        let mut tag_map: HashMap<i64, String> = HashMap::new();
        let mut job_map: HashMap<i64, String> = HashMap::new();
        let mut stage_map: HashMap<i64, String> = HashMap::new();
        let mut candidate_map: HashMap<i64, String> = HashMap::new();
        let mut app_map: HashMap<i64, String> = HashMap::new();
        let mut event_map: HashMap<i64, String> = HashMap::new();

        // ── Tier 0: app_settings ──────────────────────────────────────────
        if renamed.contains("app_settings") {
            tx.execute(
                "INSERT OR IGNORE INTO app_settings (key, value) SELECT key, value FROM app_settings_v4_legacy",
                [],
            )?;
        }

        // ── Tier 0: skill_aliases ─────────────────────────────────────────
        if renamed.contains("skill_aliases") {
            let cols = Database::get_table_columns(&tx, "skill_aliases_v4_legacy")?;
            let cat = col_or_default(&cols, "category", "'hard_skill'");
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
            let sql = format!(
                "INSERT OR IGNORE INTO skill_aliases (surface_form, canonical_name, category, created_at, updated_at, deleted_at, sync_seq)
                 SELECT surface_form, canonical_name, {cat}, {created}, {updated}, NULL, 0
                 FROM skill_aliases_v4_legacy"
            );
            tx.execute(&sql, [])?;
        }

        // ── Tier 0: clients ───────────────────────────────────────────────
        if renamed.contains("clients") {
            let cols = Database::get_table_columns(&tx, "clients_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
        }

        // ── Tier 0: candidate_sources ─────────────────────────────────────
        if renamed.contains("candidate_sources") {
            let cols = Database::get_table_columns(&tx, "candidate_sources_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
        }

        // ── Tier 0: tags ──────────────────────────────────────────────────
        if renamed.contains("tags") {
            let cols = Database::get_table_columns(&tx, "tags_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
        }

        // ── Tier 1: jobs ──────────────────────────────────────────────────
        if renamed.contains("jobs") {
            let cols = Database::get_table_columns(&tx, "jobs_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
            if dropped > 0 {
                tracing::warn!(
                    table = "jobs",
                    parent = "client_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 1: candidate_profiles ────────────────────────────────────
        if renamed.contains("candidate_profiles") {
            let cols = Database::get_table_columns(&tx, "candidate_profiles_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
                let new_source_id: Option<String> = match old_source_id
                    .and_then(|sid| source_map.get(&sid).cloned())
                {
                    Some(mapped) => Some(mapped),
                    None => {
                        if let Some(det) = deterministic_source_uuid(&source_key) {
                            Some(det.to_string())
                        } else {
                            let existing: Option<String> = tx
                                .query_row(
                                    "SELECT id FROM candidate_sources WHERE key = ?1",
                                    params![&source_key],
                                    |row| row.get(0),
                                )
                                .optional()
                                .with_context(|| {
                                    format!("Failed to look up candidate_source key '{source_key}'")
                                })?;
                            if let Some(id) = existing {
                                Some(id)
                            } else {
                                let sid = new_uuid_v7();
                                tx.execute(
                                    "INSERT OR IGNORE INTO candidate_sources (id, key, label, is_default) VALUES (?1, ?2, ?3, 0)",
                                    params![&sid, &source_key, &source_key],
                                )
                                .with_context(|| {
                                    format!("Failed to insert missing candidate_source key '{source_key}'")
                                })?;
                                let stored_id: String = tx
                                    .query_row(
                                        "SELECT id FROM candidate_sources WHERE key = ?1",
                                        params![&source_key],
                                        |row| row.get(0),
                                    )
                                    .with_context(|| {
                                        format!("Failed to re-select candidate_source id for key '{source_key}'")
                                    })?;
                                Some(stored_id)
                            }
                        }
                    }
                };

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
        }

        // ── Tier 1: client_notes ──────────────────────────────────────────
        if renamed.contains("client_notes") {
            let cols = Database::get_table_columns(&tx, "client_notes_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
            let select_sql = format!(
                "SELECT client_id, content, {pinned}, {created}, {updated} FROM client_notes_v4_legacy",
                pinned = col_or_default(&cols, "pinned", "0"),
            );
            let mut stmt = tx.prepare(&select_sql)?;
            let mut rows = stmt.query([])?;
            let mut insert_stmt = tx.prepare(
                "INSERT INTO client_notes (id, client_id, content, pinned, created_at, updated_at, deleted_at, sync_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)",
            )?;
            let mut dropped = 0usize;
            while let Some(r) = rows.next()? {
                let old_client_id: i64 = r.get(0)?;
                let Some(new_client_id) = client_map.get(&old_client_id) else {
                    dropped += 1;
                    continue;
                };
                insert_stmt.execute(params![
                    new_uuid_v7(),
                    new_client_id,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ])?;
            }
            if dropped > 0 {
                tracing::warn!(
                    table = "client_notes",
                    parent = "client_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 2: pipeline_stages ───────────────────────────────────────
        if renamed.contains("pipeline_stages") {
            let cols = Database::get_table_columns(&tx, "pipeline_stages_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
            if dropped > 0 {
                tracing::warn!(
                    table = "pipeline_stages",
                    parent = "job_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 2: job_notes ─────────────────────────────────────────────
        if renamed.contains("job_notes") {
            let cols = Database::get_table_columns(&tx, "job_notes_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
            let select_sql = format!(
                "SELECT job_id, content, {pinned}, {created}, {updated} FROM job_notes_v4_legacy",
                pinned = col_or_default(&cols, "pinned", "0"),
            );
            let mut stmt = tx.prepare(&select_sql)?;
            let mut rows = stmt.query([])?;
            let mut insert_stmt = tx.prepare(
                "INSERT INTO job_notes (id, job_id, content, pinned, created_at, updated_at, deleted_at, sync_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)",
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
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ])?;
            }
            if dropped > 0 {
                tracing::warn!(
                    table = "job_notes",
                    parent = "job_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 2: job_attachments ───────────────────────────────────────
        if renamed.contains("job_attachments") {
            let cols = Database::get_table_columns(&tx, "job_attachments_v4_legacy")?;
            let uploaded = col_or_default(
                &cols,
                "uploaded_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {uploaded})")
            } else {
                uploaded.clone()
            };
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
            if dropped > 0 {
                tracing::warn!(
                    table = "job_attachments",
                    parent = "job_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 2: candidate_resumes ─────────────────────────────────────
        if renamed.contains("candidate_resumes") {
            let cols = Database::get_table_columns(&tx, "candidate_resumes_v4_legacy")?;
            let uploaded = col_or_default(
                &cols,
                "uploaded_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {uploaded})")
            } else {
                uploaded.clone()
            };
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
            if dropped > 0 {
                tracing::warn!(
                    table = "candidate_resumes",
                    parent = "candidate_profile_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 2: candidate_tags ────────────────────────────────────────
        if renamed.contains("candidate_tags") {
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
            if dropped > 0 {
                tracing::warn!(
                    table = "candidate_tags",
                    parent = "candidate_profile_id or tag_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 3: job_applications ──────────────────────────────────────
        if renamed.contains("job_applications") {
            let cols = Database::get_table_columns(&tx, "job_applications_v4_legacy")?;
            if cols.contains("job_id") && cols.contains("candidate_profile_id") {
                let applied = col_or_default(
                    &cols,
                    "applied_at",
                    "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
                );
                let updated = if cols.contains("updated_at") {
                    format!("COALESCE(updated_at, {applied})")
                } else {
                    applied.clone()
                };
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
                if dropped > 0 {
                    tracing::warn!(
                        table = "job_applications",
                        parent = "job_id or candidate_profile_id",
                        dropped,
                        "Dropped orphan rows during v5 migration"
                    );
                }
            }
        }

        // ── Tier 4: candidate_notes ───────────────────────────────────────
        if renamed.contains("candidate_notes") {
            let cols = Database::get_table_columns(&tx, "candidate_notes_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
            if dropped > 0 {
                tracing::warn!(
                    table = "candidate_notes",
                    parent = "candidate_profile_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // ── Tier 4: calendar_events ───────────────────────────────────────
        if renamed.contains("calendar_events") {
            let cols = Database::get_table_columns(&tx, "calendar_events_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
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
        }

        // ── Tier 5: event_notes ───────────────────────────────────────────
        if renamed.contains("event_notes") {
            let cols = Database::get_table_columns(&tx, "event_notes_v4_legacy")?;
            let created = col_or_default(
                &cols,
                "created_at",
                "strftime('%Y-%m-%dT%H:%M:%f000Z', 'now')",
            );
            let updated = if cols.contains("updated_at") {
                format!("COALESCE(updated_at, {created})")
            } else {
                created.clone()
            };
            let select_sql = format!(
                "SELECT calendar_event_id, content, {pinned}, {created}, {updated} FROM event_notes_v4_legacy",
                pinned = col_or_default(&cols, "pinned", "0"),
            );
            let mut stmt = tx.prepare(&select_sql)?;
            let mut rows = stmt.query([])?;
            let mut insert_stmt = tx.prepare(
                "INSERT INTO event_notes (id, calendar_event_id, content, pinned, created_at, updated_at, deleted_at, sync_seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)",
            )?;
            let mut dropped = 0usize;
            while let Some(r) = rows.next()? {
                let old_event_id: i64 = r.get(0)?;
                let Some(new_event_id) = event_map.get(&old_event_id) else {
                    dropped += 1;
                    continue;
                };
                insert_stmt.execute(params![
                    new_uuid_v7(),
                    new_event_id,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ])?;
            }
            if dropped > 0 {
                tracing::warn!(
                    table = "event_notes",
                    parent = "calendar_event_id",
                    dropped,
                    "Dropped orphan rows during v5 migration"
                );
            }
        }

        // Drop all legacy tables.
        for table in renamed {
            let legacy_name = format!("{table}_v4_legacy");
            tx.execute(&format!("DROP TABLE IF EXISTS \"{legacy_name}\""), [])?;
        }

        // Apply indexes from DEFAULT_SCHEMA + INDEX_MIGRATIONS.
        Database::ensure_schema_indexes(&tx)?;

        // Rebuild FTS5 (and candidate_tags for pre-v1 / missing candidate_tags tables).
        let should_backfill_tags = user_version < 1 || !tables_before.contains("candidate_tags");
        for new_cid in candidate_map.values() {
            if should_backfill_tags {
                Database::sync_candidate_tags_from_profile_conn(&tx, new_cid)?;
            }
            Database::sync_candidate_fts_conn(&tx, new_cid)?;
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
        tx.commit()
            .context("Failed to commit v4 -> v5 migration transaction")?;
        Ok(())
    })();

    let _ = conn.execute("PRAGMA foreign_keys = ON", []);
    migration_result?;

    Ok(())
}
