use anyhow::Result;
use rusqlite::params;
use std::collections::HashSet;

use super::{now_sync_timestamp, sync, Database};
use crate::services::skills::{
    normalize_tag_list_with_aliases, CustomSkillAlias, SkillCategory, SkillTaxonomy,
};

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Custom Skill Aliases & Re-tagging
    // ─────────────────────────────────────────────────────────────

    /// Insert or update a custom recruiter-defined skill alias.
    pub fn upsert_skill_alias(
        &self,
        surface_form: &str,
        canonical_name: &str,
        category: SkillCategory,
    ) -> Result<()> {
        let sf = surface_form.trim().to_lowercase();
        let canonical = canonical_name.trim();
        if sf.is_empty() || canonical.is_empty() {
            anyhow::bail!("surface_form and canonical_name must not be empty");
        }
        let now = now_sync_timestamp();
        let conn = self.try_write_conn()?;
        conn.execute(
            "INSERT INTO skill_aliases (surface_form, canonical_name, category, updated_at, deleted_at, sync_seq)
             VALUES (?1, ?2, ?3, ?4, NULL, 0)
             ON CONFLICT(surface_form) DO UPDATE SET
                 canonical_name = excluded.canonical_name,
                 category = excluded.category,
                 updated_at = excluded.updated_at,
                 deleted_at = NULL,
                 sync_seq = 0",
            params![sf, canonical, category.as_str(), now],
        )?;
        sync::clear_sync_conflict_for_row(&conn, crate::models::SyncTable::SkillAliases, &sf)?;
        Ok(())
    }

    /// List all custom skill aliases ordered by surface_form.
    pub fn list_skill_aliases(&self) -> Result<Vec<CustomSkillAlias>> {
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(
            "SELECT surface_form, canonical_name, category
             FROM skill_aliases
             WHERE deleted_at IS NULL
             ORDER BY surface_form ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let cat_str: String = row.get(2)?;
            Ok(CustomSkillAlias {
                surface_form: row.get(0)?,
                canonical_name: row.get(1)?,
                category: SkillCategory::from_str_lossy(&cat_str),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Soft-delete a custom skill alias by its surface form.
    pub fn delete_skill_alias(&self, surface_form: &str) -> Result<bool> {
        let sf = surface_form.trim().to_lowercase();
        let now = now_sync_timestamp();
        let conn = self.try_write_conn()?;
        let affected = conn.execute(
            "UPDATE skill_aliases SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE surface_form = ?2 AND deleted_at IS NULL",
            params![now, sf],
        )?;
        if affected > 0 {
            sync::clear_sync_conflict_for_row(&conn, crate::models::SyncTable::SkillAliases, &sf)?;
        }
        Ok(affected > 0)
    }

    /// Re-extracts normalized skill tags from each candidate's latest resume
    /// (or normalizes existing tags when no resume is attached), fills missing
    /// title/company without overwriting manual edits, and refreshes tags & FTS5.
    /// Processes candidates in bounded keyset-paginated batches and returns the
    /// number of candidate profiles updated.
    pub fn retag_all_candidates(&self) -> Result<usize> {
        const RETAG_BATCH_SIZE: usize = 200;

        let aliases = self.list_skill_aliases()?;
        let taxonomy = SkillTaxonomy::global();

        type RetagCandidateRow = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        type RetagCandidateDiff = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        );

        let mut last_id: Option<String> = None;
        let mut updated = 0_usize;

        loop {
            let rows: Vec<RetagCandidateRow> = {
                let conn = self.try_read_conn()?;
                if let Some(after_id) = last_id.as_deref() {
                    let mut stmt = conn.prepare(
                        r#"
                        SELECT cp.id, cp.updated_at, cp.tags, cp.current_title, cp.current_company, (
                            SELECT cr.raw_text FROM candidate_resumes cr
                            WHERE cr.candidate_profile_id = cp.id
                              AND cr.deleted_at IS NULL
                            ORDER BY cr.uploaded_at DESC, cr.id DESC
                            LIMIT 1
                        ) AS latest_text
                        FROM candidate_profiles cp
                        WHERE cp.deleted_at IS NULL
                          AND cp.id > ?1
                        ORDER BY cp.id ASC
                        LIMIT ?2
                        "#,
                    )?;
                    let mapped =
                        stmt.query_map(params![after_id, RETAG_BATCH_SIZE as i64], |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        })?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                } else {
                    let mut stmt = conn.prepare(
                        r#"
                        SELECT cp.id, cp.updated_at, cp.tags, cp.current_title, cp.current_company, (
                            SELECT cr.raw_text FROM candidate_resumes cr
                            WHERE cr.candidate_profile_id = cp.id
                              AND cr.deleted_at IS NULL
                            ORDER BY cr.uploaded_at DESC, cr.id DESC
                            LIMIT 1
                        ) AS latest_text
                        FROM candidate_profiles cp
                        WHERE cp.deleted_at IS NULL
                        ORDER BY cp.id ASC
                        LIMIT ?1
                        "#,
                    )?;
                    let mapped = stmt.query_map(params![RETAG_BATCH_SIZE as i64], |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    })?;
                    mapped.collect::<rusqlite::Result<Vec<_>>>()?
                }
            };

            if rows.is_empty() {
                break;
            }
            let batch_len = rows.len();
            last_id = rows.last().map(|r| r.0.clone());

            // Compute diffs outside any database lock
            let mut diffs: Vec<RetagCandidateDiff> = Vec::new();
            for (
                cid,
                expected_updated_at,
                existing_tags,
                existing_title,
                existing_company,
                raw_text,
            ) in rows
            {
                let mut merged = Vec::new();
                let mut seen = HashSet::new();
                let mut new_title = existing_title.clone();
                let mut new_company = existing_company.clone();

                if let Some(text) = raw_text.as_deref() {
                    for tag in taxonomy.extract_skills_with_aliases(text, &aliases) {
                        if seen.insert(tag.to_lowercase()) {
                            merged.push(tag);
                        }
                    }
                    let parsed = crate::services::resume::parse_candidate_metadata_with_aliases(
                        text, "", &aliases,
                    );
                    if existing_title
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .is_none()
                    {
                        new_title = parsed.current_title;
                    }
                    if existing_company
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .is_none()
                    {
                        new_company = parsed.current_company;
                    }
                } else if let Some(existing) = existing_tags.as_deref() {
                    for tag in normalize_tag_list_with_aliases(existing, &aliases) {
                        if seen.insert(tag.to_lowercase()) {
                            merged.push(tag);
                        }
                    }
                }

                let new_tags = if merged.is_empty() {
                    None
                } else {
                    Some(merged.join(", "))
                };

                if new_tags != existing_tags
                    || new_title != existing_title
                    || new_company != existing_company
                {
                    diffs.push((cid, expected_updated_at, new_tags, new_title, new_company));
                }
            }

            if !diffs.is_empty() {
                let mut conn = self.try_write_conn()?;
                let tx = conn.transaction()?;
                let now = now_sync_timestamp();

                for (cid, expected_updated_at, new_tags, new_title, new_company) in diffs {
                    let rows_affected = tx.execute(
                        "UPDATE candidate_profiles
                         SET tags = ?1, current_title = ?2, current_company = ?3, updated_at = ?4, sync_seq = 0
                         WHERE id = ?5 AND deleted_at IS NULL AND updated_at = ?6",
                        params![
                            new_tags,
                            new_title,
                            new_company,
                            &now,
                            &cid,
                            &expected_updated_at
                        ],
                    )?;
                    if rows_affected == 1 {
                        updated += 1;
                        sync::clear_sync_conflict_for_row(
                            &tx,
                            crate::models::SyncTable::CandidateProfiles,
                            &cid,
                        )?;
                        Self::sync_candidate_tags_from_profile_conn(&tx, &cid)?;
                        Self::sync_candidate_fts_conn(&tx, &cid)?;
                    }
                }

                tx.commit()?;
            }

            if batch_len < RETAG_BATCH_SIZE {
                break;
            }
        }

        Ok(updated)
    }
}
