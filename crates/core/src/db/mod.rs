mod calendar;
mod candidates;
mod clients;
mod jobs;
mod notes;
mod tags_sources;

use std::collections::{hash_map::Entry, HashMap, HashSet};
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
const CURRENT_SCHEMA_VERSION: i64 = 2;

const COLUMN_MIGRATIONS: &[(&str, &str, &str)] = &[
    ("candidate_resumes", "parse_method", "TEXT NOT NULL DEFAULT 'digital'"),
    ("clients", "default_pipeline_stages", "TEXT"),
    ("jobs", "fee_percentage", "REAL"),
    ("candidate_profiles", "source_id", "INTEGER REFERENCES candidate_sources(id)"),
    ("candidate_profiles", "location", "TEXT"),
    ("candidate_profiles", "highest_education", "TEXT"),
    ("candidate_profiles", "educations_json", "TEXT"),
    ("candidate_profiles", "total_experience_years", "REAL"),
    ("candidate_profiles", "status", "TEXT NOT NULL DEFAULT 'active'"),
    ("candidate_profiles", "experiences_json", "TEXT"),
    ("candidate_profiles", "additional_links_json", "TEXT"),
    ("candidate_profiles", "certifications_json", "TEXT"),
    ("candidate_profiles", "languages_json", "TEXT"),
    ("candidate_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    ("client_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    ("job_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    ("event_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
];

#[derive(Clone)]
pub struct Database {
    pub(super) writer: Arc<Mutex<Connection>>,
    pub(super) reader: Arc<Mutex<Connection>>,
}
impl Database {
    pub fn new(conn: Connection) -> Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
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
        self.writer
            .lock()
            .expect("Database writer mutex poisoned: a previous thread panicked while holding the write lock")
    }

    pub(super) fn read_conn(&self) -> MutexGuard<'_, Connection> {
        self.reader
            .lock()
            .expect("Database reader mutex poisoned: a previous thread panicked while holding the read lock")
    }

    fn get_table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
        let sql = format!("PRAGMA table_info(\"{table}\")");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        let mut cols = HashSet::new();
        for col in rows {
            cols.insert(col?.to_ascii_lowercase());
        }
        Ok(cols)
    }

    fn ensure_schema_columns(tx: &Connection) -> Result<()> {
        let cal_cols = Self::get_table_columns(tx, "calendar_events")?;
        if cal_cols.contains("notes") && !cal_cols.contains("description") {
            tx.execute(
                "ALTER TABLE calendar_events RENAME COLUMN notes TO description",
                [],
            )
            .context("Failed to rename calendar_events.notes to description")?;
        }

        let mut table_cols: HashMap<&'static str, HashSet<String>> = HashMap::new();
        for &(table, column, col_def) in COLUMN_MIGRATIONS {
            let cols = match table_cols.entry(table) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Self::get_table_columns(tx, table)?),
            };
            let col_lower = column.to_ascii_lowercase();
            if !cols.contains(&col_lower) {
                let sql = format!("ALTER TABLE {table} ADD COLUMN {column} {col_def}");
                tx.execute(&sql, [])
                    .with_context(|| format!("Failed to add column {table}.{column}"))?;
                cols.insert(col_lower);
            }
        }
        Ok(())
    }

    fn backfill_sources_and_emails(tx: &Connection) -> Result<()> {
        tx.execute(
            r#"
            INSERT OR IGNORE INTO candidate_sources (key, label, is_default)
            SELECT DISTINCT source, source, 0
            FROM candidate_profiles
            WHERE source IS NOT NULL AND TRIM(source) != ''
            "#,
            [],
        )
        .context("Failed to backfill candidate_sources from candidate_profiles")?;

        tx.execute(
            "UPDATE candidate_profiles SET email = NULL WHERE email IS NOT NULL AND trim(email) = ''",
            [],
        )
        .context("Failed to normalize blank candidate_profiles.email values")?;

        tx.execute(
            r#"
            UPDATE candidate_profiles
            SET source_id = (
                SELECT id FROM candidate_sources WHERE candidate_sources.key = candidate_profiles.source
            )
            WHERE source_id IS NULL
            "#,
            [],
        )
        .context("Failed to backfill candidate_profiles.source_id")?;

        Ok(())
    }

    fn backfill_candidate_fts_and_tags(tx: &Connection) -> Result<()> {
        let ids: Vec<i64> = {
            let mut stmt = tx.prepare("SELECT id FROM candidate_profiles")?;
            let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for cid in ids {
            Self::sync_candidate_fts_conn(tx, cid)?;
            Self::sync_candidate_tags_from_profile_conn(tx, cid)?;
        }
        Ok(())
    }

    pub fn init_schema(&self) -> Result<()> {
        let mut conn = self.write_conn();
        // PRAGMA journal_mode returns a row (e.g. "wal" or "memory"), so consume via query_row.
        let _ = conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()));
        conn.execute("PRAGMA foreign_keys = ON", [])?;
        conn.execute("PRAGMA synchronous = NORMAL", [])?;

        conn.execute_batch(DEFAULT_SCHEMA)
            .context("Failed to execute initial database schema")?;

        let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version < CURRENT_SCHEMA_VERSION {
            let tx = conn
                .transaction()
                .context("Failed to begin schema migration transaction")?;

            Self::ensure_schema_columns(&tx)?;

            // Drop legacy FTS insert/update triggers that wrote un-normalized tokens
            // (Rust sync_candidate_fts_conn handles normalized FTS5 indexing directly).
            tx.execute_batch(
                r#"
                DROP TRIGGER IF EXISTS trg_candidate_profiles_insert;
                DROP TRIGGER IF EXISTS trg_candidate_profiles_update;
                DROP TRIGGER IF EXISTS trg_candidate_resumes_insert;
                DROP TRIGGER IF EXISTS trg_candidate_resumes_update;
                "#,
            )
            .context("Failed to drop legacy FTS triggers")?;

            Self::backfill_sources_and_emails(&tx)?;

            if user_version < 1 {
                Self::backfill_candidate_fts_and_tags(&tx)?;
            }

            tx.execute_batch(&format!("PRAGMA user_version = {CURRENT_SCHEMA_VERSION};"))
                .context("Failed to update PRAGMA user_version")?;
            tx.commit()
                .context("Failed to commit schema migration transaction")?;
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
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let candidate_profile_id: i64 = tx.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1",
            params![resume_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "UPDATE candidate_resumes SET raw_text = ?1, parse_method = ?2 WHERE id = ?3",
            params![raw_text, parse_method, resume_id],
        )?;
        Self::sync_candidate_fts_conn(&tx, candidate_profile_id)?;
        tx.commit()?;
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
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let candidate_profile_id: i64 = tx.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1",
            params![resume_id],
            |row| row.get(0),
        )?;
        tx.execute(
            "UPDATE candidate_resumes SET file_name = ?1, file_path = ?2, file_size = ?3, raw_text = ?4, parse_method = ?5 WHERE id = ?6",
            params![file_name, file_path, file_size, raw_text, parse_method, resume_id],
        )?;
        Self::sync_candidate_fts_conn(&tx, candidate_profile_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Update parse_method for a stored resume.
    pub fn update_resume_parse_method(&self, resume_id: i64, parse_method: &str) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE candidate_resumes SET parse_method = ?1 WHERE id = ?2",
            params![parse_method, resume_id],
        )?;
        tx.commit()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::NewCandidateProfile;

    #[test]
    fn schema_alignment_email_index_and_user_version() -> Result<()> {
        let db = Database::open_in_memory()?;
        {
            let conn = db.write_conn();
            let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            assert_eq!(user_version, CURRENT_SCHEMA_VERSION);

            let event_note_cols = Database::get_table_columns(&conn, "event_notes")?;
            assert!(event_note_cols.contains("pinned"));

            let profile_cols = Database::get_table_columns(&conn, "candidate_profiles")?;
            assert!(profile_cols.contains("source_id"));

            let mut stmt = conn.prepare("PRAGMA index_list('candidate_profiles')")?;
            let index_names: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert!(index_names.iter().any(|n| n == "idx_candidate_profiles_email_lower"));
            assert!(
                !index_names.iter().any(|n| n.starts_with("sqlite_autoindex_candidate_profiles_")),
                "unexpected redundant autoindex on candidate_profiles: {index_names:?}"
            );
        }

        // Case-insensitive uniqueness still enforced by idx_candidate_profiles_email_lower
        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Ada".to_string(),
            last_name: "Lovelace".to_string(),
            email: Some("Ada@Example.com".to_string()),
            ..Default::default()
        })?;
        let dup = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Ada2".to_string(),
            last_name: "Lovelace2".to_string(),
            email: Some("ada@example.com".to_string()),
            ..Default::default()
        });
        assert!(dup.is_err(), "expected case-insensitive email uniqueness error");

        Ok(())
    }

    #[test]
    fn migrates_legacy_v0_database_transactionally() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            r#"
            CREATE TABLE clients (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL
            );
            CREATE TABLE jobs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                title TEXT NOT NULL
            );
            CREATE TABLE candidate_profiles (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                first_name TEXT NOT NULL,
                last_name TEXT NOT NULL,
                email TEXT,
                phone TEXT,
                linkedin_url TEXT,
                current_company TEXT,
                current_title TEXT,
                source TEXT NOT NULL DEFAULT 'direct',
                tags TEXT,
                notes TEXT,
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE candidate_resumes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                raw_text TEXT,
                uploaded_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            CREATE TABLE candidate_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                candidate_profile_id INTEGER NOT NULL,
                content TEXT NOT NULL
            );
            CREATE TABLE client_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_id INTEGER NOT NULL,
                content TEXT NOT NULL
            );
            CREATE TABLE job_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL,
                content TEXT NOT NULL
            );
            CREATE TABLE job_applications (
                id INTEGER PRIMARY KEY AUTOINCREMENT
            );
            CREATE TABLE calendar_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                starts_at DATETIME NOT NULL,
                notes TEXT,
                candidate_profile_id INTEGER REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                job_id INTEGER REFERENCES jobs(id) ON DELETE CASCADE,
                job_application_id INTEGER REFERENCES job_applications(id) ON DELETE SET NULL,
                client_id INTEGER REFERENCES clients(id) ON DELETE CASCADE
            );
            CREATE TABLE event_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                calendar_event_id INTEGER NOT NULL,
                content TEXT NOT NULL
            );
            CREATE TRIGGER trg_candidate_profiles_insert AFTER INSERT ON candidate_profiles BEGIN
                SELECT 1;
            END;

            INSERT INTO candidate_profiles (first_name, last_name, email, current_title, source, tags)
            VALUES ('Grace', 'Hopper', '   ', 'Compiler Architect', 'headhunter', 'Rust, Compilers');
            INSERT INTO candidate_resumes (candidate_profile_id, file_name, file_path, raw_text)
            VALUES (1, 'grace.pdf', '/tmp/grace.pdf', 'Designed COBOL and compilers');
            INSERT INTO calendar_events (title, starts_at, notes)
            VALUES ('Intro Call', '2026-01-01T10:00:00Z', 'Initial screen');
            "#,
        )?;

        let db = Database::new(conn)?;
        let c = db.write_conn();

        let user_version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(user_version, CURRENT_SCHEMA_VERSION);

        // Verify renamed & added columns
        let cal_cols = Database::get_table_columns(&c, "calendar_events")?;
        assert!(cal_cols.contains("description"));
        assert!(!cal_cols.contains("notes"));
        let desc: Option<String> =
            c.query_row("SELECT description FROM calendar_events WHERE id = 1", [], |r| r.get(0))?;
        assert_eq!(desc.as_deref(), Some("Initial screen"));

        for (table, col, _) in COLUMN_MIGRATIONS {
            let cols = Database::get_table_columns(&c, table)?;
            assert!(cols.contains(&col.to_ascii_lowercase()), "missing {table}.{col}");
        }

        // Verify backfills: blank email -> NULL, custom source -> candidate_sources + source_id
        let (email, source_id): (Option<String>, Option<i64>) = c.query_row(
            "SELECT email, source_id FROM candidate_profiles WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(email, None);
        assert!(source_id.is_some());

        let source_key: String = c.query_row(
            "SELECT key FROM candidate_sources WHERE id = ?1",
            params![source_id],
            |r| r.get(0),
        )?;
        assert_eq!(source_key, "headhunter");

        // Verify legacy trigger was dropped
        let trigger_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'trg_candidate_profiles_insert'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(trigger_count, 0);

        // Verify FTS and normalized candidate_tags were backfilled
        let fts_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM candidate_search_fts WHERE candidate_profile_id = 1 AND resume_text MATCH 'compilers'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(fts_count, 1);

        let tag_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM candidate_tags WHERE candidate_profile_id = 1",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(tag_count, 2);

        Ok(())
    }

    #[test]
    fn migrates_v1_database_to_current_version() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(DEFAULT_SCHEMA)?;
        conn.execute_batch("PRAGMA user_version = 1;")?;

        let db = Database::new(conn)?;
        let c = db.read_conn();
        let user_version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(user_version, CURRENT_SCHEMA_VERSION);
        Ok(())
    }

    #[test]
    fn update_resume_methods_are_transactional() -> Result<()> {
        let db = Database::open_in_memory()?;
        let candidate = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Linus".to_string(),
            last_name: "Torvalds".to_string(),
            ..Default::default()
        })?;
        let resume = db.add_resume(
            candidate.id,
            "linus.pdf",
            "/tmp/linus.pdf",
            Some(100),
            Some("Original text"),
        )?;

        db.update_resume_raw_text(resume.id, "Kernel maintainer in C", "ocr")?;
        let updated = db.get_resume_by_id(resume.id)?.expect("resume exists");
        assert_eq!(updated.raw_text.as_deref(), Some("Kernel maintainer in C"));
        assert_eq!(updated.parse_method, "ocr");

        let hits = db.search_candidates_fts("Kernel", 10)?;
        assert_eq!(hits.len(), 1);

        db.update_resume_file_and_text(
            resume.id,
            "linus_v2.docx",
            "/tmp/linus_v2.docx",
            Some(250),
            "Git creator and systems engineer",
            "digital",
        )?;
        let updated2 = db.get_resume_by_id(resume.id)?.expect("resume exists");
        assert_eq!(updated2.file_name, "linus_v2.docx");
        assert_eq!(updated2.file_size, Some(250));
        assert_eq!(updated2.parse_method, "digital");

        let hits2 = db.search_candidates_fts("Git", 10)?;
        assert_eq!(hits2.len(), 1);

        db.update_resume_parse_method(resume.id, "ocr")?;
        let updated3 = db.get_resume_by_id(resume.id)?.expect("resume exists");
        assert_eq!(updated3.parse_method, "ocr");

        assert!(db.update_resume_raw_text(999_999, "missing", "ocr").is_err());
        Ok(())
    }

    #[test]
    #[should_panic(expected = "Database writer mutex poisoned")]
    fn write_conn_fails_fast_when_mutex_poisoned() {
        let db = Database::open_in_memory().expect("open db");
        let poisoned_db = db.clone();
        let _ = std::thread::spawn(move || {
            let _guard = poisoned_db.write_conn();
            panic!("intentional panic to poison writer mutex");
        })
        .join();

        drop(db.write_conn());
    }
}
