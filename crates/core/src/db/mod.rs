mod calendar;
mod candidates;
mod clients;
mod jobs;
mod migrate_v5;
mod migrate_v6;
mod migrate_v7;
mod notes;
pub(crate) mod sync;
mod tags_sources;

pub use sync::{
    is_terminal_conflict_reason, normalize_sync_timestamp, now_sync_timestamp,
    parse_sync_timestamp, SYNC_LAST_PULL_SEQ_KEY, SYNC_SERVER_SEQ_KEY,
};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::get_app_data_dir;
use crate::models::{
    CandidateNote, CandidateProfile, CandidateResume, Client, ClientNote, EventNote, Job, JobNote,
    NewCandidateProfile, UpdateCandidateProfile, UpdateClient, UpdateJob,
};
use crate::services::resume::{normalize_for_search, strip_markdown};
use crate::services::skills::{
    normalize_tag_list_with_aliases, CustomSkillAlias, SkillCategory, SkillTaxonomy,
};

pub const DEFAULT_SCHEMA: &str = include_str!("schema.sql");
const CURRENT_SCHEMA_VERSION: i64 = 7;

/// Generate a time-ordered UUIDv7 string for synced entity primary keys.
pub fn new_uuid_v7() -> String {
    uuid::Uuid::now_v7().to_string()
}

// ============================================================================
// Schema v5 Design & v4 -> v5 Migration Contract
// ============================================================================
//
// `CURRENT_SCHEMA_VERSION` is 6. The target v5 UUIDv7 schema lives in
// `schema.sql`, `new_uuid_v7()` generates entity IDs, and the transactional
// v4 -> v5 migration is implemented in `migrate_v5.rs`.
//
// 1. Primary Keys & Foreign Keys
//    - All synced entity tables use `TEXT PRIMARY KEY` (UUIDv7 strings).
//    - `candidate_tags` keeps its composite PK `(candidate_profile_id, tag_id)`
//      as `(TEXT, TEXT)`.
//    - `app_settings` keeps its device-local `(key TEXT PRIMARY KEY, value TEXT NOT NULL)`.
//    - `skill_aliases` keeps its natural `surface_form TEXT PRIMARY KEY` and gains
//      sync metadata columns (`updated_at`, `deleted_at`, `sync_seq`).
//    - The 5 built-in `candidate_sources` rows use deterministic RFC 9562 UUIDv7
//      IDs (`00000000-0000-7000-8000-000000000001..05`) so fresh installs agree
//      on IDs across devices without conflicting on `UNIQUE(key)`.
//
// 2. Transactional v4 -> v5 Migration Strategy (to implement in 1B)
//    - Run `PRAGMA foreign_keys = OFF;` OUTSIDE the transaction.
//    - Inside a single transaction:
//      a. Rename existing v4 tables to `<table>_v4_legacy` (drop legacy triggers
//         and `candidate_search_fts` first, then recreate v5 tables from
//         `DEFAULT_SCHEMA` split at `-- [INDEXES]`).
//      b. Build per-table `HashMap<i64, String>` maps (`old_id -> new_uuid_v7()`)
//         and copy rows in topological FK order:
//           - Tier 0 (roots): `clients`, `candidate_sources` (reuse the 5
//             deterministic UUIDv7 IDs for built-in keys; generate UUIDv7 for
//             custom keys), `tags`, `skill_aliases`, `app_settings` (unchanged).
//           - Tier 1: `jobs` (`client_id`), `candidate_profiles` (`source_id`),
//             `client_notes` (`client_id`).
//           - Tier 2: `pipeline_stages` (`job_id`), `job_notes` (`job_id`),
//             `job_attachments` (`job_id`), `candidate_resumes`
//             (`candidate_profile_id`), `candidate_tags`
//             (`candidate_profile_id`, `tag_id`).
//           - Tier 3: `job_applications` (`job_id`, `candidate_profile_id`,
//             `current_stage_id`).
//           - Tier 4: `candidate_notes` (`candidate_profile_id`,
//             `job_application_id`), `calendar_events` (`candidate_profile_id`,
//             `job_id`, `job_application_id`, `client_id`).
//           - Tier 5: `event_notes` (`calendar_event_id`).
//      c. Backfill sync metadata for migrated rows:
//           - `updated_at = COALESCE(existing_updated_at, created_at / uploaded_at / applied_at, CURRENT_TIMESTAMP)`
//           - `deleted_at = NULL`, `sync_seq = 0`.
//      d. Backfill file storage metadata for `candidate_resumes` & `job_attachments`:
//           - `sha256 = NULL` (compute in a follow-up hash backfill pass),
//             `has_local = 1`, `has_remote = 0`, `pending_upload = 0`,
//             `remote_verified_at = NULL`.
//      e. Drop all `<table>_v4_legacy` tables, apply indexes via
//         `ensure_schema_indexes`, and rebuild `candidate_search_fts` keyed by
//         the new `TEXT` `candidate_profile_id` values via `sync_candidate_fts_conn`.
//      f. Bump `PRAGMA user_version = 5;` and commit.
//    - Re-enable `PRAGMA foreign_keys = ON;` and verify `PRAGMA foreign_key_check`.
//
// 3. LWW Sync & Soft-Delete Tombstone Contract
//    - `updated_at`: UTC timestamp governing last-write-wins merge order
//      (break ties deterministically, e.g., by `id` / server arrival).
//    - `sync_seq`: server-assigned strictly monotonic cursor (`0` = unsynced
//      local mutation). Delta pulls query `WHERE sync_seq > ? ORDER BY sync_seq ASC`.
//    - `deleted_at`: nullable tombstone timestamp. Normal deletes set
//      `deleted_at` + bump `updated_at` (never hard-delete synced rows); for
//      `candidate_profiles`, soft-delete must also delete the corresponding row
//      from `candidate_search_fts` (since `trg_candidate_profiles_delete` only
//      fires on hard DELETE).
//    - Uniqueness note for 1B: `pipeline_stages(job_id, position)`,
//      `job_applications(job_id, candidate_profile_id)`, `candidate_sources(key)`,
//      and `tags(name)` retain inline `UNIQUE` constraints in 1A to avoid
//      breaking existing `INSERT OR IGNORE` / `ON CONFLICT` clauses. 1B should
//      either resurrect matching tombstoned rows or migrate those constraints to
//      partial unique indexes (`WHERE deleted_at IS NULL`). `idx_candidate_profiles_email_lower`
//      already filters `WHERE email IS NOT NULL AND deleted_at IS NULL`.
//
// 4. File Storage Metadata Contract (`candidate_resumes`, `job_attachments`)
//    - `sha256`: lowercase hex SHA-256 digest of file contents (content-addressed
//      dedup & integrity verification).
//    - `has_local`: `1` when the blob exists locally at `file_path`, `0` otherwise.
//    - `has_remote`: `1` when confirmed uploaded to remote object storage, `0` otherwise.
//    - `pending_upload`: `1` when queued for upload; reset to `0` once upload
//      completes and `has_remote = 1`.
//    - `remote_verified_at`: UTC timestamp of the last verified remote presence/checksum
//      check (`NULL` if never verified).

