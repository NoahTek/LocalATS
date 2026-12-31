use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::db::Database;
use crate::models::{CandidateProfile, NewCandidateProfile, UpdateCandidateProfile};

use super::{map_candidate_profile_row, CANDIDATE_PROFILE_COLS};

fn normalize_optional_email(email: Option<&str>) -> Option<String> {
    email
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_lowercase)
}

impl Database {
    fn resolve_or_create_source_id_conn(conn: &Connection, source: &str) -> Result<String> {
        let trimmed = source.trim();
        let key = if trimmed.is_empty() {
            "direct"
        } else {
            trimmed
        };
        let existing: Option<String> = conn
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = ?1 AND deleted_at IS NULL",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = existing {
            return Ok(id);
        }
        let id = crate::db::new_uuid_v7();
        let now = crate::db::now_sync_timestamp();
        conn.execute(
            "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
            params![&id, key, key, &now],
        )?;
        Ok(id)
    }

    pub(in crate::db) fn get_candidate_profile_conn(
        conn: &Connection,
        id: &str,
    ) -> Result<Option<CandidateProfile>> {
        let sql = format!("SELECT {CANDIDATE_PROFILE_COLS} FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&sql)?;
        let profile = stmt
            .query_row(params![id], map_candidate_profile_row)
            .optional()?;
        Ok(profile)
    }

    pub fn create_candidate_profile(&self, p: &NewCandidateProfile) -> Result<CandidateProfile> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let source = p
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
            .to_string();
        let source_id = Self::resolve_or_create_source_id_conn(&tx, &source)?;
        let normalized_email = normalize_optional_email(p.email.as_deref());

        let id = crate::db::new_uuid_v7();
        let now = crate::db::now_sync_timestamp();
        tx.execute(
            r#"
            INSERT INTO candidate_profiles (id, first_name, last_name, email, phone, linkedin_url, current_company, current_title, location, highest_education, educations_json, total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, source, source_id, tags, notes, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?21)
            "#,
            params![
                &id,
                p.first_name,
                p.last_name,
                normalized_email,
                p.phone,
                p.linkedin_url,
                p.current_company,
                p.current_title,
                p.location,
                p.highest_education,
                p.educations_json,
                p.total_experience_years,
                p.experiences_json,
                p.additional_links_json,
                p.certifications_json,
                p.languages_json,
                source,
                source_id,
                p.tags,
                p.notes,
                &now,
            ],
        )?;

        Self::sync_candidate_tags_from_profile_conn(&tx, &id)?;
        Self::sync_candidate_fts_conn(&tx, &id)?;
        let profile = Self::get_candidate_profile_conn(&tx, &id)?
            .context("Newly created candidate profile not found")?;
        tx.commit()?;
        Ok(profile)
    }

    pub(crate) fn update_candidate_profile_conn(
        tx: &Connection,
        id: &str,
        patch: &UpdateCandidateProfile,
    ) -> Result<CandidateProfile> {
        let now = crate::db::now_sync_timestamp();
        let source = patch
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
            .to_string();
        let source_id = Self::resolve_or_create_source_id_conn(tx, &source)?;

        let status = patch
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let normalized_email = normalize_optional_email(patch.email.as_deref());

        let affected = tx.execute(
            r#"
            UPDATE candidate_profiles
            SET first_name = ?1,
                last_name = ?2,
                email = ?3,
                phone = ?4,
                linkedin_url = ?5,
                current_company = ?6,
                current_title = ?7,
                location = ?8,
                highest_education = ?9,
                educations_json = ?10,
                total_experience_years = ?11,
                experiences_json = ?12,
                additional_links_json = ?13,
                certifications_json = ?14,
                languages_json = ?15,
                source = ?16,
                source_id = ?17,
                tags = ?18,
                notes = ?19,
                status = COALESCE(?20, status),
                updated_at = ?21,
                sync_seq = 0
            WHERE id = ?22 AND deleted_at IS NULL
            "#,
            params![
                patch.first_name.trim(),
                patch.last_name.trim(),
                normalized_email,
                patch.phone,
                patch.linkedin_url,
                patch.current_company,
                patch.current_title,
                patch.location,
                patch.highest_education,
                patch.educations_json,
                patch.total_experience_years,
                patch.experiences_json,
                patch.additional_links_json,
                patch.certifications_json,
                patch.languages_json,
                source,
                source_id,
                patch.tags,
                patch.notes,
                status,
                &now,
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Candidate profile {} not found", id);
        }
        crate::db::sync::clear_sync_conflict_for_row(
            tx,
            crate::models::SyncTable::CandidateProfiles,
            id,
        )?;

        Self::sync_candidate_tags_from_profile_conn(tx, id)?;
        Self::sync_candidate_fts_conn(tx, id)?;
        Self::get_candidate_profile_conn(tx, id)?.context("Updated candidate profile not found")
    }

    pub fn update_candidate_profile(
        &self,
        id: &str,
        patch: &UpdateCandidateProfile,
    ) -> Result<CandidateProfile> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let profile = Self::update_candidate_profile_conn(&tx, id, patch)?;
        tx.commit()?;
        Ok(profile)
    }

    pub fn delete_candidate_profile(&self, id: &str) -> Result<Vec<String>> {
        let now = crate::db::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let resume_paths = {
            let mut stmt = tx.prepare(
                "SELECT file_path FROM candidate_resumes WHERE candidate_profile_id = ?1 AND deleted_at IS NULL",
            )?;
            let paths = stmt
                .query_map(params![id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            paths
        };

        let affected = tx.execute(
            "UPDATE candidate_profiles SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Candidate profile {} not found", id);
        }
        crate::db::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateProfiles,
            id,
        )?;

        // Clear quarantined conflicts for cascaded child records before soft-deleting them
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_resumes WHERE candidate_profile_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateResumes.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_notes WHERE candidate_profile_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateNotes.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT candidate_profile_id || ':' || tag_id FROM candidate_tags WHERE candidate_profile_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CandidateTags.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM job_applications WHERE candidate_profile_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::JobApplications.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM event_notes WHERE calendar_event_id IN (SELECT id FROM calendar_events WHERE candidate_profile_id = ?2) AND deleted_at IS NULL)",
            params![crate::models::SyncTable::EventNotes.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM calendar_events WHERE candidate_profile_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CalendarEvents.as_str(), id],
        )?;

        // Soft-delete cascade for child records belonging to this candidate
        tx.execute(
            "UPDATE candidate_resumes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE candidate_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE candidate_tags SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE job_applications SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE event_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE calendar_event_id IN (SELECT id FROM calendar_events WHERE candidate_profile_id = ?2) AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE calendar_events SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE candidate_profile_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;

        // trg_candidate_profiles_delete only fires on hard DELETE, so remove from FTS explicitly.
        Self::sync_candidate_fts_conn(&tx, id)?;

        tx.commit()?;
        Ok(resume_paths)
    }

    pub fn get_candidate_profile(&self, id: &str) -> Result<Option<CandidateProfile>> {
        let conn = self.try_read_conn()?;
        Self::get_candidate_profile_conn(&conn, id)
    }

    pub fn get_candidate_by_email(&self, email: &str) -> Result<Option<CandidateProfile>> {
        let conn = self.try_read_conn()?;
        let sql = format!(
            "SELECT {CANDIDATE_PROFILE_COLS} FROM candidate_profiles WHERE lower(email) = lower(?1) AND deleted_at IS NULL"
        );
        let mut stmt = conn.prepare(&sql)?;

        let profile = stmt
            .query_row(params![email], map_candidate_profile_row)
            .optional()?;
        Ok(profile)
    }

    pub fn list_candidate_profiles(
        &self,
        source_filter: Option<&str>,
    ) -> Result<Vec<CandidateProfile>> {
        let conn = self.try_read_conn()?;
        let mut profiles = Vec::new();

        if let Some(src) = source_filter {
            let sql = format!(
                "SELECT {CANDIDATE_PROFILE_COLS} FROM candidate_profiles WHERE source = ?1 AND status = 'active' AND deleted_at IS NULL ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![src], map_candidate_profile_row)?;
            for p in rows {
                profiles.push(p?);
            }
        } else {
            let sql = format!(
                "SELECT {CANDIDATE_PROFILE_COLS} FROM candidate_profiles WHERE status = 'active' AND deleted_at IS NULL ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_candidate_profile_row)?;
            for p in rows {
                profiles.push(p?);
            }
        }

        Ok(profiles)
    }
}
