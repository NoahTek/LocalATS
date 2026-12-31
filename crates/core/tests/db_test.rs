use anyhow::Result;
use localats_core::db::Database;
use localats_core::models::{
    NewCandidateProfile, NewClient, NewJob, NewJobApplication, UpdateCandidateProfile,
};

#[test]
fn test_database_lifecycle_and_multi_client_workflow() -> Result<()> {
    let db = Database::open_in_memory()?;

    // 1. Create client
    let client = db.create_client(&NewClient {
        name: "Acme Corp".to_string(),
        website: Some("https://acme.example.com".to_string()),
        contact_name: Some("Jane Smith".to_string()),
        contact_email: Some("jane@acme.example.com".to_string()),
        contact_phone: Some("+91 98111 22334".to_string()),
        fee_percentage: Some(20.0),
        notes: Some("Strict 30-day candidate exclusivity".to_string()),
    })?;
    assert_eq!(client.name, "Acme Corp");
    assert_eq!(client.fee_percentage, Some(20.0));

    // 2. Create job under client (verifying INR default currency)
    let job = db.create_job(&NewJob {
        client_id: client.id.clone(),
        title: "Staff Backend Engineer".to_string(),
        department: Some("Core Platform".to_string()),
        location: Some("Bangalore (Hybrid)".to_string()),
        employment_type: None, // Defaults to FullTime
        salary_min: Some(3500000.0),
        salary_max: Some(5000000.0),
        currency: None, // Defaults to "INR"
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: Some("Lead distributed systems and Rust microservices".to_string()),
        pipeline_stages: None,
        save_as_client_default: None,
    })?;
    assert_eq!(job.currency, "INR");
    assert_eq!(job.client_id, client.id);

    // 3. Verify auto-generated pipeline stages
    let stages = db.list_stages_for_job(&job.id)?;
    assert_eq!(stages.len(), 7);
    assert_eq!(stages[0].name, "Applied");
    assert_eq!(stages[0].position, 0);
    assert_eq!(stages[1].name, "Screening");
    assert_eq!(stages[1].position, 1);
    assert_eq!(stages[2].name, "Interview");
    assert_eq!(stages[2].position, 2);

    // 4. Create candidate in global talent pool
    let candidate = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Hardik".to_string(),
        last_name: "Sheth".to_string(),
        email: Some("hardik.sheth@example.com".to_string()),
        phone: Some("+91 90330 42842".to_string()),
        linkedin_url: Some("https://linkedin.com/in/hardiksheth".to_string()),
        current_company: Some("Fintech Corp".to_string()),
        current_title: Some("Senior Systems Architect".to_string()),
        source: Some("naukri".to_string()),
        tags: Some("Rust, Distributed Systems, High Throughput".to_string()),
        notes: Some("Open to relocate to Bangalore".to_string()),
        ..Default::default()
    })?;
    assert_eq!(candidate.full_name(), "Hardik Sheth");

    // 5. Submit candidate to job (Talent Pool -> Job Application)
    let screening_stage = &stages[1];
    let application = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id.clone(),
        candidate_profile_id: candidate.id.clone(),
        current_stage_id: Some(screening_stage.id.clone()),
        stage_position: Some(0),
        rating: Some(5),
        status: Some("active".to_string()),
    })?;
    assert_eq!(
        application.current_stage_id.as_deref(),
        Some(screening_stage.id.as_str())
    );

    // 6. Verify cross-job submissions for candidate
    let submissions = db.list_submissions_for_candidate(&candidate.id)?;
    assert_eq!(submissions.len(), 1);
    assert_eq!(submissions[0].client_name, "Acme Corp");
    assert_eq!(submissions[0].job_title, "Staff Backend Engineer");
    assert_eq!(submissions[0].stage_name, Some("Screening".to_string()));

    // 7. Verify board cards for the job's Kanban view
    let cards = db.list_board_cards_for_job(&job.id)?;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].full_name, "Hardik Sheth");
    assert_eq!(cards[0].rating, Some(5));

    // 8. Test stage movement (e.g., Screening -> Client Interview)
    let interview_stage = &stages[2];
    db.move_candidate_stage(&application.id, &interview_stage.id, 0)?;

    let updated_submissions = db.list_submissions_for_candidate(&candidate.id)?;
    assert_eq!(
        updated_submissions[0].stage_name,
        Some("Interview".to_string())
    );

    // 9. Add resume and test FTS5 search
    db.add_resume(
        &candidate.id,
        "Hardik_Sheth_CV.pdf",
        "/data/resumes/hardik_sheth.pdf",
        Some(102400),
        Some("Deep experience with Tokio asynchronous runtime, Raft consensus, and microservices in Rust."),
    )?;

    // Search by keyword inside resume text
    let fts_results = db.search_candidates_fts("asynchronous", 10)?;
    assert_eq!(fts_results.len(), 1);
    assert_eq!(fts_results[0].id, candidate.id);

    // Verify FTS5 snippet preview and submission count in Talent Pool query
    let pool_hits = db.query_talent_pool("asynchronous", None, 10, None, None)?;
    assert_eq!(pool_hits.len(), 1);
    assert_eq!(pool_hits[0].submission_count, 1);
    let snippet = pool_hits[0]
        .cv_snippet
        .as_deref()
        .expect("expected cv_snippet");
    assert!(
        snippet.contains("[[asynchronous]]"),
        "unexpected snippet: {snippet}"
    );

    // Search by keyword in name or tags
    let name_search = db.search_candidates_fts("Hardik", 10)?;
    assert_eq!(name_search.len(), 1);

    // 10. Verify vertical card position preservation on reorder & cross-stage drop
    let cand2 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Priya".to_string(),
        last_name: "Nair".to_string(),
        email: Some("priya.nair@example.com".to_string()),
        phone: None,
        linkedin_url: None,
        current_company: None,
        current_title: Some("Systems Engineer".to_string()),
        source: Some("direct".to_string()),
        tags: None,
        notes: None,
        ..Default::default()
    })?;
    let cand3 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Rohan".to_string(),
        last_name: "Verma".to_string(),
        email: Some("rohan.verma@example.com".to_string()),
        phone: None,
        linkedin_url: None,
        current_company: None,
        current_title: Some("Backend Lead".to_string()),
        source: Some("direct".to_string()),
        tags: None,
        notes: None,
        ..Default::default()
    })?;

    let app2 = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id.clone(),
        candidate_profile_id: cand2.id,
        current_stage_id: Some(interview_stage.id.clone()),
        stage_position: Some(1),
        rating: Some(4),
        status: Some("active".to_string()),
    })?;
    let app3 = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id.clone(),
        candidate_profile_id: cand3.id,
        current_stage_id: Some(interview_stage.id.clone()),
        stage_position: Some(2),
        rating: Some(5),
        status: Some("active".to_string()),
    })?;

    // Move app3 to position 0 (top of Client Interview)
    db.move_candidate_stage(&app3.id, &interview_stage.id, 0)?;
    let ordered: Vec<String> = db
        .list_board_cards_for_job(&job.id)?
        .into_iter()
        .filter(|c| c.stage_id == interview_stage.id)
        .map(|c| c.application_id)
        .collect();
    assert_eq!(
        ordered,
        vec![app3.id.clone(), application.id.clone(), app2.id.clone()]
    );

    // Move app2 to index 1 (middle)
    db.move_candidate_stage(&app2.id, &interview_stage.id, 1)?;
    let ordered_mid: Vec<String> = db
        .list_board_cards_for_job(&job.id)?
        .into_iter()
        .filter(|c| c.stage_id == interview_stage.id)
        .map(|c| c.application_id)
        .collect();
    assert_eq!(ordered_mid, vec![app3.id, app2.id, application.id]);

    Ok(())
}

