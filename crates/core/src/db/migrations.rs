use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::collections::{hash_map::Entry, HashMap, HashSet};

use super::{
    migrate_v5, migrate_v6, migrate_v7, new_uuid_v7, Database, CURRENT_SCHEMA_VERSION,
    DEFAULT_SCHEMA,
};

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

pub(super) const COLUMN_MIGRATIONS: &[(&str, &str, &str)] = &[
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

impl Database {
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

    pub(super) fn backfill_sources_and_emails(tx: &Connection) -> Result<()> {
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
        let mut conn = self.try_write_conn()?;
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
}