const INDEX_MIGRATIONS: &[(&str, &[&str], &str)] = &[
    (
        "jobs",
        &["client_id"],
        "CREATE INDEX IF NOT EXISTS idx_jobs_client_id ON jobs(client_id)",
    ),
    (
        "jobs",
        &["status"],
        "CREATE INDEX IF NOT EXISTS idx_jobs_status ON jobs(status)",
    ),
    (
        "candidate_profiles",
        &["status", "created_at"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_profiles_status_created_at ON candidate_profiles(status, created_at)",
    ),
    (
        "candidate_profiles",
        &["source", "status"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_profiles_source_status ON candidate_profiles(source, status)",
    ),
    (
        "candidate_profiles",
        &["source_id"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_profiles_source_id ON candidate_profiles(source_id)",
    ),
    (
        "job_applications",
        &["candidate_profile_id"],
        "CREATE INDEX IF NOT EXISTS idx_job_applications_candidate_profile_id ON job_applications(candidate_profile_id)",
    ),
    (
        "job_applications",
        &["current_stage_id"],
        "CREATE INDEX IF NOT EXISTS idx_job_applications_current_stage_id ON job_applications(current_stage_id)",
    ),
    (
        "candidate_resumes",
        &["candidate_profile_id", "uploaded_at", "id"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_resumes_candidate_uploaded ON candidate_resumes(candidate_profile_id, uploaded_at DESC, id DESC)",
    ),
    (
        "candidate_notes",
        &["candidate_profile_id"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_notes_candidate_profile_id ON candidate_notes(candidate_profile_id)",
    ),
    (
        "candidate_notes",
        &["job_application_id"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_notes_job_application_id ON candidate_notes(job_application_id)",
    ),
    (
        "client_notes",
        &["client_id"],
        "CREATE INDEX IF NOT EXISTS idx_client_notes_client_id ON client_notes(client_id)",
    ),
    (
        "job_notes",
        &["job_id"],
        "CREATE INDEX IF NOT EXISTS idx_job_notes_job_id ON job_notes(job_id)",
    ),
    (
        "event_notes",
        &["calendar_event_id"],
        "CREATE INDEX IF NOT EXISTS idx_event_notes_calendar_event_id ON event_notes(calendar_event_id)",
    ),
    (
        "candidate_tags",
        &["tag_id"],
        "CREATE INDEX IF NOT EXISTS idx_candidate_tags_tag_id ON candidate_tags(tag_id)",
    ),
    (
        "calendar_events",
        &["job_application_id"],
        "CREATE INDEX IF NOT EXISTS idx_calendar_events_job_application_id ON calendar_events(job_application_id)",
    ),
    (
        "calendar_events",
        &["client_id"],
        "CREATE INDEX IF NOT EXISTS idx_calendar_events_client_id ON calendar_events(client_id)",
    ),
];

const COLUMN_MIGRATIONS: &[(&str, &str, &str)] = &[
    (
        "candidate_resumes",
        "parse_method",
        "TEXT NOT NULL DEFAULT 'digital'",
    ),
    ("clients", "default_pipeline_stages", "TEXT"),
    ("jobs", "fee_percentage", "REAL"),
    (
        "candidate_profiles",
        "source_id",
        "TEXT REFERENCES candidate_sources(id)",
    ),
    ("candidate_profiles", "location", "TEXT"),
    ("candidate_profiles", "highest_education", "TEXT"),
    ("candidate_profiles", "educations_json", "TEXT"),
    ("candidate_profiles", "total_experience_years", "REAL"),
    (
        "candidate_profiles",
        "status",
        "TEXT NOT NULL DEFAULT 'active'",
    ),
    ("candidate_profiles", "experiences_json", "TEXT"),
    ("candidate_profiles", "additional_links_json", "TEXT"),
    ("candidate_profiles", "certifications_json", "TEXT"),
    ("candidate_profiles", "languages_json", "TEXT"),
    ("candidate_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    ("client_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    ("job_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    ("event_notes", "pinned", "INTEGER NOT NULL DEFAULT 0"),
    // Sync metadata columns for all 16 synced tables (constant defaults for SQLite ALTER TABLE)
    (
        "clients",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("clients", "deleted_at", "DATETIME"),
    ("clients", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "jobs",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("jobs", "deleted_at", "DATETIME"),
    ("jobs", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "pipeline_stages",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("pipeline_stages", "deleted_at", "DATETIME"),
    ("pipeline_stages", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "candidate_profiles",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("candidate_profiles", "deleted_at", "DATETIME"),
    (
        "candidate_profiles",
        "sync_seq",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "job_applications",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("job_applications", "deleted_at", "DATETIME"),
    ("job_applications", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "candidate_resumes",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("candidate_resumes", "deleted_at", "DATETIME"),
    (
        "candidate_resumes",
        "sync_seq",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "candidate_notes",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("candidate_notes", "deleted_at", "DATETIME"),
    ("candidate_notes", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "client_notes",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("client_notes", "deleted_at", "DATETIME"),
    ("client_notes", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "job_notes",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("job_notes", "deleted_at", "DATETIME"),
    ("job_notes", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "job_attachments",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("job_attachments", "deleted_at", "DATETIME"),
    ("job_attachments", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "skill_aliases",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("skill_aliases", "deleted_at", "DATETIME"),
    ("skill_aliases", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "candidate_sources",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("candidate_sources", "deleted_at", "DATETIME"),
    (
        "candidate_sources",
        "sync_seq",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "tags",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("tags", "deleted_at", "DATETIME"),
    ("tags", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "candidate_tags",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("candidate_tags", "deleted_at", "DATETIME"),
    ("candidate_tags", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "calendar_events",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("calendar_events", "deleted_at", "DATETIME"),
    ("calendar_events", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    (
        "event_notes",
        "updated_at",
        "DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z'",
    ),
    ("event_notes", "deleted_at", "DATETIME"),
    ("event_notes", "sync_seq", "INTEGER NOT NULL DEFAULT 0"),
    // File storage metadata columns for file-backed tables
    ("candidate_resumes", "sha256", "TEXT"),
    (
        "candidate_resumes",
        "has_local",
        "INTEGER NOT NULL DEFAULT 1",
    ),
    (
        "candidate_resumes",
        "has_remote",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "candidate_resumes",
        "pending_upload",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    ("candidate_resumes", "remote_verified_at", "DATETIME"),
    ("job_attachments", "sha256", "TEXT"),
    ("job_attachments", "has_local", "INTEGER NOT NULL DEFAULT 1"),
    (
        "job_attachments",
        "has_remote",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "job_attachments",
        "pending_upload",
        "INTEGER NOT NULL DEFAULT 0",
    ),
    ("job_attachments", "remote_verified_at", "DATETIME"),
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

        let user_version: i64 = writer.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version < 5 && migrate_v5::needs_v5_migration(&writer)? {
            migrate_v5::backup_db_before_v5(&writer, path)?;
        } else if (1..6).contains(&user_version) {
            migrate_v6::backup_db_before_v6(&writer, path)?;
        } else if user_version == 6 {
            migrate_v7::backup_db_before_v7(&writer, path)?;
        }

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
        let conn =
            Connection::open_in_memory().context("Failed to open in-memory SQLite database")?;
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

    pub(super) fn get_table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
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
        let missing_sources: Vec<String> = {
            let mut stmt = tx
                .prepare(
                    r#"
                    SELECT DISTINCT cp.source
                    FROM candidate_profiles cp
                    WHERE cp.deleted_at IS NULL
                      AND cp.source IS NOT NULL
                      AND TRIM(cp.source) != ''
                      AND NOT EXISTS (
                          SELECT 1 FROM candidate_sources cs WHERE cs.key = cp.source
                      )
                    "#,
                )
                .context("Failed to query missing candidate_sources from candidate_profiles")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .context("Failed to collect missing candidate_sources from candidate_profiles")?
        };
        if !missing_sources.is_empty() {
            let mut insert_stmt = tx
                .prepare(
                    "INSERT OR IGNORE INTO candidate_sources (id, key, label, is_default) VALUES (?1, ?2, ?3, 0)",
                )
                .context("Failed to prepare candidate_sources backfill insert")?;
            for source in missing_sources {
                let id = new_uuid_v7();
                insert_stmt
                    .execute(params![id, &source, &source])
                    .context("Failed to backfill candidate_sources from candidate_profiles")?;
            }
        }

        tx.execute(
            "UPDATE candidate_profiles SET email = NULL WHERE deleted_at IS NULL AND email IS NOT NULL AND trim(email) = ''",
            [],
        )
        .context("Failed to normalize blank candidate_profiles.email values")?;

        tx.execute(
            r#"
            UPDATE candidate_profiles
            SET source_id = (
                SELECT id FROM candidate_sources WHERE candidate_sources.key = candidate_profiles.source
            )
            WHERE deleted_at IS NULL AND source_id IS NULL
            "#,
            [],
        )
        .context("Failed to backfill candidate_profiles.source_id")?;

        Ok(())
    }

    fn backfill_candidate_fts_and_tags(tx: &Connection) -> Result<()> {
        let ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM candidate_profiles")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for cid in &ids {
            Self::sync_candidate_fts_conn(tx, cid)?;
            Self::sync_candidate_tags_from_profile_conn(tx, cid)?;
        }
        Ok(())
    }

    pub(super) fn ensure_schema_indexes(tx: &Connection) -> Result<()> {
        if let Some((_tables_sql, indexes_sql)) = DEFAULT_SCHEMA.split_once("-- [INDEXES]") {
            tx.execute_batch(indexes_sql)
                .context("Failed to execute schema indexes")?;
        }
        let mut table_cols: HashMap<&'static str, HashSet<String>> = HashMap::new();
        for &(table, required_cols, sql) in INDEX_MIGRATIONS {
            let cols = match table_cols.entry(table) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Self::get_table_columns(tx, table)?),
            };
            if required_cols
                .iter()
                .all(|col| cols.contains(&col.to_ascii_lowercase()))
            {
                tx.execute(sql, [])
                    .with_context(|| format!("Failed to create index on {table}"))?;
            }
        }
        Ok(())
    }

    pub fn init_schema(&self) -> Result<()> {
        let mut conn = self.write_conn();
        // PRAGMA journal_mode returns a row (e.g. "wal" or "memory"), so consume via query_row.
        let _journal_mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .context("Failed to set PRAGMA journal_mode = WAL")?;
        conn.execute("PRAGMA foreign_keys = ON", [])?;
        conn.execute("PRAGMA synchronous = NORMAL", [])?;

        let mut user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if user_version < 5 && migrate_v5::needs_v5_migration(&conn)? {
            migrate_v5::migrate_to_v5(&mut conn)?;
            user_version = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        }

        let (tables_sql, _indexes_sql) = DEFAULT_SCHEMA
            .split_once("-- [INDEXES]")
            .unwrap_or((DEFAULT_SCHEMA, ""));
        conn.execute_batch(tables_sql)
            .context("Failed to execute initial database schema")?;

        if user_version < CURRENT_SCHEMA_VERSION {
            if user_version < 6 {
                {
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

                    tx.commit()
                        .context("Failed to commit pre-v6 schema migration transaction")?;
                }

                migrate_v6::migrate_to_v6(&mut conn)?;
                user_version = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            }

            if user_version < 7 {
                migrate_v7::migrate_to_v7(&mut conn)?;
            }
        } else {
            Self::ensure_schema_indexes(&conn)?;
        }
        Ok(())
    }

    pub(crate) fn sync_candidate_fts_conn(
        conn: &Connection,
        candidate_profile_id: &str,
    ) -> Result<()> {
        type FtsProfileRow = (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
        );
        let row: Option<FtsProfileRow> = conn
            .query_row(
                r#"
                SELECT first_name, last_name, email, current_title, tags, deleted_at
                FROM candidate_profiles WHERE id = ?1
                "#,
                params![candidate_profile_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .optional()?;

        let Some((first_name, last_name, email, current_title, tags, deleted_at)) = row else {
            conn.execute(
                "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![candidate_profile_id],
            )?;
            return Ok(());
        };

        if deleted_at.is_some() {
            conn.execute(
                "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
                params![candidate_profile_id],
            )?;
            return Ok(());
        }

        let raw_resume_text: Option<String> = conn
            .query_row(
                r#"
                SELECT raw_text FROM candidate_resumes
                WHERE candidate_profile_id = ?1 AND deleted_at IS NULL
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
        resume_id: &str,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let candidate_profile_id: String = tx.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL",
            params![resume_id],
            |row| row.get(0),
        )?;
        let now = now_sync_timestamp();
        tx.execute(
            "UPDATE candidate_resumes SET raw_text = ?1, parse_method = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            params![raw_text, parse_method, now, resume_id],
        )?;
        sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        Self::sync_candidate_fts_conn(&tx, &candidate_profile_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Update stored file metadata, extracted raw_text, and parse_method for a resume and sync FTS5.
    pub fn update_resume_file_and_text(
        &self,
        resume_id: &str,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let candidate_profile_id: String = tx.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL",
            params![resume_id],
            |row| row.get(0),
        )?;
        let now = now_sync_timestamp();
        tx.execute(
            "UPDATE candidate_resumes SET file_name = ?1, file_path = ?2, file_size = ?3, raw_text = ?4, parse_method = ?5, updated_at = ?6, sync_seq = 0 WHERE id = ?7 AND deleted_at IS NULL",
            params![file_name, file_path, file_size, raw_text, parse_method, now, resume_id],
        )?;
        sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        Self::sync_candidate_fts_conn(&tx, &candidate_profile_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Update parse_method for a stored resume.
    pub fn update_resume_parse_method(&self, resume_id: &str, parse_method: &str) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let now = now_sync_timestamp();
        let affected = tx.execute(
            "UPDATE candidate_resumes SET parse_method = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![parse_method, now, resume_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Resume {resume_id} not found");
        }
        sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically create a candidate profile, attach a resume (with optional `parse_method`),
    /// sync tags & FTS5 once, and optionally submit the candidate to a job.
    ///
    /// Returns `(profile, resume, submitted_to_job)`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_candidate_with_resume_tx(
        &self,
        profile: &NewCandidateProfile,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: Option<&str>,
        parse_method: Option<&str>,
        job_id: Option<&str>,
    ) -> Result<(CandidateProfile, CandidateResume, bool)> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;

        let source = profile
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
            .to_string();
        let existing_source: Option<String> = tx
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = ?1 AND deleted_at IS NULL",
                params![&source],
                |row| row.get(0),
            )
            .optional()?;
        let source_id: String = if let Some(id) = existing_source {
            id
        } else {
            let id = new_uuid_v7();
            let now = now_sync_timestamp();
            tx.execute(
                "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
                params![&id, &source, &source, &now],
            )?;
            id
        };
        let normalized_email = profile
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_lowercase);

        let candidate_id = new_uuid_v7();
        tx.execute(
            r#"
            INSERT INTO candidate_profiles (id, first_name, last_name, email, phone, linkedin_url, current_company, current_title, location, highest_education, educations_json, total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, source, source_id, tags, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
            "#,
            params![
                &candidate_id,
                profile.first_name,
                profile.last_name,
                normalized_email,
                profile.phone,
                profile.linkedin_url,
                profile.current_company,
                profile.current_title,
                profile.location,
                profile.highest_education,
                profile.educations_json,
                profile.total_experience_years,
                profile.experiences_json,
                profile.additional_links_json,
                profile.certifications_json,
                profile.languages_json,
                source,
                source_id,
                profile.tags,
                profile.notes,
            ],
        )?;

        let method = parse_method
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or("digital");
        let resume_id = new_uuid_v7();
        tx.execute(
            r#"
            INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![&resume_id, &candidate_id, file_name, file_path, file_size, raw_text, method],
        )?;

        Self::sync_candidate_tags_from_profile_conn(&tx, &candidate_id)?;
        Self::sync_candidate_fts_conn(&tx, &candidate_id)?;

        let mut submitted = false;
        if let Some(jid) = job_id {
            let job_exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM jobs WHERE id = ?1 AND deleted_at IS NULL",
                    params![jid],
                    |row| row.get(0),
                )
                .optional()?;
            if job_exists.is_none() {
                anyhow::bail!("Job {jid} not found");
            }
            let stage_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC LIMIT 1",
                    params![jid],
                    |row| row.get(0),
                )
                .optional()?;
            let app_id = new_uuid_v7();
            let inserted = tx.execute(
                r#"
                INSERT OR IGNORE INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status)
                VALUES (?1, ?2, ?3, ?4, 0, 4, 'active')
                "#,
                params![&app_id, jid, &candidate_id, stage_id],
            )?;
            submitted = inserted > 0;
        }

        let created_profile = Self::get_candidate_profile_conn(&tx, &candidate_id)?
            .context("Newly created candidate profile not found")?;
        let created_resume = tx.query_row(
            "SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at
             FROM candidate_resumes WHERE id = ?1",
            params![&resume_id],
            |row| {
                Ok(CandidateResume {
                    id: row.get(0)?,
                    candidate_profile_id: row.get(1)?,
                    file_name: row.get(2)?,
                    file_path: row.get(3)?,
                    file_size: row.get(4)?,
                    raw_text: row.get(5)?,
                    parse_method: row.get(6)?,
                    uploaded_at: row.get(7)?,
                })
            },
        )?;

        tx.commit()?;
        Ok((created_profile, created_resume, submitted))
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
        let now = now_sync_timestamp();
        let conn = self.write_conn();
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
        let conn = self.read_conn();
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
        let conn = self.write_conn();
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
                let conn = self.read_conn();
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
                let mut conn = self.write_conn();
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

    // ─────────────────────────────────────────────────────────────
    // Transactional Partial-Update Helpers
    // ─────────────────────────────────────────────────────────────

    fn query_client_conn(conn: &Connection, id: &str) -> Result<Option<Client>> {
        conn.query_row(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients
            WHERE id = ?1 AND deleted_at IS NULL
            "#,
            params![id],
            |row| {
                let default_stages_json: Option<String> = row.get(8)?;
                let default_pipeline_stages =
                    default_stages_json.and_then(|s| serde_json::from_str(&s).ok());
                Ok(Client {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    website: row.get(2)?,
                    contact_name: row.get(3)?,
                    contact_email: row.get(4)?,
                    contact_phone: row.get(5)?,
                    fee_percentage: row.get(6)?,
                    notes: row.get(7)?,
                    default_pipeline_stages,
                    status: row.get(9)?,
                    created_at: row.get(10)?,
                    updated_at: row.get(11)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub(crate) fn patch_client_tx<E>(
        &self,
        id: &str,
        merge: impl FnOnce(Option<Client>) -> std::result::Result<UpdateClient, E>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<Client, E> {
        let mut conn = self.write_conn();
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing = Self::query_client_conn(&tx, id).map_err(&map_err)?;
        let merged = merge(existing)?;
        let now = now_sync_timestamp();
        let affected = tx
            .execute(
                r#"
                UPDATE clients
                SET name = ?1,
                    website = ?2,
                    contact_name = ?3,
                    contact_email = ?4,
                    contact_phone = ?5,
                    fee_percentage = ?6,
                    notes = ?7,
                    status = COALESCE(?8, status),
                    updated_at = ?9,
                    sync_seq = 0
                WHERE id = ?10 AND deleted_at IS NULL
                "#,
                params![
                    merged.name.trim(),
                    merged.website,
                    merged.contact_name,
                    merged.contact_email,
                    merged.contact_phone,
                    merged.fee_percentage,
                    merged.notes,
                    merged.status,
                    now,
                    id,
                ],
            )
            .map_err(|e| map_err(e.into()))?;
        if affected == 0 {
            return Err(map_err(anyhow::anyhow!("Client {id} not found")));
        }
        sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Clients, id)
            .map_err(&map_err)?;
        let updated = Self::query_client_conn(&tx, id)
            .map_err(&map_err)?
            .ok_or_else(|| map_err(anyhow::anyhow!("Updated client {id} not found")))?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    pub(crate) fn patch_job_tx<E>(
        &self,
        id: &str,
        merge: impl FnOnce(Option<Job>) -> std::result::Result<UpdateJob, E>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<Job, E> {
        let mut conn = self.write_conn();
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing = Self::get_job_conn(&tx, id).map_err(&map_err)?;
        let merged = merge(existing)?;
        let updated = Self::update_job_conn(&tx, id, &merged).map_err(&map_err)?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    pub(crate) fn patch_candidate_tx<E>(
        &self,
        id: &str,
        merge: impl FnOnce(Option<CandidateProfile>) -> std::result::Result<UpdateCandidateProfile, E>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<CandidateProfile, E> {
        let mut conn = self.write_conn();
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing = Self::get_candidate_profile_conn(&tx, id).map_err(&map_err)?;
        let merged = merge(existing)?;
        let updated = Self::update_candidate_profile_conn(&tx, id, &merged).map_err(&map_err)?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    pub(crate) fn patch_candidate_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        job_application_id: Option<Option<&str>>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<CandidateNote, E> {
        let mut conn = self.write_conn();
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing: Option<(String, Option<String>, String, bool)> = tx
            .query_row(
                "SELECT candidate_profile_id, job_application_id, content, pinned FROM candidate_notes WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, i64>(3)? != 0)),
            )
            .optional()
            .map_err(|e| map_err(e.into()))?;
        let (_candidate_profile_id, cur_app_id, cur_content, cur_pinned) =
            existing.ok_or_else(|| map_err(anyhow::anyhow!("Note {note_id} not found")))?;

        let next_content = content.unwrap_or(&cur_content);
        let next_app_id = match job_application_id {
            None => cur_app_id.as_deref(),
            Some(v) => v,
        };
        let next_pinned = pinned.unwrap_or(cur_pinned);
        let now = now_sync_timestamp();

        tx.execute(
            "UPDATE candidate_notes SET content = ?1, job_application_id = ?2, pinned = ?3, updated_at = ?4, sync_seq = 0 WHERE id = ?5 AND deleted_at IS NULL",
            params![next_content, next_app_id, next_pinned as i64, now, note_id],
        )
        .map_err(|e| map_err(e.into()))?;
        sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::CandidateNotes, note_id)
            .map_err(&map_err)?;

        let updated = tx
            .query_row(
                "SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at FROM candidate_notes WHERE id = ?1",
                params![note_id],
                |row| {
                    Ok(CandidateNote {
                        id: row.get(0)?,
                        candidate_profile_id: row.get(1)?,
                        job_application_id: row.get(2)?,
                        content: row.get(3)?,
                        pinned: row.get::<_, i64>(4)? != 0,
                        created_at: row.get(5)?,
                    })
                },
            )
            .map_err(|e| map_err(e.into()))?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    fn patch_simple_note_tx<E>(
        &self,
        target: SimpleNoteTarget<'_>,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<(String, String, String, bool, chrono::DateTime<chrono::Utc>), E> {
        let SimpleNoteTarget {
            table,
            fk_col,
            not_found_label,
        } = target;
        let mut conn = self.write_conn();
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let select_existing_sql =
            format!("SELECT content, pinned FROM {table} WHERE id = ?1 AND deleted_at IS NULL");
        let existing: Option<(String, bool)> = tx
            .query_row(&select_existing_sql, params![note_id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))
            })
            .optional()
            .map_err(|e| map_err(e.into()))?;
        let (cur_content, cur_pinned) = existing
            .ok_or_else(|| map_err(anyhow::anyhow!("{not_found_label} {note_id} not found")))?;

        let next_content = content.unwrap_or(&cur_content);
        let next_pinned = pinned.unwrap_or(cur_pinned);
        let now = now_sync_timestamp();

        let update_sql = format!("UPDATE {table} SET content = ?1, pinned = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL");
        tx.execute(
            &update_sql,
            params![next_content, next_pinned as i64, now, note_id],
        )
        .map_err(|e| map_err(e.into()))?;
        if let Some(sync_table) = crate::models::SyncTable::from_str_name(table) {
            sync::clear_sync_conflict_for_row(&tx, sync_table, note_id).map_err(&map_err)?;
        }

        let select_sql =
            format!("SELECT id, {fk_col}, content, pinned, created_at FROM {table} WHERE id = ?1");
        let row = tx
            .query_row(&select_sql, params![note_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get(4)?,
                ))
            })
            .map_err(|e| map_err(e.into()))?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(row)
    }

    pub(crate) fn patch_client_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<ClientNote, E> {
        let (id, client_id, content, pinned, created_at) = self.patch_simple_note_tx(
            SimpleNoteTarget {
                table: "client_notes",
                fk_col: "client_id",
                not_found_label: "Note",
            },
            note_id,
            content,
            pinned,
            map_err,
        )?;
        Ok(ClientNote {
            id,
            client_id,
            content,
            pinned,
            created_at,
        })
    }

    pub(crate) fn patch_job_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<JobNote, E> {
        let (id, job_id, content, pinned, created_at) = self.patch_simple_note_tx(
            SimpleNoteTarget {
                table: "job_notes",
                fk_col: "job_id",
                not_found_label: "Note",
            },
            note_id,
            content,
            pinned,
            map_err,
        )?;
        Ok(JobNote {
            id,
            job_id,
            content,
            pinned,
            created_at,
        })
    }

    pub(crate) fn patch_event_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<EventNote, E> {
        let (id, calendar_event_id, content, pinned, created_at) = self.patch_simple_note_tx(
            SimpleNoteTarget {
                table: "event_notes",
                fk_col: "calendar_event_id",
                not_found_label: "Event note",
            },
            note_id,
            content,
            pinned,
            map_err,
        )?;
        Ok(EventNote {
            id,
            calendar_event_id,
            content,
            pinned,
            created_at,
        })
    }
}

struct SimpleNoteTarget<'a> {
    table: &'a str,
    fk_col: &'a str,
    not_found_label: &'a str,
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
            let indexes: Vec<(String, String)> = stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(1)?, row.get::<_, String>(3)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert!(indexes
                .iter()
                .any(|(n, _)| n == "idx_candidate_profiles_email_lower"));
            assert!(
                !indexes.iter().any(|(n, origin)| {
                    n.starts_with("sqlite_autoindex_candidate_profiles_") && origin != "pk"
                }),
                "unexpected redundant autoindex on candidate_profiles: {indexes:?}"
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
        assert!(
            dup.is_err(),
            "expected case-insensitive email uniqueness error"
        );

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
            c.query_row("SELECT description FROM calendar_events", [], |r| r.get(0))?;
        assert_eq!(desc.as_deref(), Some("Initial screen"));

        for (table, col, _) in COLUMN_MIGRATIONS {
            let cols = Database::get_table_columns(&c, table)?;
            assert!(
                cols.contains(&col.to_ascii_lowercase()),
                "missing {table}.{col}"
            );
        }

        // Verify backfills: blank email -> NULL, custom source -> candidate_sources + source_id
        let (cand_id, email, source_id): (String, Option<String>, Option<String>) = c.query_row(
            "SELECT id, email, source_id FROM candidate_profiles WHERE first_name = 'Grace'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert!(
            uuid::Uuid::parse_str(&cand_id).is_ok(),
            "migrated id should be UUID"
        );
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

        // Verify FTS and normalized candidate_tags were backfilled with the new UUIDv7 ID
        let fts_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM candidate_search_fts WHERE candidate_profile_id = ?1 AND resume_text MATCH 'compilers'",
            params![&cand_id],
            |r| r.get(0),
        )?;
        assert_eq!(fts_count, 1);

        let tag_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM candidate_tags WHERE candidate_profile_id = ?1",
            params![&cand_id],
            |r| r.get(0),
        )?;
        assert_eq!(tag_count, 2);

        Ok(())
    }

    #[test]
    fn migrates_v4_database_to_v5_uuidv7() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = OFF;
            CREATE TABLE clients (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-02 00:00:00'
            );
            CREATE TABLE jobs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                employment_type TEXT NOT NULL DEFAULT 'full_time',
                currency TEXT NOT NULL DEFAULT 'INR',
                status TEXT NOT NULL DEFAULT 'open',
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-02 00:00:00'
            );
            CREATE TABLE pipeline_stages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                position INTEGER NOT NULL,
                stage_type TEXT NOT NULL DEFAULT 'screening',
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-02 00:00:00',
                UNIQUE(job_id, position)
            );
            CREATE TABLE candidate_sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT NOT NULL UNIQUE,
                label TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00'
            );
            CREATE TABLE candidate_profiles (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                first_name TEXT NOT NULL,
                last_name TEXT NOT NULL,
                email TEXT,
                source TEXT NOT NULL DEFAULT 'direct',
                source_id INTEGER REFERENCES candidate_sources(id),
                tags TEXT,
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-02 00:00:00'
            );
            CREATE TABLE job_applications (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                current_stage_id INTEGER REFERENCES pipeline_stages(id) ON DELETE SET NULL,
                stage_position INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'active',
                applied_at DATETIME NOT NULL DEFAULT '2026-01-03 00:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-04 00:00:00',
                UNIQUE(job_id, candidate_profile_id)
            );
            CREATE TABLE candidate_resumes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                raw_text TEXT,
                parse_method TEXT NOT NULL DEFAULT 'digital',
                uploaded_at DATETIME NOT NULL DEFAULT '2026-01-03 00:00:00'
            );
            CREATE TABLE job_attachments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                mime_type TEXT,
                uploaded_at DATETIME NOT NULL DEFAULT '2026-01-03 00:00:00'
            );
            CREATE TABLE candidate_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                job_application_id INTEGER REFERENCES job_applications(id) ON DELETE SET NULL,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-05 00:00:00'
            );
            CREATE TABLE client_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-05 00:00:00'
            );
            CREATE TABLE job_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-05 00:00:00'
            );
            CREATE TABLE tags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00'
            );
            CREATE TABLE candidate_tags (
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                PRIMARY KEY (candidate_profile_id, tag_id)
            );
            CREATE TABLE calendar_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                event_type TEXT NOT NULL DEFAULT 'interview',
                status TEXT NOT NULL DEFAULT 'scheduled',
                starts_at DATETIME,
                ends_at DATETIME,
                all_day INTEGER NOT NULL DEFAULT 0,
                description TEXT,
                candidate_profile_id INTEGER REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                job_id INTEGER REFERENCES jobs(id) ON DELETE CASCADE,
                job_application_id INTEGER REFERENCES job_applications(id) ON DELETE SET NULL,
                client_id INTEGER REFERENCES clients(id) ON DELETE CASCADE,
                created_at DATETIME NOT NULL DEFAULT '2026-01-05 00:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-06 00:00:00'
            );
            CREATE TABLE event_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                calendar_event_id INTEGER NOT NULL REFERENCES calendar_events(id) ON DELETE CASCADE,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-05 00:00:00'
            );
            CREATE TABLE skill_aliases (
                surface_form TEXT PRIMARY KEY,
                canonical_name TEXT NOT NULL,
                category TEXT NOT NULL DEFAULT 'hard_skill',
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 00:00:00'
            );
            CREATE TABLE app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            INSERT INTO candidate_sources (id, key, label, is_default) VALUES
                (1, 'naukri', 'Naukri', 1),
                (2, 'direct', 'Direct', 1),
                (3, 'custom_board', 'Custom Board', 0);
            INSERT INTO clients (id, name) VALUES (1, 'Acme');
            INSERT INTO jobs (id, client_id, title) VALUES (1, 1, 'Rust Engineer');
            INSERT INTO pipeline_stages (id, job_id, name, position, stage_type) VALUES (1, 1, 'Applied', 0, 'applied');
            INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, tags)
                VALUES (1, 'Ada', 'Lovelace', 'ada@example.com', 'naukri', 1, 'Rust');
            INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id)
                VALUES (1, 1, 1, 1);
            INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, raw_text)
                VALUES (1, 1, 'ada.pdf', '/tmp/ada.pdf', 'Analytical Engine pioneer');
            INSERT INTO job_attachments (id, job_id, file_name, file_path)
                VALUES (1, 1, 'jd.pdf', '/tmp/jd.pdf');
            INSERT INTO candidate_notes (id, candidate_profile_id, job_application_id, content)
                VALUES (1, 1, 1, 'Strong math background');
            INSERT INTO client_notes (id, client_id, content) VALUES (1, 1, 'VIP');
            INSERT INTO job_notes (id, job_id, content) VALUES (1, 1, 'Urgent');
            INSERT INTO tags (id, name) VALUES (1, 'Rust');
            INSERT INTO candidate_tags (candidate_profile_id, tag_id) VALUES (1, 1);
            INSERT INTO calendar_events (id, title, candidate_profile_id, job_id, job_application_id, client_id)
                VALUES (1, 'Intro', 1, 1, 1, 1);
            INSERT INTO event_notes (id, calendar_event_id, content) VALUES (1, 1, 'Send link');
            INSERT INTO skill_aliases (surface_form, canonical_name) VALUES ('rustlang', 'Rust');
            INSERT INTO app_settings (key, value) VALUES ('ocr_engine', 'off');
            PRAGMA user_version = 4;
            "#,
        )?;

        let db = Database::new(conn)?;
        let c = db.read_conn();

        let user_version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(user_version, CURRENT_SCHEMA_VERSION);

        let fk_violations: i64 =
            c.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })?;
        assert_eq!(fk_violations, 0);

        // Built-in source uses deterministic UUIDv7; custom source gets generated UUIDv7
        let naukri_id: String = c.query_row(
            "SELECT id FROM candidate_sources WHERE key = 'naukri'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(naukri_id, "00000000-0000-7000-8000-000000000001");
        let custom_id: String = c.query_row(
            "SELECT id FROM candidate_sources WHERE key = 'custom_board'",
            [],
            |r| r.get(0),
        )?;
        assert!(uuid::Uuid::parse_str(&custom_id).is_ok());

        // Candidate source_id points at deterministic naukri ID & sync metadata is backfilled
        let (cand_id, src_id, deleted_at, sync_seq): (String, String, Option<String>, i64) = c
            .query_row(
                "SELECT id, source_id, deleted_at, sync_seq FROM candidate_profiles WHERE email = 'ada@example.com'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
        assert_eq!(src_id, "00000000-0000-7000-8000-000000000001");
        assert_eq!(deleted_at, None);
        assert_eq!(sync_seq, 0);

        // File storage metadata defaults backfilled
        let (sha, has_local, has_remote, pending, verified): (
            Option<String>,
            i64,
            i64,
            i64,
            Option<String>,
        ) = c.query_row(
            "SELECT sha256, has_local, has_remote, pending_upload, remote_verified_at FROM candidate_resumes WHERE candidate_profile_id = ?1",
            params![&cand_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        assert_eq!(sha, None);
        assert_eq!(has_local, 1);
        assert_eq!(has_remote, 0);
        assert_eq!(pending, 0);
        assert_eq!(verified, None);

        // Legacy tables dropped
        let legacy_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name LIKE '%_v4_legacy'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(legacy_count, 0);

        // FTS5 rebuilt against new UUIDv7 candidate_profile_id
        let fts_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM candidate_search_fts WHERE candidate_profile_id = ?1 AND resume_text MATCH 'analytical'",
            params![&cand_id],
            |r| r.get(0),
        )?;
        assert_eq!(fts_count, 1);

        drop(c);
        assert_eq!(db.get_setting("ocr_engine")?.as_deref(), Some("off"));
        assert_eq!(db.list_skill_aliases()?.len(), 1);
        assert_eq!(db.list_clients()?.len(), 1);
        assert_eq!(db.list_jobs(None)?.len(), 1);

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
            &candidate.id,
            "linus.pdf",
            "/tmp/linus.pdf",
            Some(100),
            Some("Original text"),
        )?;

        db.update_resume_raw_text(&resume.id, "Kernel maintainer in C", "ocr")?;
        let updated = db.get_resume_by_id(&resume.id)?.expect("resume exists");
        assert_eq!(updated.raw_text.as_deref(), Some("Kernel maintainer in C"));
        assert_eq!(updated.parse_method, "ocr");

        let hits = db.search_candidates_fts("Kernel", 10)?;
        assert_eq!(hits.len(), 1);

        db.update_resume_file_and_text(
            &resume.id,
            "linus_v2.docx",
            "/tmp/linus_v2.docx",
            Some(250),
            "Git creator and systems engineer",
            "digital",
        )?;
        let updated2 = db.get_resume_by_id(&resume.id)?.expect("resume exists");
        assert_eq!(updated2.file_name, "linus_v2.docx");
        assert_eq!(updated2.file_size, Some(250));
        assert_eq!(updated2.parse_method, "digital");

        let hits2 = db.search_candidates_fts("Git", 10)?;
        assert_eq!(hits2.len(), 1);

        db.update_resume_parse_method(&resume.id, "ocr")?;
        let updated3 = db.get_resume_by_id(&resume.id)?.expect("resume exists");
        assert_eq!(updated3.parse_method, "ocr");

        assert!(db
            .update_resume_raw_text("missing-id", "missing", "ocr")
            .is_err());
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

    #[test]
    fn required_indexes_exist_on_fresh_and_migrated_dbs() -> Result<()> {
        let expected = [
            "idx_jobs_client_id",
            "idx_jobs_status",
            "idx_candidate_profiles_status_created_at",
            "idx_candidate_profiles_source_status",
            "idx_candidate_profiles_source_id",
            "idx_job_applications_candidate_profile_id",
            "idx_job_applications_current_stage_id",
            "idx_candidate_resumes_candidate_uploaded",
            "idx_candidate_notes_candidate_profile_id",
            "idx_candidate_notes_job_application_id",
            "idx_client_notes_client_id",
            "idx_job_notes_job_id",
            "idx_event_notes_calendar_event_id",
            "idx_candidate_tags_tag_id",
            "idx_calendar_events_job_application_id",
            "idx_calendar_events_client_id",
        ];

        let check_indexes = |db: &Database| -> Result<()> {
            let conn = db.read_conn();
            let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'index'")?;
            let names: HashSet<String> = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<HashSet<_>>>()?;
            for idx in expected {
                assert!(names.contains(idx), "missing index {idx}");
            }
            Ok(())
        };

        let fresh = Database::open_in_memory()?;
        check_indexes(&fresh)?;

        let legacy_conn = Connection::open_in_memory()?;
        let (tables_sql, _) = DEFAULT_SCHEMA
            .split_once("-- [INDEXES]")
            .unwrap_or((DEFAULT_SCHEMA, ""));
        legacy_conn.execute_batch(tables_sql)?;
        legacy_conn.execute_batch("PRAGMA user_version = 2;")?;
        let migrated = Database::new(legacy_conn)?;
        check_indexes(&migrated)?;
        Ok(())
    }

    #[test]
    fn pipeline_swap_migration_validation_and_status_sync() -> Result<()> {
        use crate::models::{
            NewClient, NewJob, NewJobApplication, StageDeleteMigration, StageType,
            UpdateJobPipeline, UpdatePipelineStageInput,
        };

        let db = Database::open_in_memory()?;
        let client = db.create_client(&NewClient {
            name: "Acme".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job1 = db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Job 1".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        let job2 = db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Job 2".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        let stages1 = db.list_stages_for_job(&job1.id)?;
        let stages2 = db.list_stages_for_job(&job2.id)?;
        let screening = stages1
            .iter()
            .find(|s| s.name == "Screening")
            .unwrap()
            .clone();
        let interview = stages1
            .iter()
            .find(|s| s.name == "Interview")
            .unwrap()
            .clone();
        let shortlisted = stages1
            .iter()
            .find(|s| s.name == "Shortlisted")
            .unwrap()
            .clone();
        let offer = stages1.iter().find(|s| s.name == "Offer").unwrap().clone();
        let hired = stages1
            .iter()
            .find(|s| s.stage_type == StageType::Hired)
            .unwrap()
            .clone();
        let other_stage = stages2
            .iter()
            .find(|s| s.name == "Screening")
            .unwrap()
            .clone();

        // Swapping stages & inserting a new middle stage must not collide on UNIQUE(job_id, position)
        let swapped = db.update_job_pipeline(
            &job1.id,
            &UpdateJobPipeline {
                stages: vec![
                    UpdatePipelineStageInput {
                        id: None,
                        name: "Phone Screen".into(),
                        stage_type: StageType::Screening,
                    },
                    UpdatePipelineStageInput {
                        id: Some(interview.id.clone()),
                        name: "Interview".into(),
                        stage_type: StageType::Interview,
                    },
                    UpdatePipelineStageInput {
                        id: Some(screening.id.clone()),
                        name: "Screening".into(),
                        stage_type: StageType::Screening,
                    },
                    UpdatePipelineStageInput {
                        id: Some(shortlisted.id.clone()),
                        name: "Shortlisted".into(),
                        stage_type: StageType::Shortlisted,
                    },
                    UpdatePipelineStageInput {
                        id: Some(offer.id.clone()),
                        name: "Offer".into(),
                        stage_type: StageType::Offer,
                    },
                ],
                save_as_client_default: false,
                delete_stage_migrations: vec![],
            },
        )?;
        assert_eq!(swapped[1].name, "Phone Screen");
        assert_eq!(swapped[2].id, interview.id);
        assert_eq!(swapped[3].id, screening.id);

        // Reject cross-job migration target
        let err_cross_job = db.update_job_pipeline(
            &job1.id,
            &UpdateJobPipeline {
                stages: vec![UpdatePipelineStageInput {
                    id: Some(interview.id.clone()),
                    name: "Interview".into(),
                    stage_type: StageType::Interview,
                }],
                save_as_client_default: false,
                delete_stage_migrations: vec![StageDeleteMigration {
                    stage_id: screening.id.clone(),
                    move_to_stage_id: Some(other_stage.id.clone()),
                }],
            },
        );
        assert!(err_cross_job.is_err());

        // Reject migrating to a deleted stage
        let err_deleted_target = db.update_job_pipeline(
            &job1.id,
            &UpdateJobPipeline {
                stages: vec![UpdatePipelineStageInput {
                    id: Some(interview.id.clone()),
                    name: "Interview".into(),
                    stage_type: StageType::Interview,
                }],
                save_as_client_default: false,
                delete_stage_migrations: vec![StageDeleteMigration {
                    stage_id: screening.id.clone(),
                    move_to_stage_id: Some(offer.id.clone()),
                }],
            },
        );
        assert!(err_deleted_target.is_err());

        // Reject updating a stage ID belonging to another job
        let err_wrong_stage = db.update_job_pipeline(
            &job1.id,
            &UpdateJobPipeline {
                stages: vec![UpdatePipelineStageInput {
                    id: Some(other_stage.id.clone()),
                    name: "Hijacked".into(),
                    stage_type: StageType::Screening,
                }],
                save_as_client_default: false,
                delete_stage_migrations: vec![],
            },
        );
        assert!(err_wrong_stage.is_err());

        // Migrating candidates from deleted stage to Hired syncs status to 'hired'
        let cand = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Maya".into(),
            last_name: "Lin".into(),
            email: Some("maya@example.com".into()),
            ..Default::default()
        })?;
        let app = db.submit_candidate_to_job(&NewJobApplication {
            job_id: job1.id.clone(),
            candidate_profile_id: cand.id.clone(),
            current_stage_id: Some(screening.id.clone()),
            stage_position: Some(0),
            rating: None,
            status: Some("active".into()),
        })?;

        db.update_job_pipeline(
            &job1.id,
            &UpdateJobPipeline {
                stages: vec![UpdatePipelineStageInput {
                    id: Some(interview.id.clone()),
                    name: "Interview".into(),
                    stage_type: StageType::Interview,
                }],
                save_as_client_default: false,
                delete_stage_migrations: vec![StageDeleteMigration {
                    stage_id: screening.id.clone(),
                    move_to_stage_id: Some(hired.id.clone()),
                }],
            },
        )?;

        let (stage_id, status): (String, String) = db.read_conn().query_row(
            "SELECT current_stage_id, status FROM job_applications WHERE id = ?1",
            params![&app.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(stage_id, hired.id);
        assert_eq!(status, "hired");

        Ok(())
    }

    #[test]
    fn move_candidate_stage_reorders_hired_and_rejected_columns() -> Result<()> {
        use crate::models::{NewClient, NewJob, NewJobApplication, StageType};

        let db = Database::open_in_memory()?;
        let client = db.create_client(&NewClient {
            name: "Reorder Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Engineer".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        let stages = db.list_stages_for_job(&job.id)?;
        let hired = stages
            .iter()
            .find(|s| s.stage_type == StageType::Hired)
            .unwrap();

        let c1 = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "First".into(),
            last_name: "Hire".into(),
            email: Some("h1@example.com".into()),
            ..Default::default()
        })?;
        let c2 = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Second".into(),
            last_name: "Hire".into(),
            email: Some("h2@example.com".into()),
            ..Default::default()
        })?;

        let a1 = db.submit_candidate_to_job(&NewJobApplication {
            job_id: job.id.clone(),
            candidate_profile_id: c1.id.clone(),
            current_stage_id: Some(hired.id.clone()),
            stage_position: Some(0),
            rating: None,
            status: Some("hired".into()),
        })?;
        let a2 = db.submit_candidate_to_job(&NewJobApplication {
            job_id: job.id.clone(),
            candidate_profile_id: c2.id.clone(),
            current_stage_id: Some(hired.id.clone()),
            stage_position: Some(1),
            rating: None,
            status: Some("hired".into()),
        })?;

        db.move_candidate_stage(&a2.id, &hired.id, 0)?;

        let p1: i32 = db.read_conn().query_row(
            "SELECT stage_position FROM job_applications WHERE id = ?1",
            params![&a1.id],
            |r| r.get(0),
        )?;
        let p2: i32 = db.read_conn().query_row(
            "SELECT stage_position FROM job_applications WHERE id = ?1",
            params![&a2.id],
            |r| r.get(0),
        )?;
        assert_eq!(p2, 0);
        assert_eq!(p1, 1);
        Ok(())
    }

    #[test]
    fn move_candidate_stage_preserves_untouched_sibling_timestamps_and_sync_seq() -> Result<()> {
        use crate::models::{NewClient, NewJob, NewJobApplication};

        let db = Database::open_in_memory()?;
        let client = db.create_client(&NewClient {
            name: "Sibling Co".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = db.create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Engineer".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;
        let stages = db.list_stages_for_job(&job.id)?;
        let stage_a = &stages[0];
        let stage_b = &stages[1];

        let mk_app = |email: &str, pos: i32| -> Result<String> {
            let c = db.create_candidate_profile(&NewCandidateProfile {
                first_name: "Cand".into(),
                last_name: "Test".into(),
                email: Some(email.into()),
                ..Default::default()
            })?;
            Ok(db
                .submit_candidate_to_job(&NewJobApplication {
                    job_id: job.id.clone(),
                    candidate_profile_id: c.id,
                    current_stage_id: Some(stage_a.id.clone()),
                    stage_position: Some(pos),
                    rating: None,
                    status: Some("active".into()),
                })?
                .id)
        };

        let a1 = mk_app("s1@example.com", 0)?;
        let a2 = mk_app("s2@example.com", 1)?;
        let a3 = mk_app("s3@example.com", 2)?;

        let old_ts = "2025-01-01T00:00:00.000000Z";
        {
            let conn = db.write_conn();
            for (id, seq) in [(&a1, 41_i64), (&a2, 42), (&a3, 43)] {
                conn.execute(
                    "UPDATE job_applications SET updated_at = ?1, sync_seq = ?2 WHERE id = ?3",
                    params![old_ts, seq, id],
                )?;
            }
        }

        // Reorder within same stage: move a3 from pos 2 to pos 1 (a1 stays untouched at pos 0).
        db.move_candidate_stage(&a3, &stage_a.id, 1)?;

        let row_state = |id: &str| -> Result<(i32, String, i64)> {
            Ok(db.read_conn().query_row(
                "SELECT stage_position, updated_at, sync_seq FROM job_applications WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        };

        let (p1, ts1, seq1) = row_state(&a1)?;
        assert_eq!((p1, ts1.as_str(), seq1), (0, old_ts, 41));

        let (p3, ts3, seq3) = row_state(&a3)?;
        assert_eq!(p3, 1);
        assert_ne!(ts3, old_ts);
        assert_eq!(seq3, 0);

        let (p2, ts2, seq2) = row_state(&a2)?;
        assert_eq!(p2, 2);
        assert_ne!(ts2, old_ts);
        assert_eq!(seq2, 0);

        // Move a3 to stage_b: a1 stays at pos 0 untouched; a2 shifts from 2 to 1 and is updated.
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE job_applications SET updated_at = ?1, sync_seq = 52 WHERE id = ?2",
                params![old_ts, &a2],
            )?;
        }
        db.move_candidate_stage(&a3, &stage_b.id, 0)?;

        let (p1, ts1, seq1) = row_state(&a1)?;
        assert_eq!((p1, ts1.as_str(), seq1), (0, old_ts, 41));

        let (p2, ts2, seq2) = row_state(&a2)?;
        assert_eq!(p2, 1);
        assert_ne!(ts2, old_ts);
        assert_eq!(seq2, 0);

        Ok(())
    }

    #[test]
    fn candidate_create_and_update_populate_source_id() -> Result<()> {
        let db = Database::open_in_memory()?;
        let created = db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Dev".into(),
            last_name: "One".into(),
            source: Some("custom_portal".into()),
            ..Default::default()
        })?;
        let (src, src_id): (String, Option<String>) = db.read_conn().query_row(
            "SELECT source, source_id FROM candidate_profiles WHERE id = ?1",
            params![&created.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(src, "custom_portal");
        assert!(src_id.is_some());

        db.update_candidate_profile(
            &created.id,
            &UpdateCandidateProfile {
                first_name: "Dev".into(),
                last_name: "One".into(),
                source: Some("another_board".into()),
                ..Default::default()
            },
        )?;
        let (src2, src_id2): (String, Option<String>) = db.read_conn().query_row(
            "SELECT source, source_id FROM candidate_profiles WHERE id = ?1",
            params![&created.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(src2, "another_board");
        assert!(src_id2.is_some());
        assert_ne!(src_id, src_id2);
        Ok(())
    }

    #[test]
    fn migrates_v5_database_to_v6() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            r#"
            CREATE TABLE clients (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE jobs (
                id TEXT PRIMARY KEY,
                client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                employment_type TEXT NOT NULL DEFAULT 'full_time',
                currency TEXT NOT NULL DEFAULT 'INR',
                status TEXT NOT NULL DEFAULT 'open',
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE pipeline_stages (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                position INTEGER NOT NULL,
                stage_type TEXT NOT NULL DEFAULT 'screening',
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0,
                UNIQUE(job_id, position)
            );
            CREATE TABLE candidate_sources (
                id TEXT PRIMARY KEY,
                key TEXT NOT NULL UNIQUE,
                label TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE tags (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL UNIQUE COLLATE NOCASE,
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE candidate_profiles (
                id TEXT PRIMARY KEY,
                first_name TEXT NOT NULL,
                last_name TEXT NOT NULL,
                email TEXT,
                source TEXT NOT NULL DEFAULT 'direct',
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE job_applications (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                current_stage_id TEXT REFERENCES pipeline_stages(id) ON DELETE SET NULL,
                stage_position INTEGER NOT NULL DEFAULT 0,
                rating INTEGER,
                status TEXT NOT NULL DEFAULT 'active',
                applied_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0,
                UNIQUE(job_id, candidate_profile_id)
            );
            INSERT INTO clients (id, name, created_at, updated_at, sync_seq)
                VALUES ('c-1', 'Acme', '2025-02-01 10:20:30', '2025-02-01 10:20:30', 42);
            INSERT INTO jobs (id, client_id, title, created_at, updated_at, sync_seq)
                VALUES ('j-1', 'c-1', 'Backend Eng', '2025-02-01 10:20:30', '2025-02-01 10:20:30', 43);
            INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at, sync_seq)
                VALUES ('s-1', 'j-1', 'Applied', 0, 'applied', '2025-02-01 10:20:30', '2025-02-01 10:20:30', 44);
            INSERT INTO tags (id, name, created_at, updated_at, deleted_at, sync_seq)
                VALUES ('t-1', 'Rust', '2025-02-01 10:20:30', '2025-02-01 10:20:30', '2025-02-02 00:00:00', 45);
            PRAGMA user_version = 5;
            "#,
        )?;

        let db = Database::new(conn)?;
        let c = db.read_conn();

        let user_version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(user_version, CURRENT_SCHEMA_VERSION);

        // sync_conflicts table exists
        let sc_exists: i64 = c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'sync_conflicts'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(sc_exists, 1);

        // Legacy CURRENT_TIMESTAMP normalized without altering sync_seq
        let (created_at, updated_at, sync_seq): (String, String, i64) = c.query_row(
            "SELECT created_at, updated_at, sync_seq FROM clients WHERE id = 'c-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(created_at, "2025-02-01T10:20:30.000000Z");
        assert_eq!(updated_at, "2025-02-01T10:20:30.000000Z");
        assert_eq!(sync_seq, 42);

        // Inline UNIQUE constraints removed (no origin='u' autoindex)
        for table in [
            "pipeline_stages",
            "job_applications",
            "candidate_sources",
            "tags",
        ] {
            let mut stmt = c.prepare(&format!("PRAGMA index_list(\"{table}\")"))?;
            let origins: Vec<String> = stmt
                .query_map([], |r| r.get(3))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            assert!(
                !origins.iter().any(|o| o == "u"),
                "table {table} still has inline UNIQUE autoindex: {origins:?}"
            );
        }

        // Tombstoned tag name can be reused thanks to partial unique index
        c.execute(
            "INSERT INTO tags (id, name, created_at, updated_at) VALUES ('t-2', 'rust', '2025-03-01T00:00:00.000000Z', '2025-03-01T00:00:00.000000Z')",
            [],
        )?;

        Ok(())
    }

    #[test]
    fn retag_all_candidates_processes_multiple_batches() -> Result<()> {
        let db = Database::open_in_memory()?;
        {
            let mut conn = db.write_conn();
            let tx = conn.transaction()?;
            for i in 0..205_usize {
                let id = format!("01950000-0000-7000-8000-00000005{:04}", i);
                tx.execute(
                    "INSERT INTO candidate_profiles (id, first_name, last_name, tags, source) VALUES (?1, 'Cand', ?2, 'k8s, rust', 'manual')",
                    params![id, i.to_string()],
                )?;
            }
            tx.commit()?;
        }

        let updated = db.retag_all_candidates()?;
        assert_eq!(updated, 205);

        let updated_again = db.retag_all_candidates()?;
        assert_eq!(updated_again, 0);

        let last_tags: Option<String> = db.read_conn().query_row(
            "SELECT tags FROM candidate_profiles WHERE id = '01950000-0000-7000-8000-000000050204'",
            [],
            |r| r.get(0),
        )?;
        assert!(
            last_tags.as_deref().unwrap_or("").contains("Kubernetes"),
            "expected normalized Kubernetes tag in final batch, got {last_tags:?}"
        );
        Ok(())
    }

    #[test]
    fn retag_all_candidates_skips_concurrently_modified_candidate() -> Result<()> {
        let dir = tempfile::TempDir::new()?;
        let db = Database::open(dir.path().join("retag_race.db"))?;
        let cid = "01950000-0000-7000-8000-000000090001";
        let initial_ts = "2025-01-01T00:00:00.000000Z";
        let concurrent_ts = "2026-01-01T00:00:00.000000Z";

        {
            let conn = db.write_conn();
            conn.execute(
                "INSERT INTO candidate_profiles (id, first_name, last_name, tags, source, updated_at, sync_seq)
                 VALUES (?1, 'Race', 'Candidate', 'k8s', 'manual', ?2, 7)",
                params![cid, initial_ts],
            )?;
        }

        let updated = std::thread::scope(|s| -> Result<usize> {
            // Hold write_conn so retag_all_candidates reads the snapshot via read_conn,
            // computes its diff, and blocks before writing.
            let write_guard = db.write_conn();
            let handle = s.spawn(|| db.retag_all_candidates());

            // Give the worker thread time to snapshot the row and block on write_conn.
            std::thread::sleep(std::time::Duration::from_millis(50));

            write_guard.execute(
                "UPDATE candidate_profiles SET tags = 'manual-edit', updated_at = ?1, sync_seq = 9 WHERE id = ?2",
                params![concurrent_ts, cid],
            )?;
            drop(write_guard);

            handle.join().expect("retag thread panicked")
        })?;

        assert_eq!(updated, 0);

        let (tags, updated_at, sync_seq): (Option<String>, String, i64) =
            db.read_conn().query_row(
                "SELECT tags, updated_at, sync_seq FROM candidate_profiles WHERE id = ?1",
                params![cid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        assert_eq!(tags.as_deref(), Some("manual-edit"));
        assert_eq!(updated_at, concurrent_ts);
        assert_eq!(sync_seq, 9);

        Ok(())
    }

    #[test]
    fn open_creates_pre_v6_backup_for_user_version_1_to_4() -> Result<()> {
        for version in 1..=4_i64 {
            let dir = tempfile::TempDir::new()?;
            let db_path = dir.path().join(format!("legacy_v{version}.db"));
            {
                let conn = Connection::open(&db_path)?;
                conn.execute_batch(
                    r#"
                    CREATE TABLE clients (
                        id TEXT PRIMARY KEY,
                        name TEXT NOT NULL,
                        status TEXT NOT NULL DEFAULT 'active',
                        created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                        updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
                        deleted_at DATETIME,
                        sync_seq INTEGER NOT NULL DEFAULT 0
                    );
                    "#,
                )?;
                conn.execute_batch(&format!("PRAGMA user_version = {version};"))?;
            }

            let db = Database::open(&db_path)?;
            let new_version: i64 = db
                .read_conn()
                .query_row("PRAGMA user_version", [], |r| r.get(0))?;
            assert_eq!(new_version, CURRENT_SCHEMA_VERSION);

            let mut backup_os = db_path.as_os_str().to_os_string();
            backup_os.push(".v5.bak");
            let backup_path = std::path::PathBuf::from(backup_os);
            assert!(
                backup_path.exists(),
                "expected pre-v6 backup at {backup_path:?} for user_version={version}"
            );
        }
        Ok(())
    }

    #[test]
    fn backfill_sources_and_emails_ignores_soft_deleted_rows() -> Result<()> {
        let db = Database::open_in_memory()?;
        {
            let conn = db.write_conn();
            conn.execute(
                "INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, deleted_at)
                 VALUES ('cand-deleted', 'Ghost', 'User', '   ', 'ghost_source', NULL, '2025-01-01T00:00:00.000000Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, deleted_at)
                 VALUES ('cand-live', 'Live', 'User', '   ', 'live_source', NULL, NULL)",
                [],
            )?;

            Database::backfill_sources_and_emails(&conn)?;

            let ghost_source_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM candidate_sources WHERE key = 'ghost_source'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(ghost_source_count, 0);

            let live_source_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM candidate_sources WHERE key = 'live_source'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(live_source_count, 1);

            let (del_email, del_source_id): (Option<String>, Option<String>) = conn.query_row(
                "SELECT email, source_id FROM candidate_profiles WHERE id = 'cand-deleted'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!(del_email.as_deref(), Some("   "));
            assert!(del_source_id.is_none());

            let (live_email, live_source_id): (Option<String>, Option<String>) = conn.query_row(
                "SELECT email, source_id FROM candidate_profiles WHERE id = 'cand-live'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert!(live_email.is_none());
            assert!(live_source_id.is_some());
        }
        Ok(())
    }

    #[test]
    fn migrates_v6_to_v7_covering_all_four_items() -> Result<()> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            r#"
            CREATE TABLE candidate_sources (
                id TEXT PRIMARY KEY NOT NULL,
                key TEXT NOT NULL,
                label TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE clients (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE jobs (
                id TEXT PRIMARY KEY NOT NULL,
                client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'open',
                created_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE pipeline_stages (
                id TEXT PRIMARY KEY NOT NULL,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                position INTEGER NOT NULL,
                stage_type TEXT NOT NULL DEFAULT 'screening',
                created_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE candidate_profiles (
                id TEXT PRIMARY KEY NOT NULL,
                first_name TEXT NOT NULL,
                last_name TEXT NOT NULL,
                email TEXT,
                source TEXT NOT NULL DEFAULT 'direct',
                source_id TEXT REFERENCES candidate_sources(id),
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE job_applications (
                id TEXT PRIMARY KEY NOT NULL,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                current_stage_id TEXT REFERENCES pipeline_stages(id) ON DELETE SET NULL,
                stage_position INTEGER NOT NULL DEFAULT 0,
                rating INTEGER,
                status TEXT NOT NULL DEFAULT 'active',
                applied_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE calendar_events (
                id TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                event_type TEXT NOT NULL DEFAULT 'interview',
                status TEXT NOT NULL DEFAULT 'scheduled',
                starts_at DATETIME,
                ends_at DATETIME,
                all_day INTEGER NOT NULL DEFAULT 0,
                location TEXT,
                description TEXT,
                candidate_profile_id TEXT REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                job_id TEXT REFERENCES jobs(id) ON DELETE CASCADE,
                job_application_id TEXT REFERENCES job_applications(id) ON DELETE SET NULL,
                client_id TEXT REFERENCES clients(id) ON DELETE CASCADE,
                created_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                updated_at DATETIME NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                deleted_at DATETIME,
                sync_seq INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE sync_conflicts (
                table_name TEXT NOT NULL,
                record_id TEXT NOT NULL,
                reason TEXT NOT NULL,
                incoming_updated_at TEXT NOT NULL,
                existing_updated_at TEXT NOT NULL DEFAULT '',
                quarantined_at TEXT NOT NULL DEFAULT '2025-01-01T00:00:00.000000Z',
                PRIMARY KEY (table_name, record_id)
            );
            CREATE VIRTUAL TABLE candidate_search_fts USING fts5(
                candidate_profile_id UNINDEXED,
                full_name,
                email,
                current_title,
                tags,
                resume_text,
                tokenize = 'porter unicode61'
            );

            INSERT INTO candidate_sources (id, key, label, is_default)
                VALUES ('src-custom', 'custom', 'Custom', 0);
            INSERT INTO clients (id, name) VALUES ('c-1', 'Acme');
            INSERT INTO jobs (id, client_id, title) VALUES ('j-1', 'c-1', 'Eng');
            INSERT INTO pipeline_stages (id, job_id, name, position, stage_type)
                VALUES ('s-1', 'j-1', 'Applied', 0, 'applied');
            INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id, sync_seq)
                VALUES ('p-1', 'Grace', 'Hopper', 'grace@example.com', 'custom', 'src-custom', 10);
            INSERT INTO candidate_search_fts (candidate_profile_id, full_name, email, current_title, tags, resume_text)
                VALUES ('p-1', 'Grace Hopper', 'grace@example.com', '', '', '');
            INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, applied_at, updated_at, sync_seq)
                VALUES ('a-1', 'j-1', 'p-1', 's-1', '2025-01-02T00:00:00.000000Z', '2025-01-05T12:30:00.000000Z', 77);
            INSERT INTO calendar_events (id, title, starts_at, ends_at, candidate_profile_id, sync_seq)
                VALUES ('e-1', 'Screen', '2025-03-01 09:00:00', '2025-03-01T10:00:00+00:00', 'p-1', 88);
            INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at)
                VALUES ('clients', 'c-1', 'unique_constraint_conflict', '2025-02-01T00:00:00.000000Z');
            PRAGMA user_version = 6;
            "#,
        )?;

        let db = Database::new(conn)?;
        let c = db.write_conn();

        let user_version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(user_version, 7);

        let fk_violations: i64 =
            c.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })?;
        assert_eq!(fk_violations, 0);

        // 1. candidate_profiles.source_id ON DELETE SET NULL + trg_candidate_profiles_delete restored
        c.execute("DELETE FROM candidate_sources WHERE id = 'src-custom'", [])?;
        let source_id_after: Option<String> = c.query_row(
            "SELECT source_id FROM candidate_profiles WHERE id = 'p-1'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(source_id_after, None);

        let trg_exists: i64 = c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name = 'trg_candidate_profiles_delete'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(trg_exists, 1);

        // 2. job_applications.stage_entered_at backfilled without altering sync_seq
        let (stage_entered_at, app_sync_seq): (Option<String>, i64) = c.query_row(
            "SELECT stage_entered_at, sync_seq FROM job_applications WHERE id = 'a-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(
            stage_entered_at.as_deref(),
            Some("2025-01-05T12:30:00.000000Z")
        );
        assert_eq!(app_sync_seq, 77);

        // 3. calendar_events timestamps normalized without altering sync_seq
        let (starts_at, ends_at, ev_sync_seq): (String, String, i64) = c.query_row(
            "SELECT starts_at, ends_at, sync_seq FROM calendar_events WHERE id = 'e-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(starts_at, "2025-03-01T09:00:00.000000Z");
        assert_eq!(ends_at, "2025-03-01T10:00:00.000000Z");
        assert_eq!(ev_sync_seq, 88);

        // 4. sync_conflicts v7 columns + partial index
        let (direction, change_json, retry_count): (String, Option<String>, i64) = c.query_row(
            "SELECT direction, change_json, retry_count FROM sync_conflicts WHERE table_name = 'clients' AND record_id = 'c-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(direction, "push");
        assert_eq!(change_json, None);
        assert_eq!(retry_count, 0);

        let idx_exists: i64 = c.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'idx_sync_conflicts_pull_retry'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(idx_exists, 1);

        // Hard delete on candidate_profiles triggers FTS cleanup
        c.execute("DELETE FROM candidate_profiles WHERE id = 'p-1'", [])?;
        let fts_count: i64 = c.query_row(
            "SELECT COUNT(*) FROM candidate_search_fts WHERE candidate_profile_id = 'p-1'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(fts_count, 0);

        Ok(())
    }
}