#[test]
fn test_file_backed_wal_concurrent_reads_and_writes() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("wal_concurrency.db");
    let db = Database::open(&db_path)?;

    let seed_client = db.create_client(&NewClient {
        name: "Initial WAL Client".to_string(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    assert_eq!(
        db.get_client(&seed_client.id)?.map(|c| c.name),
        Some("Initial WAL Client".to_string())
    );

    let writer_db = db.clone();
    let reader_db = db.clone();

    let writer_handle = std::thread::spawn(move || -> anyhow::Result<()> {
        for i in 0..10 {
            writer_db.create_candidate_profile(&NewCandidateProfile {
                first_name: format!("Cand{i}"),
                last_name: "Wal".to_string(),
                email: Some(format!("cand{i}@wal.example.com")),
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: Some("Rust Engineer".to_string()),
                source: Some("direct".to_string()),
                tags: Some("Rust, SQLite".to_string()),
                notes: None,
                ..Default::default()
            })?;
        }
        Ok(())
    });

    let reader_handle = std::thread::spawn(move || -> anyhow::Result<()> {
        for _ in 0..20 {
            let clients = reader_db.list_clients()?;
            assert!(!clients.is_empty());
            let _ = reader_db.query_talent_pool("Rust", None, 50, None, None)?;
        }
        Ok(())
    });

    writer_handle.join().expect("writer thread panicked")?;
    reader_handle.join().expect("reader thread panicked")?;

    let all_candidates = db.list_candidate_profiles(None)?;
    assert_eq!(all_candidates.len(), 10);
    let hits = db.search_candidates_fts("Rust", 20)?;
    assert_eq!(hits.len(), 10);

    Ok(())
}

#[test]
fn test_update_multiple_candidates_without_email() -> anyhow::Result<()> {
    let db = Database::open_in_memory()?;

    let c1 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Alice".to_string(),
        last_name: "One".to_string(),
        email: None,
        ..Default::default()
    })?;
    let c2 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Bob".to_string(),
        last_name: "Two".to_string(),
        email: Some("   ".to_string()),
        ..Default::default()
    })?;

    assert_eq!(c1.email, None);
    assert_eq!(c2.email, None);

    let updated_c1 = db.update_candidate_profile(
        &c1.id,
        &UpdateCandidateProfile {
            first_name: "Alice".to_string(),
            last_name: "Updated".to_string(),
            email: Some("".to_string()),
            tags: Some("Rust".to_string()),
            ..Default::default()
        },
    )?;
    let updated_c2 = db.update_candidate_profile(
        &c2.id,
        &UpdateCandidateProfile {
            first_name: "Bob".to_string(),
            last_name: "Updated".to_string(),
            email: Some("   ".to_string()),
            notes: Some("No email yet".to_string()),
            ..Default::default()
        },
    )?;

    assert_eq!(updated_c1.email, None);
    assert_eq!(updated_c1.last_name, "Updated");
    assert_eq!(updated_c2.email, None);
    assert_eq!(updated_c2.notes.as_deref(), Some("No email yet"));

    Ok(())
}

