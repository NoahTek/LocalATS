use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::models::{CandidateSource, TagRecord};
use crate::services::resume::{normalize_for_search, strip_markdown};

use super::Database;

const TAG_BATCH_SIZE: usize = 500;

impl Database {
    /// Execute a closure inside a write transaction on the database writer connection.
    pub(crate) fn with_write_tx<T>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }

    pub(crate) fn sync_candidate_tags_from_profile_tx(
        tx: &Connection,
        candidate_id: &str,
    ) -> Result<()> {
        Self::sync_candidate_tags_from_profile_conn(tx, candidate_id)
    }

    pub(crate) fn sync_candidate_fts_tx(tx: &Connection, candidate_id: &str) -> Result<()> {
        Self::sync_candidate_fts_conn(tx, candidate_id)
    }
    pub fn list_candidate_sources(&self) -> Result<Vec<CandidateSource>> {
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE deleted_at IS NULL ORDER BY is_default DESC, label ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CandidateSource {
                id: row.get(0)?,
                key: row.get(1)?,
                label: row.get(2)?,
                is_default: row.get::<_, i64>(3)? != 0,
                created_at: row.get(4)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn create_candidate_source(&self, label: &str) -> Result<CandidateSource> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Source label cannot be empty");
        }
        let key: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if key.is_empty() {
            anyhow::bail!("Source label must contain alphanumeric characters");
        }

        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        let conn = self.try_write_conn()?;
        conn.execute(
            "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
            params![&id, key, trimmed, &now],
        )?;
        let source = conn.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
            params![&id],
            |row| {
                Ok(CandidateSource {
                    id: row.get(0)?,
                    key: row.get(1)?,
                    label: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(source)
    }

    pub fn update_candidate_source(&self, id: &str, label: &str) -> Result<CandidateSource> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Source label cannot be empty");
        }
        let new_key: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if new_key.is_empty() {
            anyhow::bail!("Source label must contain alphanumeric characters");
        }

        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let old_key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;
        if old_key == "direct" && new_key != "direct" {
            anyhow::bail!("The default 'Direct' source key cannot be renamed");
        }

        tx.execute(
            "UPDATE candidate_sources SET key = ?1, label = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            params![new_key, trimmed, &now, id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateSources,
            id,
        )?;
        if old_key != new_key {
            tx.execute(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_profiles WHERE (source_id = ?2 OR source = ?3) AND deleted_at IS NULL)",
                params![crate::models::SyncTable::CandidateProfiles.as_str(), id, old_key],
            )?;
            tx.execute(
                "UPDATE candidate_profiles SET source = ?1, updated_at = ?2, sync_seq = 0 WHERE (source_id = ?3 OR source = ?4) AND deleted_at IS NULL",
                params![new_key, &now, id, old_key],
            )?;
        }
        let updated = tx.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
            params![id],
            |row| {
                Ok(CandidateSource {
                    id: row.get(0)?,
                    key: row.get(1)?,
                    label: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_candidate_source(&self, id: &str) -> Result<()> {
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;
        if key == "direct" {
            anyhow::bail!("The default 'Direct' source cannot be deleted");
        }
        let direct_id: Option<String> = tx
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = 'direct' AND deleted_at IS NULL",
                [],
                |row| row.get(0),
            )
            .ok();
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_profiles WHERE (source_id = ?2 OR source = ?3) AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateProfiles.as_str(), id, key],
        )?;
        tx.execute(
            "UPDATE candidate_profiles SET source_id = ?1, source = 'direct', updated_at = ?2, sync_seq = 0 WHERE (source_id = ?3 OR source = ?4) AND deleted_at IS NULL",
            params![direct_id, &now, id, key],
        )?;
        tx.execute(
            "UPDATE candidate_sources SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateSources,
            id,
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn sync_candidate_tags_from_profile_conn(
        conn: &Connection,
        candidate_id: &str,
    ) -> Result<()> {
        let now = super::now_sync_timestamp();
        let tags_raw: Option<String> = conn
            .query_row(
                "SELECT tags FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                params![candidate_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();

        let mut desired_tag_ids: HashSet<String> = HashSet::new();
        if let Some(raw) = tags_raw {
            for part in raw.split(',') {
                let tag_name = part.trim();
                if tag_name.is_empty() {
                    continue;
                }
                let existing_tag: Option<String> = conn
                    .query_row(
                        "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE AND deleted_at IS NULL",
                        params![tag_name],
                        |row| row.get(0),
                    )
                    .optional()?;
                let tag_id = if let Some(id) = existing_tag {
                    id
                } else {
                    let new_id = super::new_uuid_v7();
                    conn.execute(
                        "INSERT INTO tags (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                        params![&new_id, tag_name, &now],
                    )?;
                    new_id
                };
                desired_tag_ids.insert(tag_id);
            }
        }

        let existing_links: Vec<(String, Option<String>)> = {
            let mut stmt = conn.prepare(
                "SELECT tag_id, deleted_at FROM candidate_tags WHERE candidate_profile_id = ?1",
            )?;
            let rows = stmt.query_map(params![candidate_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let mut existing_map = std::collections::HashMap::with_capacity(existing_links.len());
        for (tag_id, deleted_at) in existing_links {
            if !desired_tag_ids.contains(&tag_id) && deleted_at.is_none() {
                conn.execute(
                    "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND tag_id = ?3 AND deleted_at IS NULL",
                    params![&now, candidate_id, &tag_id],
                )?;
                super::sync::clear_sync_conflict_for_row(
                    conn,
                    crate::models::SyncTable::CandidateTags,
                    &format!("{candidate_id}:{tag_id}"),
                )?;
            }
            existing_map.insert(tag_id, deleted_at);
        }

        for tag_id in desired_tag_ids {
            match existing_map.get(&tag_id) {
                Some(Some(_)) => {
                    conn.execute(
                        "UPDATE candidate_tags SET deleted_at = NULL, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND tag_id = ?3",
                        params![&now, candidate_id, &tag_id],
                    )?;
                    super::sync::clear_sync_conflict_for_row(
                        conn,
                        crate::models::SyncTable::CandidateTags,
                        &format!("{candidate_id}:{tag_id}"),
                    )?;
                }
                Some(None) => {}
                None => {
                    conn.execute(
                        "INSERT INTO candidate_tags (candidate_profile_id, tag_id, updated_at) VALUES (?1, ?2, ?3)",
                        params![candidate_id, &tag_id, &now],
                    )?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn rebuild_candidate_tags_csv_batch_conn(
        conn: &Connection,
        candidate_ids: &[String],
        now: &str,
    ) -> Result<()> {
        if candidate_ids.is_empty() {
            return Ok(());
        }

        let mut update_profile_stmt = conn.prepare(
            "UPDATE candidate_profiles SET tags = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
        )?;
        let mut insert_fts_stmt = conn.prepare(
            r#"
            INSERT INTO candidate_search_fts (candidate_profile_id, full_name, email, current_title, tags, resume_text)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
        )?;

        for chunk in candidate_ids.chunks(TAG_BATCH_SIZE) {
            let placeholders = vec!["?"; chunk.len()].join(", ");

            let mut tag_names_by_candidate: HashMap<String, Vec<String>> =
                HashMap::with_capacity(chunk.len());
            let tags_sql = format!(
                r#"
                SELECT ct.candidate_profile_id, t.name
                FROM candidate_tags ct
                JOIN tags t ON t.id = ct.tag_id
                WHERE ct.candidate_profile_id IN ({placeholders})
                  AND ct.deleted_at IS NULL
                  AND t.deleted_at IS NULL
                ORDER BY ct.candidate_profile_id ASC, t.name COLLATE NOCASE ASC
                "#
            );
            {
                let mut stmt = conn.prepare(&tags_sql)?;
                let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (cid, name) = row?;
                    tag_names_by_candidate.entry(cid).or_default().push(name);
                }
            }

            struct ChangedProfile {
                id: String,
                first_name: String,
                last_name: String,
                email: Option<String>,
                current_title: Option<String>,
                new_csv: Option<String>,
            }

            let mut changed: Vec<ChangedProfile> = Vec::new();
            let profiles_sql = format!(
                r#"
                SELECT id, first_name, last_name, email, current_title, tags
                FROM candidate_profiles
                WHERE id IN ({placeholders})
                  AND deleted_at IS NULL
                "#
            );
            {
                let mut stmt = conn.prepare(&profiles_sql)?;
                let rows = stmt.query_map(params_from_iter(chunk.iter()), |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                })?;
                for row in rows {
                    let (id, first_name, last_name, email, current_title, prev_csv) = row?;
                    let new_csv = tag_names_by_candidate
                        .get(&id)
                        .filter(|names| !names.is_empty())
                        .map(|names| names.join(", "));
                    if prev_csv != new_csv {
                        changed.push(ChangedProfile {
                            id,
                            first_name,
                            last_name,
                            email,
                            current_title,
                            new_csv,
                        });
                    }
                }
            }

            if changed.is_empty() {
                continue;
            }

            let changed_placeholders = vec!["?"; changed.len()].join(", ");

            let clear_conflicts_sql = format!(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN ({changed_placeholders})"
            );
            let mut conflict_params: Vec<&str> = Vec::with_capacity(changed.len() + 1);
            conflict_params.push(crate::models::SyncTable::CandidateProfiles.as_str());
            for profile in &changed {
                conflict_params.push(&profile.id);
            }
            conn.execute(&clear_conflicts_sql, params_from_iter(conflict_params))?;

            let mut latest_resume_by_candidate: HashMap<String, Option<String>> =
                HashMap::with_capacity(changed.len());
            let resumes_sql = format!(
                r#"
                SELECT candidate_profile_id, raw_text
                FROM (
                    SELECT candidate_profile_id, raw_text,
                           ROW_NUMBER() OVER (
                               PARTITION BY candidate_profile_id
                               ORDER BY uploaded_at DESC, id DESC
                           ) AS rn
                    FROM candidate_resumes
                    WHERE candidate_profile_id IN ({changed_placeholders})
                      AND deleted_at IS NULL
                )
                WHERE rn = 1
                "#
            );
            {
                let mut stmt = conn.prepare(&resumes_sql)?;
                let rows = stmt.query_map(
                    params_from_iter(changed.iter().map(|p| p.id.as_str())),
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )?;
                for row in rows {
                    let (cid, raw_text) = row?;
                    latest_resume_by_candidate.insert(cid, raw_text);
                }
            }

            let delete_fts_sql = format!(
                "DELETE FROM candidate_search_fts WHERE candidate_profile_id IN ({changed_placeholders})"
            );
            conn.execute(
                &delete_fts_sql,
                params_from_iter(changed.iter().map(|p| p.id.as_str())),
            )?;

            for profile in &changed {
                update_profile_stmt.execute(params![&profile.new_csv, now, &profile.id])?;

                let full_name = format!("{} {}", profile.first_name, profile.last_name)
                    .trim()
                    .to_string();
                let norm_title =
                    normalize_for_search(profile.current_title.as_deref().unwrap_or(""));
                let norm_tags = normalize_for_search(profile.new_csv.as_deref().unwrap_or(""));
                let raw_resume_text = latest_resume_by_candidate
                    .get(&profile.id)
                    .and_then(|t| t.as_deref())
                    .unwrap_or("");
                let plain_resume = strip_markdown(raw_resume_text);
                let norm_resume = normalize_for_search(&plain_resume);

                insert_fts_stmt.execute(params![
                    &profile.id,
                    full_name,
                    profile.email.as_deref().unwrap_or(""),
                    norm_title,
                    norm_tags,
                    norm_resume,
                ])?;
            }
        }

        Ok(())
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>> {
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT t.id, t.name, COUNT(cp.id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id AND ct.deleted_at IS NULL
            LEFT JOIN candidate_profiles cp ON cp.id = ct.candidate_profile_id AND cp.deleted_at IS NULL
            WHERE t.deleted_at IS NULL
            GROUP BY t.id
            ORDER BY candidate_count DESC, t.name COLLATE NOCASE ASC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TagRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                candidate_count: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    pub fn create_tag(&self, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        let conn = self.try_write_conn()?;
        conn.execute(
            "INSERT INTO tags (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![&id, trimmed, &now],
        )?;
        let tag = conn.query_row(
            "SELECT id, name, 0, created_at FROM tags WHERE id = ?1 AND deleted_at IS NULL",
            params![&id],
            |row| {
                Ok(TagRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    candidate_count: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )?;
        Ok(tag)
    }

    pub fn update_tag(&self, id: &str, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE tags SET name = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![trimmed, &now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Tags, id)?;

        let candidate_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1 AND deleted_at IS NULL",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Self::rebuild_candidate_tags_csv_batch_conn(&tx, &candidate_ids, &now)?;

        let updated = tx.query_row(
            r#"
            SELECT t.id, t.name, COUNT(cp.id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id AND ct.deleted_at IS NULL
            LEFT JOIN candidate_profiles cp ON cp.id = ct.candidate_profile_id AND cp.deleted_at IS NULL
            WHERE t.id = ?1 AND t.deleted_at IS NULL
            GROUP BY t.id
            "#,
            params![id],
            |row| {
                Ok(TagRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    candidate_count: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_tag(&self, id: &str) -> Result<()> {
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let candidate_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1 AND deleted_at IS NULL",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let affected = tx.execute(
            "UPDATE tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Tags, id)?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE tag_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateTags.as_str(), id],
        )?;
        tx.execute(
            "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE tag_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        Self::rebuild_candidate_tags_csv_batch_conn(&tx, &candidate_ids, &now)?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NewCandidateProfile;

    #[test]
    fn update_candidate_source_rejects_renaming_direct_key() -> Result<()> {
        let db = Database::open_in_memory()?;
        let sources = db.list_candidate_sources()?;
        let direct = sources
            .iter()
            .find(|s| s.key == "direct")
            .expect("default 'direct' source must exist");

        let err = db
            .update_candidate_source(&direct.id, "Referral")
            .expect_err("renaming direct source key must fail");
        assert!(
            err.to_string().contains("Direct"),
            "unexpected error: {err}"
        );

        let direct_after = db
            .list_candidate_sources()?
            .into_iter()
            .find(|s| s.id == direct.id)
            .expect("direct source must still exist");
        assert_eq!(direct_after.key, "direct");
        assert_eq!(direct_after.label, direct.label);

        // Updating label formatting that preserves the 'direct' key should succeed.
        let updated = db.update_candidate_source(&direct.id, "direct")?;
        assert_eq!(updated.key, "direct");
        assert_eq!(updated.label, "direct");
        Ok(())
    }

    #[test]
    fn batch_tag_rename_and_delete_update_profiles_conflicts_and_fts() -> Result<()> {
        let db = Database::open_in_memory()?;
        let c1 = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".to_string(),
            last_name: "Dev".to_string(),
            tags: Some("Rust, SQL".to_string()),
            ..Default::default()
        })?;
        let c2 = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".to_string(),
            last_name: "Ops".to_string(),
            tags: Some("Rust".to_string()),
            ..Default::default()
        })?;
        let c3 = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Carol".to_string(),
            last_name: "PM".to_string(),
            tags: Some("Strategy".to_string()),
            ..Default::default()
        })?;

        db.add_resume(&c1.id, "alice.pdf", "", Some(12), Some("Systems work"))?;

        // Mark c1 and c3 as synced with a conflict on c1 to verify batch invalidation.
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE candidate_profiles SET sync_seq = 42 WHERE id IN (?1, ?2, ?3)",
                params![&c1.id, &c2.id, &c3.id],
            )?;
            conn.execute(
                "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at) VALUES ('candidate_profiles', ?1, 'test', '2026-01-01T00:00:00.000000Z')",
                params![&c1.id],
            )?;
        }

        let rust_tag = db
            .list_tags()?
            .into_iter()
            .find(|t| t.name == "Rust")
            .expect("Rust tag should exist");

        let renamed = db.update_tag(&rust_tag.id, "RustLang")?;
        assert_eq!(renamed.name, "RustLang");
        assert_eq!(renamed.candidate_count, 2);

        let c1_after_rename = db.get_candidate_profile(&c1.id)?.unwrap();
        let c2_after_rename = db.get_candidate_profile(&c2.id)?.unwrap();
        let c3_after_rename = db.get_candidate_profile(&c3.id)?.unwrap();
        assert_eq!(c1_after_rename.tags.as_deref(), Some("RustLang, SQL"));
        assert_eq!(c2_after_rename.tags.as_deref(), Some("RustLang"));
        assert_eq!(c3_after_rename.tags.as_deref(), Some("Strategy"));

        {
            let conn = db.read_conn();
            let c1_seq: i64 = conn.query_row(
                "SELECT sync_seq FROM candidate_profiles WHERE id = ?1",
                params![&c1.id],
                |r| r.get(0),
            )?;
            let c3_seq: i64 = conn.query_row(
                "SELECT sync_seq FROM candidate_profiles WHERE id = ?1",
                params![&c3.id],
                |r| r.get(0),
            )?;
            let conflict_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sync_conflicts WHERE table_name = 'candidate_profiles' AND record_id = ?1",
                params![&c1.id],
                |r| r.get(0),
            )?;
            let fts_tags: String = conn.query_row(
                "SELECT tags FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![&c1.id],
                |r| r.get(0),
            )?;
            let fts_resume: String = conn.query_row(
                "SELECT resume_text FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![&c1.id],
                |r| r.get(0),
            )?;
            assert_eq!(c1_seq, 0);
            assert_eq!(c3_seq, 42);
            assert_eq!(conflict_count, 0);
            assert!(fts_tags.contains("RustLang"), "fts tags: {fts_tags}");
            assert!(fts_resume.contains("Systems"), "fts resume: {fts_resume}");
        }

        // Delete the renamed tag; c1 keeps SQL, c2 drops to None.
        db.delete_tag(&rust_tag.id)?;
        assert_eq!(
            db.get_candidate_profile(&c1.id)?.unwrap().tags.as_deref(),
            Some("SQL")
        );
        assert_eq!(db.get_candidate_profile(&c2.id)?.unwrap().tags, None);

        let fts_tags_after_delete: String = db.read_conn().query_row(
            "SELECT tags FROM candidate_search_fts WHERE candidate_profile_id = ?1",
            params![&c1.id],
            |r| r.get(0),
        )?;
        assert!(!fts_tags_after_delete.contains("RustLang"));
        assert!(fts_tags_after_delete.contains("SQL"));
        Ok(())
    }
}
