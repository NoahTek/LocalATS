use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use crate::db::Database;
use crate::models::{CandidateProfile, NewCandidateProfile, UpdateCandidateProfile};

use super::map_candidate_profile_row;

fn normalize_optional_email(email: Option<&str>) -> Option<String> {
    email
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_lowercase)
}

impl Database {
    pub fn create_candidate_profile(&self, p: &NewCandidateProfile) -> Result<CandidateProfile> {
        let conn = self.write_conn();
        let source = p.source.clone().unwrap_or_else(|| "direct".to_string());
        let normalized_email = normalize_optional_email(p.email.as_deref());

        conn.execute(
            r#"
            INSERT INTO candidate_profiles (first_name, last_name, email, phone, linkedin_url, current_company, current_title, location, highest_education, educations_json, total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, source, tags, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
            "#,
            params![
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
                p.tags,
                p.notes,
            ],
        )?;

        let id = conn.last_insert_rowid();
        Self::sync_candidate_tags_from_profile_conn(&conn, id)?;
        Self::sync_candidate_fts_conn(&conn, id)?;
        drop(conn);
        self.get_candidate_profile(id)?
            .context("Newly created candidate profile not found")
    }

    pub fn update_candidate_profile(
        &self,
        id: i64,
        patch: &UpdateCandidateProfile,
    ) -> Result<CandidateProfile> {
        let conn = self.write_conn();
        let source = patch
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
            .to_string();

        let status = patch
            .status
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        let normalized_email = normalize_optional_email(patch.email.as_deref());

        let affected = conn.execute(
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
                tags = ?17,
                notes = ?18,
                status = COALESCE(?19, status),
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?20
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
                patch.tags,
                patch.notes,
                status,
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Candidate profile {} not found", id);
        }

        Self::sync_candidate_tags_from_profile_conn(&conn, id)?;
        Self::sync_candidate_fts_conn(&conn, id)?;
        drop(conn);
        self.get_candidate_profile(id)?
            .context("Updated candidate profile not found")
    }

    pub fn delete_candidate_profile(&self, id: i64) -> Result<Vec<String>> {
        let conn = self.write_conn();
        let mut stmt = conn.prepare(
            "SELECT file_path FROM candidate_resumes WHERE candidate_profile_id = ?1",
        )?;
        let resume_paths = stmt
            .query_map(params![id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        let affected = conn.execute("DELETE FROM candidate_profiles WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Candidate profile {} not found", id);
        }

        Ok(resume_paths)
    }

    pub fn get_candidate_profile(&self, id: i64) -> Result<Option<CandidateProfile>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                   source, tags, notes, created_at, updated_at, location, highest_education, educations_json,
                   total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, status
            FROM candidate_profiles WHERE id = ?1
            "#,
        )?;

        let profile = stmt.query_row(params![id], map_candidate_profile_row).optional()?;
        Ok(profile)
    }

    pub fn get_candidate_by_email(&self, email: &str) -> Result<Option<CandidateProfile>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                   source, tags, notes, created_at, updated_at, location, highest_education, educations_json,
                   total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, status
            FROM candidate_profiles WHERE lower(email) = lower(?1)
            "#,
        )?;

        let profile = stmt
            .query_row(params![email], map_candidate_profile_row)
            .optional()?;
        Ok(profile)
    }

    pub fn list_candidate_profiles(&self, source_filter: Option<&str>) -> Result<Vec<CandidateProfile>> {
        let conn = self.read_conn();
        let mut profiles = Vec::new();

        if let Some(src) = source_filter {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                       source, tags, notes, created_at, updated_at, location, highest_education, educations_json,
                       total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, status
                FROM candidate_profiles
                WHERE source = ?1 AND status = 'active'
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map(params![src], map_candidate_profile_row)?;
            for p in rows {
                profiles.push(p?);
            }
        } else {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                       source, tags, notes, created_at, updated_at, location, highest_education, educations_json,
                       total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, status
                FROM candidate_profiles
                WHERE status = 'active'
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map([], map_candidate_profile_row)?;
            for p in rows {
                profiles.push(p?);
            }
        }

        Ok(profiles)
    }
}