#[test]
fn test_pipeline_update_application_status_and_delete() -> Result<()> {
    let db = Database::open_in_memory()?;

    let client = db.create_client(&NewClient {
        name: "Pipeline Corp".to_string(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;

    let job = db.create_job(&NewJob {
        client_id: client.id,
        title: "Rust Engineer".to_string(),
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
    let screening_stage = &stages[1];

    let candidate = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Maya".to_string(),
        last_name: "Rao".to_string(),
        email: Some("maya.rao@example.com".to_string()),
        ..Default::default()
    })?;

    let app = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id.clone(),
        candidate_profile_id: candidate.id.clone(),
        current_stage_id: Some(screening_stage.id.clone()),
        stage_position: Some(0),
        rating: None,
        status: Some("active".to_string()),
    })?;

    // 1. Update pipeline removing "Screening" -> candidate should migrate to "Applied"
    let applied_stage = &stages[0];
    let req = localats_core::models::UpdateJobPipeline {
        stages: vec![
            localats_core::models::UpdatePipelineStageInput {
                id: Some(applied_stage.id.clone()),
                name: "Applied".to_string(),
                stage_type: localats_core::models::StageType::Applied,
            },
            localats_core::models::UpdatePipelineStageInput {
                id: None,
                name: "Technical".to_string(),
                stage_type: localats_core::models::StageType::default(),
            },
            localats_core::models::UpdatePipelineStageInput {
                id: None,
                name: "Offer".to_string(),
                stage_type: localats_core::models::StageType::default(),
            },
        ],
        delete_stage_migrations: vec![localats_core::models::StageDeleteMigration {
            stage_id: screening_stage.id.clone(),
            move_to_stage_id: Some(applied_stage.id.clone()),
        }],
        save_as_client_default: false,
    };
    let updated_stages = db.update_job_pipeline(&job.id, &req)?;
    assert!(!updated_stages.iter().any(|s| s.id == screening_stage.id));
    assert!(updated_stages.iter().any(|s| s.name == "Technical"));
    assert_eq!(updated_stages[0].name, "Applied");

    let cards = db.list_board_cards_for_job(&job.id)?;
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].stage_id, updated_stages[0].id);

    // 2. Update application status
    db.update_application_status(&app.id, "rejected")?;
    let submissions = db.list_submissions_for_candidate(&candidate.id)?;
    assert_eq!(submissions[0].status, "rejected");

    // 3. Delete job application
    db.delete_job_application(&app.id)?;
    let cards_after_delete = db.list_board_cards_for_job(&job.id)?;
    assert!(cards_after_delete.is_empty());

    Ok(())
}

