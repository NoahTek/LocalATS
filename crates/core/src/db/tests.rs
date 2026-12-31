use std::collections::HashSet;

use anyhow::Result;
use rusqlite::{params, Connection};

use super::migrations::COLUMN_MIGRATIONS;
use super::{Database, ReadPool, ReadPoolInner, CURRENT_SCHEMA_VERSION, DEFAULT_SCHEMA};
use crate::models::{NewCandidateProfile, UpdateCandidateProfile};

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
        NewClient, NewJob, NewJobApplication, StageDeleteMigration, StageType, UpdateJobPipeline,
        UpdatePipelineStageInput,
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

    let (tags, updated_at, sync_seq): (Option<String>, String, i64) = db.read_conn().query_row(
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

#[test]
fn file_backed_read_pool_allows_concurrent_readers() -> Result<()> {
    let dir = tempfile::TempDir::new()?;
    let db = Database::open(dir.path().join("concurrent_read.db"))?;
    db.set_setting("pool_check", "ok")?;

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let db = db.clone();
        let barrier = std::sync::Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || -> Result<String> {
            let conn = db.read_conn();
            // Both threads must hold a reader guard at the same time to pass the barrier.
            barrier.wait();
            let val: String = conn.query_row(
                "SELECT value FROM app_settings WHERE key = 'pool_check'",
                [],
                |r| r.get(0),
            )?;
            Ok(val)
        }));
    }

    for handle in handles {
        let val = handle.join().expect("reader thread panicked")?;
        assert_eq!(val, "ok");
    }

    Ok(())
}

#[test]
fn read_pool_try_acquire_returns_err_when_open_fails() -> Result<()> {
    let dir = tempfile::TempDir::new()?;
    let db_path = dir.path().join("pool_err.db");
    let _db = Database::open(&db_path)?;

    let missing_path = dir.path().join("does_not_exist").join("reader.db");
    let initial = ReadPool::open_reader(&db_path)?;
    let pool = ReadPool {
        path: missing_path,
        max_size: 2,
        state: std::sync::Mutex::new(ReadPoolInner {
            idle: vec![initial],
            created: 1,
        }),
        available: std::sync::Condvar::new(),
    };

    // Consume the initial idle connection so the next try_acquire must open a new one.
    let _held = pool.try_acquire()?;
    let err = pool.try_acquire().unwrap_err();
    assert!(
        err.to_string()
            .contains("Failed to open SQLite reader connection"),
        "unexpected error: {err:#}"
    );
    let Ok(state) = pool.state.lock() else {
        panic!("pool mutex unexpectedly poisoned");
    };
    assert_eq!(
        state.created, 1,
        "reserved pool slot must be released after open failure"
    );

    Ok(())
}

#[test]
fn read_pool_release_does_not_panic_when_mutex_poisoned() -> Result<()> {
    let dir = tempfile::TempDir::new()?;
    let db_path = dir.path().join("pool_poison.db");
    let _db = Database::open(&db_path)?;

    let pool = std::sync::Arc::new(ReadPool::new(&db_path, 2)?);
    let held = pool.try_acquire()?;

    let pool_clone = std::sync::Arc::clone(&pool);
    let _ = std::thread::spawn(move || {
        let Ok(_guard) = pool_clone.state.lock() else {
            return;
        };
        panic!("intentional poison");
    })
    .join();

    // Must not panic or abort even though the pool mutex is poisoned.
    pool.release(held);

    // Poison flag stays set so callers continue to receive an error.
    let err = pool.try_acquire().unwrap_err();
    assert!(
        err.to_string().contains("mutex poisoned"),
        "unexpected error: {err:#}"
    );
    let recovered = match pool.state.lock() {
        Err(poisoned) => poisoned.into_inner(),
        Ok(_) => panic!("expected poisoned mutex"),
    };
    assert_eq!(recovered.idle.len(), 1);

    Ok(())
}

#[test]
fn try_conn_helpers_return_err_on_poisoned_writer() -> Result<()> {
    let db = Database::open_in_memory()?;
    let db_clone = db.clone();
    let _ = std::thread::spawn(move || {
        let _guard = db_clone.write_conn();
        panic!("intentional writer poison");
    })
    .join();

    assert!(db.try_write_conn().is_err());
    assert!(db.try_read_conn().is_err());
    assert!(db.get_setting("any_key").is_err());
    assert!(db.set_setting("any_key", "val").is_err());

    Ok(())
}
