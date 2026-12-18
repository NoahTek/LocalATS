mod calendar;
mod candidates;
mod clients;
mod jobs;
mod notes;
mod tags_sources;

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::get_app_data_dir;
use crate::services::resume::{normalize_for_search, strip_markdown};
use crate::services::skills::{
    normalize_tag_list_with_aliases, CustomSkillAlias, SkillCategory, SkillTaxonomy,
};

pub const DEFAULT_SCHEMA: &str = include_str!("schema.sql");

#[derive(Clone)]
pub struct Database {
    pub(super) writer: Arc<Mutex<Connection>>,
    pub(super) reader: Arc<Mutex<Connection>>,
}
impl Database {
    pub fn new(conn: Connection) -> Result<Self> {
        let _ = conn.busy_timeout(Duration::from_secs(5));
        let writer = Arc::new(Mutex::new(conn));
        let db = Self {
            reader: Arc::clone(&writer),
            writer,
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let writer = Connection::open(path)
            .with_context(|| format!("Failed to open SQLite database at {:?}", path))?;
        writer.busy_timeout(Duration::from_secs(5))?;
        let writer = Arc::new(Mutex::new(writer));
        let init_db = Self {
            reader: Arc::clone(&writer),
            writer,
        };
        init_db.init_schema()?;

        let reader = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .with_context(|| format!("Failed to open SQLite reader connection at {:?}", path))?;
        reader.busy_timeout(Duration::from_secs(5))?;
        reader.execute_batch("PRAGMA query_only = ON;")?;

        Ok(Self {
            writer: init_db.writer,
            reader: Arc::new(Mutex::new(reader)),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .context("Failed to open in-memory SQLite database")?;
        Self::new(conn)
    }

    pub fn open_default() -> Result<Self> {
        let mut dir = get_app_data_dir();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create application data directory at {:?}", dir))?;
        dir.push("local_ats.db");
        Self::open(dir)
    }

    pub(super) fn write_conn(&self) -> MutexGuard<'_, Connection> {
        self.writer.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn read_conn(&self) -> MutexGuard<'_, Connection> {
        self.reader.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn init_schema(&self) -> Result<()> {
        let conn = self.write_conn();
        // PRAGMA journal_mode returns a row (e.g. "wal" or "memory"), so consume via query_row.
        let _ = conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()));
        conn.execute("PRAGMA foreign_keys = ON", [])?;
        conn.execute("PRAGMA synchronous = NORMAL", [])?;

        conn.execute_batch(DEFAULT_SCHEMA)
            .context("Failed to execute initial database schema")?;

        // Safe migration for existing databases created before parse_method existed
        let _ = conn.execute(
            "ALTER TABLE candidate_resumes ADD COLUMN parse_method TEXT NOT NULL DEFAULT 'digital'",
            [],
        );

        // Safe migration for calendar_events.notes -> description
        let _ = conn.execute(
            "ALTER TABLE calendar_events RENAME COLUMN notes TO description",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE clients ADD COLUMN default_pipeline_stages TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE jobs ADD COLUMN fee_percentage REAL",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN source_id INTEGER REFERENCES candidate_sources(id)",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE client_notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE job_notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE event_notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN location TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN highest_education TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN educations_json TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN total_experience_years REAL",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN status TEXT NOT NULL DEFAULT 'active'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN experiences_json TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN additional_links_json TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN certifications_json TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN languages_json TEXT",
            [],
        );
        // Backfill any existing candidate_profiles.source strings into candidate_sources and link source_id
        let _ = conn.execute(
            r#"
            INSERT OR IGNORE INTO candidate_sources (key, label, is_default)
            SELECT DISTINCT source, source, 0
            FROM candidate_profiles
            WHERE source IS NOT NULL AND TRIM(source) != ''
            "#,
            [],
        );
        let _ = conn.execute(
            "UPDATE candidate_profiles SET email = NULL WHERE email IS NOT NULL AND trim(email) = ''",
            [],
        );

        let _ = conn.execute(
            r#"
            UPDATE candidate_profiles
            SET source_id = (
                SELECT id FROM candidate_sources WHERE candidate_sources.key = candidate_profiles.source
            )
            WHERE source_id IS NULL
            "#,
            [],
        );

        // Drop legacy FTS insert/update triggers that wrote un-normalized tokens
        // (Rust sync_candidate_fts_conn handles normalized FTS5 indexing directly).
        conn.execute_batch(
            r#"
            DROP TRIGGER IF EXISTS trg_candidate_profiles_insert;
            DROP TRIGGER IF EXISTS trg_candidate_profiles_update;
            DROP TRIGGER IF EXISTS trg_candidate_resumes_insert;
            DROP TRIGGER IF EXISTS trg_candidate_resumes_update;
            "#,
        )?;

        // One-time backfill for existing databases before user_version = 1
        let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version < 1 {
            let ids: Vec<i64> = {
                let mut stmt = conn.prepare("SELECT id FROM candidate_profiles")?;
                let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            if !ids.is_empty() {
                conn.execute_batch("BEGIN")?;
                for cid in ids {
                    Self::sync_candidate_fts_conn(&conn, cid)?;
                    Self::sync_candidate_tags_from_profile_conn(&conn, cid)?;
                }
                conn.execute_batch("COMMIT")?;
            }
            conn.execute_batch("PRAGMA user_version = 1")?;
        }
        Ok(())
    }

    fn sync_candidate_fts_conn(conn: &Connection, candidate_profile_id: i64) -> Result<()> {
        type FtsProfileRow = (String, String, Option<String>, Option<String>, Option<String>);
        let row: Option<FtsProfileRow> = conn
            .query_row(
                r#"
                SELECT first_name, last_name, email, current_title, tags
                FROM candidate_profiles WHERE id = ?1
                "#,
                params![candidate_profile_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        let Some((first_name, last_name, email, current_title, tags)) = row else {
            return Ok(());
        };

        let raw_resume_text: Option<String> = conn
            .query_row(
                r#"
                SELECT raw_text FROM candidate_resumes
                WHERE candidate_profile_id = ?1
                ORDER BY uploaded_at DESC, id DESC
                LIMIT 1
                "#,
                params![candidate_profile_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let full_name = format!("{} {}", first_name, last_name).trim().to_string();
        let norm_title = normalize_for_search(current_title.as_deref().unwrap_or(""));
        let norm_tags = normalize_for_search(tags.as_deref().unwrap_or(""));
        let plain_resume = strip_markdown(raw_resume_text.as_deref().unwrap_or(""));
        let norm_resume = normalize_for_search(&plain_resume);

        conn.execute(
            "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
            params![candidate_profile_id],
        )?;
        conn.execute(
            r#"
            INSERT INTO candidate_search_fts (candidate_profile_id, full_name, email, current_title, tags, resume_text)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                candidate_profile_id,
                full_name,
                email.unwrap_or_default(),
                norm_title,
                norm_tags,
                norm_resume,
            ],
        )?;
        Ok(())
    }

    /// Read a persisted application setting by key.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.read_conn();
        let val = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    /// Persist an application setting key-value pair.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Update extracted raw_text and parse_method for a stored resume and sync FTS5.
    pub fn update_resume_raw_text(
        &self,
        resume_id: i64,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let conn = self.write_conn();
        let candidate_profile_id: i64 = conn.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1",
            params![resume_id],
            |row| row.get(0),
        )?;
        conn.execute(
            "UPDATE candidate_resumes SET raw_text = ?1, parse_method = ?2 WHERE id = ?3",
            params![raw_text, parse_method, resume_id],
        )?;
        Self::sync_candidate_fts_conn(&conn, candidate_profile_id)?;
        Ok(())
    }

    /// Update stored file metadata, extracted raw_text, and parse_method for a resume and sync FTS5.
    pub fn update_resume_file_and_text(
        &self,
        resume_id: i64,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let conn = self.write_conn();
        let candidate_profile_id: i64 = conn.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1",
            params![resume_id],
            |row| row.get(0),
        )?;
        conn.execute(
            "UPDATE candidate_resumes SET file_name = ?1, file_path = ?2, file_size = ?3, raw_text = ?4, parse_method = ?5 WHERE id = ?6",
            params![file_name, file_path, file_size, raw_text, parse_method, resume_id],
        )?;
        Self::sync_candidate_fts_conn(&conn, candidate_profile_id)?;
        Ok(())
    }

    /// Update parse_method for a stored resume.
    pub fn update_resume_parse_method(&self, resume_id: i64, parse_method: &str) -> Result<()> {
        let conn = self.write_conn();
        conn.execute(
            "UPDATE candidate_resumes SET parse_method = ?1 WHERE id = ?2",
            params![parse_method, resume_id],
        )?;
        Ok(())
    }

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
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO skill_aliases (surface_form, canonical_name, category)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(surface_form) DO UPDATE SET
                 canonical_name = excluded.canonical_name,
                 category = excluded.category",
            params![sf, canonical, category.as_str()],
        )?;
        Ok(())
    }

    /// List all custom skill aliases ordered by surface_form.
    pub fn list_skill_aliases(&self) -> Result<Vec<CustomSkillAlias>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT surface_form, canonical_name, category
             FROM skill_aliases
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

    /// Delete a custom skill alias by its surface form.
    pub fn delete_skill_alias(&self, surface_form: &str) -> Result<bool> {
        let sf = surface_form.trim().to_lowercase();
        let conn = self.write_conn();
        let affected = conn.execute(
            "DELETE FROM skill_aliases WHERE surface_form = ?1",
            params![sf],
        )?;
        Ok(affected > 0)
    }

    /// Re-extracts normalized skill tags from each candidate's latest resume
    /// (or normalizes existing tags when no resume is attached), fills missing
    /// title/company without overwriting manual edits, and refreshes tags & FTS5.
    /// Returns the number of candidate profiles updated.
    pub fn retag_all_candidates(&self) -> Result<usize> {
        let aliases = self.list_skill_aliases()?;
        let mut conn = self.write_conn();

        type RetagCandidateRow = (i64, Option<String>, Option<String>, Option<String>, Option<String>);
        let rows: Vec<RetagCandidateRow> = {
            let mut stmt = conn.prepare(
                r#"
                SELECT cp.id, cp.tags, cp.current_title, cp.current_company, (
                    SELECT cr.raw_text FROM candidate_resumes cr
                    WHERE cr.candidate_profile_id = cp.id
                    ORDER BY cr.uploaded_at DESC, cr.id DESC
                    LIMIT 1
                ) AS latest_text
                FROM candidate_profiles cp
                "#,
            )?;
            let mapped = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let taxonomy = SkillTaxonomy::global();
        let tx = conn.transaction()?;
        let mut updated = 0usize;

        for (cid, existing_tags, existing_title, existing_company, raw_text) in rows {
            let mut merged = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut new_title = existing_title.clone();
            let mut new_company = existing_company.clone();

            if let Some(text) = raw_text.as_deref() {
                for tag in taxonomy.extract_skills_with_aliases(text, &aliases) {
                    if seen.insert(tag.to_lowercase()) {
                        merged.push(tag);
                    }
                }
                let parsed = crate::services::resume::parse_candidate_metadata_with_aliases(
                    text,
                    "",
                    &aliases,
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
                tx.execute(
                    "UPDATE candidate_profiles
                     SET tags = ?1, current_title = ?2, current_company = ?3, updated_at = CURRENT_TIMESTAMP
                     WHERE id = ?4",
                    params![new_tags, new_title, new_company, cid],
                )?;
                Self::sync_candidate_tags_from_profile_conn(&tx, cid)?;
                Self::sync_candidate_fts_conn(&tx, cid)?;
                updated += 1;
            }
        }

        tx.commit()?;
        Ok(updated)
    }
}