#[test]
fn test_tags_and_sources_crud_and_ats_delete_candidate_cleanup() -> Result<()> {
    let db = Database::open_in_memory()?;

    // 1. Candidate sources CRUD
    let src = db.create_candidate_source("Referral Portal")?;
    let updated_src = db.update_candidate_source(&src.id, "Employee Referral")?;
    assert_eq!(updated_src.label, "Employee Referral");
    db.delete_candidate_source(&src.id)?;
    let sources = db.list_candidate_sources()?;
    assert!(!sources.iter().any(|s| s.id == src.id));

    // 2. Tags CRUD
    let tag = db.create_tag("Rustlang")?;
    let updated_tag = db.update_tag(&tag.id, "Rust")?;
    assert_eq!(updated_tag.name, "Rust");
    db.delete_tag(&tag.id)?;
    let tags = db.list_tags()?;
    assert!(!tags.iter().any(|t| t.id == tag.id));

    // 3. services::ats::delete_candidate cleans up stored resume files
    let candidate = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Kiran".to_string(),
        last_name: "Patel".to_string(),
        email: Some("kiran.patel@example.com".to_string()),
        ..Default::default()
    })?;

    let storage_dir = localats_core::services::resume::get_resume_storage_dir()?;
    let temp_resume = storage_dir.join(format!("kiran_cv_{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&temp_resume, "Kiran Patel Resume")?;
    assert!(temp_resume.exists());

    db.add_resume(
        &candidate.id,
        "kiran_cv.txt",
        &temp_resume.to_string_lossy(),
        Some(18),
        Some("Kiran Patel Resume"),
    )?;

    localats_core::services::ats::delete_candidate(&db, &candidate.id)
        .map_err(|e| anyhow::anyhow!(e))?;

    // Blobs are retained for the 30-day tombstone window so LWW resurrection stays intact.
    assert!(
        temp_resume.exists(),
        "resume file should be retained during the tombstone retention window"
    );
    assert!(db.get_candidate_profile(&candidate.id)?.is_none());

    let _ = std::fs::remove_file(&temp_resume);

    Ok(())
}

#[test]
fn test_v4_database_upgrades_to_v6_with_rfc3339_timestamps() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("v4_legacy.db");

    {
        let conn = rusqlite::Connection::open(&db_path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE candidate_sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT NOT NULL UNIQUE,
                label TEXT NOT NULL,
                is_default INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 09:30:00'
            );
            CREATE TABLE clients (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                website TEXT,
                contact_name TEXT,
                contact_email TEXT,
                contact_phone TEXT,
                fee_percentage REAL,
                notes TEXT,
                default_pipeline_stages TEXT,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 09:30:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-02 10:45:00'
            );
            CREATE TABLE jobs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                department TEXT,
                location TEXT,
                employment_type TEXT NOT NULL DEFAULT 'FullTime',
                salary_min REAL,
                salary_max REAL,
                currency TEXT NOT NULL DEFAULT 'INR',
                fee_percentage REAL,
                status TEXT NOT NULL DEFAULT 'Open',
                description TEXT,
                created_at DATETIME NOT NULL DEFAULT '2026-01-02 11:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-03 12:15:00'
            );
            CREATE TABLE pipeline_stages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                position INTEGER NOT NULL,
                stage_type TEXT NOT NULL DEFAULT 'standard',
                created_at DATETIME NOT NULL DEFAULT '2026-01-02 11:00:00'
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
                source TEXT,
                source_id INTEGER REFERENCES candidate_sources(id) ON DELETE SET NULL,
                tags TEXT,
                notes TEXT,
                created_at DATETIME NOT NULL DEFAULT '2026-01-03 08:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-04 14:20:00'
            );
            CREATE TABLE job_applications (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                current_stage_id INTEGER REFERENCES pipeline_stages(id) ON DELETE SET NULL,
                stage_position INTEGER NOT NULL DEFAULT 0,
                rating INTEGER,
                status TEXT NOT NULL DEFAULT 'active',
                applied_at DATETIME NOT NULL DEFAULT '2026-01-04 09:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-04 15:00:00'
            );
            CREATE TABLE candidate_resumes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                raw_text TEXT,
                uploaded_at DATETIME NOT NULL DEFAULT '2026-01-04 09:05:00'
            );
            CREATE TABLE job_attachments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                mime_type TEXT,
                uploaded_at DATETIME NOT NULL DEFAULT '2026-01-04 09:10:00'
            );
            CREATE TABLE candidate_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                candidate_profile_id INTEGER NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                job_application_id INTEGER REFERENCES job_applications(id) ON DELETE SET NULL,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-04 10:00:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-04 10:00:00'
            );
            CREATE TABLE client_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                client_id INTEGER NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-04 10:00:00'
            );
            CREATE TABLE job_notes (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                content TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                created_at DATETIME NOT NULL DEFAULT '2026-01-04 10:00:00'
            );
            CREATE TABLE tags (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 09:30:00'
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

            INSERT INTO candidate_sources (id, key, label, is_default) VALUES (1, 'direct', 'Direct', 1);
            INSERT INTO clients (id, name) VALUES (1, 'Legacy Corp');
            INSERT INTO jobs (id, client_id, title) VALUES (1, 1, 'Systems Engineer');
            INSERT INTO pipeline_stages (id, job_id, name, position, stage_type) VALUES (1, 1, 'Applied', 0, 'applied');
            INSERT INTO candidate_profiles (id, first_name, last_name, email, source, source_id)
                VALUES (1, 'Grace', 'Hopper', 'grace@example.com', 'direct', 1);
            INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id)
                VALUES (1, 1, 1, 1);
            INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, raw_text)
                VALUES (1, 1, 'grace.pdf', '/tmp/grace.pdf', 'Compiler pioneer');
            INSERT INTO job_attachments (id, job_id, file_name, file_path)
                VALUES (1, 1, 'spec.pdf', '/tmp/spec.pdf');
            INSERT INTO candidate_notes (id, candidate_profile_id, job_application_id, content)
                VALUES (1, 1, 1, 'Strong compiler background');
            INSERT INTO client_notes (id, client_id, content) VALUES (1, 1, 'Enterprise');
            INSERT INTO job_notes (id, job_id, content) VALUES (1, 1, 'Priority');
            INSERT INTO tags (id, name) VALUES (1, 'Compilers');
            INSERT INTO candidate_tags (candidate_profile_id, tag_id) VALUES (1, 1);
            INSERT INTO calendar_events (id, title, candidate_profile_id, job_id, job_application_id, client_id)
                VALUES (1, 'Tech Screen', 1, 1, 1, 1);
            INSERT INTO event_notes (id, calendar_event_id, content) VALUES (1, 1, 'Prepare questions');
            INSERT INTO skill_aliases (surface_form, canonical_name) VALUES ('cobol', 'COBOL');
            INSERT INTO app_settings (key, value) VALUES ('ocr_engine', 'off');
            PRAGMA user_version = 4;
            "#,
        )?;
    }

    let db = Database::open(&db_path)?;
    let clients = db.list_clients()?;
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].name, "Legacy Corp");

    let conn = rusqlite::Connection::open(&db_path)?;
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    assert_eq!(user_version, 7);

    let fk_violations: i64 =
        conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })?;
    assert_eq!(fk_violations, 0);

    let timestamp_checks = [
        ("clients", "created_at"),
        ("clients", "updated_at"),
        ("jobs", "created_at"),
        ("jobs", "updated_at"),
        ("candidate_profiles", "created_at"),
        ("candidate_profiles", "updated_at"),
        ("candidate_resumes", "uploaded_at"),
        ("job_attachments", "uploaded_at"),
        ("calendar_events", "created_at"),
        ("calendar_events", "updated_at"),
        ("event_notes", "created_at"),
    ];
    for (table, col) in timestamp_checks {
        let ts: String =
            conn.query_row(&format!("SELECT {col} FROM {table} LIMIT 1"), [], |r| {
                r.get(0)
            })?;
        assert!(
            !ts.contains(' '),
            "{table}.{col} should not contain space separator: {ts}"
        );
        assert!(
            ts.contains('T') && ts.ends_with('Z'),
            "{table}.{col} should be RFC 3339 UTC: {ts}"
        );
    }

    Ok(())
}

#[test]
fn test_intermediate_text_keyed_db_missing_v5_columns_migrates_cleanly() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("intermediate_text.db");

    {
        let conn = rusqlite::Connection::open(&db_path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE clients (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                website TEXT,
                contact_name TEXT,
                contact_email TEXT,
                contact_phone TEXT,
                fee_percentage REAL,
                notes TEXT,
                default_pipeline_stages TEXT,
                status TEXT NOT NULL DEFAULT 'active',
                created_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z'
            );
            CREATE TABLE jobs (
                id TEXT PRIMARY KEY,
                client_id TEXT NOT NULL REFERENCES clients(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                department TEXT,
                location TEXT,
                employment_type TEXT NOT NULL DEFAULT 'FullTime',
                salary_min REAL,
                salary_max REAL,
                currency TEXT NOT NULL DEFAULT 'INR',
                fee_percentage REAL,
                status TEXT NOT NULL DEFAULT 'Open',
                description TEXT,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z'
            );
            CREATE TABLE candidate_profiles (
                id TEXT PRIMARY KEY,
                first_name TEXT NOT NULL,
                last_name TEXT NOT NULL,
                email TEXT,
                phone TEXT,
                linkedin_url TEXT,
                current_company TEXT,
                current_title TEXT,
                source TEXT,
                source_id TEXT,
                tags TEXT,
                notes TEXT,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z'
            );
            CREATE TABLE candidate_resumes (
                id TEXT PRIMARY KEY,
                candidate_profile_id TEXT NOT NULL REFERENCES candidate_profiles(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                raw_text TEXT,
                uploaded_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z'
            );
            CREATE TABLE job_attachments (
                id TEXT PRIMARY KEY,
                job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
                file_name TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_size INTEGER,
                mime_type TEXT,
                uploaded_at DATETIME NOT NULL DEFAULT '2026-01-01T00:00:00Z'
            );
            INSERT INTO clients (id, name) VALUES ('00000000-0000-7000-8000-000000000101', 'Mid Corp');
            INSERT INTO jobs (id, client_id, title) VALUES ('00000000-0000-7000-8000-000000000102', '00000000-0000-7000-8000-000000000101', 'Platform Engineer');
            INSERT INTO candidate_profiles (id, first_name, last_name, email, source) VALUES ('00000000-0000-7000-8000-000000000103', 'Linus', 'Torvalds', 'linus@example.com', 'direct');
            PRAGMA user_version = 5;
            "#,
        )?;
    }

    let db = Database::open(&db_path)?;
    assert_eq!(db.list_clients()?.len(), 1);
    assert_eq!(db.list_candidate_profiles(None)?.len(), 1);

    let conn = rusqlite::Connection::open(&db_path)?;
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    assert_eq!(user_version, 7);

    let has_deleted_at: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('candidate_profiles') WHERE name = 'deleted_at')",
        [],
        |r| r.get(0),
    )?;
    assert!(
        has_deleted_at,
        "expected deleted_at column to be added by COLUMN_MIGRATIONS"
    );

    let has_resume_blob_sha256: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('candidate_resumes') WHERE name = 'sha256')",
        [],
        |r| r.get(0),
    )?;
    assert!(
        has_resume_blob_sha256,
        "expected sha256 column on candidate_resumes"
    );

    Ok(())
}

#[test]
fn test_migrate_v5_rolls_back_on_foreign_key_violation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("v4_fk_violation.db");

    {
        let conn = rusqlite::Connection::open(&db_path)?;
        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = OFF;
            CREATE TABLE clients (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                created_at DATETIME NOT NULL DEFAULT '2026-01-01 09:30:00',
                updated_at DATETIME NOT NULL DEFAULT '2026-01-02 10:45:00'
            );
            INSERT INTO clients (id, name) VALUES (1, 'Legacy Corp');

            CREATE TABLE ext_parent (
                id INTEGER PRIMARY KEY
            );
            CREATE TABLE ext_child (
                id INTEGER PRIMARY KEY,
                parent_id INTEGER NOT NULL REFERENCES ext_parent(id)
            );
            -- Deliberate orphan row that is outside LEGACY_TABLES so migrate_v5
            -- preserves it and trips pragma_foreign_key_check inside the transaction.
            INSERT INTO ext_child (id, parent_id) VALUES (1, 999);

            PRAGMA user_version = 4;
            "#,
        )?;
    }

    let err = match Database::open(&db_path) {
        Ok(_) => anyhow::bail!("expected v5 migration to fail on foreign key violation"),
        Err(err) => err,
    };
    let err_msg = format!("{err:#}");
    assert!(
        err_msg.contains("Foreign key check failed"),
        "expected foreign key check failure error, got: {err_msg}"
    );

    // Confirm the migration transaction rolled back cleanly.
    let conn = rusqlite::Connection::open(&db_path)?;
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    assert_eq!(user_version, 4, "user_version must remain 4 after rollback");

    let client_id_type: String = conn.query_row(
        "SELECT type FROM pragma_table_info('clients') WHERE name = 'id'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(
        client_id_type.to_ascii_uppercase(),
        "INTEGER",
        "legacy clients table schema must be preserved after rollback"
    );

    let legacy_row_count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM clients WHERE id = 1 AND name = 'Legacy Corp'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(legacy_row_count, 1, "legacy row must remain intact");

    let has_leftover_legacy: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'clients_v4_legacy')",
        [],
        |r| r.get(0),
    )?;
    assert!(
        !has_leftover_legacy,
        "clients_v4_legacy must not remain after rollback"
    );

    Ok(())
}
